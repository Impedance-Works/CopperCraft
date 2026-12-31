#![allow(dead_code)]
//! A KiCad schematic with one of most things, on a top sheet and on one that is used twice, and what an edit
//! changes in its files.

use crate::page::{FONT, Page, pin, power, symbol, uuid};
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::save::{Saved, save_into};
use coppercraft_model::Project;
use coppercraft_model::sch::{Component, Item, Kind};
use std::path::{Path, PathBuf};

pub fn library() -> Vec<String> {
    vec![
        symbol("R", "", &[(0, pin("passive", 0.0, "~", "1", "") + &pin("passive", 4.0, "~", "2", ""))]),
        symbol("TWO", "", &[
            (1, pin("input", 0.0, "IN", "1", "") + &pin("output", 4.0, "OUT", "2", "")),
            (2, pin("input", 0.0, "IN", "3", "") + &pin("output", 4.0, "OUT", "4", "")),
        ]),
        power("VCC", ""),
        power("LOC", " local"),
    ]
}

/// One of each kind of thing that has no designator, at places that touch nothing.
fn things(p: &mut Page) {
    p.wire((10.0, 40.0), (14.0, 40.0)).label("label", "ALONE", (10.0, 40.0), 0);
    p.line("bus", (10.0, 42.0), (14.0, 42.0)).label("label", "Q[0..3]", (10.0, 42.0), 0);
    p.add(&format!("(bus_entry (at 35.56 106.68) (size 2.54 2.54) (stroke (width 0) (type default)) (uuid \"{}\"))", uuid()));
    p.add(&format!("(junction (at 50.8 40.64) (diameter 0) (color 0 0 0 0) (uuid \"{}\"))", uuid()));
    p.add(&format!("(no_connect (at 60.96 50.8) (uuid \"{}\"))", uuid()));
    p.label("global_label", "EVERY", (30.0, 40.0), 0);
    p.add(&format!("(text \"a note\" (exclude_from_sim no) (at 20 120 0) (effects (font (size 1.27 1.27)) (justify left bottom)) (uuid \"{}\"))", uuid()));
    p.add(&format!("(text_box \"boxed\" (exclude_from_sim no) (at 40 120 0) (size 20 10) (margins 1 1 1 1) (stroke (width 0) (type solid)) (fill (type none)) {FONT} (uuid \"{}\"))", uuid()));
    p.add(&format!("(polyline (pts (xy 80 120) (xy 90 120) (xy 90 125)) (stroke (width 0.2) (type dash)) (fill (type none)) (uuid \"{}\"))", uuid()));
    p.add(&format!("(rectangle (start 100 120) (end 110 125) (stroke (width 0) (type default)) (fill (type none)) (uuid \"{}\"))", uuid()));
    p.add(&format!("(circle (center 120 120) (radius 3) (stroke (width 0) (type default)) (fill (type none)) (uuid \"{}\"))", uuid()));
    p.add(&format!("(arc (start 130 120) (mid 135 115) (end 140 120) (stroke (width 0) (type default)) (fill (type none)) (uuid \"{}\"))", uuid()));
}

/// The project: `p.kicad_sch` with the sheet `sub/ch.kicad_sch` twice.
pub fn project(dir: &Path) -> PathBuf {
    let (mut top, mut ch) = (Page::new(), Page::new());
    let a = top.sheet("One", "sub/ch.kicad_sch", (30.0, 10.0), "", &["IN"]);
    let b = top.sheet("Two", "sub/ch.kicad_sch", (30.0, 20.0), "", &["IN"]);
    let root = format!("/{}", top.id);
    let (one, two) = (format!("{root}/{a}"), format!("{root}/{b}"));
    top.part("R", (10.0, 11.0), 1, "", &[(&root, "R1", "")]).wire((14.0, 11.0), (30.0, 11.0));
    top.part("R", (10.0, 21.0), 1, "(property \"MPN\" \"abc\" (at 0 0 0) (hide yes) (effects (font (size 1.27 1.27))))", &[(&root, "R2", "")]).wire((14.0, 21.0), (30.0, 21.0));
    top.part("TWO", (10.0, 30.0), 1, "", &[(&root, "U1", "")]).part("TWO", (20.0, 30.0), 2, "", &[(&root, "U1", "")]);
    top.part("VCC", (10.0, 11.0), 1, "", &[(&root, "#PWR01", "")]).part("LOC", (10.0, 21.0), 1, "", &[(&root, "#PWR02", "")]);
    things(&mut top);
    ch.part("R", (10.0, 11.0), 1, "", &[(&one, "R10", ""), (&two, "R20", "")]).wire((6.0, 11.0), (10.0, 11.0)).label("hierarchical_label", "IN", (6.0, 11.0), 180);
    ch.part("R", (20.0, 11.0), 1, "", &[(&one, "R11", ""), (&two, "R21", "")]).wire((14.0, 11.0), (20.0, 11.0));
    ch.part("VCC", (24.0, 11.0), 1, "", &[(&one, "#PWR03", ""), (&two, "#PWR04", "")]);
    things(&mut ch);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    top.save(&dir.join("p.kicad_sch"), &library());
    ch.save(&dir.join("sub/ch.kicad_sch"), &library());
    let pro = dir.join("p.kicad_pro");
    std::fs::write(&pro, "{}").unwrap();
    pro
}

/// The text of each object of a sheet file.
pub fn objects(text: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start, mut quoted, mut escaped) = (vec![], 0, 0, false, false);
    for (i, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            '(' if !quoted => {
                depth += 1;
                if depth == 2 { start = i }
            }
            ')' if !quoted => {
                if depth == 2 { out.push(&text[start..=i]) }
                depth -= 1;
            }
            _ => {}
        }
    }
    out
}

/// What a save did.
pub struct Edited {
    pub saved: Saved,
    pub now: Project,
    pub pro: PathBuf,
    /// The objects of each changed file that are gone, and those that are new.
    pub lines: Vec<(String, Vec<String>, Vec<String>)>,
}

/// Import, change and save the project `from`, whose folder is beside `to`.
pub fn edited(from: &Path, to: &Path, change: impl FnOnce(&mut Project)) -> Result<Edited, String> {
    let i = import_project(from)?;
    let mut now = i.project;
    change(&mut now);
    let _ = std::fs::remove_dir_all(to);
    let saved = save_into(&now, from, &i.read, to)?;
    let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
    let lines = saved.changed.iter().map(|f| {
        let (a, b) = (read(&from.parent().unwrap().join(f)), read(&to.join(f)));
        let not = |a: &str, b: &str| {
            let mut left = objects(b);
            objects(a).into_iter().filter(|l| left.iter().position(|x| x == l).map(|i| left.swap_remove(i)).is_none()).map(String::from).collect::<Vec<_>>()
        };
        (f.clone(), not(&a, &b), not(&b, &a))
    }).collect();
    Ok(Edited { saved, now, pro: to.join(from.file_name().unwrap()), lines })
}

/// The first thing on the sheet that `is` one.
#[track_caller]
pub fn find(p: &mut Project, sheet: usize, is: impl Fn(&Kind) -> bool) -> &mut Item {
    p.sheets[sheet].items.iter_mut().find(|i| is(&i.kind)).expect("no such thing")
}

pub fn part<'a>(p: &'a mut Project, name: &str) -> &'a mut Component {
    p.sheets.iter_mut().flat_map(|s| s.items.iter_mut()).find_map(|i| if matches!(&i.kind, Kind::Component(c) if c.designator == name) { if let Kind::Component(c) = &mut i.kind { Some(c) } else { None } } else { None }).unwrap()
}

/// Take what `is` one off the sheet.
#[track_caller]
pub fn take(p: &mut Project, sheet: usize, is: impl Fn(&Kind) -> bool) {
    let at = p.sheets[sheet].items.iter().position(|i| is(&i.kind)).expect("no such thing");
    p.sheets[sheet].items.remove(at);
}

pub fn put(p: &mut Project, sheet: usize, kind: Kind) {
    let id = p.new_id();
    p.sheets[sheet].items.push(Item { id, origin: None, style: Default::default(), kind }.into());
}
