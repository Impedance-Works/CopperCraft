//! Write an imported project back over the Altium files it came from.
//!
//! Nothing is regenerated: each PcbDoc is read again, the original file is imported a second
//! time as a reference, and every native object is compared with its reference twin (matched by
//! its [`Origin`]). Only fields that differ are written into the original record, so an untouched
//! file comes back byte for byte and a moved track changes only that track's bytes.
//!
//! Written back: tracks, arcs, vias, pads, fills and texts (position, size, layer, net, text
//! string), component designators, comments, descriptions, locks and parameters (see `parts`), component moves, rotations
//! and flips (Components6 plus every record the component owns, 3D bodies and regions included),
//! pours (net, name, order, island removal, smallest island, a moved or reshaped outline; the fill stays as Altium
//! poured it, so the report asks for a repour), deleted primitives, deleted components with all they
//! own and components with another footprint (see `parts`), and new objects with fresh unique ids:
//! tracks, arcs, vias, pads, fills, texts, pours, nets, and components with their footprint
//! primitives, design rules and the values of the layer stack (see `setup`), the board outline and cutouts (see `outline`).
//! Nets are matched by name: deleted, renamed and reordered ones renumber or rename every
//! reference in the file (see `nets`).
//! In a SchDoc: moved components with everything they own, designators and parameter values,
//! wires, buses, junctions, net labels, power ports, ports and free texts (see `sch`).
//! Sheets and boards that the project did not have become new files, listed in the .PrjPcb (see
//! `new::added`).
//! In the .PrjPcb: the net identifier scope, the levels of the electrical checks and the connection
//! matrix (see `erc_levels`), and the variants (see `variants`).
//! Everything else that was edited is listed in [`Report::warnings`], never dropped silently.
//!
//! A project that did not come from Altium is written from scratch by [`export_new`].

use crate::pcb::Ctx;
use crate::{Error, erc_levels, file_name, keepout};
use coppercraft_altium::pcb::{self as ap, Layer as AL, PcbDoc, Primitive, PropRec, PropRecord};
use coppercraft_connect::erc_options::{LEVEL_PREFIX, is_option};
use coppercraft_model::flip::Flip;
use coppercraft_model::geom::{Arc, BoardPlacement, Placement, Point, Polygon, pt};
use coppercraft_model::pcb::{Board, COMPONENT_HEIGHT, Item, Kind, Layer, NetId, Pad, PadShape, Pour, RegionKind, StackKind, VIA_REV};
use coppercraft_model::sch::Sheet;
use coppercraft_model::{Id, Origin, Project, Shared};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

mod classes;
mod connect;
mod copper;
mod ends;
mod fonts;
mod net;
mod nets;
mod new;
mod older;
mod outline;
mod part_edits;
mod part_texts;
mod parts;
mod planes;
mod pours;
mod sch;
mod settings;
mod setup;
mod shapes;
mod shown;
mod stack_v8;
mod stacking;
mod tunings;
mod fields;
mod carry;
mod pour_records;
mod adding;
mod removing;

pub use planes::NewPlanes;
pub use stacking::Cover;
pub use part_edits::{IN_FILE, is_replaced};
pub use new::{Models, export_library, export_new, export_new_unless, export_new_with, render_library, render_new, render_new_with, render_new_with_files, there_and_back};
use fields::{bars, corner, fields, fmt_float, fmt_mil, other_fields_differ, param, put, put_component, put_component_props, same_on_every_layer, set_bool, set_net, set_text_string, shape_code, special_text, true_type};
use carry::{carry, copper_keepouts, move_keepout, turn, v7_name};
use carry::footprint_layer;
use pour_records::{VERTEX_KEYS, add_pour, as_written, blind_in_bottom_part, corners, file_orders, forget_mids, own_bottom, pours_to_repour, vertex_no, voids, write_inner, write_orders, write_pour, write_shelf};
use adding::add_new;
use removing::{close_up, delete, mid_ids, put_pad_flags, remove_at, removed_pads, warn_full_pads, write_pad_flags};
pub(crate) use removing::object_id;
pub(crate) use sch::owned_elsewhere;
pub(crate) use shapes::without_copy;

/// Whether schematic part `c` has no comment of its own to write, but a value to show as one.
fn needs_comment(c: &coppercraft_model::sch::Component) -> bool {
    coppercraft_model::param(&c.params, "Comment").is_none_or(str::is_empty) && coppercraft_model::param(&c.params, "Value").is_some_and(|v| !v.is_empty())
}

/// What [`export`] wrote.
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// Files written, relative to the output folder.
    pub files: Vec<String>,
    /// Altium records changed or added, per stream (`Tracks6` -> 1).
    pub changed: BTreeMap<String, usize>,
    pub added: BTreeMap<String, usize>,
    pub deleted: BTreeMap<String, usize>,
    pub warnings: Vec<String>,
    /// Edits the files do not hold, one by one, for a caller that must not lose any. Each is in
    /// `warnings` too. Design rules and the layer stack only so far: the other edits are in `warnings` alone.
    pub unwritten: Vec<Unwritten>,
    /// The boards written new with internal planes, whose copper Altium makes by rules of its own.
    pub planes: Vec<NewPlanes>,
    /// The objects of the document being written that a warning says are left out.
    left: BTreeSet<Id>,
    /// What the design has and no file would, with nothing in `warnings` about it.
    missing: Vec<String>,
}

/// An edit that was not written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unwritten {
    pub file: String,
    /// What was edited, by name.
    pub object: String,
    pub what: String,
}

impl Report {
    /// Refuse the export when something would go missing without a word.
    fn whole(&self) -> Result<(), Error> {
        crate::pcb::some_of(&self.missing).map_or(Ok(()), |(_, names)| Err(Error::Missing(names)))
    }

    /// Record edits to `part` of `file` that were not written, as (object, what), with one warning.
    fn lost(&mut self, file: &str, part: &str, edits: Vec<(String, String)>) {
        if edits.is_empty() {
            return;
        }
        let list: Vec<String> = edits.iter().map(|(object, what)| format!("{object}: {what}")).collect();
        self.warnings.push(format!("{file}: not written back in {part}: {}", list.join("; ")));
        self.unwritten.extend(edits.into_iter().map(|(object, what)| Unwritten { file: file.into(), object, what }));
    }
}

/// The file with the symbols of the alternate parts that the project file `prj`, `text`, fits.
pub(crate) fn alternates_beside(prj: &Path, text: &[u8]) -> Option<PathBuf> {
    new::alternates::beside(prj).filter(|_| new::alternates::any(text))
}

fn ext(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

fn io(path: &Path) -> impl Fn(std::io::Error) -> Error + '_ {
    move |e| Error::Read { path: path.display().to_string(), msg: e.to_string() }
}

/// Write `project` back as Altium files into `dir`, starting from the originals at `source` (a
/// `.PrjPcb` with its documents, or one `.PcbDoc`/`.SchDoc`). Files whose design was not edited
/// are copied unchanged byte for byte. Refuses to write over `source`.
pub fn export(project: &Project, source: &Path, dir: &Path) -> Result<Report, Error> {
    export_with(project, &[], source, dir, &BTreeSet::new())
}

/// [`export`] with the library's `parts`, for the symbols of the alternates that variants fit, and
/// the folders it writes nothing in (`kept`, links followed).
pub fn export_with(project: &Project, parts: &[coppercraft_parts::Part], source: &Path, dir: &Path, kept: &BTreeSet<PathBuf>) -> Result<Report, Error> {
    export_unless(project, parts, source, dir, |files| keep_out(files, dir, kept))
}

/// [`export_with`], unless `refuse`, which sees every file before one is written, says no.
pub fn export_unless<E: From<Error>>(project: &Project, parts: &[coppercraft_parts::Part], source: &Path, dir: &Path, refuse: impl FnOnce(&[(String, Vec<u8>)]) -> Result<(), E>) -> Result<Report, E> {
    let src_dir = folder_of(source);
    if std::fs::canonicalize(dir).ok().is_some_and(|d| std::fs::canonicalize(src_dir).ok() == Some(d)) {
        return Err(Error::Read { path: dir.display().to_string(), msg: "is the folder the Altium originals are in; choose another folder so the originals are kept".into() }.into());
    }
    let (files, report) = render_with(project, parts, source)?;
    refuse(&files)?;
    put_files(&files, dir)?;
    Ok(report)
}

/// Refuse when one of `files` below `dir` goes into a folder of `kept`, also through a link.
pub fn keep_out(files: &[(String, Vec<u8>)], dir: &Path, kept: &BTreeSet<PathBuf>) -> Result<(), Error> {
    let folders = files.iter().filter_map(|(rel, _)| dir.join(rel).parent().map(Path::to_path_buf));
    let found = folders.into_iter().find(|f| f.canonicalize().is_ok_and(|f| kept.contains(&f)));
    found.map_or(Ok(()), |f| Err(Error::Kept(f)))
}

/// Write `files` below `dir`: each beside its place first, and once all are written each is renamed
/// into it. So an export that is refused, or fails while it writes, leaves what was there as it
/// was. Only when a rename fails are the files renamed before it already the new ones. A file that
/// already holds the same bytes is not touched.
fn put_files(files: &[(String, Vec<u8>)], dir: &Path) -> Result<(), Error> {
    let mut staged: Vec<(PathBuf, PathBuf)> = vec![];
    let run = |staged: &mut Vec<(PathBuf, PathBuf)>| {
        let refused = |to: &Path, msg: &str| Err(Error::Read { path: to.display().to_string(), msg: msg.into() });
        for (rel, _) in files {
            let to = dir.join(rel);
            match std::fs::symlink_metadata(&to) {
                Ok(m) if m.is_dir() => return refused(&to, "a folder is in the way; move it or pick another `dir` or `name`"),
                Ok(m) if m.file_type().is_symlink() => return refused(&to, "it is a symbolic link; delete the link or pick another `dir` or `name`"),
                _ => {}
            }
        }
        std::fs::create_dir_all(dir).map_err(io(dir))?;
        for (rel, bytes) in files {
            let to = dir.join(rel);
            if std::fs::read(&to).is_ok_and(|b| b == *bytes) {
                continue;
            }
            let parent = to.parent().unwrap_or(dir);
            std::fs::create_dir_all(parent).map_err(io(parent))?;
            let tmp = parent.join(format!(".{}.tmp", file_name(&to)));
            staged.push((tmp.clone(), to));
            std::fs::write(&tmp, bytes).map_err(io(&tmp))?;
        }
        staged.iter().try_for_each(|(tmp, to)| std::fs::rename(tmp, to).map_err(io(to)))
    };
    let done = run(&mut staged);
    if done.is_err() {
        staged.iter().for_each(|(tmp, _)| drop(std::fs::remove_file(tmp)));
    }
    done
}

/// The folder `source` is in: "." for a bare file name, whose `parent` is empty.
fn folder_of(source: &Path) -> &Path {
    source.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

/// The files an export writes, each with its name, and what it reports.
pub type Rendered = (Vec<(String, Vec<u8>)>, Report);

/// [`export`] in memory: each file's path relative to the output folder and its bytes.
pub fn render(project: &Project, source: &Path) -> Result<Rendered, Error> {
    render_with(project, &[], source)
}

/// [`render`] with the library's `parts`.
pub fn render_with(project: &Project, parts: &[coppercraft_parts::Part], source: &Path) -> Result<Rendered, Error> {
    let src_dir = folder_of(source).to_path_buf();
    let mut rel: Vec<PathBuf> = vec![];
    let mut changed_params = vec![];
    // The variants as the .PrjPcb has them.
    let mut file_variants = None;
    let mut said = BTreeSet::new();
    // The .PrjPcb with the net options and the check levels written into it.
    let mut project_file = None;
    let mut outside = Vec::new();
    match ext(source).as_str() {
        "prjpcb" => {
            let text = std::fs::read(source).map_err(io(source))?;
            rel.push(PathBuf::from(file_name(source)));
            let prj = crate::prj::Prj::parse(&String::from_utf8_lossy(&text));
            // Only the net options and the check levels are written into the project file, so say when its parameters no longer match.
            let mut was = Project::new("");
            let scope = crate::prj::scope_for(&text, project);
            let scoped = crate::prj::with_naming(&crate::prj::with_scope(&text, scope), project);
            crate::prj::Prj::parse(&String::from_utf8_lossy(&scoped)).apply(&mut was);
            let plain = |p: &Project| p.params.iter().filter(|x| !is_option(&x.name) && !coppercraft_connect::is_net_option(&x.name) && !x.name.eq_ignore_ascii_case(coppercraft_connect::top::TOP_PARAM)).cloned().collect::<Vec<_>>();
            if plain(&was) != plain(project) || coppercraft_connect::net_scope(&was) != scope {
                changed_params.push(format!("{}: changed project parameters are not written back to the .PrjPcb yet: change them in Altium under Project Options", file_name(source)));
            }
            let ours = |p: &Project| p.params.iter().filter(|x| is_option(&x.name) && !erc_levels::fits(x)).cloned().collect::<Vec<_>>();
            if ours(&was) != ours(project) {
                changed_params.push(format!("{}: levels of checks that only CopperCraft has ({}) are not written to the .PrjPcb, which has no place for them: they stay in the .ccprj", file_name(source), ours(project).iter().map(|x| x.name.trim_start_matches(LEVEL_PREFIX)).collect::<Vec<_>>().join(", ")));
            }
            let (patched, left) = erc_levels::patch(&scoped, &project.params);
            if !left.is_empty() {
                changed_params.push(format!("{}: the .PrjPcb has its own setting for {}, and this project uses the default, so the file keeps what it had: to have the default there too, set it in Altium under Project Options", file_name(source), left.join(", ")));
            }
            project_file = Some(patched);
            // The file names parts; the project says which they are now.
            said = prj.named().iter().flat_map(|n| n.1.split('\\')).filter(|i| !i.is_empty()).map(str::to_string).collect();
            file_variants = Some((std::mem::take(&mut was.variants), prj.unique_ids()));
            for d in prj.documents() {
                let slashed = d.replace('\\', "/");
                if slashed.starts_with('/') || slashed.as_bytes().get(1) == Some(&b':') || slashed.split('/').any(|c| c == "..") {
                    if src_dir.join(&slashed).is_file() {
                        let lower = slashed.to_ascii_lowercase();
                        if lower.ends_with(".schdoc") || lower.ends_with(".pcbdoc") {
                            return Err(Error::Read { path: file_name(source), msg: format!("document {d} is outside the project's folder (an absolute path, a drive letter or `..`), so writing it back could overwrite the original (nothing was written); move it into the project's folder in Altium and import the project again") });
                        }
                        outside.push(format!("{d} is outside the project's folder, so it was not copied; the original is untouched"));
                    }
                    continue;
                }
                let from = crate::document(&src_dir, &slashed);
                if from.is_file() {
                    rel.push(from.strip_prefix(&src_dir).map_or_else(|_| PathBuf::from(slashed), Path::to_path_buf));
                }
            }
        }
        "pcbdoc" | "schdoc" => rel.push(PathBuf::from(file_name(source))),
        _ => return Err(Error::NotAltium(file_name(source))),
    }
    // The project as the import made it, to read each sheet again with: its special strings
    // (=ProjectName, =Title) then show what they showed at import, however the project has been
    // renamed or edited since, and an untouched one is not mistaken for an edit.
    let mut imported = Project::new(&source.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    if ext(source) == "prjpcb" {
        let text = std::fs::read(source).map_err(io(source))?;
        crate::prj::Prj::parse(&String::from_utf8_lossy(&text)).apply(&mut imported);
    }
    let names = crate::document_names(Path::new(""), &rel);
    let twice = |file: &str| rel.iter().filter(|r| file_name(r).eq_ignore_ascii_case(file)).count() > 1;
    let mixed = project.sheets.iter().filter(|s| s.imported < crate::sch::NAMES_REV).map(|s| (&s.name, &s.file)).chain(project.boards.iter().filter(|b| b.imported < crate::pcb::NAMES_REV).map(|b| (&b.name, &b.file)));
    if let Some((name, file)) = mixed.into_iter().find(|(_, file)| twice(file)) {
        return Err(Error::ReimportNames(name.clone(), file.clone()));
    }
    for (r, name) in rel.iter().zip(&names) {
        let name = name.clone();
        if ext(r) == "schdoc"
            && let Some(s) = sheet_of(project, &name).map(|k| &project.sheets[k])
            && s.imported < 1
        {
            return Err(Error::Reimport(s.name.clone()));
        }
        if ext(r) == "pcbdoc"
            && let Some(b) = board_of(project, &name).map(|k| &project.boards[k])
            && b.imported < 1
        {
            return Err(Error::ReimportBoard(b.name.clone()));
        }
        // Copper layers are not added to or taken out of the file, so copper is only placed right
        // when the count matches. (With the same count each copper item keeps its position, and `Conv::layer` refuses a
        // position where the file has no signal layer.)
        if ext(r) == "pcbdoc"
            && let Some(b) = board_of(project, &name).map(|k| &project.boards[k])
        {
            let from = src_dir.join(r);
            let doc = PcbDoc::from_bytes(&std::fs::read(&from).map_err(io(&from))?).map_err(|e| Error::Read { path: name.clone(), msg: e.to_string() })?;
            if b.imported < crate::pcb::SLOT_REV && doc.pads().iter().any(|p| p.slot_along_y()) {
                return Err(Error::ReimportSlots(b.name.clone()));
            }
            if !b.component_classes.is_empty() && classes::unread(b, &doc) {
                return Err(Error::ReimportClasses(b.name.clone()));
            }
            let reference = crate::pcb::unpoured(&mut Project::new("reference"), &doc, &b.file, &mut vec![], crate::pcb::BOARD_REV, crate::pcb::layer_pairs(&doc)).0;
            if b.imported < VIA_REV && blind_in_bottom_part(&reference) {
                return Err(Error::ReimportVias(b.name.clone()));
            }
            nets::check(&nets::plan(b, &reference, &b.file), &doc, &name)?;
            let (now, was) = (b.stack.copper_count(), doc.copper_layers().len());
            if now != was {
                return Err(Error::LayerCount { board: b.name.clone(), now, file: name, was });
            }
            let cu = |b: &Board| b.stack.layers.iter().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).map(|l| (l.name.clone(), l.kind)).collect::<Vec<_>>();
            if let Some(((layer, _), _)) = cu(b).into_iter().zip(cu(&reference)).find(|(now, was)| now.1 == StackKind::Signal && was.1 == StackKind::Plane) {
                return Err(Error::PlaneMadeSignal { board: b.name.clone(), layer, file: name });
            }
        }
    }
    let mut report = Report::default();
    report.warnings.extend(changed_params);
    report.warnings.append(&mut outside);
    documents_left_out(project, source, &names, &mut report);
    let mut files = vec![];
    let whole = ext(source) == "prjpcb";
    let has: Vec<String> = if whole { names.clone() } else { project.sheets.iter().map(|s| s.file.clone()).chain(project.boards.iter().map(|b| b.file.clone())).collect() };
    let mut added = new::added::Added::new(project, &has);
    added.said = said;
    if whole {
        report.warnings.extend(added.other_names());
    } else {
        added.none();
    }
    // Those of every sheet file, before any new object gets one.
    for (r, name) in rel.iter().zip(&names).filter(|(r, _)| ext(r) == "schdoc") {
        let doc = coppercraft_altium::sch::SchDoc::read(&src_dir.join(r)).map_err(|e| Error::Read { path: name.clone(), msg: e.to_string() })?;
        added.uses(sch::unique_ids(&doc));
    }
    // The sheets as the import read them, for the part parameters it gave each board.
    let mut sheets: Vec<coppercraft_model::Shared<coppercraft_model::sch::Sheet>> = vec![];
    let mut symbols = std::collections::HashMap::new();
    if !project.variants.is_empty() || rel.iter().any(|r| ext(r) == "pcbdoc") {
        let mut scratch = imported.clone();
        for (r, name) in rel.iter().zip(&names).filter(|(r, _)| ext(r) == "schdoc") {
            let doc = coppercraft_altium::sch::SchDoc::read(&src_dir.join(r)).map_err(|e| Error::Read { path: name.clone(), msg: e.to_string() })?;
            let sheet = crate::sheet(&mut scratch, &doc, name, &mut vec![]);
            symbols.extend(crate::sch::symbol_ids(&doc, &sheet));
            sheets.push(sheet.into());
        }
    }
    // A board part has the parameters of the sheets under the top alone, as at import.
    let mut compiled = Project { sheets: sheets.clone(), ..imported.clone() };
    compiled.params.extend(project.params.iter().filter(|p| p.name.eq_ignore_ascii_case(coppercraft_connect::top::TOP_PARAM) && coppercraft_model::param(&imported.params, &p.name).is_none()).cloned());
    let compiled = coppercraft_connect::top::only(std::borrow::Cow::Owned(compiled));
    // And the names of parts on repeated sheets, as the import worked them out.
    let drawn = Project { sheets: sheets.clone(), ..imported.clone() };
    let design = coppercraft_connect::channels::parts(&drawn);
    let channels = Channels { drawn: &drawn, symbols: &symbols, design: &design };
    if whole && !sheets.is_empty() {
        let original = Project { sheets: sheets.clone(), ..imported.clone() };
        report.warnings.extend(added.since(&original, &file_name(source)));
    }
    // Boards after the sheets, whose parts theirs link to.
    let (boards, others): (Vec<_>, Vec<_>) = rel.iter().cloned().zip(names).partition(|(r, _)| ext(r) == "pcbdoc");
    let first_board = others.len();
    let mut new = vec![];
    for (k, (r, name)) in others.into_iter().chain(boards).enumerate() {
        if k == first_board {
            new = added.sheets(&mut report)?;
        }
        let from = src_dir.join(&r);
        let bytes = std::fs::read(&from).map_err(io(&from))?;
        let out = match (ext(&from).as_str(), board_of(project, &name).map(|k| &project.boards[k])) {
            ("pcbdoc", Some(board)) => {
                let mut doc = PcbDoc::from_bytes(&bytes).map_err(|e| Error::Read { path: name.clone(), msg: e.to_string() })?;
                let linked = added.linked(board);
                let board = linked.as_ref().unwrap_or(board);
                let read = AsRead { sheets: &compiled.sheets, channels: Some(&channels) };
                write_board(board, &copper::Known::of(board), read, Some(&project.models), &mut doc, &name, &mut report);
                coppercraft_altium::patch::pcb_doc(&doc, &bytes).map_err(|e| Error::Read { path: name.clone(), msg: e.to_string() })?
            }
            ("schdoc", _) => match sheet_of(project, &name).map(|k| &project.sheets[k]) {
                Some(sheet) => {
                    let err = |e: coppercraft_altium::Error| Error::Read { path: name.clone(), msg: e.to_string() };
                    let mut doc = coppercraft_altium::sch::SchDoc::from_compound(coppercraft_altium::ole::Compound::from_bytes(&bytes).map_err(err)?).map_err(err)?;
                    let storage = sch::write_sheet(project, &imported, sheet, &mut doc, &mut added, &mut report);
                    let patched = coppercraft_altium::patch::sch_doc(&doc, &bytes).map_err(err)?;
                    match storage {
                        Some(s) => coppercraft_altium::patch::patch_streams(&patched, &[("/Storage", &s)]).map_err(err)?,
                        None => patched,
                    }
                }
                None => bytes,
            },
            ("prjpcb", _) => project_file.take().unwrap_or(bytes),
            _ => bytes,
        };
        files.push((r.to_string_lossy().replace('\\', "/"), out));
    }
    if files.len() == first_board {
        new = added.sheets(&mut report)?;
    }
    new.extend(added.boards(&mut report)?);
    if let Some((_, prj)) = files.first_mut().filter(|_| whole) {
        if let Some((variants, ids)) = file_variants {
            let mut read = crate::variants::original(project, &sheets);
            read.variants = variants;
            coppercraft_connect::variants::resolve(&mut read, &ids);
            let was = crate::variants::build(&read, &read.variants, added.paths(true));
            let now = crate::variants::build(project, &project.variants, added.paths(false));
            let (with, left) = crate::variants::patch(prj, &was, &now);
            *prj = with;
            report.warnings.extend(crate::variants::warning(&file_name(source), &left));
            report.warnings.extend(crate::prj::Prj::parse(&String::from_utf8_lossy(prj)).misplaced_warning());
        }
        *prj = crate::prj::with_documents(prj, &new.iter().map(|f| f.0.clone()).collect::<Vec<_>>());
    }
    files.extend(new);
    // In the order the project lists them, the new ones last.
    let place = |f: &str| rel.iter().position(|r| r.to_string_lossy().replace('\\', "/") == f).unwrap_or(rel.len());
    files.sort_by_key(|f| place(&f.0));
    report.files = files.iter().map(|f| f.0.clone()).collect();
    let mut out = (files, report);
    new::alternates::finish(project, Some(source), parts, &mut out)?;
    out.1.whole()?;
    Ok(out)
}

/// The sheet that the Altium document `file` was read into, of those that have its name: one made
/// here can have it too.
fn sheet_of(p: &Project, file: &str) -> Option<usize> {
    holder(p.sheets.iter().map(|s| (s.file.as_str(), s.imported)), file)
}

/// [`sheet_of`] for a board.
fn board_of(p: &Project, file: &str) -> Option<usize> {
    holder(p.boards.iter().map(|b| (b.file.as_str(), b.imported)), file)
}

fn holder<'a>(docs: impl Iterator<Item = (&'a str, u32)>, file: &str) -> Option<usize> {
    docs.enumerate().filter(|(_, d)| d.0.eq_ignore_ascii_case(file)).min_by_key(|(_, d)| d.1 == 0).map(|(k, _)| k)
}

/// With a lone document as `source`, name the sheets or boards that it is not (a project gets them
/// as new files). And name the documents of `source` that the design no longer has.
fn documents_left_out(project: &Project, source: &Path, names: &[String], report: &mut Report) {
    let lone = ext(source);
    if lone != "prjpcb" {
        let written = |held: Option<usize>, k: usize, file: &str| held == Some(k) && names.iter().any(|r| r.eq_ignore_ascii_case(file));
        let sheets = project.sheets.iter().enumerate().map(|(k, s)| ("schdoc", "sheet", &s.file, &s.name, written(sheet_of(project, &s.file), k, &s.file)));
        let boards = project.boards.iter().enumerate().map(|(k, b)| ("pcbdoc", "board", &b.file, &b.name, written(board_of(project, &b.file), k, &b.file)));
        for (ext, kind, file, name, _) in sheets.chain(boards).filter(|d| !d.4) {
            let doc = if file.is_empty() { name } else { file };
            let what = "is not in the Altium original, so it was not written: export.altium writes only the document that `source` names (give the .PrjPcb as `source`, or export the whole design as new files with no `source`)";
            if ext == lone {
                report.warnings.push(format!("{doc}: {kind} {name} {what}"));
            }
            report.unwritten.push(Unwritten { file: doc.clone(), object: format!("{kind} {name}"), what: what.into() });
        }
    }
    let listed = if lone == "prjpcb" { " and the .PrjPcb still lists it" } else { "" };
    for name in names.iter().filter(|r| matches!(ext(Path::new(r)).as_str(), "schdoc" | "pcbdoc")) {
        let kind = ext(Path::new(name));
        let kept = project.sheets.iter().any(|s| kind == "schdoc" && s.file.eq_ignore_ascii_case(name)) || project.boards.iter().any(|b| kind == "pcbdoc" && b.file.eq_ignore_ascii_case(name));
        if !kept {
            report.warnings.push(format!("{name}: no longer in the design, but it was copied as the original has it{listed}: remove it in Altium"));
        }
    }
}

/// Every object of `b` that came from `file`, keyed by (stream, record), with the placement of
/// the component it belongs to.
fn by_origin<'a>(b: &'a Board, file: &str) -> BTreeMap<(String, u32), (&'a Item, Option<Placement>)> {
    let mut out = BTreeMap::new();
    let mut add = |it: &'a Item, pl: Option<Placement>| {
        if let Some(Origin { file: f, stream, index }) = &it.origin
            && f == file
            && stream != "Board6"
            // Pour cutouts reuse the origin of the track or arc they were made from.
            && (stream == "Regions6" || !matches!(it.kind, Kind::Region { kind: RegionKind::Cutout, .. }))
        {
            out.entry((stream.clone(), *index)).or_insert((it, pl));
        }
    };
    b.items.iter().chain(&b.shelved).for_each(|it| add(it, None));
    for c in &b.components {
        c.footprint.items.iter().for_each(|it| add(it, Some(c.placement.xf())));
    }
    out
}

fn norm(a: f64) -> f64 {
    let a = a.rem_euclid(360.0);
    if (a - 360.0).abs() < 1e-9 { 0.0 } else { a }
}

fn u(v: i64) -> f64 {
    f64::from(ap::nm_to_units(v))
}

struct Conv<'a> {
    cx: Ctx<'a>,
    nets: usize,
}

impl Conv<'_> {
    /// The Altium layer that imports as `l`, by its [`AL::number`].
    fn layer(&self, l: Layer) -> Option<f64> {
        // Copper only goes on the file's own copper layers: any other id is unused, and an
        // internal plane's position has no signal layer at all.
        let other = if matches!(l, Layer::Copper(_)) { 0..0 } else { 1..75u8 };
        let high = if let Layer::Mechanical(n @ 17..=32) = l { AL::Mechanical(n).number() } else { None };
        high.or_else(|| self.cx.copper.iter().copied().chain(other).find(|&id| self.cx.layer(AL::from_id(id)) == l).map(u32::from)).map(f64::from)
    }
    /// Board-space layer of a footprint item.
    fn side(&self, pl: Option<Placement>, l: Layer) -> Option<f64> {
        self.layer(if pl.is_some_and(|p| p.mirror) { self.cx.flip(l) } else { l })
    }
    fn net(&self, n: Option<NetId>) -> Option<f64> {
        match n {
            None => Some(-1.0),
            Some(NetId(k)) => ((k as usize) < self.nets.min(0xFFFF)).then_some(f64::from(k)),
        }
    }
}

/// Why `k` cannot be put where it is: an Altium internal plane is negative.
fn on_plane(k: &Kind) -> Option<String> {
    let l = match k {
        Kind::Track { layer, .. } | Kind::Arc { layer, .. } | Kind::Fill { layer, .. } => *layer,
        Kind::Text(t) => t.layer,
        _ => return None,
    };
    matches!(l, Layer::Plane(_)).then(|| format!("layer {l:?} is an internal plane, which Altium reads as negative, so copper drawn there would cut the plane"))
}

fn at(pl: Option<Placement>, p: Point) -> Point {
    pl.map_or(p, |pl| pl.apply(p))
}

/// An expansion that follows the board rules.
const UNSET: f64 = f64::MIN;

/// Altium's usual colours of a port's border and name, and of its inside.
pub(crate) const PORT_LINE: i64 = 128;
pub(crate) const PORT_FILL: i64 = 8_454_143;
/// The colour Altium gives a new signal harness.
pub(crate) const HARNESS_LINE: i64 = 15_187_117;
const STREAMS: [&str; 6] = ["Tracks6", "Arcs6", "Vias6", "Pads6", "Texts6", "Fills6"];

/// A component move in Altium units: a board point through the old placement's frame into the
/// new one, the same mapping the import and [`fields`] use for footprint primitives.
#[derive(Clone, Copy)]
struct Move {
    old: Placement,
    new: Placement,
}

impl Move {
    fn p(&self, x: f64, y: f64) -> (f64, f64) {
        let (o, n) = (self.old, self.new);
        let (x, y) = turn(x - u(o.at.x), y - u(o.at.y), -o.rotation);
        let x = if o.mirror != n.mirror { -x } else { x };
        let (x, y) = turn(x, y, n.rotation);
        (x + u(n.at.x), y + u(n.at.y))
    }
    /// A board angle of something drawn in the footprint (pads, arcs, model rotation).
    fn angle(&self, a: f64) -> f64 {
        let (o, n) = (self.old, self.new);
        let d = a - o.rotation;
        norm(if o.mirror != n.mirror { 180.0 - d } else { d } + n.rotation)
    }
}

/// The sheets of the files, and what names the parts on the repeated ones.
#[derive(Default, Clone, Copy)]
struct AsRead<'a> {
    sheets: &'a [Shared<Sheet>],
    channels: Option<&'a Channels<'a>>,
}

impl AsRead<'_> {
    /// Name the parts of repeated sheets on `b`, read from the file, as the import of that revision did.
    fn name(&self, imported: u32, b: &mut Board) {
        // An older import kept the sheet's names, and is compared with them.
        if let Some(c) = self.channels.filter(|_| imported >= crate::pcb::CHANNEL_REV) {
            coppercraft_connect::channels::key_board_by_path(c.drawn, c.symbols, c.design, b);
            coppercraft_connect::channels::name_board(c.design, b);
        }
    }
}

struct Channels<'a> {
    drawn: &'a Project,
    symbols: &'a std::collections::HashMap<coppercraft_model::Id, String>,
    design: &'a coppercraft_connect::channels::Design<'a>,
}

/// A board imported before unboxed TrueType text was read on its baseline has its texts at the
/// Altium anchor, though `on_baseline` was not stored yet.
fn mark_old_baseline(b: &mut Board) {
    let mark = |i: &mut Item| {
        if i.origin.is_some()
            && let Kind::Text(t) = &mut i.kind
            && !t.font.is_stroke()
            && t.text_box.is_none()
        {
            t.on_baseline = true;
        }
    };
    b.items.iter_mut().for_each(|i| mark(i));
    for c in &mut b.components {
        c.footprint.items.iter_mut().for_each(mark);
    }
}

/// Patch `doc` so it matches `board`, recording what changed in `report`. `original` has the
/// project's 3D models when `doc` is the file the board is from. One written from scratch gets
/// its design rules, layer stack and 3D bodies elsewhere.
fn write_board(board: &Board, known: &copper::Known, as_read: AsRead, original: Option<&[coppercraft_model::Model]>, doc: &mut PcbDoc, file: &str, report: &mut Report) {
    // Nothing here looks at the fill of a plane, or at a pour's hash: see [`as_written`] and
    // [`pours_to_repour`].
    let read = |doc: &PcbDoc| crate::pcb::unpoured(&mut Project::new("reference"), doc, file, &mut vec![], board.imported, board.layer_pairs.clone()).0;
    let mut reference = read(doc);
    let design = board;
    report.left.clear();
    // Renumber first, so what follows compares like with like.
    let plan = nets::plan(board, &reference, file);
    nets::apply(&plan, board, doc, file, report);
    reference = read(doc);
    file_orders(board, &mut reference, doc, file);
    let adjusted = (1..crate::pcb::PART_PARAMS_REV).contains(&board.imported).then(|| {
        let mut b = (*board).clone();
        crate::pcb::board_specials(&mut b, &reference);
        b
    });
    let board = adjusted.as_ref().unwrap_or(board);
    let baseline = (board.imported < crate::pcb::BASELINE_REV).then(|| {
        let mut b = (*board).clone();
        mark_old_baseline(&mut b);
        mark_old_baseline(&mut reference);
        b
    });
    let board = baseline.as_ref().unwrap_or(board);
    crate::params_from_schematic(as_read.sheets, &mut reference);
    as_read.name(board.imported, &mut reference);
    if board.imported < crate::pcb::LAYERS_REV {
        forget_mids(&mut reference, doc, board.imported);
    }
    classes::sync(board, &reference, doc, file, report);
    sync_pairs(board, doc, file, report);
    let cut = if original.is_some() { outline::sync(board, &reference, doc, file, report) } else { vec![] };
    outline::warn_splits(board, file, report);
    let cv = Conv { cx: Ctx::new(file, doc, &board.layer_pairs), nets: doc.nets().len() };
    let as_copper = if board.imported < keepout::KEEPOUT_REV { copper_keepouts(doc, &cv) } else { 0 };
    if as_copper > 0 {
        report.warnings.push(format!("{file}: {as_copper} keepout(s) in the Altium file are copper in this board, which was imported by an older CopperCraft. They stay keepouts in the Altium file, but fab files made here have them as copper: import it again before making any"));
    }
    let warn = |report: &mut Report, msg: String| report.warnings.push(format!("{file}: {msg}"));

    let settled = parts::adopted(board, &reference, file);
    let board = settled.as_ref().unwrap_or(board);
    let remade = shapes::remade(board, &reference, file);
    let board = remade.as_ref().unwrap_or(board);
    // Altium gives a board text a height and no width.
    let wide = board.items.iter().map(|i| &**i).chain(board.components.iter().flat_map(|c| &c.footprint.items)).filter(|i| matches!(&i.kind, Kind::Text(t) if t.width.is_some())).count();
    if wide > 0 {
        warn(report, format!("{wide} text(s) set wider or narrower than high are as wide as high in the Altium file, which holds no width: check that they still fit"));
    }
    let cur = by_origin(board, file);
    let old = by_origin(&reference, file);
    // One of these joined to another has lost what the file says of it, or has it for longer.
    if board.imported < crate::TUNING_REV {
        let long = |i: &Item| if let Kind::Track { a, b, .. } = i.kind { a.distance(b) } else { 0.0 };
        let own: BTreeSet<_> = reference.own_settings.iter().map(|o| o.id).collect();
        let n = old.iter().filter(|(k, (i, _))| own.contains(&i.id) && cur.get(*k).is_none_or(|(now, _)| long(now) > long(i) + 1_000.0)).count();
        if n > 0 {
            warn(report, format!("{n} track(s) that have a solder mask or paste opening, a lock or a union of their own in the Altium file were made longer or removed here. An older CopperCraft imported this board without noting them, so they could be joined to other tracks: check their openings in Altium, or import the board again"));
        }
    }
    // While the records are as the import found them.
    if let Some(w) = shapes::old_polygons(doc, board, &reference, file) {
        warn(report, w);
    }
    let tuning_kept = tunings::drop_changed(board, &reference, doc, (&cur, &old), file, report);
    let seen = |i: u32| cur.contains_key(&("Texts6".to_string(), i));

    // Components first: their records, then their primitives follow through the comparison below
    // (or move rigidly in [`carry`] when they have no native twin).
    let refs: BTreeMap<u32, BoardPlacement> = reference.components.iter().filter_map(|c| Some((c.origin.as_ref()?.index, c.placement))).collect();
    let ref_comps: BTreeMap<u32, &coppercraft_model::pcb::Component> = reference.components.iter().filter_map(|c| Some((c.origin.as_ref()?.index, &**c))).collect();
    let mut owners: BTreeMap<u16, &coppercraft_model::pcb::Component> = BTreeMap::new();
    let mut swapped = BTreeSet::new();
    for c in &board.components {
        let Some(o) = c.origin.as_ref().filter(|o| o.file == file && o.stream == "Components6") else { continue };
        let Some(&wc) = ref_comps.get(&o.index) else { continue };
        let i = o.index as usize;
        if i >= doc.components().len() {
            continue;
        }
        owners.insert(o.index as u16, c);
        let mut any = put_component_props(doc, i, c, wc, file, report);
        let was = wc.placement;
        if was != c.placement {
            put_component(&mut doc.components_mut()[i], was, c.placement);
            any = true;
        }
        if parts::swapped(c, wc) {
            swapped.insert(o.index as u16);
        } else if was != c.placement {
            carry(doc, &cv, o.index as u16, Move { old: was.xf(), new: c.placement.xf() }, board.imported, &seen, report);
        }
        if any {
            *report.changed.entry("Components6".into()).or_default() += 1;
        }
    }

    let mut skipped: BTreeMap<String, usize> = BTreeMap::new();
    let mut unread_bottoms = vec![];
    let mut written_pours = BTreeSet::new();
    let (locked, was_locked) = (board.locked_ids(), reference.locked_ids());
    for (key, &(it, pl)) in &cur {
        let Some(&(was, wpl)) = old.get(key) else { continue };
        let stream = key.0.as_str();
        let lockable = matches!(stream, "Tracks6" | "Arcs6" | "Vias6" | "Fills6" | "Polygons6");
        let (lock, had_lock) = (locked.contains(&it.id), was_locked.contains(&was.id));
        // A board imported before locks were read lacks the file's: only a lock made here is written.
        let lock_changed = lockable && lock != had_lock && (lock || board.imported >= crate::pcb::LOCK_REV);
        if as_written(&it.kind) == as_written(&was.kind) && it.net == was.net && pl == wpl && !lock_changed {
            continue;
        }
        // A footprint region or keepout that only rode along with its component was moved by `carry`.
        if matches!(was.kind, Kind::Region { .. }) && it.kind == was.kind && it.net == was.net {
            continue;
        }
        if stream == crate::mask::OPENINGS {
            // One that moved with its copper is where Altium will make it.
            let by = |of: &BTreeMap<_, (&Item, _)>, o: &Item| crate::mask::opens(doc, key.1 as usize).and_then(|(s, k)| coppercraft_model::bare::grown_by(&of.get(&(s.to_string(), k as u32))?.0.kind, &o.kind));
            if by(&old, was).zip(by(&cur, it)).is_some_and(|(a, b)| (a - b).abs() < 3_000.0) {
                continue;
            }
            warn(report, format!("the solder mask or paste opening Altium makes over {} was changed here, which is not written back: change its Solder Mask or Paste Mask Expansion in Altium", crate::mask::opens(doc, key.1 as usize).map_or_else(String::new, |(s, k)| format!("{s} record {k}"))));
            continue;
        }
        if matches!(was.kind, Kind::Region { .. }) {
            let i = key.1 as usize;
            let done = if stream == "Regions6" {
                shapes::edit_region(doc, &cv, i, (it, was), pl)
            } else if stream == "ShapeBasedRegions6" {
                shapes::edit_shape_region(doc, &cv, i, (it, was), pl)
            } else if shapes::edit_keepout(doc, &cv, (stream, i), it, was, pl, board.imported >= crate::pcb::KEEPOUT_ARC_REV) {
                Ok(())
            } else {
                Err("a keepout can only be on copper or on the keepout layer")
            };
            match done {
                Ok(()) => *report.changed.entry(stream.into()).or_default() += 1,
                Err(why) => warn(report, format!("{stream} record {i} is a region that was changed here, and the file keeps it as it was: {why}")),
            }
            continue;
        }
        if let (Kind::Pour(a), Kind::Pour(b)) = (&it.kind, &was.kind)
            && stream == "Polygons6"
        {
            if lock_changed && let Some(pr) = doc.polygons_mut().get_mut(key.1 as usize) {
                pr.set("LOCKED", if locked.contains(&it.id) { "TRUE" } else { "FALSE" });
            }
            // A lock alone is not an edit of the pour: its copper stays as it is.
            let edited = (as_written(&it.kind) != as_written(&was.kind) || it.net != was.net) && write_pour(doc, &cv, key.1 as usize, (a, it.net), (b, was.net), file, report);
            if edited {
                written_pours.insert(key.1);
            }
            if edited || lock_changed {
                *report.changed.entry(stream.into()).or_default() += 1;
            }
            continue;
        }
        if !STREAMS.contains(&stream) || other_fields_differ(&it.kind, &was.kind) {
            *skipped.entry(stream.to_string()).or_default() += 1;
            continue;
        }
        // Only a move onto a plane: what the file already draws there stays editable.
        if let Some(e) = on_plane(&it.kind).filter(|_| on_plane(&was.kind).is_none()) {
            warn(report, format!("{stream} record {} was not written back: {e}", key.1));
            continue;
        }
        let kept = doc.pads().get(key.1 as usize).filter(|_| stream == "Pads6").and_then(|a| own_bottom(a, it, was, wpl.is_some_and(|pl| pl.mirror), board.imported));
        if let (Some(_), Kind::Pad(p)) = (&kept, &it.kind) {
            unread_bottoms.push(owner_of(doc, stream, key.1 as usize).and_then(|c| owners.get(&c)).map_or_else(|| format!("free pad {}", p.name), |c| format!("{}.{}", c.designator, p.name)));
        }
        let it = kept.as_ref().unwrap_or(it);
        let (now, then) = match (fields(&cv, it, pl), fields(&cv, was, wpl)) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(e), _) | (_, Err(e)) => {
                warn(report, format!("{stream} record {} was not written back: {e}", key.1));
                continue;
            }
        };
        let i = key.1 as usize;
        // A simple pad that gets a stack: the file's other layers may hold anything until then.
        let restack = stream == "Pads6" && now != then && !same_on_every_layer(&now) && doc.pads()[i].stack_mode() == 0;
        if stream == "Pads6" && [7, 11, 18].iter().any(|k| now[*k] == 9.0) && (restack || [7, 8, 11, 18, 21, 22].iter().any(|k| now[*k] != then[*k])) && doc.pads()[i].prim().sub(5).len() < 596 {
            warn(report, format!("Pads6 record {i} was not written back: this pad has no per-layer block to hold a rounded rectangle (make it rounded in Altium once, then edit it here)"));
            continue;
        }
        let mut any = false;
        if lock_changed {
            let want = locked.contains(&it.id);
            match stream {
                "Tracks6" => doc.tracks_mut()[i].set_locked(want),
                "Arcs6" => doc.arcs_mut()[i].set_locked(want),
                "Vias6" => doc.vias_mut()[i].set_locked(want),
                "Fills6" => doc.fills_mut()[i].set_locked(want),
                _ => {}
            }
            any = true;
        }
        if let (Kind::Pad(a), Kind::Pad(b)) = (&it.kind, &was.kind)
            && a.name != b.name
        {
            doc.pads_mut()[i].set_name(&a.name);
            any = true;
        }
        if let (Kind::Text(a), Kind::Text(b)) = (&it.kind, &was.kind)
            && a.text != b.text
        {
            // Designator and comment strings follow their component (written above).
            let owner = owner_of(doc, stream, i).and_then(|c| owners.get(&c).copied());
            match (special_text(doc, i), owner) {
                (Some(true), Some(c)) if c.designator == a.text => {}
                (Some(false), Some(c)) if param(c, "Comment") == Some(a.text.as_str()) => {}
                (Some(d), _) => warn(report, format!("Texts6 record {i} was not written back: a {} text shows its component's {0}, so change the component instead", if d { "designator" } else { "comment" })),
                (None, _) => {
                    set_text_string(doc, i, &a.text);
                    any = true;
                }
            }
        }
        if let (Kind::Text(a), Kind::Text(b)) = (&it.kind, &was.kind)
            && a.font != b.font
        {
            if doc.texts_mut()[i].set_true_type(true_type(a)) {
                any = true;
            } else {
                warn(report, format!("Texts6 record {i} font was not written back: the record is too short to hold a font"));
            }
        }
        // Most pads' inner layers are the record's middle fields (16 to 18); the others are written here.
        let inner = if let (Kind::Pad(a), Kind::Pad(b)) = (&it.kind, &was.kind) { write_inner((doc, i), a, b, &mut any, report, file) } else { false };
        // A via its rule covers has no flag for it: one opened here needs a mask of its own. A
        // board from before the rules were read was compared with the flags alone.
        if stream == "Vias6" && board.imported >= crate::pcb::TENT_REV && now[7..9] != then[7..9] {
            let v = &mut doc.vias_mut()[i];
            if v.tented() != (then[7] != 0.0, then[8] != 0.0) {
                v.set_tented(now[7] != 0.0, now[8] != 0.0);
                v.own_mask();
            }
        }
        // A pad is here where its copper is. Its offset may count only after the edit: one with a hole
        // is drawn on the hole, and a part turned over has its pads on another layer.
        let offset = stream == "Pads6" && board.imported >= crate::pcb::PADS_REV && doc.pads()[i].furthest_offset() > 0.0;
        let placed = offset && (doc.pads()[i].copper_offset().is_some() || then[12] != 0.0 && now[12] == 0.0);
        for (k, (a, b)) in now.iter().zip(&then).enumerate().filter(|(k, _)| !(inner && matches!(k, 16..=18 | 22))) {
            if a != b || restack && matches!(k, 5..=11 | 16..=18 | 21 | 22) {
                put(doc, stream, i, k, *a);
                any = true;
            }
        }
        if offset && (placed || doc.pads()[i].copper_offset().is_some()) && [0, 1, 2, 4, 12].iter().any(|k| now[*k] != then[*k]) {
            doc.pads_mut()[i].set_copper_at(now[0] as i32, now[1] as i32);
        }
        // Altium reads the middle and bottom sizes only in a top, middle, bottom stack.
        if restack {
            ap::build::set_pad_mode(&mut doc.pads_mut()[i], 1);
        }
        if any {
            *report.changed.entry(stream.into()).or_default() += 1;
        }
    }
    if let Some((count, names)) = crate::pcb::some_of(&unread_bottoms) {
        warn(report, format!("{count} keep the shape the Altium file has on the bottom, which is not the one here: {names}. An older CopperCraft read a rounded bottom wrong, so if this board was imported by one, import it again before making fab files. If you changed the bottom here, change it in Altium too"));
    }
    for (stream, n) in skipped {
        let why = if stream == "Dimensions6" { "dimensions are not: change them in Altium" } else { "pad slots are not" };
        warn(report, format!("{n} edited {stream} objects are not written back yet ({why})"));
    }
    // Before the deletions, while the records are where the import found them.
    let (unflagged, unsure) = write_pad_flags(board, &reference, doc, &cv, &cur, &old, report);
    // Deletions. A deleted part goes with all it owns, and one with another footprint loses the old
    // one's objects. Designator and comment texts of the other parts stay, and so do pours.
    let kept: BTreeSet<u32> = board.components.iter().filter_map(|c| c.origin.as_ref().filter(|o| o.file == file).map(|o| o.index)).collect();
    let lost: BTreeSet<u16> = refs.keys().filter(|k| !kept.contains(k)).map(|&k| k as u16).collect();
    let mut gone: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut stuck: BTreeMap<&str, usize> = BTreeMap::new();
    for (stream, i) in old.keys().filter(|k| !cur.contains_key(*k)) {
        let i = *i as usize;
        let owner = owner_of(doc, stream, i);
        let ok = (STREAMS.contains(&stream.as_str()) || stream == "Regions6" || stream == "ShapeBasedRegions6") && !(stream == "Texts6" && owner.is_some());
        if owner.is_some_and(|c| lost.contains(&c) || swapped.contains(&c)) {
            continue; // With its part, below.
        }
        if stream == crate::mask::OPENINGS {
            crate::mask::close(doc, i);
            *report.deleted.entry(stream.clone()).or_default() += 1;
        } else if ok {
            gone.entry(stream.as_str()).or_default().push(i);
        } else {
            *stuck.entry(stream.as_str()).or_default() += 1;
        }
    }
    if let Some(regions) = gone.get_mut("Regions6") {
        let (copies, alone) = shapes::copies(doc, regions);
        regions.retain(|i| !alone.contains(i));
        if !alone.is_empty() {
            stuck.insert("Regions6", alone.len());
        }
        gone.entry("ShapeBasedRegions6").or_default().extend(copies);
    }
    for (stream, i) in cut {
        gone.entry(stream).or_default().push(i);
    }
    for (stream, n) in stuck {
        warn(report, format!("{n} {stream} objects deleted here are still in the Altium file (deleting these is not written back yet)"));
    }
    parts::remove(doc, &lost, &swapped, |stream, i| cur.contains_key(&(stream.to_string(), i)), &mut gone);
    for (stream, idx) in gone {
        *report.deleted.entry(stream.into()).or_default() += idx.len();
        delete(doc, stream, &idx);
    }
    for i in write_shelf(board, &reference, doc, file, report).into_iter().chain(write_orders(board, &reference, doc, file)) {
        if written_pours.insert(i) {
            *report.changed.entry("Polygons6".into()).or_default() += 1;
        }
    }
    let pours = pours_to_repour(board, &reference, doc, file);
    if !pours.is_empty() {
        warn(report, format!("the copper of polygon {} in the file is still what Altium poured, and it no longer suits the board: repour in Altium (Tools > Polygon Pours > Repour All) before making outputs", pours.join(", ")));
    }
    let now = voids(board, file);
    for ((stream, i), was) in voids(&reference, file) {
        if now.get(&(stream, i)) != Some(&was) {
            warn(report, format!("{stream} record {i} is a void in an internal plane, and moving or deleting it is not written back: the file keeps it as it was (change it in Altium)"));
        }
    }
    let mut unflagged = unflagged;
    // Where each part is in the file now: `None` for a new one.
    let place = |c: &coppercraft_model::pcb::Component| parts::index(c, file).map(|i| (i as usize - lost.range(..i as u16).count(), swapped.contains(&(i as u16))));
    let mut added_records = BTreeMap::new();
    let had = doc.components().len();
    unflagged.extend(add_new(board, known, doc, &cv, (file, report), place, &mut added_records));
    if original.is_some() {
        let mut sync = vec![];
        let mut next_new = had;
        for c in &board.components {
            let at = match parts::index(c, file) {
                Some(i) => {
                    let i = i as usize;
                    let at = i.saturating_sub(lost.range(..i as u16).count());
                    if at >= had { continue; }
                    at
                }
                None if c.origin.is_none() => {
                    let at = next_new;
                    if at >= doc.components().len() { continue; }
                    next_new += 1;
                    at
                }
                None => continue,
            };
            let was = c.origin.as_ref().filter(|o| o.file == file && o.stream == "Components6").and_then(|o| ref_comps.get(&o.index).copied());
            if was.is_none_or(|w| parts::stored_params(c) != parts::stored_params(w)) {
                sync.push((at, &**c, c.origin.is_none() || board.imported >= crate::pcb::PART_PARAMS_REV));
            }
        }
        parts::sync_parameters(doc, &sync, report);
    }
    tunings::finish(board, doc, &tuning_kept, &added_records, file, report);
    warn_full_pads(board, &unflagged, unsure, file, report);
    if let Some(models) = original {
        new::bodies(board, models, |c| c.origin.is_none() || place(c).is_some_and(|(_, swapped)| swapped), doc, file, report);
        setup::write_rules(board, &reference, |scope| plan.scope(scope), doc, file, report);
        setup::write_stack(board, doc, file, report);
        setup::check_profiles(board, &reference, file, report);
    }
    let left = std::mem::take(&mut report.left);
    let mut now = read(doc);
    as_read.name(board.imported, &mut now);
    net::board(design, &now, &reference, file, known, &left, report);
}

/// The component that owns record `i` of a primitive stream.
fn owner_of(doc: &PcbDoc, stream: &str, i: usize) -> Option<u16> {
    match stream {
        "Tracks6" => doc.tracks().get(i)?.component(),
        "Arcs6" => doc.arcs().get(i)?.component(),
        "Vias6" => doc.vias().get(i)?.component(),
        "Pads6" => doc.pads().get(i)?.component(),
        "Fills6" => doc.fills().get(i)?.component(),
        "Texts6" => doc.texts().get(i)?.component(),
        "Regions6" => doc.regions().get(i)?.component(),
        "ShapeBasedRegions6" => doc.shape_regions().get(i)?.component(),
        crate::mask::OPENINGS => crate::mask::opens(doc, i).and_then(|(s, k)| owner_of(doc, s, k)),
        _ => None,
    }
}

/// Streams of information about primitives, by (`PRIMITIVEOBJECTID`, `PRIMITIVEINDEX`).
pub const INDEXED: [&str; 2] = ["UniqueIDPrimitiveInformation", "ExtendedPrimitiveInformation"];

/// DifferentialPairs6 follows the board's pairs. Untouched when they match the file; otherwise
/// the records go in the board's order, a pair keeping its record (and unique id) by name.
fn sync_pairs(board: &Board, doc: &mut PcbDoc, file: &str, report: &mut Report) {
    let key = |r: &PropRecord| (r.get("NAME").unwrap_or_default(), r.get("POSITIVENETNAME").unwrap_or_default(), r.get("NEGATIVENETNAME").unwrap_or_default());
    let want: Vec<(String, String, String)> = board.pairs.iter().map(|p| (p.name.clone(), p.positive.clone(), p.negative.clone())).collect();
    if doc.diff_pairs().iter().map(key).collect::<Vec<_>>() == want {
        return;
    }
    let old = doc.diff_pairs().to_vec();
    let mut used = vec![false; old.len()];
    let mut out = vec![];
    for (name, pos, neg) in &want {
        let found = old.iter().enumerate().position(|(i, r)| !used[i] && r.get("NAME").as_deref() == Some(name.as_str()));
        let rec = match found {
            Some(i) => {
                used[i] = true;
                let mut r = old[i].clone();
                r.set("POSITIVENETNAME", pos);
                r.set("NEGATIVENETNAME", neg);
                if r != old[i] || i != out.len() {
                    *report.changed.entry("DifferentialPairs6".into()).or_default() += 1;
                }
                r
            }
            None => {
                *report.added.entry("DifferentialPairs6".into()).or_default() += 1;
                let uid = letters(&format!("{file}/pair/{name}"), 0);
                PropRecord::from_pairs(&[
                    ("SELECTION", "FALSE"),
                    ("LAYER", "TOP"),
                    ("LOCKED", "FALSE"),
                    ("POLYGONOUTLINE", "FALSE"),
                    ("USERROUTED", "TRUE"),
                    ("KEEPOUT", "FALSE"),
                    ("UNIONINDEX", "0"),
                    ("POSITIVENETNAME", pos.as_str()),
                    ("NEGATIVENETNAME", neg.as_str()),
                    ("NAME", name.as_str()),
                    ("GATHERCONTROL", "FALSE"),
                    ("UNIQUEID", uid.as_str()),
                ])
            }
        };
        out.push(rec);
    }
    let gone = used.iter().filter(|u| !**u).count();
    if gone > 0 {
        *report.deleted.entry("DifferentialPairs6".into()).or_default() += gone;
    }
    *doc.diff_pairs_mut() = out;
}

/// A new component that footprint primitives are being written for.
#[derive(Clone, Copy)]
struct Owner<'a> {
    index: u16,
    c: &'a coppercraft_model::pcb::Component,
    /// The board from its other side.
    flip: Flip,
}

/// Altium's eight capital letter unique id for a native one (kept when it already is one).
pub(crate) fn altium_id(native: &str) -> String {
    if native.len() == 8 && native.bytes().all(|b| b.is_ascii_uppercase()) { native.to_string() } else { letters(native, 0) }
}

/// What new records must not repeat, read from the file once: a big board adds 100,000 of them.
struct Fresh<'a> {
    /// Every unique id in the document (primitives and components).
    ids: std::collections::HashSet<String>,
    /// The first unique id entry for each kind of primitive.
    entries: BTreeMap<&'static str, PropRecord>,
    /// The next free number in the wide string table.
    wide: u32,
    known: &'a copper::Known,
    /// Whether the primitive being added is locked.
    locked: bool,
}

impl<'a> Fresh<'a> {
    fn new(doc: &PcbDoc, known: &'a copper::Known) -> Self {
        let mut ids: std::collections::HashSet<String> = doc.components().iter().filter_map(|c| c.get("UNIQUEID")).collect();
        if let Some(ap::Data::Props(r)) = doc.streams.get("UniqueIDPrimitiveInformation") {
            ids.extend(r.items.iter().filter_map(|p| p.get("UNIQUEID")));
        }
        Self { ids, entries: BTreeMap::new(), wide: doc.wide_strings().iter().map(|w| w.index() + 1).max().unwrap_or(0), known, locked: false }
    }

    /// An unused unique id made from `seed`.
    fn id(&mut self, seed: &str) -> String {
        let id = (0..).map(|k| letters(seed, k)).find(|id| !self.ids.contains(id)).unwrap_or_default();
        self.ids.insert(id.clone());
        id
    }

    /// Give new record `n` of `stream` its own unique id, the way Altium does, when the file keeps
    /// unique ids for that kind of primitive. The entry is a copy of an existing one for the kind.
    fn give_unique_id(&mut self, doc: &mut PcbDoc, stream: &str, n: usize, file: &str) {
        let obj = object_id(stream);
        let Some(ap::Data::Props(r)) = doc.streams.get_mut("UniqueIDPrimitiveInformation") else { return };
        let mut rec = self
            .entries
            .entry(obj)
            .or_insert_with(|| {
                let first = r.items.iter().find(|p| p.get("PRIMITIVEOBJECTID").is_some_and(|o| o.eq_ignore_ascii_case(obj)));
                // A file written from scratch has none to copy.
                first.cloned().unwrap_or_else(|| PropRecord::from_pairs(&[("PRIMITIVEINDEX", "0"), ("PRIMITIVEOBJECTID", obj), ("UNIQUEID", "")]))
            })
            .clone();
        rec.set("PRIMITIVEINDEX", &n.to_string());
        rec.set("UNIQUEID", &self.id(&format!("{file}/{stream}/{n}")));
        r.items.push(rec);
    }
}

/// Eight capital letters, the form Altium gives every object. Derived from the file, stream,
/// record and attempt so exporting twice gives the same bytes.
fn letters(seed: &str, attempt: u32) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in seed.bytes().chain(attempt.to_le_bytes()) {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    (0..8).map(|k| char::from(b'A' + ((h >> (k * 8)) % 26) as u8)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn altium_number_formats() {
        assert_eq!(fmt_float(90.0, " 0.00000000000000E+0000"), " 9.00000000000000E+0001");
        assert_eq!(fmt_float(0.0, "1E0"), " 0.00000000000000E+0000");
        assert_eq!(fmt_float(270.5, "90"), "270.5");
        assert_eq!(fmt_float(0.25, "E"), " 2.50000000000000E-0001");
        assert_eq!(fmt_mil(43_700_000), "4370mil");
        assert_eq!(fmt_mil(43_705_000), "4370.5mil");
        assert_eq!(fmt_mil(-5), "-0.0005mil");
    }
}

#[cfg(test)]
mod side_tests {
    use super::carry::{flipped, object_layer_name};
    use super::*;

    #[test]
    fn a_flipped_part_takes_its_paired_mechanical_layers_across() {
        let cv = Conv { cx: Ctx { file: "a.PcbDoc", copper: vec![1, 32], high: true, flip: 2.into() }, nets: 0 };
        for (from, to) in [(15, 16), (16, 15)] {
            let now = flipped(&cv, AL::Mechanical(from));
            assert_eq!(now, Some(AL::Mechanical(to)));
            assert_eq!(now.and_then(object_layer_name), Some(format!("MECHANICAL{to}")));
        }
    }
}
