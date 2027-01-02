//! Running a job: expand templates, generate, write loose files or a zip.

use crate::{Container, Error, GerberSettings, Kind, OutJob, Output, Result, outputs};
use coppercraft_gerber::{Options, Plot};
use coppercraft_geom::{mm, to_mm};
use coppercraft_model::Project;
use coppercraft_model::pcb::Board;
use std::borrow::Cow;
use std::cell::RefCell;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct OutputReport {
    pub container: String,
    pub output: String,
    /// The folder or zip file the files went to.
    pub path: PathBuf,
    /// File names, relative to the folder or inside the zip.
    pub files: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Report {
    pub outputs: Vec<OutputReport>,
}

impl Report {
    pub fn warnings(&self) -> impl Iterator<Item = &str> {
        self.outputs.iter().flat_map(|o| o.warnings.iter().map(|w| w.as_str()))
    }
}

/// The date as `DD/MM/YY` and the time as `HH:MM` of Unix time `secs` at UTC offset `offset`
/// seconds, the way Altium's file headers write them.
pub(crate) fn parts_at(secs: u64, offset: i64) -> (String, String) {
    let local = secs as i64 + offset;
    let d = coppercraft_model::date::date_of(local);
    let day = local.rem_euclid(86400);
    (format!("{}/{}/{}", &d[8..10], &d[5..7], &d[2..4]), format!("{:02}:{:02}", day / 3600, day % 3600 / 60))
}

/// The date as `DD/MM/YY` and the time as `HH:MM` on the user's clock, as Altium's file headers
/// write them.
pub(crate) fn now_parts() -> (String, String) {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    parts_at(secs, coppercraft_model::date::local_offset(secs as i64))
}

/// The revision every output header and drawing shows: the project's `Revision` parameter
/// (the engine sets it from version control), or "-" when there is none.
pub(crate) fn revision(project: &Project) -> String {
    coppercraft_model::param(&project.params, "Revision").filter(|r| !r.is_empty()).unwrap_or("-").to_string()
}

pub use coppercraft_model::date::{date_from_epoch_days, today};

fn clean(s: &str) -> String {
    s.chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect()
}

/// Fill a name template's `{project}`, `{board}`, `{variant}` and `{date}` with the names, cleaned for a file name.
pub fn expand(template: &str, project: &str, board: &str, variant: &str, date: &str) -> String {
    template.replace("{project}", &clean(project)).replace("{board}", &clean(board)).replace("{variant}", &clean(variant)).replace("{date}", date)
}

struct Ctx<'a> {
    project: &'a str,
    board: &'a str,
    variant: &'a str,
    date: String,
    drawn: &'a Drawn,
    /// The enabled fab outputs of the same board that go with this one, by name: those of its own
    /// container, or of the whole job when it holds no Gerber or drill output.
    beside: Vec<(&'a str, &'a Kind)>,
    open: &'a OpenNets<'a>,
    /// Where a temporary file for this container goes.
    spool_in: &'a Path,
}

impl Ctx<'_> {
    fn expand(&self, t: &str) -> String {
        crate::expand(t, self.project, self.board, self.variant, &self.date)
    }
}

/// What tells one board's (or panel's) output folders from another's: its name, when the project has
/// more than one, and its number too if another board has that name.
pub fn board_suffix(project: &Project, index: usize) -> Option<String> {
    if project.boards.len() < 2 {
        return None;
    }
    let name = clean(&project.boards[index].name);
    let shared = project.boards.iter().filter(|b| clean(&b.name).eq_ignore_ascii_case(&name)).count() > 1;
    Some(if shared || name.is_empty() { format!("{name}{}", index + 1) } else { name })
}

/// A relative path that stays under its root: `..`, roots and prefixes are dropped.
fn safe_rel(s: &str) -> PathBuf {
    Path::new(s).components().filter_map(|c| if let Component::Normal(p) = c { Some(p) } else { None }).collect()
}

fn file_name(template: &str, default: &str, ctx: &Ctx) -> String {
    let f = ctx.expand(if template.is_empty() { default } else { template });
    safe_rel(&f).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| ctx.expand(default))
}

fn options(s: &GerberSettings) -> Options {
    Options { stem: s.stem.clone(), mask_expansion: mm(s.mask_expansion_mm), paste_expansion: mm(s.paste_expansion_mm), profile_width: mm(s.profile_width_mm), mechanical: s.mechanical.clone(), absolute: s.absolute }
}

/// A board by its place in the project, the settings it was drawn with, and its files.
type DrawnBoard = (usize, GerberSettings, Rc<Vec<Plot>>);

/// The Gerber and drill files of a run, each board drawn once for all outputs with the same
/// settings, and the fab warnings of each board, looked for once.
#[derive(Default)]
struct Drawn(RefCell<Vec<DrawnBoard>>, RefCell<std::collections::BTreeMap<usize, Vec<String>>>);

impl Drawn {
    fn of(&self, board: &Board, bi: usize, s: &GerberSettings) -> Rc<Vec<Plot>> {
        let key = GerberSettings { layers: vec![], exclude: vec![], ..s.clone() };
        let had = self.0.borrow().iter().find(|d| d.0 == bi && d.1 == key).map(|d| d.2.clone());
        had.unwrap_or_else(|| {
            let plots = Rc::new(coppercraft_gerber::plot(board, &options(&key)));
            self.0.borrow_mut().push((bi, key, plots.clone()));
            plots
        })
    }

    /// The files the Gerber and drill outputs among `kinds` write; with none of those, all that `s` draws.
    fn written(&self, board: &Board, bi: usize, kinds: &[(&str, &Kind)], s: &GerberSettings) -> Vec<Plot> {
        let mut out: Vec<Plot> = vec![];
        let mut any = false;
        for (_, kind) in kinds {
            if let Kind::Gerber(g) | Kind::NcDrill(g) = kind {
                any = true;
                out.extend(self.of(board, bi, g).iter().filter(|p| writes(kind, &p.name)).cloned());
            }
        }
        if !any {
            return self.of(board, bi, s).to_vec();
        }
        let mut seen = std::collections::HashSet::new();
        out.retain(|p| seen.insert(p.name.clone()));
        out
    }
}

/// Whether a Gerber or drill output of `kind` writes the file `name`.
fn writes(kind: &Kind, name: &str) -> bool {
    match kind {
        Kind::Gerber(s) => name.ends_with(".gbr") && s.keeps(name),
        Kind::NcDrill(_) => name.ends_with(".drl"),
        _ => false,
    }
}

/// Makes the files of the outputs this crate cannot make itself (the check reports, which need
/// the engine's checks): `None` for a kind it does not make.
pub type Made<'a> = dyn Fn(&Kind, Option<&str>) -> Option<Vec<(String, Vec<u8>)>> + 'a;

/// What a made file holds until its container is written.
enum Content {
    Bytes(Vec<u8>),
    /// A file too big to hold in memory.
    File(Spool),
}

/// A temporary file, removed when dropped.
struct Spool(PathBuf);

/// Where the temporary files of an output written under `folder` go: the folder, or the nearest
/// one above it that is there, so that nothing is made before the outputs are and the file is on
/// the same disk as they are. The system's temporary folder is not used: it is often in memory.
fn spool_folder(folder: &Path) -> &Path {
    folder.ancestors().find(|d| d.is_dir()).unwrap_or(Path::new("."))
}

impl Spool {
    fn step(project: &Project, bi: usize, variant: Option<&str>, warnings: &mut Vec<String>, dir: &Path) -> Result<Spool> {
        // The first name not taken, by this run or another in this process.
        let mut number = 0;
        let (spool, file) = loop {
            let path = dir.join(format!(".coppercraft-spool-{}-{number}.step", std::process::id()));
            match std::fs::File::create_new(&path) {
                Ok(file) => break (Spool(path), file),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
                Err(e) => return Err(e.into()),
            }
        };
        let mut file = std::io::BufWriter::new(file);
        let models = coppercraft_models::StepModels::new(project);
        crate::step::write_to(project, bi, variant, &crate::ipc2581::now(), warnings, &models, &mut file).map_err(|e| match e {
            crate::step::Failed::Write(e) => Error::from(e),
            crate::step::Failed::Refused(why) => Error::Step(why),
        })?;
        Ok(spool)
    }
}

impl Drop for Spool {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The warnings a board's fab files carry: its short circuits and open nets, found by the caller,
/// as `Made` is.
pub type OpenNets<'a> = dyn Fn(&Board) -> Vec<String> + 'a;

fn generate(out: &Output, project: &Project, board_index: Option<usize>, variant: Option<&str>, ctx: &Ctx, warnings: &mut Vec<String>, made: &Made) -> Result<Vec<(String, Content)>> {
    let bi = board_index.unwrap_or(0);
    let board = &project.boards[bi];
    if matches!(out.kind, Kind::Gerber(_) | Kind::NcDrill(_) | Kind::Ipc2581) {
        warnings.extend(ctx.drawn.1.borrow_mut().entry(bi).or_insert_with(|| (ctx.open)(board)).clone());
    }
    if matches!(out.kind, Kind::Gerber(_) | Kind::NcDrill(_) | Kind::GerberJob(_)) {
        coppercraft_gerber::check_vias(board).map_err(Error::Vias)?;
        for w in coppercraft_gerber::fab_warnings(board) {
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
    }
    Ok(match &out.kind {
        k @ (Kind::Gerber(s) | Kind::NcDrill(s)) => {
            let plots = ctx.drawn.of(board, bi, s);
            if matches!(k, Kind::Gerber(_)) {
                let missing: Vec<&str> = s.layers.iter().filter(|l| !plots.iter().any(|p| p.name.ends_with(".gbr") && l.eq_ignore_ascii_case(crate::layer_of(&p.name)))).map(String::as_str).collect();
                if !missing.is_empty() {
                    warnings.push(format!("no file for {}: the board has nothing to plot there", missing.join(", ")));
                }
            }
            plots.iter().filter(|p| writes(k, &p.name)).map(|p| (p.name.clone(), p.text.clone().into_bytes())).collect()
        }
        Kind::GerberJob(s) => {
            let files = ctx.drawn.written(board, bi, &ctx.beside, s);
            let (name, text) = coppercraft_gerber::job(board, &s.stem, &files.iter().collect::<Vec<_>>());
            vec![(name, text.into_bytes())]
        }
        Kind::Bom(s) => vec![(file_name(&s.file, &format!("{{project}}-BOM.{}", s.format.extension()), ctx), outputs::bom(project, board_index.map(|_| &**board), variant, s, warnings)?)],
        Kind::PickAndPlace(s) => vec![(file_name(&s.file, "{project}-PnP.csv", ctx), outputs::pnp(project, board, variant, s, warnings)?.into_bytes())],
        Kind::Netlist(s) => vec![(file_name(&s.file, &format!("{{project}}-netlist.{}", s.format.extension()), ctx), outputs::netlist(project, s, warnings).into_bytes())],
        Kind::FabNotes(s) => {
            let own = GerberSettings { stem: s.stem.clone(), ..Default::default() };
            let mut files: Vec<String> = ctx.drawn.written(board, bi, &ctx.beside, &own).into_iter().map(|p| p.name).collect();
            let jobs: Vec<&str> = ctx.beside.iter().filter_map(|(_, k)| if let Kind::GerberJob(g) = k { Some(g.stem.as_str()) } else { None }).collect();
            files.extend(if ctx.beside.is_empty() { vec![s.stem.as_str()] } else { jobs }.into_iter().map(|stem| coppercraft_gerber::job(board, stem, &[]).0));
            vec![(file_name(&s.file, "readme.txt", ctx), crate::fabnotes::readme(board, &files).into_bytes())]
        }
        Kind::SchematicPdf(_) if project.sheets.is_empty() => {
            warnings.push("no schematic sheets, so no schematic PDF (add sheets with sch.sheet.add, or turn this output off)".into());
            vec![]
        }
        Kind::SchematicPdf(settings) => vec![(ctx.expand("{project}-Schematic.pdf"), crate::pdfs::schematic_variant(project, &ctx.date, settings.unwrap_or_default(), Some(variant.unwrap_or(""))).map_err(Error::Pdf)?)],
        Kind::AssemblyPdf => vec![(ctx.expand("{project}-Assembly.pdf"), crate::pdfs::assembly(project, bi, variant, &ctx.date, warnings).map_err(Error::Pdf)?)],
        Kind::FabDrawingPdf => vec![(ctx.expand("{project}-Fab-Drawing.pdf"), crate::pdfs::fab_drawing(project, bi, &ctx.date).map_err(Error::Pdf)?)],
        Kind::Ipc2581 => vec![(ctx.expand("{project}-IPC-2581C.xml"), crate::ipc2581::write_with(project, bi, variant, &crate::ipc2581::now(), &openings(&ctx.beside, warnings), warnings).map_err(Error::Ipc2581)?.into_bytes())],
        Kind::Step => return Ok(vec![(ctx.expand("{project}-3D.step"), Content::File(Spool::step(project, bi, variant, warnings, ctx.spool_in)?))]),
        Kind::DrcReport | Kind::ErcReport | Kind::DesignCheck => match made(&out.kind, variant) {
            Some(files) => files,
            None => return Err(Error::Soon(format!("{} (check reports are made by the outjob.run command)", out.kind.id()))),
        },
        Kind::Unsupported { type_name } => return Err(Error::Soon(type_name.clone())),
        k => return Err(Error::Soon(k.id().into())),
    }
    .into_iter()
    .map(|(name, bytes)| (name, Content::Bytes(bytes)))
    .collect())
}

/// The enabled Gerber, drill and job file outputs of board `bi` in `containers` of a job run for
/// board `run_for`, whether or not this run makes them.
fn fab_outputs<'a>(containers: &'a [Container], project: &Project, run_for: usize, bi: usize) -> Vec<(&'a str, &'a Kind)> {
    let of = |o: &Output| o.source.as_deref().filter(|n| !n.is_empty()).map_or(Some(run_for), |n| project.boards.iter().position(|b| b.name == n));
    let enabled = containers.iter().flat_map(|c| &c.outputs).filter(|o| o.enabled && of(o) == Some(bi));
    enabled.filter(|o| matches!(o.kind, Kind::Gerber(_) | Kind::NcDrill(_) | Kind::GerberJob(_))).map(|o| (o.name.as_str(), &o.kind)).collect()
}

/// Each Gerber and drill output of `outputs`, and whether it writes from absolute zero.
fn origins<'a>(outputs: &[(&'a str, &Kind)]) -> Vec<(&'a str, bool)> {
    outputs.iter().filter_map(|(name, kind)| if let Kind::Gerber(g) | Kind::NcDrill(g) = kind { Some((*name, g.absolute)) } else { None }).collect()
}

/// The mask and paste openings of the Gerber outputs in `beside`, for a file that has settings of
/// neither. Warns when the outputs differ: the first is followed.
fn openings(beside: &[(&str, &Kind)], warnings: &mut Vec<String>) -> Options {
    let mut gerbers = beside.iter().filter_map(|(name, kind)| if let Kind::Gerber(g) = kind { Some((*name, g)) } else { None });
    let Some((name, first)) = gerbers.next() else { return Options::default() };
    let of = |g: &GerberSettings| (g.mask_expansion_mm, g.paste_expansion_mm);
    let other: Vec<&str> = gerbers.filter(|(_, g)| of(g) != of(first)).map(|x| x.0).collect();
    if !other.is_empty() {
        warnings.push(format!("the mask and paste openings are those of {name}, and {} has others (set the mask and paste expansion the same on all of them)", other.join(", ")));
    }
    options(first)
}

/// Output `o` of `board`, with a pick and place file taking absolute zero from the job's Gerber and
/// drill outputs of that board (`gerbers`) so the files line up. Warns when they differ among
/// themselves or from its settings. Any other output is as it was.
fn on_one_origin<'a>(o: &'a Output, board: &Board, gerbers: &[(&str, bool)], warnings: &mut Vec<String>) -> Cow<'a, Output> {
    let Kind::PickAndPlace(s) = &o.kind else { return Cow::Borrowed(o) };
    let absolute = s.absolute || !gerbers.is_empty() && gerbers.iter().all(|g| g.1);
    let origin = board.options.as_ref().map(|o| o.origin).unwrap_or_default();
    let other: Vec<&str> = gerbers.iter().filter(|g| g.1 != absolute).map(|g| g.0).collect();
    if (origin.x, origin.y) != (0, 0) && !other.is_empty() {
        let (user, zero) = (format!("the user origin ({:.3}, {:.3}) mm", to_mm(origin.x), to_mm(origin.y)), "the board's absolute zero".to_string());
        let (mine, theirs) = if absolute { (zero, user) } else { (user, zero) };
        warnings.push(format!("positions are measured from {mine}, but {} from {theirs}, so the files do not line up (set `absolute` the same on all of them)", other.join(", ")));
    }
    Cow::Owned(Output { kind: Kind::PickAndPlace(crate::PnpSettings { absolute, ..s.clone() }), ..o.clone() })
}

type Generated<'a> = (&'a Output, Vec<(String, Content)>, Option<&'a str>, Vec<String>);

fn selected(c: &Container, o: &Output, only: Option<&str>) -> bool {
    o.enabled && only.is_none_or(|w| c.name.eq_ignore_ascii_case(w) || o.name.eq_ignore_ascii_case(w))
}

/// The bills this run makes files of: the board and variant of each BOM, pick and place, assembly
/// drawing and IPC-2581 output, once each.
pub fn bills(job: &OutJob, project: &Project, board_index: usize, only: Option<&str>) -> Vec<(usize, Option<String>)> {
    let active = project.active_variant().map(|v| v.name.as_str());
    let mut out = vec![];
    for (o, board) in made_from(job, project, board_index, only).filter(|(o, _)| matches!(o.kind, Kind::Bom(_) | Kind::PickAndPlace(_) | Kind::AssemblyPdf | Kind::Ipc2581)) {
        let one = (board, job.builds(Some(o), active).map(str::to_string));
        if !out.contains(&one) {
            out.push(one);
        }
    }
    out
}

/// Each output this run makes, with the board it is made from. One whose board is not there is left
/// out: that stops the run itself.
fn made_from<'a>(job: &'a OutJob, project: &'a Project, board_index: usize, only: Option<&'a str>) -> impl Iterator<Item = (&'a Output, usize)> {
    job.containers.iter().flat_map(move |c| c.outputs.iter().filter(move |o| selected(c, o, only))).filter_map(move |o| {
        let board = o.source.as_deref().filter(|n| !n.is_empty()).map_or(Some(board_index), |n| project.boards.iter().position(|b| b.name == n));
        Some((o, board?))
    })
}

/// What the imports of the boards this run makes copper or holes of could not hold, each said once:
/// those files would be wrong.
pub fn not_held(job: &OutJob, project: &Project, board_index: usize, only: Option<&str>) -> Vec<String> {
    let mut out = vec![];
    for (_, board) in made_from(job, project, board_index, only).filter(|(o, _)| matches!(o.kind, Kind::Gerber(_) | Kind::NcDrill(_) | Kind::Ipc2581)) {
        for w in coppercraft_model::panel::not_held(project, board) {
            if !out.contains(&w) {
                out.push(w);
            }
        }
    }
    out
}

/// A container's folder, or zip without its extension, relative to the output root: its template filled in,
/// kept under the root, and told apart by `suffix`, which stands for `{board}` where the template
/// names it, so two boards of one name never share a folder.
pub fn container_folder(folder: &str, project: &str, board: &str, variant: &str, date: &str, suffix: Option<&str>) -> PathBuf {
    let mut rel = safe_rel(&expand(folder, project, suffix.unwrap_or(board), variant, date));
    if !folder.contains("{board}") && let Some(suffix) = suffix {
        match rel.file_name() {
            Some(last) => {
                let mut name = last.to_os_string();
                name.push(format!("-{suffix}"));
                rel.set_file_name(name);
            }
            None => rel.push(suffix),
        }
    }
    rel
}

/// How a file of `size` bytes goes into a zip. An entry over 4 GB has to be marked large when it is
/// started; only those are, so every other zip stays readable by tools without ZIP64. The mark
/// comes a little early because packing can make a file slightly longer.
fn zip_entry(size: u64) -> zip::write::SimpleFileOptions {
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    options.large_file(size >= 0xFF00_0000)
}

/// Write what a container's outputs made to its folder or zip.
fn write_container(c: &Container, folder: &Path, generated: Vec<Generated>) -> Result<Vec<OutputReport>> {
    let mut out = vec![];
    let mut zip = None;
    let path = if c.zip {
        let mut p = folder.as_os_str().to_os_string();
        p.push(".zip");
        let p = PathBuf::from(p);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        zip = Some(zip::ZipWriter::new(std::fs::File::create(&p)?));
        p
    } else {
        if generated.iter().any(|g| !g.1.is_empty()) {
            std::fs::create_dir_all(folder)?;
        }
        folder.to_path_buf()
    };
    let mut seen = std::collections::BTreeSet::new();
    for (o, files, variant, mut warnings) in generated {
        let mut names = vec![];
        for (mut name, content) in files {
            // One output per variant is one file per variant: the second says which it is.
            if seen.contains(&name) && o.kind.follows_variant() {
                let (stem, ext) = name.rsplit_once('.').unwrap_or((&name, ""));
                name = format!("{stem}-{}.{ext}", clean(variant.unwrap_or("No Variations")));
            }
            if !seen.insert(name.clone()) {
                warnings.push(format!("`{name}` was already written by an earlier output in `{}`", c.name));
                continue;
            }
            match zip.as_mut() {
                Some(z) => {
                    let size = match &content {
                        Content::Bytes(bytes) => bytes.len() as u64,
                        Content::File(spool) => std::fs::metadata(&spool.0)?.len(),
                    };
                    z.start_file(name.as_str(), zip_entry(size))?;
                    match content {
                        Content::Bytes(bytes) => z.write_all(&bytes)?,
                        Content::File(spool) => {
                            std::io::copy(&mut std::fs::File::open(&spool.0)?, z)?;
                        }
                    }
                }
                None => match content {
                    Content::Bytes(bytes) => std::fs::write(folder.join(&name), bytes)?,
                    // Made on this disk, so moving it in takes no more room.
                    Content::File(spool) => std::fs::rename(&spool.0, folder.join(&name))?,
                },
            }
            names.push(name);
        }
        out.push(OutputReport { container: c.name.clone(), output: o.name.clone(), path: path.clone(), files: names, warnings });
    }
    if let Some(z) = zip {
        z.finish()?;
    }
    Ok(out)
}

/// Run the job's enabled outputs for one board. `only` limits the run to the container or
/// output of that name. An enabled output that is not implemented yet fails with
/// [`Error::Soon`] before anything is written for it. No check reports are made and fab warnings
/// are not looked for: commands use [`run_with`].
pub fn run(job: &OutJob, project: &Project, board_index: usize, out_root: &Path, only: Option<&str>) -> Result<Report> {
    run_with(job, project, board_index, out_root, only, &|_, _| None, &|_| Vec::new())
}

/// Refuse a variant that is gone, which is never built as the base design.
pub fn variants_exist(job: &OutJob, project: &Project, only: Option<&str>) -> Result<()> {
    let named = job.containers.iter().flat_map(|c| c.outputs.iter().filter(move |o| selected(c, o, only) && o.kind.follows_variant())).filter_map(|o| o.variant.as_deref());
    job.variant.as_deref().into_iter().chain(named).try_for_each(|v| crate::rows::variant_named(project, Some(v)).map(drop))
}

/// [`run`], with `made` making the check reports and `open` finding what the fab outputs warn of.
pub fn run_with(job: &OutJob, project: &Project, board_index: usize, out_root: &Path, only: Option<&str>, made: &Made, open: &OpenNets) -> Result<Report> {
    if let Some(want) = only {
        let names: Vec<&str> = job.containers.iter().flat_map(|c| std::iter::once(c.name.as_str()).chain(c.outputs.iter().map(|o| o.name.as_str()))).collect();
        if !names.iter().any(|n| n.eq_ignore_ascii_case(want)) {
            return Err(Error::NoOutput(want.into(), if names.is_empty() { "the job has no containers or outputs".into() } else { format!("use one of {}", names.join(", ")) }));
        }
    }
    variants_exist(job, project, only)?;
    // A project with no board yet still makes its schematic outputs (BOM, netlist, PDF, ERC) on a
    // blank board.
    let blank;
    let boardless = project.boards.is_empty() && board_index == 0;
    let project = if boardless {
        let mut p = project.clone();
        p.boards.push(coppercraft_model::pcb::Board { name: project.name.clone(), ..Default::default() }.into());
        blank = p;
        &blank
    } else {
        project
    };
    project.boards.get(board_index).ok_or(Error::NoBoard(board_index))?;
    // A panel's outputs cover every copy of its embedded boards.
    let flat = coppercraft_model::panel::flatten_project(project, board_index).map_err(Error::Panel)?;
    // Outputs made from another board (their data source) get that board, flattened once.
    let mut others: std::collections::HashMap<usize, Project> = Default::default();
    let whole = project;
    // Refuse before anything is written: an out-of-date pour would put wrong copper in the files.
    // With no board yet those outputs are skipped below, whatever board they name.
    for c in job.containers.iter().filter(|_| !boardless) {
        for o in c.outputs.iter().filter(|o| selected(c, o, only) && matches!(o.kind, Kind::Gerber(_) | Kind::Ipc2581)) {
            let bi = match o.source.as_deref().filter(|n| !n.is_empty()) {
                Some(n) => whole.boards.iter().position(|b| b.name == n).ok_or_else(|| Error::NoSource(o.name.clone(), n.into()))?,
                None => board_index,
            };
            if let Kind::Gerber(g) = &o.kind {
                g.check_layers().map_err(|e| Error::Layers(format!("{}: {e}", o.name)))?;
            }
            if let Some(why) = coppercraft_pour::out_of_date(whole, bi) {
                return Err(Error::StalePours(why));
            }
        }
    }
    let project = &flat;
    let board = &project.boards[board_index];
    // A job that names no variant builds the project's active one; an empty name is the base design.
    let active = project.active_variant().map(|v| v.name.as_str());
    let variant = job.builds(None, active);
    let drawn = Drawn::default();
    let suffix = board_suffix(whole, board_index);
    let ctx = Ctx { project: &project.name, board: suffix.as_deref().unwrap_or(&board.name), variant: variant.unwrap_or(""), date: today(), drawn: &drawn, beside: vec![], open, spool_in: Path::new("") };
    let mut report = Report::default();
    let mut ready = vec![];
    let (mut number, total) = (0usize.., job.containers.iter().flat_map(|c| c.outputs.iter().filter(move |o| selected(c, o, only))).count());
    for c in &job.containers {
        let chosen: Vec<&Output> = c.outputs.iter().filter(|o| selected(c, o, only)).collect();
        if chosen.is_empty() {
            continue;
        }
        let folder = out_root.join(container_folder(&c.folder, ctx.project, ctx.board, ctx.variant, &ctx.date, suffix.as_deref()));
        // A zip is written beside the folder it is named after.
        let spool_in = spool_folder(if c.zip { folder.parent().unwrap_or(&folder) } else { &folder });
        let mut generated: Vec<Generated> = vec![];
        for o in chosen {
            coppercraft_model::progress::report(&format!("Making {}", o.name), number.next().unwrap_or(0), total);
            let mut warnings = vec![];
            // An output that names its own variant builds that one instead of the job's.
            let variant = job.builds(Some(o).filter(|o| o.kind.follows_variant()), active);
            if boardless && !matches!(o.kind, Kind::Bom(_) | Kind::Netlist(_) | Kind::SchematicPdf(_) | Kind::ErcReport) {
                generated.push((o, vec![], variant, vec!["needs a board, and the project has none yet".into()]));
                continue;
            }
            let bi = match o.source.as_deref().filter(|n| o.kind.from_board() && !n.is_empty()) {
                Some(n) => whole.boards.iter().position(|b| b.name == n).ok_or_else(|| Error::NoSource(o.name.clone(), n.into()))?,
                None => board_index,
            };
            if bi != board_index && !others.contains_key(&bi) {
                others.insert(bi, coppercraft_model::panel::flatten_project(whole, bi).map_err(Error::Panel)?);
            }
            let from = if bi == board_index { project } else { &others[&bi] };
            let (whole_job, mut beside) = (fab_outputs(&job.containers, whole, board_index, bi), fab_outputs(std::slice::from_ref(c), whole, board_index, bi));
            if !beside.iter().any(|(_, k)| !matches!(k, Kind::GerberJob(_))) {
                beside = whole_job.clone();
            }
            let ctx = Ctx { variant: variant.unwrap_or(""), date: ctx.date.clone(), beside, spool_in, ..ctx };
            let files = generate(&on_one_origin(o, &from.boards[bi], &origins(&whole_job), &mut warnings), from, (!boardless).then_some(bi), variant, &ctx, &mut warnings, made)?;
            generated.push((o, files, variant, warnings));
        }
        ready.push((c, folder, generated));
    }
    // Make every output before writing any container, so a refusal late in the job writes nothing.
    for (c, folder, generated) in ready {
        report.outputs.extend(write_container(c, &folder, generated)?);
    }
    Ok(report)
}

#[cfg(test)]
mod zip_tests {
    #[test]
    fn only_a_file_near_4_gb_or_over_is_marked_large() {
        let large = |size| format!("{:?}", super::zip_entry(size)).contains("large_file: true");
        assert!(large(0xFF00_0000) && large(u64::from(u32::MAX) + 1) && large(5_700_655_029));
        assert!(!large(0) && !large(0xFEFF_FFFF));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_header_date_and_time_are_local() {
        assert_eq!(parts_at(1_798_156_800, 9 * 3600), ("25/12/26".to_string(), "09:00".to_string()));
        assert_eq!(parts_at(1_798_156_800, -12 * 3600), ("24/12/26".to_string(), "12:00".to_string()));
        assert_eq!(parts_at(1_798_156_800 + 86_399, 9 * 3600), ("26/12/26".to_string(), "08:59".to_string()));
    }

    #[test]
    fn an_empty_file_template_falls_back_to_the_expanded_default_name() {
        let drawn = Drawn::default();
        let open = |_: &Board| Vec::<String>::new();
        let ctx = Ctx { project: "Board", board: "Board", variant: "", date: "2026-12-29".into(), drawn: &drawn, beside: vec![], open: &open, spool_in: Path::new("") };
        assert_eq!(file_name("{variant}", "{project}-BOM.csv", &ctx), "Board-BOM.csv");
        assert_eq!(file_name("/", "{project}-BOM.csv", &ctx), "Board-BOM.csv");
        assert_eq!(file_name("out/custom.csv", "{project}-BOM.csv", &ctx), "custom.csv");
    }

    #[test]
    fn a_file_template_that_expands_to_nothing_uses_the_expanded_default() {
        let drawn = Drawn::default();
        let open = |_: &Board| Vec::<String>::new();
        let ctx = Ctx { project: "Board", board: "Board", variant: "", date: "2026-12-29".into(), drawn: &drawn, beside: vec![], open: &open, spool_in: Path::new("") };
        assert_eq!(file_name("{variant}", "{project}-BOM.csv", &ctx), "Board-BOM.csv");
        assert_eq!(file_name("/", "{project}-BOM.csv", &ctx), "Board-BOM.csv");
        assert_eq!(file_name("out/custom.csv", "{project}-BOM.csv", &ctx), "custom.csv");
    }

    #[test]
    fn a_folder_template_with_board_tells_boards_of_the_same_name_apart() {
        let mut p = crate::tests::led_project();
        p.boards[0].name = "Main".into();
        let mut second = (*p.boards[0]).clone();
        second.name = "Main".into();
        p.boards.push(second.into());
        let mut job = OutJob::new("t");
        job.containers.push(Container { name: "Docs".into(), folder: "Fab/{board}".into(), zip: false, outputs: vec![Output::new("N", Kind::Netlist(Default::default()))], extra: Default::default() });
        let root = crate::tests::scratch("dupboards");
        let first = run(&job, &p, 0, &root, None).unwrap().outputs[0].path.clone();
        let other = run(&job, &p, 1, &root, None).unwrap().outputs[0].path.clone();
        assert_eq!(first, root.join("Fab/Main1"));
        assert_eq!(other, root.join("Fab/Main2"));
        // The editor shows a container's folder with the same function.
        assert_eq!(container_folder("Fab/{board}", "P", "Main", "", "", board_suffix(&p, 1).as_deref()), PathBuf::from("Fab/Main2"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_board_template_keeps_boards_of_the_same_name_apart() {
        let mut s = coppercraft_engine::session();
        s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
        s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
        let p = s.project;
        let mut job = OutJob::new("t");
        job.containers.push(Container { name: "Docs".into(), folder: "Fab/{board}".into(), zip: false, outputs: vec![Output::new("N", Kind::Netlist(Default::default()))], extra: Default::default() });
        let root = std::env::temp_dir().join(format!("coppercraft-outjob-dupboards-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let first = run(&job, &p, 0, &root, None).unwrap().outputs[0].path.clone();
        let other = run(&job, &p, 1, &root, None).unwrap().outputs[0].path.clone();
        assert_eq!(first, root.join("Fab/Main1"));
        assert_eq!(other, root.join("Fab/Main2"));
        assert_eq!(container_folder("Fab/{board}", "P", "Main", "", "", board_suffix(&p, 1).as_deref()), PathBuf::from("Fab/Main2"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
