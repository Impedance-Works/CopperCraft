//! The footprint side of the part editor, beyond drawing pads and graphics (part.rs): Set
//! Reference, as Altium's PCB library editor, and which other parts and placed components share a
//! footprint, so saving one can say what else it changes.
//!
//! A footprint belongs to a library, and parts link to it (footprint.rs). Parts in one .cclib that name the same footprint share it, as
//! the file stores it once (cclib.rs), so part.save gives every one of them the saved copy.

use super::P;
use super::part::open_part;
use crate::{Command, Error, Session, params};
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::pcb;
use coppercraft_parts::Part;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

pub fn all() -> Vec<&'static Command> {
    vec![&PART_FOOTPRINT_ORIGIN, &PART_FOOTPRINT_USERS]
}

/// The library file `part.save` writes the open part `id` to, if it knows one yet.
pub fn save_path(s: &Session, id: &str) -> Option<PathBuf> {
    s.part_files.get(id).cloned().or_else(|| s.project_lib_path())
}

/// The other parts in `path` that name the footprint `name` (any case), so share it with `id`,
/// or an error when the file cannot be read.
fn sharing_in_file(path: &std::path::Path, id: &str, name: &str) -> std::result::Result<Vec<Part>, coppercraft_parts::Error> {
    if name.is_empty() || !path.exists() {
        return Ok(vec![]);
    }
    let all = coppercraft_parts::cclib::load(path)?;
    Ok(shared_in(&all, id, name).into_iter().cloned().collect())
}

/// The other parts in `path` that name the footprint `name` (any case), so share it with `id`.
/// Not the project's record of a built-in it uses: a built-in never changes.
pub fn sharing(path: &std::path::Path, id: &str, name: &str) -> Vec<Part> {
    sharing_in_file(path, id, name).unwrap_or_default()
}

/// As [`sharing`], from the parts of a library file already read.
pub(super) fn shared_in<'a>(all: &'a [Part], id: &str, name: &str) -> Vec<&'a Part> {
    // Of several footprints with that name in the file, the one `id` has there is the shared one.
    let had = super::footprint::linked(all, id, name);
    all.iter().filter(|p| !name.is_empty() && had.is_none_or(|h| p.footprint == *h) && !p.id.eq_ignore_ascii_case(id) && p.footprint.name.eq_ignore_ascii_case(name) && !coppercraft_parts::starter().contains(p)).collect()
}

/// Board components with the footprint `name` (none for a blank one): (board, designator), by board then designator.
pub fn placed(s: &Session, name: &str) -> Vec<(usize, String)> {
    let mut v: Vec<(usize, String)> = s.project.boards.iter().enumerate().flat_map(|(b, board)| board.components.iter().filter(|c| !name.is_empty() && c.footprint.name.eq_ignore_ascii_case(name)).map(move |c| (b, c.designator.clone()))).collect();
    v.sort();
    v
}

/// Put every point of a footprint item through `f`, which only shifts.
pub(super) fn shift_item(kind: &mut pcb::Kind, f: &dyn Fn(Point) -> Point) {
    match kind {
        pcb::Kind::Track { a, b, .. } | pcb::Kind::Fill { a, b, .. } => (*a, *b) = (f(*a), f(*b)),
        pcb::Kind::Arc { arc, .. } => arc.centre = f(arc.centre),
        pcb::Kind::Via(v) => v.at = f(v.at),
        pcb::Kind::Pad(p) => p.at = f(p.at),
        pcb::Kind::Text(t) => t.at = f(t.at),
        pcb::Kind::Region { polygon, .. } => polygon.outline.iter_mut().chain(polygon.holes.iter_mut().flatten()).for_each(|p| *p = f(*p)),
        pcb::Kind::Pour(p) => p.outline.iter_mut().for_each(|q| *q = f(*q)),
        pcb::Kind::Dimension(d) => d.map(&f, 0.0),
    }
}

/// Move every point of a part's footprint by `-o`, so `o` becomes its origin. Its 3D models go
/// with it: one with no placement of its own sat on the old origin, and now says where that is.
fn shift(p: &mut Part, o: Point) {
    let f = |p: Point| pt(p.x - o.x, p.y - o.y);
    let carrier = (!p.model3d.is_empty()).then(|| super::part_3d::carrier(&mut p.footprint));
    let fp = &mut p.footprint;
    fp.items.iter_mut().for_each(|i| shift_item(&mut i.kind, &f));
    for (i, b) in fp.bodies.iter_mut().enumerate() {
        b.outline.iter_mut().for_each(|p| *p = f(*p));
        if b.placement.is_none() && (b.has_model() || carrier == Some(i)) {
            b.placement = Some(b.model_place());
        }
        if let Some(m) = &mut b.placement {
            m.offset = f(m.offset);
        }
    }
}

cmd!(PART_FOOTPRINT_ORIGIN, "part.footprint.origin", "Set Reference", "Move an open part's footprint origin, the point a board places and turns it by, as Edit > Set Reference in the PCB library editor does: to `at` (a point in the footprint as it is now), or `to` \"centre\" (the middle of the pads) or \"pin1\" (pad 1's centre). Everything in the footprint, its 3D bodies and models too, moves so that point becomes 0, 0. The part turns Unverified.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "to": "centre"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, at: Option<P>, to: Option<String> }
        let a: A = params("part.footprint.origin", v)?;
        let p = open_part(s, &a.part)?;
        let fp = &p.footprint;
        let pads: Vec<&pcb::Pad> = fp.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(p) } else { None }).collect();
        let o: Point = match (a.at, a.to.as_deref().map(str::to_ascii_lowercase).as_deref()) {
            (Some(p), None) => p.pt(),
            (None, Some("centre" | "center")) => pads.iter().map(|p| coppercraft_parts::tidy::pad_rect(p)).reduce(|a, b| a.union(b)).ok_or_else(|| Error::Refused(format!("`{}` has no pads to centre on; place pads first (part.pad.add)", p.id)))?.centre(),
            (None, Some("pin1" | "pad1" | "1")) => pads.iter().find(|q| q.name == "1").map(|q| q.at).ok_or_else(|| Error::Refused(format!("`{}` has no pad 1; name a pad 1 (part.pad.set) or give `at`", p.id)))?,
            (None, Some(t)) => return Err(Error::Refused(format!("`to` is \"centre\" or \"pin1\", not \"{t}\""))),
            _ => return Err(Error::Refused("give `at` (the point that becomes the origin) or `to` (\"centre\" or \"pin1\"), not both".into())),
        };
        if o != Point::default() {
            shift(p, o);
            p.verified = None;
            p.checked_against.clear();
        }
        Ok(json!({"part": p.id, "moved_by": [-o.x, -o.y]}))
    });

cmd!(PART_FOOTPRINT_USERS, "part.footprint.users", "Footprint Users", "What else uses an open part's footprint: `shared_with`, the other parts in the library it saves to that name the same footprint (part.save gives them this copy too, and they turn Unverified; part.footprint.copy first changes this part only), and `placed`, the board components with that footprint (pcb.tools.update_footprint_from_library brings them up to date after saving). `saving_changes` lists the parts whose footprint a save would change now, each with how it is `verified` and the components `placed` from it (empty when the footprint is as it was saved), and `changes` what is different from the saved copy: `what`, `was` (null when there is no value to give) and `now`. Read both before saving a footprint that several parts use.", edits: false, effect: Reads,
    example: json!({"part": "RES-0603-WIDE"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String }
        let a: A = params("part.footprint.users", v)?;
        let p = open_part(s, &a.part)?.clone();
        let path = save_path(s, &p.id);
        let shared: Vec<String> = match path.as_deref() {
            Some(f) => sharing_in_file(f, &p.id, &p.footprint.name).map_err(|e| Error::Refused(format!("cannot read {}: {e}", f.display())))?.into_iter().map(|q| q.id).collect(),
            None => vec![],
        };
        let placed: Vec<Value> = placed(s, &p.footprint.name).into_iter().map(|(b, d)| json!({"board": b, "designator": d})).collect();
        let (saving_changes, changes) = super::fp_saving::saving(s, &p).json();
        Ok(json!({"part": p.id, "footprint": p.footprint.name, "library": path, "shared_with": shared, "placed": placed, "saving_changes": saving_changes, "changes": changes}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::pcb;
    use serde_json::json;

    fn pads(s: &Session, id: &str) -> Vec<(String, i64, i64)> {
        let p = s.editing.iter().find(|p| p.id == id).unwrap();
        p.footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(q) = &i.kind { Some((q.name.clone(), q.at.x, q.at.y)) } else { None }).collect()
    }

    /// A three-pin part drawn by commands, its footprint as SOT-23-like pads with silk and an arc.
    fn draw(s: &mut Session, id: &str, footprint: &str) {
        s.run("part.new", json!({"id": id, "prefix": "Q"})).unwrap();
        for (n, y) in [("1", 100), ("2", -100), ("3", 0)] {
            s.run("part.pin.add", json!({"part": id, "at": [if n == "3" { "300mil" } else { "-300mil" }, format!("{y}mil")], "side": if n == "3" { "right" } else { "left" }, "number": n})).unwrap();
        }
        s.run("part.pad.add", json!({"part": id, "at": ["1mm", "1.95mm"], "size": ["0.6mm", "0.7mm"]})).unwrap();
        s.run("part.pad.add", json!({"part": id, "at": ["3mm", "1.95mm"], "size": ["0.6mm", "0.7mm"]})).unwrap();
        s.run("part.pad.add", json!({"part": id, "at": ["2mm", "4.05mm"], "size": ["0.6mm", "0.7mm"]})).unwrap();
        s.run("part.graphic.add", json!({"part": id, "shape": "line", "a": ["0.5mm", "2.6mm"], "b": ["3.5mm", "2.6mm"]})).unwrap();
        s.run("part.graphic.add", json!({"part": id, "shape": "arc", "centre": ["2mm", "3mm"], "radius": "0.3mm", "start": 0, "end": 180, "layer": "mechanical13"})).unwrap();
        s.run("part.set", json!({"part": id, "footprint": footprint})).unwrap();
    }

    #[test]
    fn set_reference_moves_the_footprint_and_refuses_what_it_cannot_do() {
        let mut s = crate::session();
        draw(&mut s, "MY-FET", "MY_SOT23");
        let before = pads(&s, "MY-FET");
        // Refusals change nothing.
        assert!(s.run("part.footprint.origin", json!({"part": "MY-FET", "to": "corner"})).is_err());
        assert!(s.run("part.footprint.origin", json!({"part": "MY-FET"})).is_err());
        assert!(s.run("part.footprint.origin", json!({"part": "NOPE", "to": "centre"})).is_err());
        assert_eq!(pads(&s, "MY-FET"), before);
        s.run("part.footprint.origin", json!({"part": "MY-FET", "to": "pin1"})).unwrap();
        assert_eq!(pads(&s, "MY-FET")[0], ("1".into(), 0, 0));
        s.run("part.footprint.origin", json!({"part": "MY-FET", "to": "centre"})).unwrap();
        // The pads span 0.7 to 3.3 mm across and 1.6 to 4.4 mm down: the middle is 2, 3 mm from the start.
        assert_eq!(pads(&s, "MY-FET")[2], ("3".into(), 0, 1_050_000));
        let arc = s.editing[0].footprint.items.iter().find_map(|i| if let pcb::Kind::Arc { arc, layer, .. } = &i.kind { Some((arc.centre, *layer)) } else { None }).unwrap();
        assert_eq!(arc, (coppercraft_model::geom::pt(0, 0), pcb::Layer::Mechanical(13)));
        s.run("part.footprint.origin", json!({"part": "MY-FET", "at": ["1mm", "0mm"]})).unwrap();
        assert_eq!(pads(&s, "MY-FET")[2], ("3".into(), -1_000_000, 1_050_000));
        // One undo per change.
        s.undo();
        s.undo();
        assert_eq!(pads(&s, "MY-FET")[0], ("1".into(), 0, 0));
        assert_eq!(s.editing[0].trust().label(), "no");
    }

    /// The model origin and height of each body, against pad 1: what must not change.
    fn models_from_pad(s: &Session, id: &str) -> Vec<(i64, i64, i64)> {
        let (_, x, y) = pads(s, id)[0].clone();
        let p = s.editing.iter().find(|p| p.id == id).unwrap();
        p.footprint.bodies.iter().map(|b| {
            let m = b.placement.unwrap_or_default();
            (m.offset.x - x, m.offset.y - y, b.placement.map_or(b.standoff, |m| m.dz))
        }).collect()
    }

    #[test]
    fn set_reference_moves_the_3d_models_with_the_pads() {
        let mut s = crate::session();
        draw(&mut s, "MY-FET", "MY_SOT23");
        s.run("part.body.add", json!({"part": "MY-FET", "height": "1mm", "standoff": "0.1mm"})).unwrap();
        s.run("part.body.add", json!({"part": "MY-FET", "height": "2mm"})).unwrap();
        s.run("part.body.set", json!({"part": "MY-FET", "body": 2, "offset": ["2mm", "3mm"], "angle": 90, "dz": "0.2mm"})).unwrap();
        let before = models_from_pad(&s, "MY-FET");
        s.run("part.footprint.origin", json!({"part": "MY-FET", "to": "pin1"})).unwrap();
        assert_eq!(models_from_pad(&s, "MY-FET")[1], before[1]);
        let m = s.editing[0].footprint.bodies[1].placement.unwrap();
        assert_eq!((m.offset, m.angle, m.dz), (coppercraft_model::geom::pt(1_000_000, 1_050_000), 90.0, 200_000));
        // A plain extrusion has no model to place.
        assert_eq!(s.editing[0].footprint.bodies[0].placement, None);
        // A model nobody placed sat on the old origin and stays there, above its body's standoff.
        for bodies in [2, 0] {
            s.editing[0].model3d = "models/fet.step".into();
            s.editing[0].footprint.bodies.truncate(bodies);
            s.editing[0].footprint.bodies.iter_mut().for_each(|b| b.placement = None);
            let (_, x, y) = pads(&s, "MY-FET")[0].clone();
            s.run("part.footprint.origin", json!({"part": "MY-FET", "to": if bodies == 2 { "centre" } else { "pin1" }})).unwrap();
            let dz = if bodies == 2 { 100_000 } else { 0 };
            assert_eq!(models_from_pad(&s, "MY-FET")[0], (-x, -y, dz), "{bodies} bodies");
        }
    }

    #[test]
    fn a_shared_footprint_saves_for_every_part_and_placed_copies_update() {
        let dir = std::env::temp_dir().join(format!("coppercraft-fpshare-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = crate::session();
        s.run("project.save", json!({"path": dir.join("d.ccprj")})).unwrap();
        draw(&mut s, "FET-A", "MY_SOT23");
        draw(&mut s, "FET-B", "MY_SOT23");
        s.run("part.save", json!({"part": "FET-A"})).unwrap();
        s.run("part.save", json!({"part": "FET-B"})).unwrap();
        let users = s.run("part.footprint.users", json!({"part": "FET-A"})).unwrap();
        assert_eq!(users["shared_with"], json!(["FET-B"]));
        // A board with FET-B on it, wired to a resistor and routed.
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "FET-B", "at": ["2000mil", "2000mil"], "designator": "Q1"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["3000mil", "2000mil"], "designator": "R1"})).unwrap();
        s.run("sch.connect", json!({"from": "Q1.3", "to": "R1.1"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let board = 0;
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["20mm", "10mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        s.run("pcb.component.place", json!({"board": 0, "designator": "Q1", "at": ["5mm", "5mm"]})).unwrap();
        s.run("pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["14mm", "5mm"]})).unwrap();
        s.run("pcb.route", json!({"from": "Q1.3", "to": "R1.1", "width": "0.25mm"})).unwrap();
        assert!(s.project.boards[board].items.iter().any(|i| matches!(i.kind, pcb::Kind::Track { .. })), "routed to the drawn footprint's pad");
        let users = s.run("part.footprint.users", json!({"part": "FET-A"})).unwrap();
        assert_eq!(users["placed"], json!([{"board": board, "designator": "Q1"}]));
        // Wider pad 3 on FET-A, saved: FET-B takes it too and turns unverified.
        s.run("part.pad.set", json!({"part": "FET-A", "pad": "3", "size": ["1mm", "0.7mm"]})).unwrap();
        let out = s.run("part.save", json!({"part": "FET-A"})).unwrap();
        assert_eq!(out["shared_updated"], json!(["FET-B"]));
        let lib = coppercraft_parts::cclib::load(&dir.join("d.cclib")).unwrap();
        let b = lib.iter().find(|p| p.id == "FET-B").unwrap();
        let a = lib.iter().find(|p| p.id == "FET-A").unwrap();
        assert_eq!(a.footprint, b.footprint);
        assert_eq!(b.trust().label(), "no");
        // The placed copy updates from the library, keeping its net on pad 3.
        let up = s.run("pcb.tools.update_footprint_from_library", json!({"board": board, "designators": ["Q1"]})).unwrap();
        assert_eq!(up["updated"], json!(["Q1"]));
        let q1 = s.project.boards[board].components.iter().find(|c| c.designator == "Q1").unwrap();
        let p3 = q1.footprint.items.iter().find_map(|i| if let pcb::Kind::Pad(p) = &i.kind { (p.name == "3").then_some(p) } else { None }).unwrap();
        assert_eq!(p3.size.x, 1_000_000);
        assert!(p3.net.is_some(), "pad 3 keeps its net");
        // Renamed, a footprint is this part's alone: nothing else changes.
        s.run("part.set", json!({"part": "FET-A", "footprint": "MY_SOT23_WIDE"})).unwrap();
        let out = s.run("part.save", json!({"part": "FET-A"})).unwrap();
        assert_eq!(out.get("shared_updated"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn footprint_users_refuses_to_read_a_corrupt_library() {
        let dir = std::env::temp_dir().join(format!("coppercraft-fpcorrupt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = crate::session();
        s.run("project.save", json!({"path": dir.join("d.ccprj")})).unwrap();
        draw(&mut s, "FET-A", "MY_SOT23");
        draw(&mut s, "FET-B", "MY_SOT23");
        s.run("part.save", json!({"part": "FET-A"})).unwrap();
        s.run("part.save", json!({"part": "FET-B"})).unwrap();
        std::fs::write(dir.join("d.cclib"), "not a library\n").unwrap();
        let e = s.run("part.footprint.users", json!({"part": "FET-A"})).unwrap_err().to_string();
        assert!(e.contains("cannot read") && e.contains("d.cclib"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
