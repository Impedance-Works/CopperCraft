//! Writes a Coppercraft [`Project`] as a KiCad 10 project: `.kicad_pro`, schematics, a project
//! symbol library, boards, a footprint library and the library tables that point at them.
//!
//! Units: the model is nanometres with Y up; KiCad is millimetres with Y down. Schematic pages are
//! sized to the sheet (grown to fit its items) with the origin at the top left, so a point lands at
//! `(x, page_height - y)`. Boards keep their own origin and only flip Y.

pub mod compare;
pub mod import;
pub mod project;
pub mod save;
pub mod sexpr;

mod dru;
mod exact;
mod fields;
mod harness;
mod labels;
pub use labels::kicad_names;
mod layers;
pub mod models;
mod netcopper;
mod netdiff;
mod pcb;
mod pro;
mod sch;
mod slit;
mod symbols;
mod ties;
mod slots;
mod tidy;
mod util;
pub use util::{read_text, read_text_within};
pub mod wks;

mod vars;

use coppercraft_model::Project;
use coppercraft_model::pcb::{Component, Kind, Pad};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use util::{Unique, sanitize};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("writing {}: {source}", path.display())]
    Io { path: PathBuf, source: std::io::Error },
    #[error("encoding the project file: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Refused(String),
}

/// The files `write_project` produced.
#[derive(Debug, Clone, Default)]
pub struct Files {
    pub project: PathBuf,
    /// The root schematic, which is also in `schematics`.
    pub root_sheet: PathBuf,
    pub schematics: Vec<PathBuf>,
    pub boards: Vec<PathBuf>,
    pub symbol_lib: PathBuf,
    pub footprint_lib: PathBuf,
    pub footprints: Vec<PathBuf>,
    /// The STEP files of the 3D models in the project.
    pub models: Vec<PathBuf>,
    pub sym_lib_table: PathBuf,
    pub fp_lib_table: PathBuf,
    /// The `.kicad_dru` custom rules file, when any rule needed one.
    pub rules: Option<PathBuf>,
    /// For each board after the first, a project file of its own (KiCad has one board to a
    /// project, and keeps the net classes there) and its rules file when it needs one.
    pub board_projects: Vec<PathBuf>,
    /// The `.ccset` files beside the boards' projects, holding settings KiCad has no place for.
    pub settings: Vec<PathBuf>,
    /// Design rules with no KiCad equivalent, each with the reason. Not exported.
    pub unmapped_rules: Vec<String>,
    /// The `.kicad_wks` drawing sheet made from the first sheet's template.
    pub worksheet: Option<PathBuf>,
    /// What the export could not write, each naming the parts or sheets. Not exported.
    pub warnings: Vec<String>,
}

impl Files {
    pub fn all(&self) -> Vec<&Path> {
        let mut v: Vec<&Path> = vec![&self.project, &self.symbol_lib, &self.sym_lib_table, &self.fp_lib_table];
        v.extend(self.rules.as_deref());
        v.extend(self.worksheet.as_deref());
        v.extend(self.board_projects.iter().map(PathBuf::as_path));
        v.extend(self.settings.iter().map(PathBuf::as_path));
        v.extend(self.schematics.iter().map(PathBuf::as_path));
        v.extend(self.boards.iter().map(PathBuf::as_path));
        v.extend(self.footprints.iter().map(PathBuf::as_path));
        v.extend(self.models.iter().map(PathBuf::as_path));
        v
    }
}

fn write_bytes(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    std::fs::write(path, bytes).map_err(|source| Error::Io { path: path.to_path_buf(), source })
}

fn write(path: &Path, text: &str) -> Result<(), Error> {
    write_bytes(path, text.as_bytes())
}

/// What tells the library footprint of a part from another.
fn fp_key(c: &Component, removed: &dyn Fn(&Pad) -> pcb::PadLayers) -> String {
    let fp = &c.footprint;
    let items: Vec<Kind> = fp
        .items
        .iter()
        .map(|i| {
            let mut k = i.kind.clone();
            if let Kind::Pad(p) = &mut k {
                p.net = None;
            }
            k
        })
        .collect();
    let models: Vec<_> = fp.bodies.iter().filter(|b| b.has_model()).map(|b| (b.model, &b.file, b.model_place())).collect();
    let bare: Vec<_> = fp.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some(removed(p)) } else { None }).collect();
    format!("{}|{}|{:?}|{:?}|{:?}|{}", fp.name, fp.description, items, models, bare, c.is_net_tie())
}

/// The pictures on each sheet, which the schematic export does not write.
fn pictures_left_out(project: &Project) -> Vec<String> {
    let count = |sh: &coppercraft_model::sch::Sheet| sh.items.iter().filter(|i| matches!(i.kind, coppercraft_model::sch::Kind::Image(_))).count();
    project.sheets.iter().map(|sh| (&sh.name, count(sh))).filter(|(_, n)| *n > 0).map(|(name, n)| format!("sheet {name}: {n} picture(s) are left out; place them again in KiCad's schematic editor")).collect()
}

/// Each board's rules file, and for each board after the first a project of its own to carry its
/// net classes and rules.
fn board_rules(project: &Project, dir: &Path, stems: &[String], names: &HashMap<String, String>, files: &mut Files) -> Result<(), Error> {
    let write = |p: &Path, text: &str| std::fs::write(p, text).map_err(|source| Error::Io { path: p.to_path_buf(), source });
    for (bi, b) in project.boards.iter().enumerate() {
        let (bstem, d) = (&stems[bi], dru::build(b, names));
        let rules = (d.text.lines().count() > 1).then(|| dir.join(format!("{bstem}.kicad_dru")));
        if let Some(p) = &rules {
            write(p, &d.text)?;
        }
        if bi == 0 {
            (files.rules, files.unmapped_rules) = (rules, d.unmapped);
            files.warnings.extend(d.warnings);
            continue;
        }
        let who = if b.name.is_empty() { format!("board {}", bi + 1) } else { format!("board {}", b.name) };
        files.unmapped_rules.extend(d.unmapped.iter().map(|r| format!("{who}: {r}")));
        files.warnings.extend(d.warnings.iter().map(|w| format!("{who}: {w}")));
        let p = dir.join(format!("{bstem}.kicad_pro"));
        write(&p, &(serde_json::to_string_pretty(&pro::project_json(project, bi, &format!("{bstem}.kicad_pro"), names))? + "\n"))?;
        files.board_projects.push(p);
        files.board_projects.extend(rules);
        files.warnings.push(format!("{who} is written as {bstem}.kicad_pcb with a project of its own, {bstem}.kicad_pro, for its net classes and rules (KiCad has one board to a project): open that project to work on it; it has no schematic"));
    }
    Ok(())
}

/// The names KiCad calls the project's nets by, where they differ from ours: the plain labels'
/// sheet path, with its escapes, for the board, its net classes and its rules.
pub fn kicad_net_names(project: &Project) -> HashMap<String, String> {
    let project = &*coppercraft_connect::spelling::one_way(project);
    let project = &*coppercraft_connect::top::under(project);
    Sheets::draw(project, "project", "project", &HashMap::new(), &HashMap::new()).names
}

/// `names` also under the boards' spelling of a net, where only its capitals differ from the
/// schematic's.
fn respelled(names: &mut HashMap<String, String>, project: &Project, nets: &coppercraft_connect::Netlist) {
    let ours: HashSet<&str> = nets.nets.iter().map(|n| n.name.as_str()).collect();
    let mut folded: HashMap<String, Vec<&str>> = HashMap::new();
    ours.iter().for_each(|n| folded.entry(n.to_lowercase()).or_default().push(n));
    for net in project.boards.iter().flat_map(|b| &b.nets).filter(|n| !ours.contains(n.name.as_str())) {
        if let Some([theirs]) = folded.get(&net.name.to_lowercase()).map(Vec::as_slice) {
            let name = names.get(*theirs).cloned().unwrap_or_else(|| theirs.to_string());
            names.insert(net.name.clone(), name);
        }
    }
}

/// `names` with no two nets of a board under one name, which KiCad would take for one net. The
/// schematic's net keeps the name; one the board alone still has gets its own, or a number after it.
fn kept_apart(names: &mut HashMap<String, String>, project: &Project, nets: &coppercraft_connect::Netlist) {
    let ours: HashSet<&str> = nets.nets.iter().map(|n| n.name.as_str()).collect();
    for b in &project.boards {
        let (drawn, stale): (Vec<&str>, Vec<&str>) = b.nets.iter().map(|n| n.name.as_str()).partition(|n| ours.contains(n));
        let called = |names: &HashMap<String, String>, n: &str| names.get(n).cloned().unwrap_or_else(|| n.to_string());
        let mut taken: HashSet<String> = drawn.iter().map(|n| called(names, n)).collect();
        for net in stale {
            let name = called(names, net);
            if taken.insert(name.clone()) {
                continue;
            }
            let own = std::iter::once(net.to_string()).chain((2..).map(|k| format!("{name}_{k}"))).find(|n| !taken.contains(n));
            if let Some(own) = own {
                taken.insert(own.clone());
                names.insert(net.to_string(), own);
            }
        }
    }
}

/// The sheets of a project as they are written.
struct Sheets<'a> {
    plan: sch::Plan<'a>,
    /// Each file's name and text.
    files: Vec<(String, String)>,
    symlib: symbols::SymLib,
    /// Where each part is in the hierarchy, by its unique id and by its designator.
    paths: HashMap<String, String>,
    refs: HashMap<String, String>,
    /// The fields of the symbol at each path.
    fields: HashMap<String, Vec<(String, String)>>,
    /// KiCad's name for each net it calls something else.
    names: HashMap<String, String>,
    /// The nets a harness joins here that KiCad still has in pieces.
    apart: Vec<String>,
    lone: netdiff::Lone,
}

impl<'a> Sheets<'a> {
    fn draw(project: &'a Project, name: &str, nick: &str, fp_names: &HashMap<String, String>, fp_parts: &HashMap<(String, String), String>) -> Sheets<'a> {
        let plan = sch::plan(project, name);
        let nets = coppercraft_connect::netlist_of(&plan.design);
        let bridges = harness::bridges(&plan.design, &nets, project);
        let mut entangled = labels::entangled(&plan.design, &nets);
        entangled.extend(bridges.nets.iter().map(|n| (n.clone(), true)));
        let plain = labels::plain_names(&plan.design, &entangled);
        let mut names = labels::kicad_names(&plan.design, &nets);
        let mut symlib = symbols::SymLib::default();
        let mut pwr = 0u32;
        let (mut paths, mut refs): (HashMap<String, String>, HashMap<String, String>) = Default::default();
        let mut files: Vec<(String, String)> = vec![];
        let mut fields = HashMap::new();
        let mut under = labels::UnderPorts::new();
        let mut ctx = sch::Ctx {
            project,
            name,
            nick,
            fp_nick: nick,
            symlib: &mut symlib,
            fp_names,
            fp_parts,
            plan: &plan,
            pwr_count: &mut pwr,
            paths: &mut paths,
            refs: &mut refs,
            fields: &mut fields,
            entangled: &entangled,
            plain: &plain,
            bridges: &bridges,
            nets: &nets,
            under: &mut under,
        };
        if plan.root_sheet.is_none() {
            files.push((plan.root_file.clone(), sch::render_root(&mut ctx).text));
        }
        for si in 0..project.sheets.len() {
            files.push((plan.sheets[si].file.clone(), sch::render_sheet(&mut ctx, si).text));
        }
        let mut apart = vec![];
        if !nets.nets.is_empty() && let Ok(written) = project::schematic::nets_of(&files, &plan.root_file) {
            labels::as_written(&mut names, &nets, &written);
            apart = harness::left_apart(&bridges, &nets, &written, &names);
        }
        labels::named_by_ports(&mut names, &plan.design, &nets, &under);
        labels::automatic_look_alikes(&mut names, &plan.design, &nets);
        respelled(&mut names, project, &nets);
        kept_apart(&mut names, project, &nets);
        let lone = netdiff::lone_pins(&plan.design, &nets);
        Sheets { plan, files, symlib, paths, refs, fields, names, apart, lone }
    }
}

/// The file stems of the boards an export of `project` as `name` writes.
fn board_stems(project: &Project, stem: &str) -> Vec<String> {
    let mut stems = Unique::default();
    project.boards.iter().enumerate().map(|(bi, b)| match &b.name {
        _ if bi == 0 => stems.take(stem),
        n if n.is_empty() => stems.take(&format!("{stem}_board{}", bi + 1)),
        n => stems.take(&format!("{stem}_{}", sanitize(n))),
    }).collect()
}

/// The `.ccset` file names an export of `project` as `name` keeps beside its boards.
pub fn settings_names(project: &Project, name: &str) -> Vec<String> {
    let name = if name.is_empty() { "project" } else { name };
    let stem = sanitize(name);
    board_stems(project, &stem).into_iter().map(|s| format!("{s}.{}", save::extra::EXT)).collect()
}

/// Write `project` into `dir` (created if needed) as `<name>.kicad_pro` and friends.
pub fn write_project(project: &Project, dir: &Path, name: &str) -> Result<Files, Error> {
    let io = |p: &Path, source| Error::Io { path: p.to_path_buf(), source };
    // KiCad tells clk from CLK, which are one net here.
    let project = &*coppercraft_connect::spelling::one_way(project);
    let name = if name.is_empty() { "project" } else { name };
    let stem = sanitize(name);
    let nick = stem.clone();
    let fp_nick = stem.clone();
    let board_stems = board_stems(project, &stem);
    // Read every sidecar before the first write, so a link or a file this version cannot read
    // leaves the folder as it was.
    let settings: Vec<(PathBuf, save::Extra)> = board_stems.iter().map(|s| {
        let p = save::settings_of(&dir.join(format!("{s}.kicad_pro")));
        let extra = if dir.exists() && !dir.is_dir() {
            save::Extra::default()
        } else {
            save::Extra::read_checked(&p).map_err(Error::Refused)?
        };
        Ok((p, extra))
    }).collect::<Result<_, Error>>()?;
    std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    let mut files = Files::default();
    // KiCad takes every sheet in its hierarchy to be part of the design.
    let left = coppercraft_connect::top::left_out_names(project);
    let project = &*coppercraft_connect::top::under(project);

    let models = models::Written::write(project, dir, &stem).map_err(|e| io(&dir.join(format!("{stem}.3dshapes")), e))?;

    // Footprint library: one entry per unique footprint, named after it and made unique.
    let mut fp_names = Unique::default();
    let mut fp_by_key: HashMap<String, String> = HashMap::new();
    let mut fp_by_name: HashMap<String, String> = HashMap::new();
    // By a board part's unique id and designator, and the footprint name it has, in lower case.
    let mut fp_by_part: HashMap<(String, String), String> = HashMap::new();
    let pretty = dir.join(format!("{stem}.pretty"));
    std::fs::create_dir_all(&pretty).map_err(|e| io(&pretty, e))?;
    let rings: Vec<_> = project.boards.iter().map(|b| coppercraft_pour::rings_on_planes(b)).collect();
    for (b, rings) in project.boards.iter().zip(&rings) {
        let lm = layers::LayerMap::new(b);
        for c in &b.components {
            let removed = |p: &Pad| pcb::no_pad(b, rings, c.id, p.at, Some(&p.name));
            let key = fp_key(c, &removed);
            let mut used = |unique: &String| {
                for part in [&c.unique_id, &c.designator].into_iter().filter(|p| !p.is_empty()) {
                    fp_by_part.entry((part.clone(), c.footprint.name.to_lowercase())).or_insert_with(|| unique.clone());
                }
            };
            if let Some(unique) = fp_by_key.get(&key) {
                used(unique);
                continue;
            }
            let base = if c.footprint.name.is_empty() { "Footprint" } else { &c.footprint.name };
            let unique = fp_names.take(&sanitize(base));
            let path = pretty.join(format!("{unique}.kicad_mod"));
            write(&path, &pcb::footprint_file(&lm, &c.footprint, &unique, &models, &removed).children(ties::all_tied(c)).to_text())?;
            files.footprints.push(path);
            fp_by_name.entry(c.footprint.name.clone()).or_insert_with(|| unique.clone());
            used(&unique);
            fp_by_key.insert(key, unique);
        }
    }

    // Schematics.
    let Sheets { plan, files: outputs, symlib, paths, refs, fields, names: kicad_names, apart, lone } = Sheets::draw(project, name, &nick, &fp_by_name, &fp_by_part);
    for (file, text) in outputs {
        let p = dir.join(&file);
        write(&p, &text)?;
        files.schematics.push(p);
    }
    files.root_sheet = dir.join(&plan.root_file);
    files.warnings = sch::unwritten(&plan, project);
    files.warnings.extend((!left.is_empty()).then(|| format!("sheets that are not under the top sheet are left out: {}", left.join(", "))));
    files.warnings.extend(netdiff::warnings(project, &kicad_names, &apart));
    files.warnings.extend(pictures_left_out(project));
    files.warnings.extend(models.missing(project));

    // Boards.
    for (bi, b) in project.boards.iter().enumerate() {
        let file = format!("{}.kicad_pcb", board_stems[bi]);
        let lib_name = |c: &coppercraft_model::pcb::Component| {
            fp_by_key.get(&fp_key(c, &|p| pcb::no_pad(b, &rings[bi], c.id, p.at, Some(&p.name)))).cloned().unwrap_or_else(|| sanitize(&c.footprint.name))
        };
        let variants = vars::named(project, Some(bi));
        let fpn = pcb::FpNames { nick: &fp_nick, lib_name: &lib_name, paths: &paths, refs: &refs, fields: &fields, models: &models, rings: &rings[bi], variants: &variants };
        let p = dir.join(file);
        write(&p, &pcb::board_file(&netdiff::name_lone(b, &lone), bi, &fpn, &kicad_names).to_text())?;
        files.boards.push(p);
        files.warnings.extend(pcb::unwritten(b, &rings[bi]));
        files.warnings.extend(b.not_held.iter().cloned());
    }

    files.models = models.files;

    // Libraries and tables.
    files.symbol_lib = dir.join(format!("{stem}.kicad_sym"));
    write(&files.symbol_lib, &symlib.file().to_text())?;
    files.footprint_lib = pretty;
    files.sym_lib_table = dir.join("sym-lib-table");
    files.fp_lib_table = dir.join("fp-lib-table");
    for (path, kind, nick, lib) in [(&files.sym_lib_table, "sym_lib_table", &nick, format!("{stem}.kicad_sym")), (&files.fp_lib_table, "fp_lib_table", &fp_nick, format!("{stem}.pretty"))] {
        // A KiCad project already in the folder keeps the libraries its table lists.
        let (text, lost) = pro::lib_table(kind, nick, &lib, std::fs::read_to_string(path).ok().as_deref());
        if let Some(lost) = lost {
            files.warnings.push(format!("{} in the folder {lost} in KiCad (Preferences > Manage Symbol or Footprint Libraries)", path.file_name().unwrap_or_default().to_string_lossy()));
        }
        write(path, &text)?;
    }

    board_rules(project, dir, &board_stems, &kicad_names, &mut files)?;

    // What KiCad has no place for, such as a board's impedance profiles, goes in a `.ccset` beside each board's project.
    for ((b, stem), (p, mut extra)) in project.boards.iter().zip(&board_stems).zip(settings) {
        let taken = extra.take_outcome(b, &format!("{stem}.kicad_pcb"));
        files.warnings.extend(extra.warnings.iter().cloned());
        files.warnings.extend(taken.warnings);
        match extra.bytes() {
            Some(bytes) => {
                write_bytes(&p, &bytes)?;
                files.settings.push(p);
            }
            None => match std::fs::remove_file(&p) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(source) => return Err(Error::Io { path: p, source }),
            },
        }
    }

    // The sheet template as KiCad's drawing sheet (one per project: the first sheet's).
    let wks_name = format!("{stem}.kicad_wks");
    let mut vars = serde_json::Map::new();
    if let Some(sh) = project.sheets.first() {
        let t = coppercraft_model::frame::template(project, &sh.template).or_else(|| coppercraft_model::frame::template(project, coppercraft_model::frame::DEFAULT)).expect("the default template is built in");
        let size = if sh.size.x > 0 && sh.size.y > 0 { sh.size } else { coppercraft_model::geom::pt(coppercraft_model::geom::mm(297.0), coppercraft_model::geom::mm(210.0)) };
        let p = dir.join(&wks_name);
        write(&p, &wks::worksheet(project, &t, size))?;
        files.worksheet = Some(p);
        vars = wks::text_variables(project, &t, &coppercraft_model::frame::Fields::of(project, 0));
    }

    files.project = dir.join(format!("{stem}.kicad_pro"));
    let mut json = pro::project_json(project, 0, &format!("{stem}.kicad_pro"), &kicad_names);
    if files.worksheet.is_some() {
        json["schematic"] = serde_json::json!({"page_layout_descr_file": wks_name});
        json["text_variables"] = serde_json::Value::Object(vars);
    }
    let variant_names: Vec<&str> = project.variants.iter().map(|v| v.name.as_str()).filter(|n| *n != crate::project::VARIANT).collect();
    if !variant_names.is_empty() {
        let sch = json.as_object_mut().expect("project_json is an object").entry("schematic").or_insert_with(|| serde_json::json!({}));
        if let Some(o) = sch.as_object_mut() {
            o.insert("variants".into(), serde_json::json!(variant_names.iter().map(|n| serde_json::json!({"name": n})).collect::<Vec<_>>()));
        }
    }
    write(&files.project, &(serde_json::to_string_pretty(&json)? + "\n"))?;
    Ok(files)
}
