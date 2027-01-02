//! What two designs differ in that [`coppercraft_vcs::diff`] has no line for. Loading Altium's
//! version drops what was changed here, so nothing may go untold: whole sheets and boards are
//! compared, as a save writes them, and a field nobody thought of here is still told by its name.

use coppercraft_model::pcb::{self, Board};
use coppercraft_model::sch::{self, Sheet};
use coppercraft_model::{Id, Project, Shared};
use coppercraft_vcs::{Change, ChangeKind, alike, pcb_object, same_nets, sch_object};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};

/// A line for everything that differs from `a` to `b` and that no line of `said` is about.
pub fn rest(a: &Project, b: &Project, said: &[Change]) -> Vec<Change> {
    let mut out = Rest { said: said.iter().filter_map(|c| c.id).collect(), docs: said.iter().map(|c| (c.doc, c.object)).collect(), out: vec![] };
    let bare = |p: &Project| Project { sheets: vec![], boards: vec![], models: Default::default(), next_id: 0, altium: None, net_names: vec![], ..p.clone() };
    out.fields("project", None, "the project", &fields(&bare(a)), &fields(&bare(b)));
    out.objects("project", None, &a.models, &b.models, |m| (m.id, "model", format!("3D model {}", m.name)), |x, y| x == y);
    for (x, y) in both(&a.sheets, &b.sheets, |s| s.id) {
        out.sheet(x, y);
    }
    for (x, y) in both(&a.boards, &b.boards, |b| b.id) {
        out.board(x, y);
    }
    out.out
}

/// The things that are in both lists. One in only one of them has its line.
fn both<'a, T>(a: &'a [T], b: &'a [T], id: impl Fn(&T) -> Id) -> Vec<(&'a T, &'a T)> {
    let was: HashMap<Id, &T> = a.iter().map(|x| (id(x), x)).collect();
    b.iter().filter_map(|y| Some((*was.get(&id(y))?, y))).collect()
}

fn fields(v: &impl Serialize) -> Map<String, Value> {
    match serde_json::to_value(v) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

/// What a field is called on screen.
fn words(field: &str) -> String {
    match field {
        "arrays" => "embedded boards",
        "device_items" => "device sheet links",
        "fab" => "finish and colours",
        "frame" => "frame settings",
        "guides" => "guide lines",
        "impedance" => "impedance profiles",
        "keepout_kinds" => "what keepouts keep out",
        "layer_pairs" => "mechanical layer pairs",
        "locked" => "locked objects",
        "mechanical_names" => "mechanical layer names",
        "not_held" => "what the import could not hold",
        "options" => "board options",
        "params" => "parameters",
        "own_settings" => "tracks with settings of their own",
        "pairs" => "differential pairs",
        "pair_classes" => "differential pair classes",
        "port_xrefs" => "port cross references",
        "schematic_constraints" => "constraints from the schematic",
        "stackup" => "chosen stackup",
        "stripped" => "removed pad shapes",
        "tables" => "drill and stack tables",
        "template" => "sheet template",
        "tunings" => "length tuning patterns",
        f => return f.replace('_', " "),
    }
    .into()
}

/// What `diff` calls a change of a field it does look at.
fn object(field: &str) -> Option<&'static str> {
    Some(match field {
        "name" | "size" => "sheet",
        "params" => "parameter",
        "variants" => "variant",
        "libraries" => "library",
        "stack" => "stack",
        "outline" => "outline",
        "cutouts" => "cutout",
        "classes" | "component_classes" | "pair_classes" | "pad_classes" | "polygon_classes" => "class",
        "rules" => "rule",
        _ => return None,
    })
}

struct Rest {
    said: HashSet<Id>,
    docs: HashSet<(Option<Id>, &'static str)>,
    out: Vec<Change>,
}

impl Rest {
    fn push(&mut self, on: &'static str, doc: Option<Id>, object: &'static str, id: Option<Id>, summary: String) {
        self.out.push(Change { change: ChangeKind::Changed, object, on, doc, id, name: summary.clone(), summary, details: vec![] });
    }

    fn told(&self, on: &'static str, doc: Option<Id>, field: &str) -> bool {
        let whole = matches!(field, "name" | "size") || field == "params" && on == "sheet";
        self.docs.contains(&(doc, if whole { on } else { object(field).unwrap_or("") }))
    }

    /// A line for each field that is not the same.
    fn fields(&mut self, on: &'static str, doc: Option<Id>, name: &str, a: &Map<String, Value>, b: &Map<String, Value>) {
        let all: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
        for f in all.into_iter().filter(|f| a.get(*f) != b.get(*f)) {
            if !self.told(on, doc, f) {
                self.push(on, doc, "settings", None, format!("{} of {name} changed", words(f)));
            }
        }
    }

    /// A line for each object in both lists that is not the same.
    fn objects<T>(&mut self, on: &'static str, doc: Option<Id>, a: &[T], b: &[T], what: impl Fn(&T) -> (Id, &'static str, String), same: impl Fn(&T, &T) -> bool) {
        for (x, y) in both(a, b, |x| what(x).0) {
            let (id, object, name) = what(y);
            if !self.said.contains(&id) && !same(x, y) {
                self.push(on, doc, object, Some(id), format!("{name} changed"));
            }
        }
    }

    fn sheet(&mut self, a: &Sheet, b: &Sheet) {
        // The file is where it is saved, and what differs in the importer is never compared.
        // An import from before the unit was read has none, which is no change.
        let unit = a.display_unit.and(b.display_unit);
        let bare = |s: &Sheet| Sheet { items: vec![], file: String::new(), display_unit: unit.and(s.display_unit), ..s.clone() };
        self.fields("sheet", Some(b.id), &format!("sheet {}", b.name), &fields(&bare(a)), &fields(&bare(b)));
        let name = |i: &Shared<sch::Item>| match &i.kind {
            sch::Kind::Component(c) => c.designator.clone(),
            k => format!("{} on {}", sch_object(k).replace('_', " "), b.name),
        };
        self.objects("sheet", Some(b.id), &a.items, &b.items, |i| (i.id, sch_object(&i.kind), name(i)), |x, y| x.style == y.style && x.kind == y.kind);
        if crate::altium_order::restacked(a, b) {
            self.push("sheet", Some(b.id), "settings", None, format!("drawing order of sheet {} changed", b.name));
        }
    }

    fn board(&mut self, a: &Board, b: &Board) {
        // With its nets numbered as in `b`. That one was added, removed or renamed has its line.
        let a = &same_nets(a, b).0;
        // As a save orders them.
        let bare = |b: &Board| {
            let mut b = Board { nets: vec![], components: vec![], items: vec![], shelved: vec![], file: String::new(), ..b.clone() };
            b.arrays.sort_by_key(|x| x.id);
            b.unions.sort_by_key(|x| x.id);
            b.tunings.sort_by_key(|x| x.id);
            b.tables.sort_by_key(|x| x.id);
            b.keepout_kinds.sort_by_key(|x| (x.id, x.owner));
            b.own_settings.sort_by_key(|x| x.id);
            b.locked.sort_by_key(|x| x.id);
            b.stripped.sort_by(|x, y| (x.id, &x.pad).cmp(&(y.id, &y.pad)));
            b
        };
        let name = b.name.clone();
        self.fields("board", Some(b.id), &format!("board {name}"), &fields(&bare(a)), &fields(&bare(b)));
        let same = |x: &pcb::Item, y: &pcb::Item| x.net == y.net && x.kind == y.kind;
        for (x, y) in [(&a.items, &b.items), (&a.shelved, &b.shelved)] {
            self.objects("board", Some(b.id), x, y, |i| (i.id, pcb_object(&i.kind), format!("{} on {name}", pcb_object(&i.kind))), |x, y| same(x, y));
        }
        // Shelving a pour has a line of its own where it leaves the board.
        let shelf = |b: &Board| b.shelved.iter().map(|i| i.id).collect::<BTreeSet<_>>();
        if shelf(a).symmetric_difference(&shelf(b)).any(|i| !self.said.contains(i)) {
            self.push("board", Some(b.id), "settings", None, format!("shelved pours of board {name} changed"));
        }
        self.objects("board", Some(b.id), &a.components, &b.components, |c| (c.id, "component", c.designator.clone()), |x, y| {
            let (f, g) = (&x.footprint, &y.footprint);
            let pads = f.items.len() == g.items.len() && f.items.iter().zip(&g.items).all(|(p, q)| same(p, q) || p.net == q.net && alike(&p.kind, &q.kind));
            let bodies = f.bodies.len() == g.bodies.len() && f.bodies.iter().zip(&g.bodies).all(|(p, q)| *p == pcb::Body { origin: p.origin.clone(), ..q.clone() });
            let bare = |c: &pcb::Component| pcb::Component { origin: None, footprint: pcb::Footprint { items: vec![], bodies: vec![], ..c.footprint.clone() }, ..c.clone() };
            pads && bodies && bare(x) == bare(y)
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::altium_merge::rows;
    use coppercraft_model::geom::{BoardPlacement, Point, pt};
    use coppercraft_model::impedance::ImpedanceProfile;
    use coppercraft_model::pcb::{self, Board, Layer};
    use coppercraft_model::sch::{self, Sheet};
    use coppercraft_model::tuning::Tuning;
    use coppercraft_model::variant::StoredVariant;
    use coppercraft_model::{Id, LibraryPin, Model, Param, Project};
    use serde::{Serialize, de::DeserializeOwned};
    use serde_json::{Value, json};

    fn one<T: DeserializeOwned>(v: Value) -> Vec<T> {
        vec![serde_json::from_value(v).unwrap()]
    }

    fn param() -> Vec<Param> {
        vec![Param { name: "A".into(), value: "1".into() }]
    }

    fn pad(id: u64) -> pcb::Item {
        let track = pcb::Kind::Track { layer: Layer::Copper(0), a: pt(0, 0), b: pt(9_000_000, 0), width: 200_000 };
        pcb::Item { id: Id(id), origin: None, net: None, kind: track }
    }

    fn wire(id: u64) -> sch::Item {
        sch::Item { id: Id(id), origin: None, style: Default::default(), kind: sch::Kind::Junction { at: pt(0, 0) } }
    }

    fn part() -> pcb::Component {
        let footprint = pcb::Footprint { name: "F".into(), description: String::new(), items: vec![pad(11)], bodies: vec![] };
        pcb::Component { id: Id(10), origin: None, designator: "R1".into(), placement: BoardPlacement::default(), footprint, params: vec![], unique_id: "U".into(), locked: false, part: "7".into() }
    }

    /// The fields of `full` that can be changed in `base` without a word. The structs below are
    /// written out without `..`, so that a new field stops the build here: give it a value that is
    /// not its default.
    fn unsaid<T: Serialize + DeserializeOwned>(base: &T, full: &T, but: &[&str], project: impl Fn(T) -> Project) -> Vec<String> {
        let (was, full) = (serde_json::to_value(base).unwrap(), serde_json::to_value(full).unwrap());
        let read = |v: &Value| project(serde_json::from_value(v.clone()).unwrap());
        assert_eq!(rows(&read(&was), &read(&was)).1, [""; 0]);
        let mut out = vec![];
        for (k, v) in full.as_object().unwrap().iter().filter(|(k, _)| !but.contains(&k.as_str())) {
            let mut now = was.clone();
            assert_ne!(now.get(k), Some(v), "{k} is the same in both");
            now[k] = v.clone();
            for (a, b) in [(&was, &now), (&now, &was)] {
                if rows(&read(a), &read(b)).1.is_empty() {
                    out.push(k.clone());
                }
            }
        }
        out
    }

    #[test]
    fn every_field_of_a_board_is_told_of() {
        let base = Board { id: Id(1), name: "B".into(), components: vec![part().into()], items: vec![pad(20).into()], ..Default::default() };
        let stack = pcb::LayerStack { layers: one(json!({"layer": null, "name": "Core", "kind": "dielectric", "thickness": 1})) };
        let full = Board {
            id: Id(1),
            name: "C".into(),
            file: "C.PcbDoc".into(),
            stack,
            stackup: Some(pcb::ChosenStackup { id: "x".into(), ..Default::default() }),
            mechanical_names: [(1, "Assembly".into())].into(),
            outline: vec![pcb::Edge::Line { a: pt(0, 0), b: pt(1, 0) }],
            cutouts: vec![vec![pcb::Edge::Line { a: pt(0, 0), b: pt(1, 0) }]],
            nets: one(json!({"name": "N"})),
            classes: one(json!({"name": "N", "nets": []})),
            component_classes: one(json!({"name": "N", "components": []})),
            pairs: one(json!({"name": "N", "positive": "P", "negative": "N"})),
            pair_classes: one(json!({"name": "N", "pairs": []})),
            pad_classes: one(json!({"name": "N", "pads": []})),
            polygon_classes: one(json!({"name": "N", "polygons": []})),
            schematic_constraints: pcb::SchematicConstraints { pairs: one(json!({"name": "N", "positive": "P", "negative": "N"})), members: vec![] },
            options: Some(pcb::BoardOptions { origin: pt(1, 1), ..Default::default() }),
            rules: vec![pcb::Rule::new(pcb::RuleKind::Clearance, "Clearance", 1)],
            components: vec![pcb::Component { id: Id(12), ..part() }.into()],
            items: vec![pad(21).into()],
            fab: Some(pcb::FabSpec::default()),
            arrays: one(json!({"id": 30, "child": "D", "at": pt(0, 0), "rows": 1, "cols": 1, "spacing": pt(1, 1)})),
            copied: Default::default(),
            unions: vec![pcb::Union { id: Id(31), members: vec![Id(10), Id(20)] }],
            tunings: vec![Tuning { id: Id(33), origin: None, settings: Default::default(), lanes: vec![] }],
            silk_over_mask: true,
            stripped: vec![pcb::Stripped { id: Id(20), pad: None, layers: vec![Layer::Copper(1)] }],
            keepout_kinds: vec![pcb::KeepOutKinds { id: Id(20), kinds: vec![pcb::KeptOut::Via], owner: pcb::KeepOutOwner::Board }],
            own_settings: vec![pcb::OwnSettings { id: Id(20) }],
            locked: vec![pcb::Locked { id: Id(20) }],
            shelved: vec![pad(22).into()],
            tables: vec![pcb::FabTable { id: Id(32), kind: pcb::TableKind::Drill, layer: Layer::Mechanical(1), at: pt(0, 0), height: 1 }],
            impedance: vec![ImpedanceProfile::default()],
            layer_pairs: vec![(2, 3)],
            imported: 1,
            not_held: vec!["w".into()],
        };
        // `file` is where it is saved. A design read by another importer is refused before this.
        assert_eq!(unsaid(&base, &full, &["id", "file", "imported"], |b| Project { boards: vec![b.into()], ..Default::default() }), [""; 0]);
    }

    #[test]
    fn every_field_of_a_sheet_is_told_of() {
        // An order is told of where it shows.
        let fill = |id| sch::Item { kind: sch::Kind::Shape(sch::Shape::Rect { a: pt(0, 0), b: pt(9, 9), width: 1, filled: true }), ..wire(id) };
        let base = Sheet { id: Id(1), name: "S".into(), items: vec![fill(20).into(), fill(21).into()], display_unit: Some(4), ..Default::default() };
        let full = Sheet {
            id: Id(1),
            name: "T".into(),
            file: "T.SchDoc".into(),
            size: Point { x: 1, y: 1 },
            items: vec![fill(21).into(), fill(20).into()],
            params: param(),
            template: "A".into(),
            system_font: sch::Font { size: 5, face: Default::default() },
            port_xrefs: true,
            frame: sch::SheetFrame { x_zones: 9, ..Default::default() },
            imported: 1,
            guides: vec![sch::Guide { vertical: true, at: 5 }],
            device_items: [(Id(20), sch::DeviceItem::default())].into(),
            display_unit: Some(1),
        };
        assert_eq!(unsaid(&base, &full, &["id", "file", "imported"], |s| Project { sheets: vec![s.into()], ..Default::default() }), [""; 0]);
    }

    #[test]
    fn every_field_of_an_object_is_told_of() {
        let mut footprint = part().footprint;
        footprint.description = "D".into();
        let full = pcb::Component { id: Id(10), origin: None, designator: "R2".into(), placement: BoardPlacement { at: pt(1, 1), ..Default::default() }, footprint, params: param(), unique_id: "V".into(), locked: true, part: "8".into() };
        assert_eq!(unsaid(&part(), &full, &["id"], |c| Project { boards: vec![Board { components: vec![c.into()], ..Default::default() }.into()], ..Default::default() }), [""; 0]);

        let nets: Vec<pcb::Net> = one(json!({"name": "N"}));
        let on = |shelf: bool| {
            let nets = nets.clone();
            move |i: pcb::Item| {
                let (items, shelved) = if shelf { (vec![], vec![i.into()]) } else { (vec![i.into()], vec![]) };
                Project { boards: vec![Board { items, shelved, nets: nets.clone(), ..Default::default() }.into()], ..Default::default() }
            }
        };
        let full = pcb::Item { id: Id(20), origin: None, net: Some(pcb::NetId(0)), kind: pcb::Kind::Fill { layer: Layer::Copper(0), a: pt(0, 0), b: pt(1, 1), angle: 0.0 } };
        for shelf in [false, true] {
            assert_eq!(unsaid(&pad(20), &full, &["id"], on(shelf)), [""; 0]);
        }

        let full = sch::Item { id: Id(20), origin: None, style: sch::Style { color: Some(1), ..Default::default() }, kind: sch::Kind::Junction { at: pt(1, 1) } };
        assert_eq!(unsaid(&wire(20), &full, &["id"], |i| Project { sheets: vec![Sheet { items: vec![i.into()], ..Default::default() }.into()], ..Default::default() }), [""; 0]);
    }

    #[test]
    fn every_field_of_a_project_is_told_of() {
        let full = Project {
            name: "P".into(),
            params: param(),
            sheets: vec![Sheet::default().into()],
            boards: vec![Board::default().into()],
            variants: vec![StoredVariant { name: "V".into(), ..Default::default() }],
            libraries: vec![LibraryPin { name: "L".into(), url: String::new(), rev: String::new(), path: String::new() }],
            harness_types: vec![sch::HarnessType { name: "H".into(), signals: vec![] }],
            // Never made here: an import works them out from the names on its sheets and board.
            net_names: vec![Default::default()],
            models: vec![Model::new(Id(40), "M".into(), vec![])].into(),
            // These nine are not in the `.ccprj`: a load keeps ours, and a picture shown on a
            // sheet is told of by the object that shows it.
            logo: Default::default(),
            logo_missing: false,
            unowned_kinds: vec![],
            images: Default::default(),
            change_orders: Default::default(),
            templates: Default::default(),
            stamp: Default::default(),
            doomed: Default::default(),
            left: Default::default(),
            next_id: 9,
            altium: Some(Default::default()),
            kicad: Some(Default::default()),
            font: pcb::TextFont::StrokeAltium,
        };
        assert_eq!(unsaid(&Project::default(), &full, &["next_id", "altium", "net_names"], |p| p), [""; 0]);
    }
}
