//! Wires to pins off the grid. Altium keeps a sheet position in steps of 1/10000 mil (2.54 nm), so
//! a wire and the pin it was drawn to must be written on the same step. Hand-made designs only.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::units_to_nm;
use coppercraft_altium::sch::{Record, RecordType, SchDoc};
use coppercraft_altium_import::writeback::{export_new, render};
use coppercraft_model::geom::{Placement, Point, pt};
use coppercraft_model::sch::{Component, Item, Kind, Pin, PinType, Sheet};
use coppercraft_model::{Id, Project};
use std::collections::BTreeSet;

/// Pairs of parts on each sheet, to be wired together.
const PAIRS: i32 = 24;
/// 10 mil, the unit of a sheet's whole numbers, in steps.
const UNIT: i32 = 100_000;

/// Where part `name` is, in steps: each on a fraction of its own, some left of and below the
/// sheet's corner.
fn place(name: &str) -> [i32; 2] {
    let k: i32 = name[2..].parse().unwrap();
    [if name.starts_with('A') { -200 * UNIT } else { 300 * UNIT } + 7 * k + 1, (k - PAIRS / 2) * 30 * UNIT + 3 * k + 2]
}

fn part(id: usize, designator: String) -> Item {
    let [x, y] = place(&designator);
    let pin = Pin { number: "1".into(), name: "1".into(), at: pt(0, 0), length: 2_540_000, angle: 0.0, electrical: PinType::Passive, hidden: false, hide_name: false, hide_number: false, part: 1, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None };
    let mut c = Component { designator, part: 1, part_count: 1, placement: Placement { at: pt(units_to_nm(x), units_to_nm(y)), ..Default::default() }, symbol: Default::default(), lib_ref: "TP".into(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() };
    c.symbol.pins.push(pin);
    Item { id: Id(id as u64), origin: None, kind: Kind::Component(c), style: Default::default() }
}

fn wire(id: usize, points: Vec<Point>) -> Item {
    Item { id: Id(id as u64), origin: None, kind: Kind::Wire { points, style: Default::default() }, style: Default::default() }
}

/// Pair `k` of a sheet, whose parts are `A<sheet><k>` and `B<sheet><k>`.
fn pair(sheet: &Sheet, k: i32) -> [String; 2] {
    ["A", "B"].map(|c| format!("{c}{}{k}", &sheet.name[..1]))
}

/// A line from pin to pin of a pair.
fn line(s: &Sheet, k: i32) -> Vec<Point> {
    let [a, b] = pair(s, k).map(|name| {
        s.items.iter().find_map(|i| if let Kind::Component(c) = &i.kind { (c.designator == name).then(|| c.placement.apply(c.symbol.pins[0].hot())) } else { None }).unwrap()
    });
    vec![a, pt(b.x, a.y), b]
}

/// Put every part of the file on its own step, as Altium would have written it.
fn on_their_steps(doc: &mut SchDoc) {
    for i in 0..doc.objects().len() {
        let owner = doc.objects()[i].owner_index();
        let part = match doc.objects()[i].kind() {
            Some(RecordType::Component) => i,
            Some(RecordType::Pin) => owner.unwrap(),
            _ => continue,
        };
        let at = place(&doc.objects()[doc.designator_record(part).unwrap()].get_str("TEXT").unwrap());
        for (key, v) in ["LOCATION.X", "LOCATION.Y"].into_iter().zip(at) {
            let r = &mut doc.objects_mut()[i];
            r.set(key, v.div_euclid(UNIT).to_string());
            r.set(&format!("{key}_FRAC"), v.rem_euclid(UNIT).to_string());
        }
    }
}

/// How many wires the file has, and how many of their ends are on no pin's step.
fn missed(doc: &SchDoc) -> (usize, usize) {
    let of = |t: RecordType| doc.objects().iter().filter(move |r| r.kind() == Some(t));
    let tip = |r: &Record| r.location().map(|(x, y)| (x + r.coord("PINLENGTH").unwrap(), y)).unwrap();
    let pins: BTreeSet<(i64, i64)> = of(RecordType::Pin).map(tip).collect();
    let ends = of(RecordType::Wire).map(|r| r.vertices()).flat_map(|v| [v[0], v[v.len() - 1]]);
    (of(RecordType::Wire).count(), ends.filter(|e| !pins.contains(e)).count())
}

/// The nets of more than one pin.
fn nets(p: &Project) -> BTreeSet<Vec<String>> {
    let pins = |n: &coppercraft_connect::Net| n.pins.iter().map(|p| p.designator.clone()).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>();
    coppercraft_connect::netlist(p).nets.iter().map(pins).filter(|n| n.len() > 1).collect()
}

/// On `Top` some wires are redrawn, and new ones copy them. `New` has no wire to copy.
#[test]
fn a_wire_drawn_to_a_pin_off_the_grid_ends_on_the_pin() {
    let mut p = Project::new("P");
    for (n, name) in ["Top", "New"].into_iter().enumerate() {
        let mut s = Sheet { name: name.into(), file: format!("{name}.SchDoc"), size: pt(279_400_000, 215_900_000), ..Default::default() };
        let names: Vec<String> = (0..PAIRS).flat_map(|k| pair(&s, k)).collect();
        s.items.extend(names.into_iter().enumerate().map(|(i, name)| part(1 + 100 * n + i, name).into()));
        if n == 0 {
            s.items.extend((0..PAIRS / 2).map(|k| wire(200 + k as usize, vec![pt(0, 25_400 * i64::from(k)), pt(2_540_000, 25_400 * i64::from(k))]).into()));
        }
        p.sheets.push(s.into());
    }
    let dir = std::env::temp_dir().join(format!("coppercraft-off-grid-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    export_new(&p, &dir).unwrap();
    for file in ["Top.SchDoc", "New.SchDoc"] {
        let mut doc = SchDoc::read(&dir.join(file)).unwrap();
        on_their_steps(&mut doc);
        doc.write(&dir.join(file)).unwrap();
    }
    let prj = dir.join("P.PrjPcb");
    let mut edited = coppercraft_altium_import::import(&prj).unwrap().project;
    for s in &mut edited.sheets {
        // Every other B moves by half a millimetre, which is no whole number of steps.
        for i in &mut s.items {
            if let Kind::Component(c) = &mut i.kind && c.designator.starts_with('B') && place(&c.designator)[1] % 2 != 0 {
                c.placement.at = c.placement.at + pt(500_000, -500_000);
            }
        }
        let mut lines: Vec<Vec<Point>> = (0..PAIRS).map(|k| line(s, k)).collect();
        for i in &mut s.items {
            if let Kind::Wire { points, .. } = &mut i.kind {
                *points = lines.pop().unwrap();
            }
        }
        s.items.extend(lines.into_iter().enumerate().map(|(k, points)| wire(1000 + k, points).into()));
    }
    let (files, report) = render(&edited, &prj).unwrap();
    let mut found = vec![];
    for name in ["Top.SchDoc", "New.SchDoc"] {
        let bytes = &files.iter().find(|f| f.0 == name).unwrap().1;
        found.push(missed(&SchDoc::from_compound(Compound::from_bytes(bytes).unwrap()).unwrap()));
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    let back = coppercraft_altium_import::import(&prj).unwrap().project;
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(nets(&edited).len(), 2 * PAIRS as usize);
    assert_eq!(nets(&back), nets(&edited));
    assert_eq!(found, [(PAIRS as usize, 0); 2], "the wires of each sheet, and their ends off a pin's step");
}
