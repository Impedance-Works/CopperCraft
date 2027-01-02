//! Altium designs into the native model: a PrjPcb with its documents, or one SchDoc or PcbDoc.
//!
//! Every imported object carries an [`Origin`] (file, stream, record index) so a writer can tell
//! where it came from. The codecs in `coppercraft-altium` read the files; this crate only maps them.

pub(crate) use coppercraft_model::altium_link::{base_name, document};
use coppercraft_model::pcb::Board;
use coppercraft_model::sch::{Kind, Sheet};
use coppercraft_model::{Id, Origin, Param, Project, Shared};
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

mod erc_levels;
pub mod impedance;
pub mod kept;
mod keepout;
pub mod library;
mod mask;
mod part_type;
mod pcb;
mod pictures;
pub mod writeback;
mod prj;
mod sch;
mod top;
mod tuning;
mod variants;
mod wrapped;

pub use pcb::{BASELINE_REV, DIMENSION_REV, ISLANDS_REV, KEEPOUT_ARC_REV, LOCK_REV, OWN_REV, PART_PARAMS_REV, PLANE_VOID_REV, SHAPE_POUR_REV, TEARDROP_REV, board, board_specials};
pub use tuning::TUNING_REV;
pub use sch::{SPECIAL_REV, sheet, sheet_specials};

/// `data` made smaller, for [`unpack`].
pub fn pack(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::fast());
    // Neither fails, as they write to memory.
    _ = z.write_all(data);
    z.finish().unwrap_or_default()
}

/// What [`pack`] made smaller, or None when it is not whole.
pub fn unpack(data: &[u8]) -> Option<Vec<u8>> {
    coppercraft_altium::read_unpacked(flate2::read::ZlibDecoder::new(data), "", 4 << 30).ok()
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path}: {msg}")]
    Read { path: String, msg: String },
    #[error("{} is a folder the Altium originals are in (nothing was written); choose another folder", .0.display())]
    Kept(PathBuf),
    #[error("{0} is not an Altium design (give a .PrjPcb, .SchDoc or .PcbDoc)")]
    NotAltium(String),
    #[error("{0} is not an Altium library or design (give a .SchLib, .PcbLib, .IntLib, .SchDoc, .PcbDoc or .PrjPcb)")]
    NotAltiumLibrary(String),
    #[error("{0} lists no schematic or board documents that could be found next to it")]
    Empty(String),
    #[error("sheet {0} was imported by an older CopperCraft, and writing it back would lose pictures and dates from the Altium file; import it again first (nothing was written)")]
    Reimport(String),
    #[error("{0} was imported by an older CopperCraft, and the Altium project has more than one document called {1}, so which one it came from is not known; import the project again first (nothing was written)")]
    ReimportNames(String, String),
    #[error("board {0} was imported by an older CopperCraft, and writing it back could move bottom-side courtyards between Mechanical 15 and 16 in the Altium file; import it again first (nothing was written)")]
    ReimportBoard(String),
    #[error("board {0} was imported by an older CopperCraft, which read its slotted holes that run across their pads a quarter turn out, and writing it back would turn those pads in the Altium file; import it again first (nothing was written)")]
    ReimportSlots(String),
    #[error("board {0} was imported by an older CopperCraft, which read the blind and buried vias in its bottom-side parts from the wrong side, and writing it back would move them in the Altium file; import it again first (nothing was written)")]
    ReimportVias(String),
    #[error("board {0} was imported by an older CopperCraft, which did not read the Altium file's component classes, so writing back the component classes made here would delete the file's own; import it again first, or delete the ones made here (pcb.component_class.delete) to keep the file's as they are (nothing was written)")]
    ReimportClasses(String),
    #[error("board {board} has {now} copper layers and {file} has {was}: writing back keeps the original's copper layers, so copper would land on the wrong layers (nothing was written); set the board back to {was} copper layers (pcb.stackup), or to keep {now} write new Altium files instead: run export.altium with \"new_files\": true")]
    LayerCount { board: String, now: usize, file: String, was: usize },
    #[error("{layer} is a signal layer on board {board} and an internal plane in {file}: writing back keeps the original's layers, and Altium would read copper drawn there as gaps in the plane (nothing was written); make {layer} a plane again (pcb.stackup.layer), or to keep it write new Altium files instead: run export.altium with \"new_files\": true")]
    PlaneMadeSignal { board: String, layer: String, file: String },
    #[error("{0} would not be in the Altium files, though the design here has it and it was not deleted (nothing was written). This is a fault in CopperCraft and not in your design: save the project and report it. To get Altium files until it is fixed, write new ones: run export.altium with \"new_files\": true")]
    Missing(String),
}

/// An imported project, and what could not be brought across.
#[derive(Debug, Clone, Default)]
pub struct Imported {
    pub project: Project,
    pub warnings: Vec<String>,
    /// Things worth knowing about the import that need no action.
    pub info: Vec<String>,
    /// Boards an older import read otherwise in a way the project does not show: the file, the
    /// revision from which it is read as here, and why.
    misplaced: Vec<(String, u32, String)>,
    /// The graphics of each sheet's template: the file, and which of its objects they are.
    templates: Vec<(String, BTreeSet<u32>)>,
    /// Sheets no object of which an export can delete.
    fixed: Vec<String>,
    /// The regions of each board that an export cannot delete, as their other copy is not found.
    alone: Vec<(String, BTreeSet<usize>)>,
}

impl Imported {
    /// Why this import, made now, cannot be compared with `ours`, an older one of the same files,
    /// as far as only the files tell. [`board_read_otherwise`] has the rest.
    pub fn read_otherwise(&self, ours: &Project) -> Option<String> {
        let older = |file: &str, rev: u32| ours.boards.iter().any(|b| b.imported < rev && base_name(&b.file).eq_ignore_ascii_case(base_name(file)));
        self.misplaced.iter().find(|(file, rev, _)| older(file, *rev)).map(|(.., why)| why.clone())
    }

    /// Whether an export over these files leaves the object at `o` there, with a warning, when it is
    /// deleted here, for what its record is and not for its kind.
    pub fn stays(&self, o: &Origin) -> bool {
        o.stream == "FileHeader" && self.fixed.contains(&o.file) || o.stream == "Regions6" && self.alone.iter().any(|(f, r)| *f == o.file && r.contains(&(o.index as usize)))
    }

    /// `ours`, an older import of the same files, with the sheets' templates where this one has
    /// them: what is only read otherwise is no change made there.
    pub fn as_read_now<'a>(&self, ours: &'a Project) -> Cow<'a, Project> {
        let mut ours = Cow::Borrowed(ours);
        for k in 0..ours.sheets.len() {
            let s = &ours.sheets[k];
            if (1..sch::TEMPLATE_REV).contains(&s.imported) && let Some((_, t)) = self.templates.iter().find(|(f, _)| *f == s.file) {
                sch::template_under(&mut ours.to_mut().sheets[k], t);
            }
        }
        ours
    }
}

pub(crate) fn origin(file: &str, stream: &str, index: usize) -> Option<Origin> {
    Some(Origin { file: file.into(), stream: stream.into(), index: index as u32 })
}

pub(crate) fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// What each of `docs` is called in the project: see [`coppercraft_model::altium_link::document_names`].
pub(crate) fn document_names(dir: &Path, docs: &[PathBuf]) -> Vec<String> {
    let from = |d: &PathBuf| d.strip_prefix(dir).unwrap_or(d).to_string_lossy().replace('\\', "/");
    coppercraft_model::altium_link::document_names(&docs.iter().map(from).collect::<Vec<_>>())
}

/// The sheet symbols whose file name several sheets have, so the wrong one may be under them.
fn sheets_in_doubt(p: &Project) -> Vec<String> {
    let symbols = p.sheets.iter().flat_map(|s| s.items.iter().filter_map(move |i| if let coppercraft_model::sch::Kind::SheetSymbol(ss) = &i.kind { Some((s, ss)) } else { None }));
    symbols.filter_map(|(sheet, ss)| {
        let fits: Vec<&str> = coppercraft_model::frame::sheets_in_doubt(p, ss).into_iter().map(|i| p.sheets[i].file.as_str()).collect();
        (fits.len() > 1).then(|| format!("sheet symbol {} on {} says {}, and the project has {} sheets of that name ({}). The first is used, so check the nets of this symbol; if another is meant, set the symbol's file to it in Properties", ss.name, sheet.name, ss.file, fits.len(), fits.join(", ")))
    }).collect()
}

/// Why a sheet imported as revision `was` cannot be compared with `fresh`, an import of the same
/// files made now, or None when it was read the same. Each revision has its own condition: what
/// it reads differently in this project from the one before it.
pub fn sheet_read_otherwise(was: u32, fresh: &Project) -> Option<String> {
    read_otherwise(was, sch::IMPORT_REV, |rev| match rev {
        sch::NAMES_REV => shared_name(fresh),
        sch::PAPER_REV => paper(fresh),
        sch::POINTS_REV => unread_points(fresh),
        // See [`Imported::as_read_now`].
        sch::TEMPLATE_REV => None,
        // A comparison gives an older sheet its special strings again; 7 is another branch.
        7 | sch::SPECIAL_REV => None,
        _ => Some(OTHERWISE.into()),
    })
}

/// [`sheet_read_otherwise`] for a board.
pub fn board_read_otherwise(was: u32, fresh: &Project) -> Option<String> {
    read_otherwise(was, pcb::BOARD_REV, |rev| match rev {
        pcb::NAMES_REV => shared_name(fresh),
        pcb::PART_NAMES_REV => channel_part(fresh),
        pcb::SPLIT_REV => split_plane(fresh).or_else(|| high_mechanical(fresh)).or_else(|| tenting_rule(fresh)),
        pcb::PADS_REV => removed_pads(fresh).or_else(|| boxed_text(fresh)),
        // A comparison gives the pours, tracks and teardrops of an older import what was not read,
        // and it the tuning patterns, dimensions, part parameters, shape based copper, text on
        // its baseline and locks. 19 to 21, 24, 27 and 28 are not used.
        // [`Imported::read_otherwise`] says the rest of CHANNEL_REV, as only an import can tell.
        pcb::ISLANDS_REV | pcb::OWN_REV | TUNING_REV | 27 | 28 => None,
        pcb::DIMENSION_REV..=pcb::TEARDROP_REV | pcb::BASELINE_REV | pcb::LOCK_REV => None,
        pcb::PLANE_VOID_REV => plane_art_voids(fresh),
        pcb::LOCK_REV => None,
        _ => Some(OTHERWISE.into()),
    })
}

/// Text and the graphics of parts on an internal plane were copper before `PLANE_VOID_REV`.
fn plane_art_voids(fresh: &Project) -> Option<String> {
    use coppercraft_model::pcb::{Kind, Layer, RegionKind};
    let cut = |i: &coppercraft_model::pcb::Item| matches!(&i.kind, Kind::Region { layer: Layer::Plane(_), kind: RegionKind::Cutout, .. }) && i.origin.is_some();
    let b = fresh.boards.iter().find(|b| {
        b.items.iter().any(|i| cut(i) && i.origin.as_ref().is_some_and(|o| o.stream == "Texts6"))
            || b.components.iter().any(|c| c.footprint.items.iter().any(cut))
    })?;
    Some(format!("this design was imported by an older CopperCraft, which drew text and the graphics of parts on the internal planes of {} as copper, not as the gaps they make in Altium; import it again", b.name))
}

/// Vias covered only by a solder mask rule were left open before `TENT_REV`.
fn tenting_rule(fresh: &Project) -> Option<String> {
    let b = fresh.boards.iter().find(|b| mask::any_tents(b))?;
    Some(format!("this design was imported by an older CopperCraft, which did not cover the vias of {} that a solder mask rule covers; import it again", b.name))
}

/// The areas of a split plane had no copper before `SPLIT_REV`.
fn split_plane(fresh: &Project) -> Option<String> {
    use coppercraft_model::pcb::{Kind, Layer};
    let area = |i: &coppercraft_model::pcb::Item| matches!(&i.kind, Kind::Pour(p) if matches!(p.layer, Layer::Plane(_))) && i.origin.as_ref().is_some_and(|o| o.stream == "Polygons6");
    let b = fresh.boards.iter().find(|b| b.items.iter().any(|i| area(i)))?;
    Some(format!("this design was imported by an older CopperCraft, which left the split internal planes of {} without copper; import it again", b.name))
}

/// A through-hole pad was drawn on the inner layers it was removed on before `PADS_REV`.
fn removed_pads(fresh: &Project) -> Option<String> {
    use coppercraft_model::pcb::Kind;
    let pad = |b: &coppercraft_model::pcb::Board, s: &coppercraft_model::pcb::Stripped| s.pad.is_some() || b.items.iter().any(|i| i.id == s.id && matches!(i.kind, Kind::Pad(_)));
    let b = fresh.boards.iter().find(|b| b.stripped.iter().any(|s| pad(b, s)))?;
    Some(format!("this design was imported by an older CopperCraft, which drew through-hole pads of {} on inner layers they were removed on, where they can short to other copper; import it again", b.name))
}

/// A text did not have its box before `PADS_REV`.
fn boxed_text(fresh: &Project) -> Option<String> {
    use coppercraft_model::pcb::{Item, Kind};
    let boxed = |i: &Item| matches!(&i.kind, Kind::Text(t) if t.text_box.is_some());
    let b = fresh.boards.iter().find(|b| b.items.iter().any(|i| boxed(i)) || b.components.iter().any(|c| c.footprint.items.iter().any(boxed)))?;
    Some(format!("this design was imported by an older CopperCraft, which did not read the boxes that texts of {} are in; import it again", b.name))
}

/// Drawings and pads on Mechanical 17 to 32 were read on 16 before `HIGH_REV`.
fn high_mechanical(fresh: &Project) -> Option<String> {
    use coppercraft_model::pcb::{Item, Kind, Layer};
    let high = |i: &Item| !matches!(i.kind, Kind::Region { .. }) && i.kind.layers().iter().flatten().any(|l| matches!(l, Layer::Mechanical(17..)));
    let b = fresh.boards.iter().find(|b| b.items.iter().any(|i| high(i)) || b.components.iter().any(|c| c.footprint.items.iter().any(high)))?;
    Some(format!("this design was imported by an older CopperCraft, which put what {} has on Mechanical 17 to 32 on Mechanical 16; import it again", b.name))
}

/// A sheet's colour, and a title block without a border, were not read before `PAPER_REV`.
fn paper(fresh: &Project) -> Option<String> {
    let s = fresh.sheets.iter().find(|s| s.frame.sheet_color.is_some() || s.frame.hide_border)?;
    Some(format!("this design was imported by an older CopperCraft, which did not read the colour or the border setting of the sheet {}; import it again", s.name))
}

/// Not every point of a wire was read before `POINTS_REV`.
fn unread_points(fresh: &Project) -> Option<String> {
    let s = fresh.sheets.iter().find(|s| s.items.iter().any(|i| sch::has_unread_points(i)))?;
    Some(format!("this design was imported by an older CopperCraft, which did not read every point of a wire on the sheet {}; import it again", s.name))
}

const OTHERWISE: &str = "this design was imported by another version of CopperCraft, which read the files differently";

/// The first of the revisions after `was` that changed something, by `change`.
fn read_otherwise(was: u32, newest: u32, change: impl Fn(u32) -> Option<String>) -> Option<String> {
    if was > newest { Some(OTHERWISE.into()) } else { (was + 1..=newest).find_map(change) }
}

/// Documents of one name were not told apart before `NAMES_REV`.
fn shared_name(fresh: &Project) -> Option<String> {
    let mut files = fresh.sheets.iter().map(|s| &s.file).chain(fresh.boards.iter().map(|b| &b.file));
    // One outside the project's folder has a name of its own.
    let numbered = || fresh.altium.as_ref()?.away.iter().find(|(name, path)| *name != base_name(path)).map(|(_, path)| path);
    let name = base_name(files.find(|f| f.contains('/')).or_else(numbered)?);
    Some(format!("this design was imported by an older CopperCraft, and the Altium project has more than one document called {name}, so which one a sheet or board here came from is not known; import it again"))
}

/// A part had its name on the sheet before `PART_NAMES_REV`, which on a repeated sheet is not the
/// board's name for it.
fn channel_part(fresh: &Project) -> Option<String> {
    let drawn: std::collections::HashMap<Id, &str> = fresh.sheets.iter().flat_map(|s| s.items.iter()).filter_map(|i| if let coppercraft_model::sch::Kind::Component(c) = &i.kind { Some((i.id, c.designator.as_str())) } else { None }).collect();
    let on_sheet = |key: &str| drawn.get(&Id(key.rsplit('/').next()?.parse().ok()?)).copied();
    let (board, sheet) = fresh.boards.iter().flat_map(|b| b.components.iter()).find_map(|c| on_sheet(&c.part).filter(|n| *n != c.designator).map(|n| (&c.designator, n)))?;
    Some(format!("this design was imported by an older CopperCraft, which gave parts of repeated sheets their name on the sheet ({sheet}) and not the board's ({board}); import it again"))
}

fn ext(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

/// The harness types an Altium `.Harness` file lists, each with its signals.
fn harness_types(path: &Path) -> Vec<(String, Vec<String>)> {
    let Ok(text) = std::fs::read_to_string(path) else { return vec![] };
    text.trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|line| {
            let (name, signals) = line.split_once('=')?;
            let name = name.trim();
            (!name.is_empty()).then(|| (name.to_string(), signals.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()))
        })
        .collect()
}

/// Those of `files`, given from the folder of the `.PrjPcb` at `prj`, that it lists as documents.
/// All of them when it cannot be read.
pub fn still_listed(prj: &Path, files: Vec<String>) -> Vec<String> {
    let Ok(text) = std::fs::read(prj) else { return files };
    let dir = prj.parent().unwrap_or(Path::new("."));
    // As Windows sees a path: `.\A.SCHDOC` is `a.SchDoc`.
    let plain = |f: &str| {
        let mut at: Vec<String> = vec![];
        for step in dir.join(f.replace('\\', "/")).to_string_lossy().replace('\\', "/").split('/') {
            match step {
                "" | "." => {}
                ".." => drop(at.pop()),
                _ => at.push(step.to_lowercase()),
            }
        }
        at
    };
    let listed: Vec<_> = prj::Prj::parse(&String::from_utf8_lossy(&text)).documents().iter().map(|d| plain(d)).collect();
    files.into_iter().filter(|f| listed.contains(&plain(f))).collect()
}

/// A board length as it comes back from an Altium file, which counts in 2.54 nm.
pub fn on_grid(nm: coppercraft_model::geom::Coord) -> coppercraft_model::geom::Coord {
    use coppercraft_altium::pcb::units::{nm_to_units, units_to_nm};
    units_to_nm(nm_to_units(nm))
}

/// Import a `.PrjPcb` (with every SchDoc and PcbDoc it lists) or a single `.SchDoc`/`.PcbDoc`.
pub fn import(path: &Path) -> Result<Imported, Error> {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Imported".into());
    let mut out = Imported { project: Project::new(&stem), ..Imported::default() };
    let (mut file, mut unique_ids) = (None, std::collections::BTreeMap::new());
    // The file with the symbols of the alternate parts goes with the project file, and those with the
    // signals of the harnesses with their sheets. One outside the project's folder has no copy.
    let mut beside = vec![];
    let mut harness_files = vec![];
    let docs: Vec<PathBuf> = match ext(path).as_str() {
        "prjpcb" => {
            let text = std::fs::read(path).map_err(|e| Error::Read { path: path.display().to_string(), msg: e.to_string() })?;
            let prj = prj::Prj::parse(&String::from_utf8_lossy(&text));
            prj.apply(&mut out.project);
            unique_ids = prj.unique_ids();
            beside.extend(writeback::alternates_beside(path, &text));
            out.warnings.extend(prj.scope_warning(&out.project));
            out.warnings.extend(prj.alternate_warning(&out.project));
            out.warnings.extend(prj.misplaced_warning());
            let dir = path.parent().unwrap_or(Path::new("."));
            let mut docs = vec![];
            for d in prj.documents() {
                let p = document(dir, &d);
                match ext(&p).as_str() {
                    "schdoc" | "pcbdoc" if p.is_file() => docs.push(p),
                    "schdoc" | "pcbdoc" => out.warnings.push(format!("{} is listed in the project but was not found", file_name(&p))),
                    "harness" if p.is_file() && !coppercraft_model::altium_link::outside(&d.replace('\\', "/")) => {
                        harness_files.push(p.clone());
                        beside.push(p);
                    }
                    _ => {}
                }
            }
            if docs.is_empty() {
                return Err(Error::Empty(file_name(path)));
            }
            file = Some(prj);
            docs
        }
        "schdoc" | "pcbdoc" => vec![path.to_path_buf()],
        _ => return Err(Error::NotAltium(file_name(path))),
    };
    let mut linked = docs.clone();
    linked.extend(beside);
    out.project.altium = Some(coppercraft_model::AltiumLink::now(path, &linked));
    // COPPERCRAFT_TIMING: how long reading and mapping each kind of document took, in total.
    let timing = std::env::var_os("COPPERCRAFT_TIMING").is_some_and(|v| !v.is_empty() && v != "0");
    let mut spent = [std::time::Duration::ZERO; 4];
    let mut special = vec![];
    let mut symbols = std::collections::HashMap::new();
    let names = document_names(path.parent().unwrap_or(Path::new("")), &docs);
    let total = docs.len();
    for (i, (d, name)) in docs.into_iter().zip(names).enumerate() {
        coppercraft_model::progress::go_on(&format!("Reading {name}"), i, total).map_err(|msg| Error::Read { path: name.clone(), msg })?;
        let read_err = |e: coppercraft_altium::Error| Error::Read { path: name.clone(), msg: e.to_string() };
        let t = std::time::Instant::now();
        if ext(&d) == "schdoc" {
            let doc = coppercraft_altium::sch::SchDoc::read(&d).map_err(read_err)?;
            let m = std::time::Instant::now();
            spent[0] += m - t;
            let s = sheet(&mut out.project, &doc, &name, &mut out.warnings);
            special.extend(sch::special_types(&doc, &s));
            symbols.extend(sch::symbol_ids(&doc, &s));
            out.fixed.extend(writeback::owned_elsewhere(&doc).then(|| name.clone()));
            out.templates.push((name.clone(), sch::of_template(doc.objects())));
            out.project.sheets.push(s.into());
            spent[1] += m.elapsed();
        } else {
            let doc = coppercraft_altium::pcb::PcbDoc::read(&d).map_err(read_err)?;
            if let Some(e) = pcb::damaged(&name, &doc) {
                return Err(e);
            }
            let m = std::time::Instant::now();
            spent[2] += m - t;
            let b = board(&mut out.project, &doc, &name, &mut out.warnings);
            for (n, what) in pcb::planes_filled(&b).into_iter().zip(["", " area"]).filter(|(n, _)| *n > 0) {
                out.info.push(format!("{name}: {n} internal plane{what}{} filled from the plane rules (Altium stores no fill for planes)", if n == 1 { " was" } else { "s were" }));
            }
            out.alone.push((name.clone(), writeback::without_copy(&doc, &b)));
            out.misplaced.extend(pcb::misplaced(&doc, &b).map(|why| (name.clone(), pcb::PADS_REV, why)));
            out.project.boards.push(b.into());
            spent[3] += m.elapsed();
        }
    }
    for (name, signals) in harness_files.iter().flat_map(|f| harness_types(f)) {
        match out.project.harness_types.iter_mut().find(|t| t.name == name) {
            Some(t) => t.signals = signals,
            None => out.project.harness_types.push(coppercraft_model::sch::HarnessType { name, signals }),
        }
    }
    special.sort_by_cached_key(|d| coppercraft_model::designator_key(d));
    special.dedup();
    if !special.is_empty() {
        let more = if special.len() > 10 { format!(" and {} more", special.len() - 10) } else { String::new() };
        out.warnings.push(format!("{}{more}: Altium gives these parts a special type whose number CopperCraft does not know. They were imported as Standard, so they will be in the BOM; check them in Altium and set each one's Type in Properties", special[..special.len().min(10)].join(", ")));
    }
    let away = out.project.altium.as_ref().map(|l| l.away.clone()).unwrap_or_default();
    out.project.sheets.iter_mut().for_each(|s| coppercraft_model::altium_link::plain_symbols(s, &away));
    out.warnings.extend(sheets_in_doubt(&out.project));
    out.warnings.extend(top::choose(&mut out.project, path, &symbols));
    file.iter().for_each(|prj| prj.settle_scope(&mut out.project));
    let mut sheets = out.project.clone();
    let design = coppercraft_connect::channels::parts(&sheets);
    let part_of_it = coppercraft_connect::top::only(std::borrow::Cow::Borrowed(&sheets));
    let unsure: Vec<String> = out.project.boards.iter_mut().flat_map(|b| params_from_schematic(&part_of_it.sheets, b)).collect();
    // Each board part says which schematic part it is, as Update PCB would have it.
    for b in &mut out.project.boards {
        coppercraft_connect::channels::key_board_by_path(&sheets, &symbols, &design, b);
        if coppercraft_connect::channels::name_board(&design, b) {
            let why = format!("this design was imported by an older CopperCraft, which gave parts of repeated sheets on {} the name they have on the sheet, not their channel's; import it again", b.name);
            out.misplaced.push((b.file.clone(), pcb::CHANNEL_REV, why));
        }
    }
    out.warnings.extend(other_channel_names(&design, &out.project.boards));
    // The words of a text come from the whole project.
    out.warnings.extend((0..out.project.boards.len()).filter_map(|i| wrapped::warning(&out.project, i)));
    sheets.boards.clone_from(&out.project.boards);
    let design = coppercraft_connect::channels::expand(&sheets);
    let report = coppercraft_connect::board_names::report(&design, &out.project.boards);
    out.project.net_names = report.names;
    out.warnings.extend(report.warnings);
    out.info.extend(report.info);
    let unmatched = coppercraft_connect::variants::resolve(&mut out.project, &unique_ids);
    out.warnings.extend(unmatched.into_iter().map(|(v, n)| format!("variant {v} names {n}, which is no part of the design: that entry is kept and applies to nothing")));
    if !unsure.is_empty() {
        let more = if unsure.len() > 10 { format!(" and {} more", unsure.len() - 10) } else { String::new() };
        out.warnings.push(format!("{}{more} could be more than one schematic part, so the parameters those parts do not agree on (in brackets) were not copied: give each schematic part its own designator and import again", unsure[..unsure.len().min(10)].join(", ")));
    }
    if timing {
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
        eprintln!("COPPERCRAFT_TIMING: import SchDoc read {:.0} ms, map {:.0} ms; PcbDoc read {:.0} ms, map {:.0} ms", ms(spent[0]), ms(spent[1]), ms(spent[2]), ms(spent[3]));
    }
    Ok(out)
}

/// A warning naming the parts of repeated sheets that the board calls something else than the
/// design does, which Update PCB would rename.
fn other_channel_names(design: &coppercraft_connect::channels::Design, boards: &[Shared<Board>]) -> Option<String> {
    use coppercraft_connect::channel_names::{DEFAULT_FORMAT, FORMAT_PARAM};
    let index = coppercraft_connect::variants::Index::new(design);
    let mut other: Vec<(&str, &str)> = boards.iter().flat_map(|b| &b.components).filter_map(|c| Some((c.designator.as_str(), index.name_of(&c.part)?))).filter(|(board, name)| board != name && design.drawn.contains_key(*name)).collect();
    other.sort_by_cached_key(|x| coppercraft_model::designator_key(x.0));
    let list = other.iter().take(10).map(|(board, name)| format!("{board} is {name}")).collect::<Vec<_>>().join(", ");
    let more = if other.len() > 10 { format!(" and {} more", other.len() - 10) } else { String::new() };
    let format = coppercraft_model::param(&design.project.params, FORMAT_PARAM).unwrap_or(DEFAULT_FORMAT);
    (!other.is_empty()).then(|| format!("parts of repeated sheets have other names on the board than CopperCraft gives them ({list}{more}), so Update PCB will rename them: see `renamed` in its result. The project names them with {format}; formats without a room name, such as $Component$ChannelAlpha or $Component_$ChannelIndex, are followed for a sheet repeated on one level"))
}

/// A PcbDoc holds only a part's comment and description: its other parameters are on the
/// schematic. Each board part gets those from its schematic part, as Update PCB would give them,
/// replacing the value of a parameter the file has under the same name (such a value may be older
/// than the sheet's): the one its unique id links to (every channel of a repeated sheet links to
/// the same one), else the one with its designator; the units of a multi-unit part count as one.
/// Where several schematic parts could be its own, it gets what they agree on, and is returned with
/// the names of the parameters they do not.
pub(crate) fn params_from_schematic(sheets: &[Shared<Sheet>], board: &mut Board) -> Vec<String> {
    let mut by_uid: HashMap<&str, Vec<_>> = HashMap::new();
    let mut by_designator: HashMap<&str, Vec<_>> = HashMap::new();
    for item in sheets.iter().flat_map(|s| &s.items) {
        if let Kind::Component(c) = &item.kind {
            if !c.unique_id.is_empty() {
                by_uid.entry(c.unique_id.as_str()).or_default().push(c);
            }
            by_designator.entry(c.designator.as_str()).or_default().push(c);
        }
    }
    let mut unsure = vec![];
    for c in &mut board.components {
        let linked = c.unique_id.rsplit('\\').next().and_then(|u| by_uid.get(u));
        let Some(mut found) = linked.or_else(|| by_designator.get(c.designator.as_str())).cloned() else { continue };
        if found.iter().any(|p| p.designator == c.designator) {
            found.retain(|p| p.designator == c.designator);
        }
        // The other units of a multi-unit part (U1B beside U1A) are the same part.
        for f in found.clone().into_iter().filter(|f| f.part_count > 1) {
            for u in by_designator.get(f.designator.as_str()).into_iter().flatten() {
                if u.lib_ref == f.lib_ref && u.part_count > 1 && !found.iter().any(|x| x.part == u.part) {
                    found.push(u);
                }
            }
        }
        let one_part = found.iter().enumerate().all(|(i, f)| f.part_count > 1 && f.designator == found[0].designator && f.lib_ref == found[0].lib_ref && !found[..i].iter().any(|x| x.part == f.part));
        let mut names: Vec<&str> = vec![];
        for p in found.iter().flat_map(|f| &f.params) {
            // Names starting `_` are the schematic's own (where its texts sit), not the part's.
            if !p.name.starts_with('_') && !names.iter().any(|n| n.eq_ignore_ascii_case(&p.name)) {
                names.push(&p.name);
            }
        }
        // The board part has its schematic part's Type too, where the PcbDoc does not say it.
        let kind = found[0].attrs.kind;
        if kind != Default::default() && c.kind().is_none() && found.iter().all(|f| f.attrs.kind == kind) {
            c.params.push(Param { name: coppercraft_model::pcb::COMPONENT_KIND.into(), value: kind.label().into() });
        }
        let mut differ = vec![];
        // These the PcbDoc's own record and texts hold, not PrimitiveParameters: the file's stay.
        let record = |name: &str| ["Comment", "Description", coppercraft_model::pcb::COMPONENT_KIND, coppercraft_model::pcb::COMPONENT_HEIGHT].iter().any(|n| name.eq_ignore_ascii_case(n));
        for name in names {
            let have = coppercraft_model::param(&c.params, name).is_some();
            if have && record(name) {
                continue;
            }
            let each: Vec<Option<&Param>> = found.iter().map(|f| f.params.iter().find(|p| p.name.eq_ignore_ascii_case(name))).collect();
            // Units of one part share what any of them says; different parts must all say it.
            let mut said = each.iter().flatten().filter(|p| !one_part || !p.value.is_empty());
            let first = said.next().or_else(|| each.iter().flatten().next());
            let Some(first) = first else { continue };
            let agree = said.all(|p| p.value == first.value) && (one_part || each.iter().all(|p| p.is_some_and(|p| p.value == first.value)));
            if agree {
                match c.params.iter_mut().find(|q| q.name.eq_ignore_ascii_case(name)) {
                    Some(q) => q.value.clone_from(&first.value),
                    None => c.params.push((*first).clone()),
                }
            } else if !have {
                differ.push(name);
            }
        }
        if !differ.is_empty() {
            unsure.push(format!("{} ({})", c.designator, differ.join(", ")));
        }
    }
    unsure
}

/// A fresh id from the project.
pub(crate) fn id(p: &mut Project) -> Id {
    p.new_id()
}

/// The bundled font family nearest an Altium font name: monospaced names (Courier, Consolas,
/// anything "Mono" or "Code") are JetBrains Mono, Inter is Inter, Arial and Times New Roman keep
/// their names (the renderer uses the system face when it has one, else Liberation Sans or
/// Serif with the same widths), and every other (Segoe UI, ...) is Liberation Sans, which has
/// Arial's widths, so imported text keeps the room it had in Altium.
pub(crate) fn family_of(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if ["mono", "courier", "consol", "code", "lucida console", "fixed"].iter().any(|k| n.contains(k)) {
        "JetBrains Mono"
    } else if n.trim() == "arial" {
        "Arial"
    } else if n.trim() == "times new roman" {
        "Times New Roman"
    } else if n.starts_with("inter") {
        "Inter"
    } else {
        "Liberation Sans"
    }
}

#[cfg(test)]
mod channel_params_tests {
    use super::*;
    use coppercraft_model::pcb::{Component as Placed, Footprint};
    use coppercraft_model::sch::{Component, Item};
    use coppercraft_model::param;

    pub(crate) fn sheet_part(designator: &str, unique_id: &str, mpn: &str) -> Item {
        let params = vec![Param { name: "MPN".into(), value: mpn.into() }, Param { name: "_Comment".into(), value: "x".into() }];
        let kind = Kind::Component(Component { designator: designator.into(), part: 1, part_count: 1, placement: Default::default(), symbol: Default::default(), lib_ref: "Res".into(), description: String::new(), params, footprints: vec![], unique_id: unique_id.into(), shown: None, attrs: Default::default() });
        Item { id: Id(0), origin: None, kind, style: Default::default() }
    }

    fn unit(designator: &str, part: u32, params: &[(&str, &str)]) -> Item {
        let mut i = sheet_part(designator, &format!("{designator}{part}"), "");
        let Kind::Component(c) = &mut i.kind else { unreachable!() };
        (c.part, c.part_count) = (part, 2);
        c.params = params.iter().map(|(n, v)| Param { name: (*n).into(), value: (*v).into() }).collect();
        i
    }

    pub(crate) fn board_part(designator: &str, unique_id: &str) -> Placed {
        Placed { part: Default::default(), id: Id(0), origin: None, designator: designator.into(), placement: Default::default(), footprint: Footprint { name: String::new(), description: String::new(), items: vec![], bodies: vec![] }, params: vec![], unique_id: unique_id.into(), locked: false }
    }

    #[test]
    fn parts_of_a_repeated_sheet_get_their_parameters_and_ambiguous_ones_are_named() {
        let sheet = Sheet { items: vec![sheet_part("R1", "AAAAAAAA", "one").into(), sheet_part("R7", "BBBBBBBB", "two").into(), sheet_part("R7", "CCCCCCCC", "three").into()], ..Default::default() };
        let mut board = Board::default();
        for (d, u) in [("R1_CH1", "\\SYMONE\\AAAAAAAA"), ("R1_CH2", "\\SYMTWO\\AAAAAAAA"), ("R7", "\\UNKNOWN"), ("R9", "")] {
            board.components.push(board_part(d, u).into());
        }
        let unsure = params_from_schematic(&[sheet.into()], &mut board);
        let mpn: Vec<_> = board.components.iter().map(|c| param(&c.params, "MPN")).collect();
        assert_eq!(mpn, [Some("one"), Some("one"), None, None]);
        assert!(board.components.iter().all(|c| param(&c.params, "_Comment").is_none()));
        assert_eq!(unsure, ["R7 (MPN)"]);
    }

    /// Each imported board part is keyed by its schematic part: by Altium's unique id when one
    /// part has it, else by designator, and not at all when neither says which or the ids differ.
    #[test]
    fn board_parts_are_keyed_by_unique_id_then_designator() {
        let mut items = [sheet_part("R1", "AAAAAAAA", ""), sheet_part("R7", "", ""), sheet_part("R8", "BBBBBBBB", "")];
        (items[0].id, items[1].id, items[2].id) = (Id(11), Id(12), Id(13));
        let mut project = coppercraft_model::Project::new("P");
        project.sheets.push(Sheet { items: items.into_iter().map(Into::into).collect(), ..Default::default() }.into());
        let mut board = Board::default();
        for (d, u) in [("R9", "\\SYM\\AAAAAAAA"), ("R7", "\\UNKNOWN"), ("R8", "\\UNKNOWN"), ("R6", "")] {
            board.components.push(board_part(d, u).into());
        }
        coppercraft_connect::channels::key_board(&coppercraft_connect::channels::parts(&project), &mut board);
        assert_eq!(board.components.iter().map(|c| c.part.as_str()).collect::<Vec<_>>(), ["11", "12", "", ""]);
    }

    /// Altium puts the channel's number before the id of a Repeat symbol.
    #[test]
    fn channels_of_a_repeat_go_by_the_number_in_the_path() {
        use coppercraft_model::sch::SheetSymbol;
        let repeat = Item { id: Id(1), origin: None, kind: Kind::SheetSymbol(SheetSymbol { name: "Repeat(CH,1,2)".into(), file: "C.SchDoc".into(), ..Default::default() }), style: Default::default() };
        let mut p = coppercraft_model::Project::new("P");
        p.params.push(Param { name: "ChannelDesignatorFormatString".into(), value: "$Component$ChannelAlpha".into() });
        p.sheets.push(Sheet { file: "T.SchDoc".into(), items: vec![repeat.into()], ..Default::default() }.into());
        p.sheets.push(Sheet { file: "C.SchDoc".into(), items: vec![Item { id: Id(4), ..sheet_part("R1", "AAAAAAAA", "x") }.into()], ..Default::default() }.into());
        let mut board = Board::default();
        for (d, u) in [("R1B", "\\2ONE\\AAAAAAAA"), ("R1A", "\\1ONE\\AAAAAAAA")] {
            board.components.push(board_part(d, u).into());
        }
        let design = coppercraft_connect::channels::parts(&p);
        let symbols = [(Id(1), "ONE".to_string())].into();
        coppercraft_connect::channels::key_board_by_path(&p, &symbols, &design, &mut board);
        assert_eq!(board.components.iter().map(|c| c.part.as_str()).collect::<Vec<_>>(), ["1:2/4", "1:1/4"]);
        assert_eq!(other_channel_names(&design, &[board.clone().into()]), None);
        // Names the format does not give are said.
        board.components[0].designator = "R1_X".into();
        let said = other_channel_names(&design, &[board.into()]).unwrap();
        assert!(said.contains("R1_X is R1B") && !said.contains("R1A is"), "{said}");
    }

    /// The whole path of Altium ids tells the channels of a repeated sheet apart, whatever the
    /// board calls their parts, and a variant's parts go by it: a part that took the name of one
    /// that is gone from the schematic is another part.
    #[test]
    fn variants_and_channels_go_by_the_path_of_unique_ids() {
        use coppercraft_model::sch::SheetSymbol;
        use coppercraft_model::{PartRef, StoredVariant};
        let symbol = |id, file: &str| Item { id: Id(id), origin: None, kind: Kind::SheetSymbol(SheetSymbol { name: format!("S{id}"), file: file.into(), ..Default::default() }), style: Default::default() };
        let part = |id, d: &str, u: &str| Item { id: Id(id), ..sheet_part(d, u, d) };
        let mut project = coppercraft_model::Project::new("P");
        let top = vec![symbol(1, "C.SchDoc").into(), symbol(2, "C.SchDoc").into(), part(3, "U1", "NEWPARTT").into()];
        project.sheets.push(Sheet { file: "T.SchDoc".into(), items: top, ..Default::default() }.into());
        project.sheets.push(Sheet { file: "C.SchDoc".into(), items: vec![part(4, "R1", "AAAAAAAA").into()], ..Default::default() }.into());
        let symbols = [(Id(1), "ONE".to_string()), (Id(2), "TWO".to_string())].into();
        let mut board = Board::default();
        for (i, (d, u)) in [("R1", "\\ONE\\AAAAAAAA"), ("R1", "\\TWO\\AAAAAAAA"), ("U1", "\\ONE\\GONEPART")].into_iter().enumerate() {
            board.components.push(Placed { id: Id(20 + i as u64), ..board_part(d, u) }.into());
        }
        let drawn = project.clone();
        coppercraft_connect::channels::key_board_by_path(&drawn, &symbols, &coppercraft_connect::channels::parts(&drawn), &mut board);
        assert_eq!(board.components.iter().map(|c| c.part.as_str()).collect::<Vec<_>>(), ["1/4", "2/4", ""]);
        project.boards.push(board.into());
        project.variants.push(StoredVariant { name: "Lite".into(), not_fitted: ["R1", "U1", "U7"].map(|n| PartRef::Legacy(n.into())).into(), ..Default::default() });
        let uids = [("R1", "\\TWO\\AAAAAAAA"), ("U1", "\\ONE\\GONEPART"), ("U7", "\\NEWPARTT")].map(|(d, u)| (d.to_string(), u.to_string())).into();
        assert!(coppercraft_connect::variants::resolve(&mut project, &uids).is_empty());
        let got = &project.variants[0].not_fitted;
        assert!(matches!(&got[..], [PartRef::Part { part: r, .. }, PartRef::BoardPart { board_part: Id(22), .. }, PartRef::Part { part: u, .. }] if r == "2/4" && u == "3"), "{got:?}");
        // The id of a part that is nowhere now: the part that has its name is not it.
        project.variants[0].not_fitted = vec![PartRef::Legacy("U1".into())];
        let gone = [("U1".to_string(), "\\ONE\\LONGGONE".to_string())].into();
        assert_eq!(coppercraft_connect::variants::resolve(&mut project, &gone), [("Lite".to_string(), "U1".to_string())]);
    }

    #[test]
    fn documents_are_found_whatever_the_case_of_their_name() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        std::fs::create_dir_all(dir.join("Sheets")).unwrap();
        std::fs::write(dir.join("Sheets/Power_Management.SchDoc"), b"x").unwrap();
        assert!(document(&dir, "sheets\\POWER_Management.schdoc").is_file());
        assert!(!document(&dir, "sheets\\Other.SchDoc").exists());
    }

    #[test]
    fn units_of_one_part_share_their_parameters() {
        let items = [
            unit("U1", 1, &[("MPN", "q"), ("Tol", "")]),
            unit("U1", 2, &[("MPN", ""), ("Tol", "1%"), ("Extra", "e")]),
            unit("U2", 1, &[("MPN", "q"), ("Tol", "1%")]),
            unit("U2", 2, &[("MPN", "q"), ("Tol", "5%")]),
        ];
        let sheet = Sheet { items: items.into_iter().map(Into::into).collect(), ..Default::default() };
        let mut board = Board::default();
        board.components.push(board_part("U1", "").into());
        board.components.push(board_part("U2", "").into());
        let unsure = params_from_schematic(&[sheet.into()], &mut board);
        let got = |i: usize, n: &str| param(&board.components[i].params, n);
        assert_eq!([got(0, "MPN"), got(0, "Tol"), got(0, "Extra")], [Some("q"), Some("1%"), Some("e")]);
        assert_eq!([got(1, "MPN"), got(1, "Tol")], [Some("q"), None]);
        assert_eq!(unsure, ["U2 (Tol)"]);
    }
}

