//! The built-in commands. Lengths in params are numbers of nanometres or strings with a unit
//! ("100mil", "2.54mm", "0.1in"); points are `[x, y]` pairs of lengths.

use coppercraft_commands_reports::{bom, navigator, netreports, schquery};
use crate::{no_params, Command, Error, Result, Sel, Session, params};
use coppercraft_model::geom::{BoardPlacement, Coord, Point, pt};
use coppercraft_model::{Id, part_text, pcb, sch};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// A length: nanometres, or a string with a unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Len(pub Coord);

impl<'de> Deserialize<'de> for Len {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Len, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            N(f64),
            S(String),
        }
        match Raw::deserialize(d)? {
            Raw::N(n) => whole(n).map(Len).ok_or_else(|| serde::de::Error::custom(format!("{n} nanometres is too far (100 m at most); a number is in nanometres, or give the unit, as in \"2.54mm\""))),
            Raw::S(s) => parse_len(&s).map(Len).ok_or_else(|| serde::de::Error::custom(format!("`{s}` is not a length of at most 100 m (try \"100mil\" or \"2.54mm\")"))),
        }
    }
}

/// `nm` as a coordinate; none beyond 100 m, where sums of coordinates could overflow.
fn whole(nm: f64) -> Option<Coord> {
    (nm.abs() <= 1e11).then(|| nm.round() as Coord)
}

pub fn parse_len(s: &str) -> Option<Coord> {
    let s = s.trim();
    let split = s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let v: f64 = num.trim().parse().ok()?;
    let nm = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "nm" => v,
        "um" => v * 1e3,
        "mm" => v * 1e6,
        "mil" | "mils" => v * 25_400.0,
        "in" | "inch" => v * 25_400_000.0,
        _ => return None,
    };
    whole(nm)
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct P(pub Len, pub Len);

impl P {
    pub fn pt(self) -> Point {
        pt(self.0.0, self.1.0)
    }
}

/// Where an exported file goes: `path` names a file with one of `extensions` or a folder that gets
/// `default`; relative paths are in the project's folder, and no path means `Project Outputs`.
pub(crate) fn target(s: &Session, path: Option<PathBuf>, default: &str, extensions: &[&str]) -> PathBuf {
    let base = s.path.as_deref().map(design::project_dir).unwrap_or_default();
    let p = match path {
        Some(p) if p.is_relative() => base.join(p),
        Some(p) => p,
        None => base.join("Project Outputs"),
    };
    if p.extension().is_some_and(|e| extensions.iter().copied().any(|x| e.eq_ignore_ascii_case(x))) { p } else { p.join(default) }
}

/// Write `bytes` to `path`, making its folder. A failed write's message ends with `hint`.
pub(crate) fn write_file(path: &Path, bytes: &[u8], hint: &str) -> Result<()> {
    if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d).map_err(|e| Error::Refused(format!("could not make {}: {e}", d.display())))?;
    }
    std::fs::write(path, bytes).map_err(|e| Error::Refused(format!("could not write {}: {e} ({hint})", path.display())))
}

mod altium;
mod altium_planes;
mod bare;
pub mod altium_reload;
mod dimension_more;
mod fab_table;
mod impedance;
mod impedance_suggest;
pub(crate) mod areas;
pub(crate) mod align;
mod trackedit;
mod tuning;
mod tuning_apply;
mod tuning_drc;
mod tuning_inter_apply;
mod tuning_suggest;
mod selmore;
mod boardshape;
mod planning;
pub(crate) mod routeclean;
pub mod libupdate;
pub mod choosefp;
pub mod contribute;
pub mod needs;
mod stdlib;
mod fanout_more;
mod nettools;
mod convert;
mod padvia;
pub(crate) use padvia::restore_joined_pads;
mod netedit;
mod reroute;
pub mod via_net;
mod dim_object;
mod paste_special;
mod backanno;
pub mod eco;
mod back_annotate;
pub(crate) mod board;
pub use board::board_text_at;
mod channels;
mod bom_checks;
mod check;
pub use check::NO_ERC_RULES;
pub use blanket::{Plan as BlanketPlan, plan_at as blanket_at};
pub use netparams::{NetInfo, NetValue, net_info};
pub use nettools::layer_of;
pub(crate) mod classes;
mod editmenu;
mod sheetfiles;
mod comp_params;
mod param_show;
mod design;
pub use bom_checks::{export_problems, unconfirmed_footprints};
pub use design::{next_unit, schematic_part_params};
pub mod drc_report;
mod drc_waive;
mod templates;
mod outjob_edit;
mod designators;
mod silk;
mod texts;
pub(crate) use texts::{owned, part_item, part_kind};
mod annotate;
mod parameter_table;
mod reset_designators;
mod place_more;
mod docs;
mod drag;
mod follow;
mod resize;
pub use resize::{Handle, edge_points, frame};
mod drag_push;
mod drag_track;
mod drag_via;
mod guides;
mod drawing;
pub mod review;
mod blanket;
pub(crate) mod replace;
mod replace_keep;
mod set_package;
mod component_mgmt;
mod sch_audit;
mod sch_design;
mod sch_style;
mod sch_more;
mod netparams;
mod edit2;
pub use edit2::unannotated;
mod imported;
mod kicad;
mod kicad_keep;
mod save_kicad;
mod staged;
mod find;
mod labels;
mod wire_vertex;
mod carry;
pub mod libs;
pub mod supplier;
pub mod library;
mod generics;
mod mpns;
mod net;
mod objects;
mod variant_update;
pub(crate) mod variants;
mod paste;
mod turn;
pub use turn::{footprint_box, footprint_origin, turn_clip, turn_point};
pub use paste::{PASTE_ARRAY_LIMIT, paste_array_copies, paste_array_position};
pub mod part;
pub mod footprint;
pub mod part_fp;
pub mod fp_saving;
pub mod part_clip;
pub mod part_items;
mod part_lib;
pub mod part_3d;
pub mod libsync;
mod side;
mod place;
mod pour;
pub mod pour_manage;
mod recover;
mod history;
mod save_as;
pub(crate) mod add_existing;
pub mod pcb_pair;
pub mod pcb_route;
mod ipc2581;
mod step;
mod fab_outputs;
mod panel_fiducials;
mod panelize;
mod strip_text;
pub use panel_fiducials::Fiducials;
pub use panelize::{fiducial_lengths, panel_lengths, panel_name};
mod pdf;
mod sch_route;
mod rules;
pub mod harness;
mod sheets;
pub use sheets::file_name as sheet_file_name;
mod top_sheet;
mod break_wire;
mod inline;
pub use break_wire::{WireCut, cut_contacts, cut_ends, cut_pieces, wire_cut, wire_point};
pub mod sheet_sync;
mod select;
mod frames;
pub(crate) use frames::stamp as frame_stamp;
pub mod stackup;
pub mod stackup_apply;
mod stitch;
mod stack_layer;
mod stack_moves;
mod board_edit;
pub mod polygon_vertex;
pub mod pad_array;
pub mod vcs;

/// The box the selection fills (each object's extent, as Align uses), for View > Selected Objects;
/// None when nothing is selected.
pub fn selection_extent(s: &Session) -> Option<coppercraft_model::geom::Rect> {
    s.selection.iter().filter_map(|&sel| edit2::extent(s, sel)).reduce(|a, b| a.union(b))
}

pub fn all() -> Vec<&'static Command> {
    let mut v = vec![
        &PROJECT_NEW, &PROJECT_OPEN, &PROJECT_SAVE, &PROJECT_SUMMARY, &PROJECT_FONT, &EDIT_UNDO, &EDIT_REDO, &EDIT_SELECT, &EDIT_DELETE, &EDIT_MOVE, &EDIT_ROTATE,
        &SCH_SHEET_ADD, &SCH_WIRE, &SCH_NET_LABEL, &SCH_POWER, &SCH_JUNCTION, &SCH_SET_PARAM, &SCH_ANNOTATE, &PCB_BOARD_ADD, &PCB_TRACK, &PCB_VIA, &PCB_MOVE_COMPONENT, &INSPECT_LIST,
    ];
    v.extend(altium::all());
    v.extend(altium_reload::all());
    v.extend(fab_outputs::all());
    v.extend(areas::all());
    v.extend(align::all());
    v.extend(trackedit::all());
    v.extend(selmore::all());
    v.extend(boardshape::all());
    v.extend(planning::all());
    v.extend(routeclean::all());
    v.extend(libupdate::all());
    v.extend(choosefp::all());
    v.extend(needs::all());
    v.extend(stdlib::all());
    v.extend(fanout_more::all());
    v.extend(nettools::all().into_iter().chain(tuning::all()).chain(tuning_apply::all()).chain(tuning_suggest::all()));
    v.extend(convert::all());
    v.extend(padvia::all());
    v.extend(netedit::all());
    v.extend(reroute::all());
    v.extend(dim_object::all());
    v.extend(dimension_more::all());
    v.extend(fab_table::all());
    v.extend(impedance::all());
    v.extend(impedance_suggest::all());
    v.extend(paste_special::all());
    v.extend(backanno::all());
    v.extend(back_annotate::all());
    v.extend(design::all());
    v.extend(docs::all());
    v.extend(board::all());
    v.extend(check::all());
    v.extend(classes::all());
    v.extend(comp_params::all());
    v.extend(param_show::all());
    v.extend(templates::all());
    v.extend(outjob_edit::all());
    v.extend(designators::all());
    v.extend(silk::all());
    v.extend(texts::all());
    v.extend(reset_designators::all());
    v.extend(navigator::all());
    v.extend(parameter_table::all());
    v.extend(place_more::all());
    v.extend(drag::all());
    v.extend(resize::all());
    v.extend(drawing::all());
    v.extend(review::all());
    v.extend(sch_more::all());
    v.extend(blanket::all());
    v.extend(replace::all());
    v.extend(set_package::all());
    v.extend(component_mgmt::all());
    v.extend(sch_audit::all());
    v.extend(sch_design::all());
    v.extend(sch_style::all());
    v.extend(netparams::all());
    v.extend(edit2::all());
    v.extend(kicad::all());
    v.extend(save_kicad::all());
    v.extend(library::all());
    v.extend(generics::all());
    v.extend(mpns::all());
    v.extend(libs::all());
    v.extend(contribute::all());
    v.extend(supplier::all());
    v.extend(bom::all());
    v.extend(labels::all());
    v.extend(wire_vertex::all());
    v.extend(find::all());
    v.extend(place::all());
    v.extend(net::all());
    v.extend(objects::all());
    v.extend(paste::all());
    v.extend(netreports::all());
    v.extend(variants::all());
    v.extend(variant_update::all());
    v.extend(part::all());
    v.extend(footprint::all());
    v.extend(part_fp::all());
    v.extend(part_items::all());
    v.extend(part_clip::all());
    v.extend(part_lib::all());
    v.extend(part_3d::all());
    v.extend(libsync::all());
    v.extend(side::all());
    v.extend(rules::all());
    v.extend(pcb_route::all().into_iter().chain(pcb_pair::all()));
    v.extend(stitch::all());
    v.extend(pdf::all());
    v.extend(drc_report::all());
    v.extend(drc_waive::all());
    v.extend(ipc2581::all());
    v.extend(step::all());
    v.extend(panelize::all());
    v.extend(pour::all());
    v.extend(pour_manage::all());
    v.push(eco::command());
    v.extend(vcs::all());
    v.extend(recover::all());
    v.extend(history::all());
    v.extend(save_as::all());
    v.extend(add_existing::all());
    v.extend(sheets::all());
    v.extend(top_sheet::all());
    v.extend(guides::all());
    v.extend(break_wire::all());
    v.extend(sheet_sync::all());
    v.extend(select::all());
    v.extend(schquery::all());
    v.extend(editmenu::all());
    v.extend(sheetfiles::all());
    v.extend(frames::all());
    v.extend(harness::all());
    v.extend(stackup::all());
    v.extend(stackup_apply::all());
    v.extend(stack_layer::all());
    v.extend(board_edit::all());
    v.extend(polygon_vertex::all());
    v.extend(pad_array::all());
    v
}

// ---- project

/// Close the parts open in the editor, returning their ids: one left open would be saved into the
/// next project, over its part of the same id. Not in `Session::replace`, which recovery and
/// version control use on the same project.
pub(crate) fn close_parts(s: &mut Session) -> Vec<String> {
    s.editing.drain(..).map(|p| p.id).collect()
}

cmd!(PROJECT_NEW, "project.new", "New Project", "Start an empty project (the current one is closed without saving). Optional `font` is \"stroke\" or a bundled TrueType family (`bold`, `italic` style it): its sheets and new board text start with it. Parts open in the editor are closed without saving; `parts_closed` lists them. An agent attached to the open window is refused while there is unsaved work, unless it adds `\"discard_unsaved\": true`.", edits: false, effect: Replaces,
    example: json!({"name": "Demo"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { name: String, font: Option<String>, bold: Option<bool>, italic: Option<bool> }
        let a: A = params("project.new", v)?;
        let font = board::font_arg(&Default::default(), a.font.as_deref(), a.bold, a.italic)?;
        let closed = close_parts(s);
        let mut p = coppercraft_model::Project::new(&a.name);
        p.font = font;
        s.replace(p, None);
        Ok(if closed.is_empty() { json!({}) } else { json!({"parts_closed": closed}) })
    });

cmd!(PROJECT_OPEN, "project.open", "Open Project", "Open a .ccprj project, or a lone .ccsch or .ccpcb. If an autosave with work the project's files lack is waiting (after a crash), or one of parts that were open with unsaved edits, the result has `recovery`; run project.recover to get it back. With `older_than_files` in it, the files were saved by another window or git since that work was begun from them, and may have work it lacks. `warnings` names what could not be read, such as the missing file of a 3D model, whose parts then have a plain body, or of a logo or picture, which is then left out of the drawing, and any part id the project's own library shares with a linked library (the project's copy wins). `missing` names each listed sheet or board file that was not on disk, which the project opens without and a save keeps in the `.ccprj`. If a save that stopped halfway left the `.ccprj` as a hidden copy (like `.X.ccprj.old123`), opening refuses and names it; add `\"restore\": true` to put the newest copy back, which never replaces a file that is already there. Parts open in the editor are closed without saving; `parts_closed` lists them. An agent attached to the open window is refused while there is unsaved work, unless it adds `\"discard_unsaved\": true`.", edits: false, effect: Replaces,
    example: json!({"path": "/path/to/design.ccprj"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { path: std::path::PathBuf, #[serde(default, alias = "restore_old")] restore: bool }
        let a: A = params("project.open", v)?;
        if a.restore {
            coppercraft_model::file::restore_old(&a.path).map_err(|e| Error::Refused(e.to_string()))?;
        }
        let mut p = coppercraft_model::file::open(&a.path).map_err(|e| Error::Refused(e.to_string()))?;
        let missing = coppercraft_model::file::missing_documents(&p, &a.path);
        let unmatched = coppercraft_connect::variants::load(&mut p);
        let recovery = crate::autosave::on_open(s, &a.path);
        let closed = close_parts(s);
        crate::autosave::let_go(s);
        s.replace(p, Some(a.path.clone()));
        if let (Some(link), Some(store)) = (&s.project.altium, &s.altium_originals) {
            link.used(store);
        }
        let unkept = crate::altium_kept::opened(s);
        if let Some(found) = &recovery {
            crate::autosave::wait_for(s, &a.path, found);
        }
        let clashes = s.tell_clashes(false);
        let warnings: Vec<String> = s.project_lib_path().filter(|f| f.is_file()).and_then(|f| coppercraft_parts::cclib::load(&f).err().map(|e| format!("cannot read {}: {e}. Its parts are not loaded, and saving is refused while the design uses parts: mend the file or move it elsewhere", f.display()))).into_iter()
            .chain(s.path.as_deref().and_then(|p| coppercraft_model::file::locate(p).ok()).and_then(|f| coppercraft_model::change_order::load(&f).err().map(|e| format!("cannot read the change orders: {e}. The design is open without them: mend {} or move it elsewhere", coppercraft_model::change_order::path_of(&f).display()))))
            .chain(coppercraft_model::file::missing_pictures(&s.project).into_iter().map(|(file, on)| missing_picture(&file, &on)))
            .chain(s.project.unowned_kinds.iter().map(|(board, id)| format!("board {board}: different keepouts share id {}, so the saved choice of what one of them keeps out is not used: each of them keeps everything out", id.0)))
            .chain(unmatched.into_iter().map(|(v, n)| format!("variant {v} names {n}, which is no part of the design: that entry applies to nothing (design.check lists it)")))
            .chain(s.project.models.iter().filter(|m| m.missing()).map(|m| format!("the file of 3D model {} is missing (models/{}.step in the project's folder): its parts are drawn with a plain body. Put the file back and open the project again, or give the parts another model", m.name, m.sha256())))
            .chain(clashes)
            .chain(unkept)
            .collect();
        let mut out = json!({"recovery": recovery, "warnings": warnings});
        if !closed.is_empty() {
            out["parts_closed"] = json!(closed);
        }
        if !missing.is_empty() {
            out["missing"] = json!(missing.iter().map(|e| coppercraft_model::file::listed_name(&e.rel)).collect::<Vec<_>>());
        }
        Ok(out)
    });

cmd!(PROJECT_SAVE, "project.save", "Save Project", "Save as text files for git: the .ccprj and its .ccsch/.ccpcb documents beside it, to `path` (a .ccprj, or a folder for <name>.ccprj) or where it was opened from. An Untitled project takes its name from the file (or folder) it is first saved to. Each project needs a folder of its own: a `path` to a new place in a folder that holds another project is refused. A `path` to an existing file that this project was not opened from is refused unless `overwrite` is true, and so is a save over files that another program, session or git changed since the project was opened: the refusal says what `overwrite` does to each. A sheet or board added on disk since then stays in the project (`kept` in the result; open the project again to see it), one changed there and here is `replaced`, and one removed here is `taken_out`; a new one here whose name is taken is renamed (`warnings`). The first save of a new project outside any git repository makes one there (see vcs.commit), and a save sets up the merge driver of a git repository that was there before for CopperCraft files when it is missing or the program it names has gone; `note` says so. A project of one sheet or one board can be saved as that document alone (a .ccsch or .ccpcb `path`); `warnings` says what such a file has no place for, as the link to the Altium file it came from. A project imported from Altium gets a compressed copy of each Altium file in altium-originals beside the .ccprj, which export.altium uses when the originals are gone: whoever gets the project gets those files too. `warnings` names a file it could not copy. Files of sheets and boards removed with `delete_file` go to the system's Trash now; `warnings` names any that could not, which stay where they are. An autosave that project.open told of is kept until project.recover brings it back or discards it; the result then has `recovery`. `warnings` also names a part id the project's own library has come to share with a linked library (the project's copy wins) since that was last said.", edits: false, effect: Files,
    example: json!({"path": "/path/to/design.ccprj"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { path: Option<std::path::PathBuf>, #[serde(default)] overwrite: bool }
        let a: A = params("project.save", v)?;
        let (first, old) = (s.path.is_none(), s.path.clone());
        let new_place = a.path.is_some();
        let path = a.path.or(s.path.clone()).ok_or_else(|| Error::Refused("no path to save to".into()))?;
        // The library is checked before any file is written, so a refusal changes nothing.
        let name = s.project.name.clone();
        name_from_path(s, &path);
        let checked = coppercraft_model::file::destination(&s.project, &path).map_err(|e| Error::Refused(e.to_string())).and_then(|to| {
            if new_place {
                save_as::check_folder(s, &to, a.overwrite)?;
            }
            save_as::check_disk(s, &to, a.overwrite)?;
            s.project_lib(&to.with_extension(coppercraft_parts::cclib::EXT))
        });
        let mut lib = checked.inspect_err(|_| s.project.name.clone_from(&name))?;
        let fate = coppercraft_model::file::destination(&s.project, &path).ok().and_then(|to| save_as::over(s, &to));
        let first_copies = coppercraft_model::file::destination(&s.project, &path).is_ok_and(|to| crate::altium_kept::first_copies(&to));
        let (path, kept, moved) = save_as::save_to(s, &path, lib.as_mut()).inspect_err(|_| s.project.name = name)?;
        s.path = Some(path.clone());
        if let Some(moved) = moved {
            s.follow_models(moved);
        }
        if let Some(lib) = lib {
            s.wrote_project_lib(lib);
        }
        s.see_disk();
        let (repo, driver) = if first {
            vcs::ensure_repo(&path)?
        } else {
            (None, vcs::keep_driver(&path))
        };
        s.dirty = false;
        let waiting = crate::autosave::saved(s, old.as_deref());
        s.refresh_stamp();
        let warnings: Vec<String> = save_as::not_saved(s, &path).into_iter().chain(kept).chain(s.tell_clashes(true)).chain(review::saved(s, old.as_deref(), &path)).collect();
        let mut out = json!({"path": path, "new_repository": repo, "warnings": warnings});
        save_as::tell(&mut out, fate);
        save_as::tell_copies(&mut out, first_copies, &path);
        if driver {
            save_as::add_note(&mut out, vcs::DRIVER_NOTE);
        }
        kicad_keep::after_save(s, old.as_deref(), &mut out);
        if let Some(waiting) = waiting {
            out["recovery"] = json!(waiting);
            out["next"] = json!(crate::autosave::get_back(s));
        }
        Ok(out)
    });

/// The warning for a logo or picture that the project was opened without. `on` are the sheets that show it.
fn missing_picture(file: &str, on: &[String]) -> String {
    let (what, or) = if on.is_empty() { ("the company logo is".into(), "choose it again with project.logo") } else { (format!("a picture on {} is", on.join(", ")), "delete the picture from the sheet") };
    format!("{what} missing ({file} in the project's folder) and is not drawn. Put the file back and open the project again, or {or}. A save keeps its place")
}

/// An "Untitled" (or unnamed) project takes its name from where it is first saved: the file's
/// name for a .ccprj (`rt.ccprj` names it "rt"), else the folder's.
pub(crate) fn name_from_path(s: &mut Session, path: &std::path::Path) {
    let n = s.project.name.trim();
    if !n.is_empty() && !n.eq_ignore_ascii_case("untitled") {
        return;
    }
    let name = if path.extension().is_some() { path.file_stem() } else { path.file_name() };
    if let Some(name) = name.map(|x| x.to_string_lossy().trim().to_string()).filter(|x| !x.is_empty() && !x.eq_ignore_ascii_case("untitled")) {
        s.project.name = name;
    }
}

cmd!(PROJECT_SUMMARY, "project.summary", "Summary", "Counts of everything in the project.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("project.summary", v)?;
        let p = &s.project;
        let sheets: Vec<Value> = p.sheets.iter().map(|sh| {
            let count = |f: fn(&sch::Kind) -> bool| sh.items.iter().filter(|i| f(&i.kind)).count();
            json!({"name": sh.name, "components": count(|k| matches!(k, sch::Kind::Component(_))), "wires": count(|k| matches!(k, sch::Kind::Wire{..})), "items": sh.items.len()})
        }).collect();
        let boards: Vec<Value> = p.boards.iter().map(|b| {
            let count = |f: fn(&pcb::Kind) -> bool| b.items.iter().filter(|i| f(&i.kind)).count();
            json!({"name": b.name, "components": b.components.len(), "nets": b.nets.len(), "tracks": count(|k| matches!(k, pcb::Kind::Track{..})),
                   "arcs": count(|k| matches!(k, pcb::Kind::Arc{..})), "vias": count(|k| matches!(k, pcb::Kind::Via(_))), "copper_layers": b.stack.copper_count()})
        }).collect();
        Ok(json!({"name": p.name, "sheets": sheets, "boards": boards, "undo": s.can_undo(), "dirty": s.dirty}))
    });

cmd!(PROJECT_FONT, "project.font", "Project Font", "Set the project's font: `font` is \"stroke\" (none) or a bundled TrueType family, with `bold` and `italic`. New sheets and boards take it, and with `documents` (default true) every sheet and board too; text with a font of its own keeps it. With nothing given it shows the current font.", edits: true,
    example: json!({"font": "Roboto"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { font: Option<String>, bold: Option<bool>, italic: Option<bool>, documents: Option<bool> }
        let a: A = params("project.font", v)?;
        let font = if a.font.is_some() || a.bold.is_some() || a.italic.is_some() {
            board::font_arg(&s.project.font, a.font.as_deref(), a.bold, a.italic)?
        } else {
            s.project.font.clone()
        };
        s.project.font = font.clone();
        let (mut sheets, mut boards) = (0, 0);
        if a.documents.unwrap_or(true) {
            for sh in s.project.sheets.iter_mut() {
                if sh.system_font.face != font {
                    sh.system_font.face = font.clone();
                    sheets += 1;
                }
            }
            for b in s.project.boards.iter_mut() {
                let same = b.options.as_ref().map_or_else(|| font.is_default(), |o| o.text_font == font);
                if !same {
                    b.options.get_or_insert_with(Default::default).text_font = font.clone();
                    boards += 1;
                }
            }
        }
        let (name, bold, italic) = match &font {
            pcb::TextFont::Stroke => ("stroke".to_string(), false, false),
            pcb::TextFont::StrokeAltium => (font.label("stroke"), false, false),
            pcb::TextFont::TrueType { family, bold, italic } => (family.clone(), *bold, *italic),
        };
        Ok(json!({"font": name, "bold": bold, "italic": italic, "sheets": sheets, "boards": boards}))
    });

// ---- edit

cmd!(EDIT_UNDO, "edit.undo", "Undo", "Undo the last change, or the last `steps` changes (edit.history lists them).", edits: false, effect: Edits, example: json!({}),
    run: |s, v| {
        let n = history::steps("edit.undo", v, s.history().0.len())?;
        let shelf = place_more::on_shelf(s);
        let done: Vec<_> = (0..n).filter_map(|_| s.undo()).collect();
        place_more::select_unshelved(s, shelf);
        Ok(json!({"undone": done}))
    });
cmd!(EDIT_REDO, "edit.redo", "Redo", "Redo the last undone change, or the next `steps` of them.", edits: false, effect: Edits, example: json!({}),
    run: |s, v| {
        let n = history::steps("edit.redo", v, s.history().1.len())?;
        let shelf = place_more::on_shelf(s);
        let done: Vec<_> = (0..n).filter_map(|_| s.redo()).collect();
        place_more::select_unshelved(s, shelf);
        Ok(json!({"redone": done}))
    });

cmd!(EDIT_SELECT, "edit.select", "Select", "Replace the selection (empty clears it). Selecting one member of a union or a length tuning pattern selects the whole of it.", edits: false, effect: Selects,
    example: json!({"items": [{"in": "sheet", "sheet": 0, "id": 12}]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { items: Vec<Sel> }
        s.selection = params::<A>("edit.select", v)?.items;
        convert::expand_unions(s);
        Ok(json!({"selected": s.selection.len()}))
    });

#[derive(Deserialize, Default)]
struct Targets {
    #[serde(default)]
    items: Option<Vec<Sel>>,
}

/// The items a command acts on: `items` as sent, all of which must exist, or else what is
/// selected, less anything that has gone since (undo leaves the selection as it was).
fn targets(s: &Session, t: Targets) -> Result<Vec<Sel>> {
    let stale = t.items.is_none();
    let items = t.items.unwrap_or_else(|| s.selection.clone());
    if items.is_empty() {
        return Err(Error::Refused("nothing selected".into()));
    }
    // What is inside a part that is itself in the list goes with the part.
    let whole: HashSet<Sel> = items.iter().copied().filter(|x| matches!(x, Sel::Board { .. })).collect();
    let mut seen: HashSet<Sel> = HashSet::with_capacity(items.len());
    // A few items are looked up one by one: listing every id of a large board costs more.
    let few = items.len() <= 16;
    let mut sheets: HashMap<usize, HashSet<Id>> = HashMap::new();
    let mut boards: HashMap<usize, HashSet<Id>> = HashMap::new();
    let mut out = Vec::with_capacity(items.len());
    for sel in items.iter().copied() {
        let inside = matches!(sel, Sel::Part { board, id, .. } if whole.contains(&Sel::Board { board, id }));
        if inside || !seen.insert(sel) {
            continue;
        }
        let missing = match sel {
            Sel::Sheet { sheet, id } => match s.project.sheets.get(sheet) {
                Some(sh) => {
                    let mut ids = sh.items.iter().map(|i| i.id);
                    let found = if few { ids.any(|x| x == Id(id)) } else { sheets.entry(sheet).or_insert_with(|| ids.collect()).contains(&Id(id)) };
                    (!found).then(|| Error::Refused(format!("no item {id} on sheet {sheet} (inspect.list lists them)")))
                }
                None => Some(Error::Refused(format!("no sheet {sheet} (the project has {})", s.project.sheets.len()))),
            },
            Sel::Board { board, id } => match s.project.boards.get(board) {
                Some(b) => {
                    let mut ids = b.items.iter().map(|i| i.id)
                        .chain(b.components.iter().map(|c| c.id))
                        .chain(b.arrays.iter().map(|a| a.id))
                        .chain(b.shelved.iter().map(|i| i.id));
                    let found = if few { ids.any(|x| x == Id(id)) } else { boards.entry(board).or_insert_with(|| ids.collect()).contains(&Id(id)) };
                    (!found).then(|| Error::Refused(format!("no item {id} on board {board} (inspect.list lists them)")))
                }
                None => Some(Error::Refused(format!("no board {board} (the project has {})", s.project.boards.len()))),
            },
            Sel::Part { board, id, item } => part_item(s, board, id, item).err(),
        };
        match missing {
            None => out.push(sel),
            Some(e) if !stale => return Err(e),
            Some(_) => {}
        }
    }
    if out.is_empty() {
        return Err(Error::Refused("nothing selected".into()));
    }
    Ok(out)
}

cmd!(EDIT_DELETE, "edit.delete", "Delete", "Delete `items`, or the selection. On a panel an embedded board array is one item, by its id: every copy goes, the panel's rails, slots and tabs stay.", edits: true,
    example: json!({"items": [{"in": "board", "board": 0, "id": 40}]}),
    run: |s, v| {
        let items = targets(s, params("edit.delete", v)?)?;
        let mut n = 0;
        let mut boards: std::collections::BTreeMap<usize, Vec<u64>> = std::collections::BTreeMap::new();
        for sel in &items {
            match *sel {
                Sel::Sheet { sheet, id } => {
                    let sh = sheet_mut(s, sheet)?;
                    let before = sh.items.len();
                    sh.items.retain(|i| i.id != Id(id));
                    n += before - sh.items.len();
                }
                Sel::Board { board, id } => boards.entry(board).or_default().push(id),
                Sel::Part { board, id, item } => {
                    let (c, i) = part_item(s, board, id, item)?;
                    return Err(owned(c, &i.kind));
                }
            }
        }
        let mut removed: std::collections::BTreeMap<usize, std::collections::HashSet<Id>> = std::collections::BTreeMap::new();
        for (board, ids) in boards {
            let b = board_mut(s, board)?;
            let gone: std::collections::HashSet<Id> = ids.into_iter().map(Id).collect();
            let drops: std::collections::HashSet<Id> = coppercraft_route::teardrops_gone(b, &gone).into_iter().collect();
            let before = b.items.len() + b.components.len() + b.arrays.len();
            b.items.retain(|i| !gone.contains(&i.id) && !drops.contains(&i.id));
            b.components.retain(|c| !gone.contains(&c.id));
            b.arrays.retain(|a| !gone.contains(&a.id));
            b.prune_keepout_kinds();
            n += before - b.items.len() - b.components.len() - b.arrays.len();
            removed.insert(board, gone.union(&drops).copied().collect());
        }
        s.selection.retain(|x| match *x {
            Sel::Board { board, id } => !removed.get(&board).is_some_and(|r| r.contains(&Id(id))),
            _ => !items.contains(x),
        });
        Ok(json!({"deleted": n}))
    });

#[derive(Deserialize)]
struct MoveArgs {
    #[serde(flatten)]
    t: Targets,
    dx: Len,
    dy: Len,
    #[serde(default)]
    inline: bool,
}

cmd!(EDIT_MOVE, "edit.move", "Move", "Move `items` (or the selection) by dx, dy. An embedded board array moves with all its copies; the panel's outline, rails, slots and tabs stay where they are (pcb.panel.auto lays them out again). A locked schematic part refuses to move (untick Locked in its Properties first). With `inline` true a two-pin part that lands on a wire with both pins sits in line with it, as in sch.place.part, and `wires_split` says which wire was cut.", edits: true,
    example: json!({"dx": "100mil", "dy": 0}),
    run: |s, v| {
        let a: MoveArgs = params("edit.move", v)?;
        let d = pt(a.dx.0, a.dy.0);
        let items = targets(s, a.t)?;
        drag::refuse_locked(s, &items)?;
        if let Some(out) = tuning::slide_moved(s, &items, d)? {
            return Ok(out);
        }
        let (before, mut out) = (s.project.clone(), json!({}));
        for sel in bare::with_openings(s, items.clone()) {
            transform(s, sel, &|p| p + d, 0.0)?;
        }
        inline::landed(s, &before, &items, a.inline, &mut out)?;
        Ok(out)
    });

#[derive(Deserialize)]
struct RotateArgs {
    #[serde(flatten)]
    t: Targets,
    #[serde(default = "ninety")]
    angle: f64,
    about: Option<P>,
}
fn ninety() -> f64 {
    90.0
}

cmd!(EDIT_ROTATE, "edit.rotate", "Rotate", "Rotate `items` (or the selection) counter-clockwise about `about`, or as one group about the middle of their bodies and pins or pads (on a sheet, the point nearest it that keeps pins on the 25 mil grid). A sheet symbol or harness connector turns whole: its entries go to the matching edges. Wires that are not in `items` stay behind (sch.drag with `angle` takes them along). To turn several parts each in place, rotate them one at a time. An embedded board array turns whole, rows becoming columns, by 90, 180 or 270 degrees (one copy by any angle). A locked schematic part refuses to turn (untick Locked in its Properties first).", edits: true,
    example: json!({"angle": 90}),
    run: |s, v| {
        let a: RotateArgs = params("edit.rotate", v)?;
        let items = targets(s, a.t)?;
        drag::refuse_locked(s, &items)?;
        let doc = |sel: &Sel| match *sel {
            Sel::Sheet { sheet, .. } => (true, sheet),
            Sel::Board { board, .. } | Sel::Part { board, .. } => (false, board),
        };
        let mut about = std::collections::BTreeMap::new();
        for d in items.iter().map(doc).collect::<std::collections::BTreeSet<_>>() {
            let here: Vec<Sel> = items.iter().filter(|i| doc(i) == d).copied().collect();
            about.insert(d, a.about.map(P::pt).or_else(|| turn_point(s, &here, turn::SHEET_GRID, false)).unwrap_or_default());
        }
        for sel in bare::with_openings(s, items) {
            let (c, ang) = (about[&doc(&sel)], a.angle);
            transform(s, sel, &|p| (p - c).rotated(ang) + c, ang)?;
        }
        Ok(json!({}))
    });

pub(crate) fn sheet_mut(s: &mut Session, i: usize) -> Result<&mut sch::Sheet> {
    s.project.sheets.get_mut(i).map(|x| &mut **x).ok_or_else(|| Error::Refused(format!("no sheet {i}")))
}
pub(crate) fn board_ref(s: &Session, i: usize) -> Result<&pcb::Board> {
    s.project.boards.get(i).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {i} (the project has {})", s.project.boards.len())))
}
pub(crate) fn board_mut(s: &mut Session, i: usize) -> Result<&mut pcb::Board> {
    s.project.boards.get_mut(i).map(|x| &mut **x).ok_or_else(|| Error::Refused(format!("no board {i}")))
}

/// The refusal for a locked board object, naming it and how to unlock it.
pub(crate) fn locked_item_error(b: &pcb::Board, id: Id) -> Error {
    let name = pcb_route::name_of(b, &coppercraft_route::ItemRef::Item(id));
    Error::Refused(format!("{name} is locked; unlock it first with pcb.unlock (untick Locked in its Properties)"))
}

/// The point a schematic item rotates about, and its Location in Properties.
pub fn sch_anchor(i: &sch::Item) -> Point {
    match &i.kind {
            sch::Kind::Component(c) => c.placement.at,
            sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } => points.first().copied().unwrap_or_default(),
            sch::Kind::NetLabel(l) => l.at,
            sch::Kind::PowerPort(p) => p.at,
            sch::Kind::Port(p) => p.at,
            sch::Kind::Junction { at } | sch::Kind::NoErc { at, .. } => *at,
            sch::Kind::BusEntry { a, .. } => *a,
            sch::Kind::SheetSymbol(x) => x.at,
            sch::Kind::HarnessConnector(x) => x.at,
            sch::Kind::SignalHarness { points, .. } => points.first().copied().unwrap_or_default(),
            sch::Kind::Text(t) => t.at,
            sch::Kind::Shape(sh) => sh.bbox().centre(),
            sch::Kind::TextFrame(f) => f.a,
            sch::Kind::Image(m) => m.a,
            sch::Kind::ParameterSet(p) => p.at,
            sch::Kind::CompileMask { a, .. } => *a,
            sch::Kind::Blanket(b) => b.points.first().copied().unwrap_or_default(),
    }
}

/// The embedded board array `sel` names on a panel, if it is one.
fn array(s: &Session, sel: Sel) -> Option<&pcb::EmbeddedBoard> {
    let Sel::Board { board, id } = sel else { return None };
    s.project.boards.get(board)?.arrays.iter().find(|a| a.id == Id(id))
}

/// The point an object rotates about by default.
fn anchor(s: &Session, sel: Sel) -> Option<Point> {
    match sel {
        Sel::Sheet { sheet, id } => s.project.sheets.get(sheet)?.items.iter().find(|i| i.id == Id(id)).map(|i| sch_anchor(i)),
        Sel::Board { board, id } => {
            let b = s.project.boards.get(board)?;
            b.components.iter().find(|c| c.id == Id(id)).map(|c| c.placement.at).or_else(|| b.items.iter().find(|i| i.id == Id(id)).map(|i| pcb_anchor(&i.kind))).or_else(|| b.arrays.iter().find(|a| a.id == Id(id)).map(|a| a.at))
        }
        Sel::Part { board, id, item } => part_kind(s, board, id, item).ok().map(|k| pcb_anchor(&k)),
    }
}

fn pcb_anchor(k: &pcb::Kind) -> Point {
    match k {
        pcb::Kind::Track { a, .. } => *a,
        pcb::Kind::Arc { arc, .. } => arc.centre,
        pcb::Kind::Via(v) => v.at,
        pcb::Kind::Pad(p) => p.at,
        pcb::Kind::Fill { a, .. } => *a,
        pcb::Kind::Text(t) => t.at,
        pcb::Kind::Region { polygon, .. } => polygon.bbox().centre(),
        pcb::Kind::Pour(p) => p.outline.first().copied().unwrap_or_default(),
        pcb::Kind::Dimension(d) => d.anchor(),
    }
}

/// Apply a point map (and a rotation for angled objects) to one object.
pub(crate) fn transform(s: &mut Session, sel: Sel, f: &dyn Fn(Point) -> Point, turn: f64) -> Result<()> {
    let spin = |a: &mut f64| *a = (*a + turn).rem_euclid(360.0);
    match sel {
        Sel::Sheet { sheet, id } => {
            let item = sheet_mut(s, sheet)?.items.iter_mut().find(|i| i.id == Id(id)).ok_or_else(|| Error::Refused(format!("no item {id}")))?;
            match &mut item.kind {
                sch::Kind::Component(c) => {
                    c.placement.at = f(c.placement.at);
                    spin(&mut c.placement.rotation);
                }
                sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } => points.iter_mut().for_each(|p| *p = f(*p)),
                sch::Kind::BusEntry { a, b } => (*a, *b) = (f(*a), f(*b)),
                sch::Kind::Junction { at } | sch::Kind::NoErc { at, .. } => *at = f(*at),
                sch::Kind::NetLabel(l) => (l.at, l.angle) = (f(l.at), (l.angle + turn).rem_euclid(360.0)),
                sch::Kind::PowerPort(p) => (p.at, p.angle) = (f(p.at), (p.angle + turn).rem_euclid(360.0)),
                sch::Kind::Port(p) => turn::map_port(p, f),
                sch::Kind::SheetSymbol(x) => turn::map_symbol(x, f),
                sch::Kind::HarnessConnector(x) => turn::map_connector(x, f),
                sch::Kind::SignalHarness { points, .. } => points.iter_mut().for_each(|p| *p = f(*p)),
                sch::Kind::Text(t) => (t.at, t.angle) = (f(t.at), (t.angle + turn).rem_euclid(360.0)),
                sch::Kind::Shape(sh) => sh.map(f, turn),
                sch::Kind::ParameterSet(p) => (p.at, p.angle) = (f(p.at), (p.angle + turn).rem_euclid(360.0)),
                sch::Kind::TextFrame(sch::TextFrame { a, b, .. }) | sch::Kind::Image(sch::Image { a, b, .. }) | sch::Kind::CompileMask { a, b } => (*a, *b) = (f(*a), f(*b)),
                sch::Kind::Blanket(b) => {
                    b.points.iter_mut().for_each(|q| *q = f(*q));
                    b.tag = b.tag.map(|(at, angle)| (f(at), (angle + turn).rem_euclid(360.0)));
                }
            }
        }
        Sel::Board { board, id } => {
            let b = board_mut(s, board)?;
            if let Some(c) = b.components.iter_mut().find(|c| c.id == Id(id)) {
                if c.locked {
                    return Err(Error::Refused(format!("{0} is locked; unlock it first with pcb.unlock {{\"designators\": [\"{0}\"]}}", c.designator)));
                }
                c.placement.at = f(c.placement.at);
                spin(&mut c.placement.rotation);
                return Ok(());
            }
            if let Some(a) = b.arrays.iter_mut().find(|a| a.id == Id(id)) {
                return coppercraft_model::panel::transform_array(a, f, turn).map_err(Error::Refused);
            }
            if b.is_locked(Id(id)) {
                return Err(locked_item_error(b, Id(id)));
            }
            let item = b.items.iter_mut().find(|i| i.id == Id(id)).ok_or_else(|| Error::Refused(format!("no board item {id}")))?;
            match &mut item.kind {
                pcb::Kind::Track { a, b, .. } => (*a, *b) = (f(*a), f(*b)),
                pcb::Kind::Arc { arc, .. } => {
                    arc.centre = f(arc.centre);
                    arc.start += turn;
                }
                pcb::Kind::Via(v) => v.at = f(v.at),
                pcb::Kind::Pad(p) => (p.at, p.angle) = (f(p.at), (p.angle + turn).rem_euclid(360.0)),
                pcb::Kind::Text(t) => (t.at, t.angle) = (f(t.at), (t.angle + turn).rem_euclid(360.0)),
                pcb::Kind::Region { polygon, .. } => polygon.outline.iter_mut().chain(polygon.holes.iter_mut().flatten()).for_each(|p| *p = f(*p)),
                pcb::Kind::Pour(p) => {
                    p.outline.iter_mut().for_each(|q| *q = f(*q));
                    p.fill.clear();
                }
                pcb::Kind::Fill { a, b, angle, .. } => {
                    // A fill is a rectangle turned by `angle` about its middle: move the middle, turn the angle.
                    let half = |a: i64, b: i64| ((i128::from(a) + i128::from(b)) / 2) as i64;
                    let mid = pt(half(a.x, b.x), half(a.y, b.y));
                    let to = f(mid);
                    let dx = i128::from(to.x) - i128::from(mid.x);
                    let dy = i128::from(to.y) - i128::from(mid.y);
                    let shift = |p: Point| Some(pt(i64::try_from(i128::from(p.x) + dx).ok()?, i64::try_from(i128::from(p.y) + dy).ok()?));
                    let (Some(start), Some(end)) = (shift(*a), shift(*b)) else {
                        return Err(Error::Refused("the moved fill goes beyond the coordinate range".into()));
                    };
                    (*a, *b) = (start, end);
                    spin(angle);
                }
                pcb::Kind::Dimension(d) => d.map(f, turn),
            }
        }
        Sel::Part { board, id, item } => {
            // A part's texts move on their own; the rest of its footprint does not.
            let (c, i) = part_item(s, board, id, item)?;
            if !matches!(i.kind, pcb::Kind::Text(_)) {
                return Err(owned(c, &i.kind));
            }
            texts::edit(s, board, id, item, |t, pl| {
                t.at = pl.unapply(f(pl.apply(t.at)));
                t.angle = (t.angle + if pl.mirror { -turn } else { turn }).rem_euclid(360.0);
                Ok(true)
            })?;
        }
    }
    Ok(())
}

/// Mirror one object: `f` moves its points, `swap_x` says left to right (else top to bottom).
/// Angles that describe geometry are reflected; text keeps its angle, so it stays readable, and
/// is justified on its other side instead.
fn reflect(s: &mut Session, sel: Sel, f: &dyn Fn(Point) -> Point, swap_x: bool) -> Result<()> {
    // A direction at `a` degrees points at `half_turn - a` once mirrored.
    let half_turn = if swap_x { 180.0 } else { 0.0 };
    let flip = |a: f64| (half_turn - a).rem_euclid(360.0);
    // An arc runs counter-clockwise either way round, so its old end is its new start.
    let flip_arc = |arc: &mut coppercraft_model::geom::Arc| arc.start = flip(arc.start + arc.sweep);
    // A footprint cannot be mirrored: moving only its origin would take its pads off their tracks.
    if let Sel::Board { board, id } = sel
        && let Some(c) = board_mut(s, board)?.components.iter().find(|c| c.id == Id(id))
    {
        return Err(Error::Refused(format!("{} is a placed part and cannot be mirrored: flip it to the other side (pcb.flip, or L) or rotate it, or leave it out of the selection", c.designator)));
    }
    if let Some(a) = array(s, sel) {
        return Err(Error::Refused(format!("the array of {} cannot be mirrored, as copies are always top side up: rotate it by 180 degrees (edit.rotate), or leave it out of the selection", a.child)));
    }
    if let Sel::Board { board, id } = sel
        && let Some(pcb::Kind::Dimension(d)) = board_mut(s, board)?.items.iter_mut().find(|i| i.id == Id(id)).map(|i| &mut i.kind)
    {
        // A dimension also has a side its line is drawn on, so it needs the whole reflection.
        d.transform(&coppercraft_model::geom::Placement { at: f(Point::default()), rotation: if swap_x { 0.0 } else { 180.0 }, mirror: true });
        return Ok(());
    }
    if let Sel::Board { board, id } = sel
        && let Some(pcb::Kind::Text(t)) = board_mut(s, board)?.items.iter_mut().find(|i| i.id == Id(id)).map(|i| &mut i.kind)
    {
        // Text keeps its angle so it stays readable; move its whole box to the mirrored box.
        let b = align::board_text_box(t);
        let want: coppercraft_model::geom::Rect = [b.min, pt(b.max.x, b.min.y), b.max, pt(b.min.x, b.max.y)].into_iter().map(f).collect();
        t.at = t.at + (want.min - b.min);
        return Ok(());
    }
    transform(s, sel, f, 0.0)?;
    match sel {
        Sel::Sheet { sheet, id } => match sheet_mut(s, sheet)?.items.iter_mut().find(|i| i.id == Id(id)).map(|i| &mut i.kind) {
            Some(sch::Kind::Component(c)) => {
                // A placement mirrors in local coordinates before it rotates. A document-axis
                // reflection reverses that rotation and, for a Y flip, adds a half turn.
                let old = (c.placement.rotation, c.placement.mirror);
                let half_turn = if swap_x { 0.0 } else { 180.0 };
                c.placement.rotation = (half_turn - c.placement.rotation).rem_euclid(360.0);
                c.placement.mirror = !c.placement.mirror;
                let new = (c.placement.rotation, c.placement.mirror);
                reflect_texts(c, old, new, swap_x);
            }
            Some(sch::Kind::Shape(sch::Shape::Arc { arc, .. })) => flip_arc(arc),
            Some(sch::Kind::NetLabel(l)) => l.angle = flip(l.angle),
            Some(sch::Kind::PowerPort(p)) => p.angle = flip(p.angle),
            Some(sch::Kind::ParameterSet(p)) => p.angle = flip(p.angle),
            Some(sch::Kind::Blanket(b)) => b.tag = b.tag.map(|(at, angle)| (at, flip(angle))),
            Some(sch::Kind::Text(t) | sch::Kind::Shape(sch::Shape::Text(t))) => {
                let (x, y) = sch::justify_anchor(t.justify);
                let upright = (t.angle.rem_euclid(180.0) - 90.0).abs() < 45.0;
                t.justify = comp_params::justify_of(if swap_x != upright { (1.0 - x, y) } else { (x, 1.0 - y) });
            }
            _ => {}
        },
        Sel::Board { board, id } => match board_mut(s, board)?.items.iter_mut().find(|i| i.id == Id(id)).map(|i| &mut i.kind) {
            Some(pcb::Kind::Arc { arc, .. }) => flip_arc(arc),
            // Pad and fill shapes are the same either way up, so only the turn changes sense.
            Some(pcb::Kind::Fill { angle, .. }) => *angle = (360.0 - *angle).rem_euclid(360.0),
            Some(pcb::Kind::Pad(p)) => p.angle = (360.0 - p.angle).rem_euclid(360.0),
            _ => {}
        },
        Sel::Part { .. } => {}
    }
    Ok(())
}

/// Keep the texts of `c` where their mirror image goes when `c` is reflected: the symbol frame
/// mirrors their positions with the part, and their angles and justification are turned so the
/// same readable sheet text follows. A text set by its bottom stands a descent above its anchor
/// but one set by its middle or top has its capitals there, so the anchor also moves when the
/// mirror turns it, putting the box itself on the mirror image.
fn reflect_texts(c: &mut sch::Component, old: (f64, bool), new: (f64, bool), swap_x: bool) {
    let shown_angle = |a: f64| {
        let d = if old.1 { 180.0 - a } else { a };
        (d + old.0).rem_euclid(360.0)
    };
    let symbol_angle = |d: f64| if new.1 { (180.0 + new.0 - d).rem_euclid(360.0) } else { (d - new.0).rem_euclid(360.0) };
    let justify = |j: sch::Justify, d: f64| {
        let (x, y) = sch::justify_anchor(j);
        let upright = (d.rem_euclid(180.0) - 90.0).abs() < 45.0;
        comp_params::justify_of(if swap_x != upright { (1.0 - x, y) } else { (x, 1.0 - y) })
    };
    let placement = c.placement;
    let shift = |j: sch::Justify, j2: sch::Justify, d: f64, size: i64| -> Point {
        let (angle, anchor) = sch::upright(d, sch::justify_anchor(j));
        let (_, anchor2) = sch::upright(d, sch::justify_anchor(j2));
        let flipped = (d.rem_euclid(360.0) - 180.0).abs() < 1.0;
        let offset = |a: (f64, f64)| if flipped { Point::ZERO } else { sch::text_baseline(Point::ZERO, a, size, angle) };
        let (v, v2) = (offset(anchor), offset(anchor2));
        let (x, y) = if swap_x { (-v.x, v.y) } else { (v.x, -v.y) };
        pt(x - v2.x, y - v2.y)
    };
    let moved = |at: Point, delta: Point| if delta == Point::ZERO { at } else { placement.unapply(placement.apply(at) + delta) };
    let text_h = coppercraft_model::sch_look::TEXT_H;
    let (d_drawn, k_drawn) = sch::component_labels(c);
    if let Some(shown) = &mut c.shown {
        for t in shown {
            let j = t.justify;
            let d = shown_angle(t.angle);
            let j2 = justify(j, d);
            let size = if t.size > 0 { t.size } else { text_h };
            t.at = moved(t.at, shift(j, j2, d, size));
            t.angle = symbol_angle(d);
            t.justify = j2;
        }
    }
    for (name, fallback) in [(part_text::DESIGNATOR_TEXT, d_drawn.size), (part_text::COMMENT_TEXT, k_drawn.map_or(text_h, |l| l.size))] {
        let mut style = part_text::get(c, name);
        if let Some(at) = style.at {
            let j = style.justify;
            let d = shown_angle(style.angle);
            let j2 = justify(j, d);
            let size = if style.size > 0 { style.size } else { fallback };
            style.at = Some(moved(at, shift(j, j2, d, size)));
            style.angle = symbol_angle(d);
            style.justify = j2;
            part_text::set(c, name, &style);
        }
    }
}

// ---- schematic

pub(crate) fn push_sch(s: &mut Session, sheet: usize, kind: sch::Kind) -> Result<Value> {
    let id = s.project.new_id();
    sheet_mut(s, sheet)?.items.push(sch::Item { id, origin: None, style: Default::default(), kind }.into());
    Ok(json!({"id": id.0}))
}

cmd!(SCH_SHEET_ADD, "sch.sheet.add", "Add Sheet", "Add an empty sheet. Optional `size` (A4 A3 A2 A1 A0 A B C D E, default A4), `orientation` (landscape or portrait), `template` (default Column, see sch.sheet.template.list), `title`, `subtitle`, `rev`, `drawn_by`, `date`, `company`, `notes` ([\"text\", ...]) and `revisions` ([{rev, date, note, by}], oldest first) fill the title block.", edits: true,
    example: json!({"name": "Power", "size": "A4", "title": "Power supply", "rev": "A"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { name: String, #[serde(flatten)] f: sheets::SheetFields }
        let a: A = params("sch.sheet.add", v)?;
        let id = s.project.new_id();
        let mut sheet = sch::Sheet::new(id, &a.name, sheets::file_name(&s.project, &a.name));
        if !s.project.font.is_default() {
            sheet.system_font.face = s.project.font.clone();
        }
        sheets::apply_sheet_fields(&coppercraft_model::frame::templates(&s.project), &mut sheet, a.f)?;
        s.project.sheets.push(sheet.into());
        Ok(json!({"sheet": s.project.sheets.len() - 1}))
    });

cmd!(SCH_WIRE, "sch.place.wire", "Wire", "Place a wire through `points`. Optional `width` (Smallest, Small, Medium or Large) and `color` (#RRGGBB); a wire left at the defaults is drawn Small in the theme's wire colour. With `inline` true a wire drawn right through a two-pin part along its pins stops at each pin and goes on from the other, unless something else joins it between them; `wires_split` says at which parts and the ids of the pieces. Without it the wire runs across the part and `warnings` says the part is shorted out.", edits: true,
    example: json!({"sheet": 0, "points": [["1000mil", "1000mil"], ["1500mil", "1000mil"]]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, points: Vec<P>, width: Option<Value>, color: Option<Value>, #[serde(default)] inline: bool }
        let a: A = params("sch.place.wire", v)?;
        let style = sheets::line_style(&a.width, &a.color)?;
        if a.points.len() < 2 {
            return Err(Error::Refused("a wire needs two points".into()));
        }
        let mut out = push_sch(s, a.sheet, sch::Kind::Wire { points: a.points.into_iter().map(P::pt).collect(), style })?;
        if let Some(id) = out["id"].as_u64() { inline::drawn(s, a.sheet, Id(id), a.inline, &mut out)? }
        Ok(out)
    });

cmd!(SCH_NET_LABEL, "sch.place.net_label", "Net Label", "Place a net label: `text` names the net of the wire or pin end at `at`. `angle` (0, 90, 180 or 270, counter-clockwise) points the label away from that end: 0 reads to the right. On the wiring end of a pin whose body is to the right, a label with no `angle` or `justify` is placed at angle 0 and justified \"bottom_right\", so its text runs away from the part; any angle or justification given is used as it is. `font` is \"stroke\" (the schematic default) or a bundled family (Inter, JetBrains Mono, Liberation Sans), with `bold` and `italic`. `justify` says which point of the text sits on `at`: \"bottom_left\" (the default), \"bottom_centre\", \"middle_left\", \"top_right\" and so on. An overbar (active low) is written `~{FAULT}`, `~FAULT` for the whole name, or Altium's `F\\A\\U\\L\\T\\` or `/F/A/U/L/T`. The bar is drawn over the text; the net keeps the name as typed, so spell it the same way everywhere.", edits: true,
    example: json!({"sheet": 0, "at": ["1200mil", "1000mil"], "text": "SDA", "angle": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, at: P, text: String, angle: Option<f64>, font: Option<String>, bold: Option<bool>, italic: Option<bool>, justify: Option<sch::Justify> }
        let a: A = params("sch.place.net_label", v)?;
        if a.text.trim().is_empty() {
            return Err(Error::Refused("a net label needs `text`: the name of the net".into()));
        }
        let font = board::font_arg(&Default::default(), a.font.as_deref(), a.bold, a.italic)?;
        let at = a.at.pt();
        let (angle, justify) = crate::sch_snap::net_label_place(s.project.sheets.get(a.sheet).map(|x| &**x), at, a.angle, a.justify);
        push_sch(s, a.sheet, sch::Kind::NetLabel(sch::Label { at, text: a.text, angle, size: 0, justify, font }))
    });

cmd!(SCH_POWER, "sch.place.power_port", "Power Port", "Place a power port on net `net`. An overbar (active low) is written `~{FAULT}`, `~FAULT` for the whole name, or Altium's `F\\A\\U\\L\\T\\` or `/F/A/U/L/T`.", edits: true,
    example: json!({"sheet": 0, "at": ["1000mil", "900mil"], "net": "GND", "style": "power_ground"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, at: P, net: String, #[serde(default)] style: sch::PowerStyle, #[serde(default)] angle: f64 }
        let a: A = params("sch.place.power_port", v)?;
        if a.net.trim().is_empty() {
            return Err(Error::Refused("a power port needs a `net` name, such as \"GND\"".into()));
        }
        push_sch(s, a.sheet, sch::Kind::PowerPort(sch::PowerPort { at: a.at.pt(), net: a.net, style: a.style, angle: a.angle, show_net: true, label: Point::ZERO, ..Default::default() }))
    });

cmd!(SCH_JUNCTION, "sch.place.manual_junction", "Manual Junction", "Place a junction dot.", edits: true,
    example: json!({"sheet": 0, "at": ["1200mil", "1000mil"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, at: P }
        let a: A = params("sch.place.manual_junction", v)?;
        push_sch(s, a.sheet, sch::Kind::Junction { at: a.at.pt() })
    });

cmd!(SCH_SET_PARAM, "sch.set_param", "Set Parameter", "Set a component's designator (name \"Designator\") or a parameter such as Value or MPN, adding it if new. Name the component by `designator` (\"R1\", any sheet) or by `sheet` and item `id`.", edits: true,
    example: json!({"designator": "R1", "name": "MPN", "value": "RC0603FR-0710KL"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] sheet: usize, id: Option<u64>, designator: Option<String>, name: String, value: String }
        let a: A = params("sch.set_param", v)?;
        let (sheet, id) = match (a.id, &a.designator) {
            (Some(id), _) => (a.sheet, id),
            (None, Some(d)) => {
                // Every unit of a multi-unit part takes a parameter, so set it on each one.
                let hits: Vec<(usize, u64)> = s.project.sheets.iter().enumerate().flat_map(|(si, sh)| sh.items.iter().filter(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == *d)).map(move |i| (si, i.id.0))).collect();
                let Some(&first) = hits.first() else { return Err(channels::no_component(&s.project, d, &format!("no component {d} on any sheet (sch.tools.find_component lists them)"))) };
                if !a.name.eq_ignore_ascii_case("designator") {
                    for &(si, id) in &hits[1..] {
                        if let Some(sch::Kind::Component(c)) = s.project.sheets[si].items.iter_mut().find(|i| i.id == Id(id)).map(|i| &mut i.kind) {
                            sheets::set_param(&mut c.params, &sheets::canonical(&a.name), a.value.clone());
                        }
                    }
                }
                first
            }
            (None, None) => return Err(Error::Refused("say which component: `designator` (\"R1\") or `sheet` and `id`".into())),
        };
        set_sch_param(s, sheet, id, &a.name, &a.value)?;
        Ok(json!({}))
    });

/// Set a parameter on a schematic part and on every other unit of its package (a multi-part
/// component shares them); `Designator` renames them all.
pub(crate) fn set_sch_param(s: &mut Session, sheet: usize, id: u64, name: &str, value: &str) -> Result<()> {
    if name.eq_ignore_ascii_case("designator") {
        return rename_sch_component(s, sheet, id, value);
    }
    let item = s.project.sheets.get(sheet).ok_or_else(|| Error::Refused(format!("no sheet {sheet}")))?.items.iter().find(|i| i.id == Id(id)).ok_or_else(|| Error::Refused(format!("no item {id} on sheet {sheet}")))?;
    let sch::Kind::Component(c) = &item.kind else { return Err(Error::Refused("not a component".into())) };
    let (lib, des, multi) = (c.lib_ref.clone(), c.designator.clone(), c.part_count > 1);
    let trimmed = name.trim();
    let stored = c.params.iter().find(|p| p.name.eq_ignore_ascii_case(name))
        .or_else(|| c.params.iter().find(|p| !trimmed.is_empty() && p.name.trim().eq_ignore_ascii_case(trimmed)))
        .or_else(|| if trimmed.is_empty() { c.params.iter().find(|p| p.name.trim().is_empty()) } else { None })
        .map(|p| p.name.clone());
    if trimmed.is_empty() && stored.is_none() {
        return Err(Error::Refused("the parameter needs a `name` (e.g. Value or MPN)".into()));
    }
    let name = stored.unwrap_or_else(|| sheets::canonical(name));
    let hit = |it: &sch::Item| it.id == Id(id) || (multi && matches!(&it.kind, sch::Kind::Component(u) if u.designator == des && u.lib_ref == lib && u.part_count > 1));
    edit_sch_items(s, hit, |it| {
        if let sch::Kind::Component(u) = &mut it.kind {
            sheets::set_param(&mut u.params, &name, value.to_string());
        }
    });
    Ok(())
}

/// Runs `f` on every schematic item `hit` picks. Only the sheets and items it picks are copied:
/// the rest stay shared with the undo snapshot.
pub(crate) fn edit_sch_items(s: &mut Session, hit: impl Fn(&sch::Item) -> bool, mut f: impl FnMut(&mut sch::Item)) {
    for sheet in s.project.sheets.iter_mut().filter(|sh| sh.items.iter().any(|i| hit(i))) {
        for it in sheet.items.iter_mut().filter(|i| hit(i)) {
            f(it);
        }
    }
}

/// Runs `f` on every schematic part `hit` picks, copying only the sheets and items it changes.
pub(crate) fn edit_sch_parts(s: &mut Session, hit: impl Fn(&sch::Component) -> bool, mut f: impl FnMut(&mut sch::Component)) {
    let part = |i: &sch::Item| matches!(&i.kind, sch::Kind::Component(c) if hit(c));
    edit_sch_items(s, part, |i| {
        if let sch::Kind::Component(c) = &mut i.kind {
            f(c);
        }
    });
}

/// Rename all units of the selected schematic component's package.
pub(crate) fn rename_sch_component(s: &mut Session, sheet: usize, id: u64, name: &str) -> Result<()> {
    let item = sheet_mut(s, sheet)?.items.iter_mut().find(|i| i.id == Id(id)).ok_or_else(|| Error::Refused(format!("no item {id} on sheet {sheet}")))?;
    let sch::Kind::Component(c) = &mut item.kind else { return Err(Error::Refused("not a component".into())) };
    let old = std::mem::replace(&mut c.designator, name.to_string());
    if c.part_count > 1 {
        let lib = c.lib_ref.clone();
        edit_sch_parts(s, |u| u.designator == old && u.lib_ref == lib && u.part_count > 1, |u| u.designator = name.to_string());
    }
    Ok(())
}

cmd!(SCH_ANNOTATE, "sch.tools.annotate", "Annotate Schematics", "Number every designator ending in `?` (R? -> next free R number). `order` is up_then_across, down_then_across, across_then_up or across_then_down (default across_then_down: rows from the top, left to right); `start_index` (default 1) and `suffix` shape the names; `sheets` limits the sheets; `only` is unannotated (default), all (number every part again) or reset (put every designator back to its prefix and `?` without numbering); all and reset leave a locked part alone (a part is locked by its DesignatorLocked parameter = true); `preview: true` returns the proposed `changes` (from, to) without applying them.", edits: true,
    example: json!({"order": "across_then_down", "start_index": 1}),
    run: |s, v| annotate::run(s, v));

// ---- board

cmd!(PCB_BOARD_ADD, "pcb.board.add", "Add Board", "Add an empty two-layer board, with starter design rules for common low-cost fabs (rules.list shows them).", edits: true,
    example: json!({"name": "Main"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { name: String }
        let a: A = params("pcb.board.add", v)?;
        let id = s.project.new_id();
        let mut b = pcb::Board::new(id, &a.name);
        if !s.project.font.is_default() {
            b.options.get_or_insert_with(Default::default).text_font = s.project.font.clone();
        }
        s.project.boards.push(b.into());
        Ok(json!({"board": s.project.boards.len() - 1}))
    });

fn net_of(b: &mut pcb::Board, name: Option<String>) -> Option<pcb::NetId> {
    let name = name?;
    Some(b.net(&name).unwrap_or_else(|| {
        b.nets.push(pcb::Net { name });
        pcb::NetId(b.nets.len() as u32 - 1)
    }))
}

cmd!(PCB_TRACK, "pcb.place.line", "Track", "Place tracks along `points` on a copper signal `layer`: a number (0 = top) or its name, with a `width` above zero. Internal planes take no tracks. pcb.place.drawing_line draws a plain line on any layer.", edits: true,
    example: json!({"board": 0, "layer": 0, "points": [["1000mil", "1000mil"], ["1500mil", "1000mil"]], "width": "10mil", "net": "GND"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { board: usize, layer: board::LayerArg, points: Vec<P>, width: Len, net: Option<String> }
        let a: A = params("pcb.place.line", v)?;
        if a.width.0 <= 0 {
            return Err(Error::Refused("a track needs a width above zero, e.g. \"width\": \"0.25mm\"".into()));
        }
        let segs: Vec<(Point, Point)> = a.points.windows(2).map(|w| (w[0].pt(), w[1].pt())).filter(|(p, q)| p != q).collect();
        if segs.is_empty() {
            return Err(Error::Refused("a track needs two different `points`".into()));
        }
        let ids: Vec<Id> = segs.iter().map(|_| s.project.new_id()).collect();
        let b = board_mut(s, a.board)?;
        let layer = board::copper_layer(b, &a.layer).map_err(|e| match board::layer(b, &a.layer) {
            Ok(_) => Error::Refused(format!("{e}; to draw a plain line on that layer use pcb.place.drawing_line")),
            Err(_) => e,
        })?;
        coppercraft_route::signal(b, layer).map_err(Error::Refused)?;
        let net = net_of(b, a.net);
        for ((p, q), id) in segs.into_iter().zip(&ids) {
            b.items.push(pcb::Item { id: *id, origin: None, net, kind: pcb::Kind::Track { layer, a: p, b: q, width: a.width.0 } }.into());
        }
        Ok(json!({"ids": ids.iter().map(|i| i.0).collect::<Vec<_>>()}))
    });

cmd!(PCB_VIA, "pcb.place.via", "Via", "Place a through via. `diameter` and `hole` default to the preferred size of its net's RoutingVias rule (of the board's, or 0.6 mm and 0.3 mm without one), and both must be above zero with the hole smaller than the diameter. Without a net it takes the net of the copper it lands on (a track, pad, via or pour, on any layer), and the pours around it are repoured (in the app they wait for a repour, and `stale_pours` names them). Where it touches two or more nets it refuses until `net` names one; `\"net\": \"\"` places it on no net.", edits: true,
    example: json!({"board": 0, "at": ["1500mil", "1000mil"], "diameter": "24mil", "hole": "12mil", "net": "GND"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { board: usize, at: P, diameter: Option<Len>, hole: Option<Len>, net: Option<String> }
        let a: A = params("pcb.place.via", v)?;
        let (id, refill, listed) = (s.project.new_id(), s.refill_pours, s.lists_stale_pours());
        let b = board_mut(s, a.board)?;
        let bottom = pcb::Layer::Copper(b.stack.copper_count().max(2) as u8 - 1);
        let at = a.at.pt();
        let probe = a.diameter.map_or_else(|| coppercraft_route::preferred_via_for(b, None).diameter, |l| l.0);
        let net = match a.net {
            Some(n) if n.is_empty() => None,
            Some(n) => net_of(b, Some(n)),
            None => match via_net::touching_nets(b, at, probe)[..] {
                [] => None,
                [one] => Some(one),
                ref many => {
                    let names: Vec<&str> = many.iter().filter_map(|n| b.net_name(*n)).collect();
                    let mm = |c: coppercraft_model::geom::Coord| c as f64 / 1e6;
                    return Err(Error::Refused(format!("the via at ({:.2}mm, {:.2}mm) touches {}; pass \"net\" to say which (or \"net\": \"\" for no net)", mm(at.x), mm(at.y), via_net::and_list(&names))));
                }
            },
        };
        let preferred = coppercraft_route::preferred_via_for(b, net);
        let diameter = a.diameter.map_or(preferred.diameter, |l| l.0);
        let hole = a.hole.map_or(preferred.hole, |l| l.0);
        if diameter <= 0 {
            return Err(Error::Refused("a via needs a diameter above zero, e.g. \"diameter\": \"0.6mm\"".into()));
        }
        if hole <= 0 {
            return Err(Error::Refused("a via needs a hole above zero, e.g. \"hole\": \"0.3mm\"".into()));
        }
        if hole >= diameter {
            return Err(Error::Refused(format!("the via hole ({:.3} mm) must be smaller than its diameter ({:.3} mm): make `hole` smaller or `diameter` bigger", hole as f64 / 1e6, diameter as f64 / 1e6)));
        }
        b.items.push(pcb::Item { id, origin: None, net, kind: pcb::Kind::Via(pcb::Via { at, diameter, hole, from: pcb::Layer::Copper(0), to: bottom, mask: Default::default() }) }.into());
        let stale = if listed { coppercraft_pour::stale(b) } else { vec![] };
        let pours = pour::touch(b, stale, refill)?;
        Ok(json!({"id": id.0, "net": net.and_then(|n| b.net_name(n)), "repoured": pours.repoured, "stale_pours": pours.stale}))
    });

cmd!(PCB_MOVE_COMPONENT, "pcb.component.place", "Place Component", "Move a component by designator to `at`, with optional rotation and side. Rotation is the same number on either side: a bottom part (`bottom: true`) is flipped top to bottom in its own frame, then turned by `rotation`. A locked part is refused: unlock it first.", edits: true,
    example: json!({"board": 0, "designator": "R1", "at": ["2000mil", "1500mil"], "rotation": 90, "bottom": false}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { board: usize, designator: String, at: P, rotation: Option<f64>, bottom: Option<bool> }
        let a: A = params("pcb.component.place", v)?;
        let b = board_mut(s, a.board)?;
        let c = b.components.iter_mut().find(|c| c.designator == a.designator).ok_or_else(|| Error::Refused(format!("no component {}", a.designator)))?;
        let to = BoardPlacement { at: a.at.pt(), rotation: a.rotation.unwrap_or(c.placement.rotation), mirror: a.bottom.unwrap_or(c.placement.mirror) };
        if c.locked && to != c.placement {
            return Err(Error::Refused(format!("{0} is locked; unlock it first with pcb.unlock {{\"designators\": [\"{0}\"]}}", c.designator)));
        }
        c.placement = to;
        Ok(json!({"id": c.id.0}))
    });

cmd!(INSPECT_LIST, "inspect.list", "List Objects", "List a sheet's or board's objects with ids (first `limit`, default 50).", edits: false, effect: Reads,
    example: json!({"board": 0, "limit": 20}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: Option<usize>, board: Option<usize>, limit: Option<usize> }
        let a: A = params("inspect.list", v)?;
        let limit = a.limit.unwrap_or(50);
        if let Some(i) = a.sheet {
            let sh = s.project.sheets.get(i).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no sheet {i}")))?;
            return Ok(Value::Array(sh.items.iter().take(limit).map(|it| json!({"id": it.id.0, "item": it.kind})).collect()));
        }
        let i = a.board.unwrap_or(0);
        let b = s.project.boards.get(i).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {i}")))?;
        let comps = b.components.iter().map(|c| json!({"id": c.id.0, "designator": c.designator, "at": c.placement.at, "rotation": c.placement.rotation, "bottom": c.placement.mirror}));
        let items = b.items.iter().map(|it| json!({"id": it.id.0, "net": it.net.and_then(|n| b.net_name(n)), "item": it.kind}));
        Ok(Value::Array(comps.chain(items).take(limit).collect()))
    });

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_take_units() {
        assert_eq!(parse_len("100mil"), Some(2_540_000));
        assert_eq!(parse_len("2.54 mm"), Some(2_540_000));
        assert_eq!(parse_len("0.1in"), Some(2_540_000));
        assert_eq!(parse_len("12"), Some(12));
        assert_eq!((parse_len("100m"), parse_len("99999mm"), parse_len("1e300"), parse_len("NaN")), (None, Some(99_999_000_000), None, None));
        assert!(serde_json::from_value::<Len>(json!(1e19)).is_err() && serde_json::from_value::<Len>(json!(-254_000)).is_ok());
        assert_eq!(parse_len("3 furlongs"), None);
    }

    #[test]
    fn script_edits_and_undo() {
        let mut s = crate::session();
        let out = s
            .run_script(&json!([
                {"command": "sch.sheet.add", "params": {"name": "Main"}},
                {"command": "sch.place.wire", "params": {"sheet": 0, "points": [["0mil", "0mil"], ["100mil", "0mil"]]}},
                {"command": "sch.place.power_port", "params": {"sheet": 0, "at": ["0mil", "0mil"], "net": "GND"}},
                {"command": "pcb.board.add", "params": {"name": "Main"}},
                {"command": "pcb.place.line", "params": {"board": 0, "layer": 0, "points": [[0, 0], ["1mm", 0], ["1mm", "1mm"]], "width": "0.2mm", "net": "GND"}},
            ]))
            .unwrap();
        let wire = out[1]["id"].as_u64().unwrap();
        assert_eq!(s.project.boards[0].items.len(), 2);
        assert_eq!(s.project.boards[0].nets[0].name, "GND");
        s.run("edit.move", json!({"items": [{"in": "sheet", "sheet": 0, "id": wire}], "dx": "50mil", "dy": 0})).unwrap();
        let sch::Kind::Wire { points, .. } = &s.project.sheets[0].items[0].kind else { panic!() };
        assert_eq!(points[0], pt(1_270_000, 0));
        assert_eq!(s.undo().as_deref(), Some("Move"));
        let sch::Kind::Wire { points, .. } = &s.project.sheets[0].items[0].kind else { panic!() };
        assert_eq!(points[0], pt(0, 0));
        assert_eq!(s.redo().as_deref(), Some("Move"));
        // A failing step leaves the project untouched and names the step.
        let before = s.project.clone();
        let err = s.run_script(&json!([{"command": "edit.delete", "params": {"items": []}}])).unwrap_err().to_string();
        assert!(err.contains("step 1") && err.contains("nothing selected"), "{err}");
        assert_eq!(s.project, before);
    }

    #[test]
    fn annotate_numbers_question_marks() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        let comp = |d: &str, y: i64| sch::Kind::Component(sch::Component {
            designator: d.into(), part: 1, part_count: 1, placement: coppercraft_model::geom::Placement { at: pt(0, y), ..Default::default() }, symbol: Default::default(),
            lib_ref: "RES".into(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default(),
        });
        for (d, y) in [("R1", 0), ("R?", 10), ("R?", 20), ("C?", 0)] {
            push_sch(&mut s, 0, comp(d, y)).unwrap();
        }
        assert_eq!(s.run("sch.tools.annotate", json!({})).unwrap()["annotated"], 3);
        let names: Vec<String> = s.project.sch_components().map(|(_, c)| c.designator.clone()).collect();
        assert_eq!(names, ["R1", "R3", "R2", "C1"]);
    }

    #[test]
    fn every_command_has_unique_id_and_parsable_example() {
        let s = crate::session();
        let mut ids: Vec<&str> = s.commands().iter().map(|c| c.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), s.commands().len());
        for c in s.commands() {
            assert!((c.example)().is_object(), "{}", c.id);
        }
    }
    #[test]
    fn a_parameter_needs_a_name() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [0, 0], "designator": "R1"})).unwrap();
        let before = s.project.clone();
        let e = s.run("sch.set_param", json!({"designator": "R1", "name": "  ", "value": "x"})).unwrap_err().to_string();
        assert!(e.contains("name"), "{e}");
        assert_eq!(s.project, before);
    }

}
