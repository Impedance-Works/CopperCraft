//! Edits of every kind picked at random, here and in Altium, with undo, saves and reopens between:
//! all that a design says is listed, and after each trip it says what each side made of it.

use super::*;
use super::chains::Random;
use coppercraft_model::sch::Kind;
use coppercraft_model::{Id, Project};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Everything a design says, each thing under a name that says what and where it is.
type Facts = BTreeMap<String, String>;

/// Numbers to about 10 um, further than a trip through Altium's files moves anything, and without
/// what is empty or an id.
fn plain(v: &Value) -> Value {
    match v {
        // What nothing says is what Altium's files say in so many words: its usual font and colours.
        Value::Object(m) => m.iter().filter(|(k, v)| !usual(k, v)).filter(|(k, v)| !(k.as_str() == "id" && v.is_number())).filter(|(k, _)| !["id", "origin", "model", "poured", "fill", "imported", "file", "unique_id"].contains(&k.as_str()) || k.as_str() == "fill" && !v["fill"].is_array()).map(|(k, v)| (k.clone(), plain(v))).filter(|(_, v)| !blank(v)).collect(),
        Value::Array(a) => a.iter().map(plain).collect(),
        Value::Number(n) if n.as_f64().unwrap().abs() > 1000.0 => json!((n.as_f64().unwrap() / 9973.0).round() as i64),
        Value::Number(n) if n.is_f64() => json!((n.as_f64().unwrap() * 100.0).round() as i64),
        v => v.clone(),
    }
}

fn usual(k: &str, v: &Value) -> bool {
    match k {
        "font" | "file_font" | "name_font" | "system_font" => v.to_string().contains("Times New Roman") || v["kind"] == "stroke_altium",
        "size" => v.as_i64().is_some_and(|n| (1_770_000..=1_800_000).contains(&n)),
        "color" => *v == json!(0),
        "style" => *v == json!("left_right") || v["border_color"] == json!(8_388_608) || v["align"] == "left",
        "mask" => v["expansion"].as_i64().is_some_and(|n| n < 60_000),
        "border" => *v == json!(true),
        "display_unit" | "frame" | "template" => true,
        _ => false,
    }
}

fn blank(v: &Value) -> bool {
    match v {
        Value::Null | Value::Bool(false) => true,
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(m) => m.is_empty(),
        _ => false,
    }
}

fn value(v: &impl serde::Serialize) -> Value {
    let mut v = plain(&serde_json::to_value(v).unwrap());
    // Which two corners a box is given by is no matter.
    fn box_of(v: &mut Value) {
        if v["shape"] != "line" && let [Some(a), Some(b)] = ["a", "b"].map(|k| v[k]["x"].as_i64().zip(v[k]["y"].as_i64())) {
            (v["a"], v["b"]) = (json!({"x": a.0.min(b.0), "y": a.1.min(b.1)}), json!({"x": a.0.max(b.0), "y": a.1.max(b.1)}));
        }
    }
    if v.is_object() {
        box_of(&mut v);
        v.as_object_mut().unwrap().values_mut().filter(|v| v.is_object()).for_each(box_of);
    }
    v
}

fn put(out: &mut Facts, name: String, v: Value) {
    let mut key = name.clone();
    let mut n = 2;
    while out.contains_key(&key) {
        key = format!("{name} #{n}");
        n += 1;
    }
    out.insert(key, v.to_string());
}

fn fields(out: &mut Facts, of: &str, v: &impl serde::Serialize, but: &[&str]) {
    for (k, v) in serde_json::to_value(v).unwrap().as_object().unwrap() {
        if usual(k, v) {
            continue;
        }
        let v = plain(v);
        if !but.contains(&k.as_str()) && !blank(&v) {
            put(out, format!("{of}: {k}"), v);
        }
    }
}

/// The parts that got another number, by the new one: those still in their places, and of the rest
/// the one that is left.
fn renames(was: &Facts, now: &Facts) -> BTreeMap<String, String> {
    let parts = |f: &Facts| f.keys().filter(|k| k.starts_with("part ") && k.split(' ').count() == 2).cloned().collect::<BTreeSet<_>>();
    let (was_parts, now_parts) = (parts(was), parts(now));
    let mut old: Vec<&String> = was_parts.difference(&now_parts).collect();
    let (mut out, mut rest) = (BTreeMap::new(), vec![]);
    for new in now_parts.difference(&was_parts) {
        let place = now.get(&format!("{new} place"));
        match old.iter().position(|o| was.get(&format!("{o} place")) == place) {
            Some(k) => _ = out.insert(new.clone(), old.remove(k).clone()),
            None => rest.push(new),
        }
    }
    if let ([old], [new]) = (&old[..], &rest[..]) {
        out.insert((*new).clone(), (*old).clone());
    }
    out
}

/// What `key`, of a part, was called before that part got another number.
fn renamed(was: &Facts, now: &Facts, key: &str) -> Option<String> {
    renames(was, now).into_iter().find_map(|(new, old)| key.strip_prefix(new.as_str()).filter(|k| k.starts_with(' ')).map(|k| format!("{old}{k}")))
}

/// The number that part `d` of `was` has in `now`.
fn new_number(was: &Facts, now: &Facts, d: &str) -> String {
    let key = renamed(now, was, &format!("part {d} place")).filter(|_| !now.contains_key(&format!("part {d}")));
    key.map_or_else(|| d.to_string(), |k| k[5..k.len() - 6].to_string())
}

/// What a variant says in `now`, with the number that each part had before.
fn variant_by(now: &Facts, was: &Facts, key: &str) -> Option<Vec<String>> {
    let lists: [Vec<String>; 2] = serde_json::from_str(now.get(key)?).unwrap();
    let old = |d: &str| renamed(was, now, &format!("part {d} place")).map_or_else(|| d.to_string(), |k| k[5..k.len() - 6].to_string());
    let mut out: Vec<String> = lists.iter().flatten().map(|x| x.split_once(' ').map_or_else(|| old(x), |(d, rest)| format!("{} {rest}", old(d)))).collect();
    out.sort();
    Some(out)
}

/// The names of the texts a part shows. One without a value is not drawn, and a part without a
/// list of them shows its designator and its comment.
fn shown(c: &coppercraft_model::sch::Component) -> Value {
    let param = |name: &str| coppercraft_model::param(&c.params, name).filter(|v| !v.is_empty());
    // A comment that a part does not have is drawn as its value.
    let comment = if param("Comment").is_some_and(|c| c != "=Value") { "Comment" } else { "Value" };
    let usual = || vec![("Designator", false), (comment, false)];
    let named = |n| if n == "Comment" { comment } else { n };
    let mut all = c.shown.as_ref().map_or_else(usual, |l| l.iter().map(|t| (named(t.name.as_str()), t.show_name)).collect());
    all.retain(|t| t.0 == "Designator" || param(t.0).is_some());
    all.sort();
    all.dedup();
    json!(all)
}

fn at(p: Option<coppercraft_model::geom::Point>) -> String {
    p.map_or_else(String::new, |p| format!("{} {}", (p.x as f64 / 9973.0).round(), (p.y as f64 / 9973.0).round()))
}

fn facts(p: &Project) -> Facts {
    let mut out = Facts::new();
    let names: HashMap<Id, String> = p.sheets.iter().flat_map(|s| &s.items).filter_map(|i| if let Kind::Component(c) = &i.kind { Some((i.id, c.designator.clone())) } else { None }).collect();
    let params = |v: &[coppercraft_model::Param]| {
        let mut v: Vec<_> = v.iter().filter(|p| !p.name.starts_with('_') && p.name != "Replaced").filter(|p| !(p.name == "ErcLevel.single_pin_net" && p.value == "No Report")).map(|p| format!("{}={}", p.name, p.value)).collect();
        v.sort();
        v
    };
    params(&p.params).into_iter().for_each(|x| put(&mut out, format!("project parameter {}", x.split('=').next().unwrap()), json!(x)));
    for v in &p.variants {
        let of = |r: &coppercraft_model::variant::PartRef| match r {
            coppercraft_model::variant::PartRef::Part { part, .. } => part.split('/').filter_map(|i| i.parse().ok()).filter_map(|i| names.get(&Id(i)).cloned()).collect::<Vec<_>>().join("/"),
            coppercraft_model::variant::PartRef::BoardPart { was, .. } => was.clone(),
            coppercraft_model::variant::PartRef::Name { name } | coppercraft_model::variant::PartRef::Legacy(name) => name.clone(),
        };
        let there = |d: &str| d.contains('/') || p.sch_components().any(|c| c.1.designator == d);
        let (mut not, mut other): (Vec<_>, Vec<_>) = (v.not_fitted.iter().map(of).collect(), v.overrides.iter().map(|(r, p)| format!("{} {}={}", of(r), p.name, p.value)).collect());
        // Of a part that was deleted from the sheets, nothing is left to say.
        not.retain(|x| there(x));
        other.retain(|x: &String| there(x.split(' ').next().unwrap()));
        not.sort();
        other.sort();
        // A part of a sheet and the one it left on the board can both be told by one name.
        not.dedup();
        put(&mut out, format!("variant {}", v.name), json!([not, other]));
    }
    fields(&mut out, "project", p, &["name", "params", "sheets", "boards", "variants", "libraries", "models", "next_id", "altium", "net_names"]);
    for s in &p.sheets {
        fields(&mut out, &format!("sheet {}", s.name), &**s, &["id", "name", "file", "items", "imported", "params"]);
        params(&s.params).into_iter().for_each(|x| put(&mut out, format!("sheet {} parameter {}", s.name, x.split('=').next().unwrap()), json!(x)));
        for i in &s.items {
            match &i.kind {
                Kind::Component(c) => {
                    let mut hidden: Vec<_> = c.symbol.pins.iter().filter(|p| p.hidden).map(|p| &p.number).collect();
                    hidden.sort();
                    let d = &c.designator;
                    put(&mut out, format!("part {d}"), json!([c.lib_ref, c.symbol.pins.len()]));
                    for (k, v) in [("place", value(&c.placement)), ("footprint", json!(c.footprints.first())), ("hidden", json!(hidden)), ("locked", json!(c.attrs.locked)), ("shown", shown(c))] {
                        put(&mut out, format!("part {d} {k}"), v);
                    }
                    params(&own_params(c).cloned().collect::<Vec<_>>()).into_iter().for_each(|x| put(&mut out, format!("part {d} parameter {}", x.split('=').next().unwrap()), json!(x)));
                }
                k => {
                    // Turned or mirrored, a mask is told by other corners of it.
                    let from = if let Kind::CompileMask { a, b } = k { Some(coppercraft_model::geom::Point { x: a.x.min(b.x), y: a.y.min(b.y) }) } else { k.anchor() };
                    put(&mut out, format!("{} on {} at {}", coppercraft_vcs::sch_object(k), s.name, at(from)), value(k));
                }
            }
        }
    }
    for b in &p.boards {
        let on = &b.name;
        fields(&mut out, &format!("board {on}"), &**b, &["id", "name", "file", "nets", "rules", "components", "items", "shelved", "imported", "not_held", "own_settings", "layer_pairs", "unions", "stripped", "classes", "component_classes", "pairs", "impedance"]);
        for r in &b.rules {
            // A field that is empty in the file says as much as none.
            let mut v = value(r);
            v.as_array_mut().unwrap().retain(|f| !f.as_str().unwrap().ends_with('='));
            put(&mut out, format!("rule {} on {on}", r.name()), v);
        }
        for (what, v) in [("class", value(&b.classes)), ("component class", value(&b.component_classes)), ("pair", value(&b.pairs)), ("impedance", value(&b.impedance))] {
            v.as_array().unwrap().iter().for_each(|c| put(&mut out, format!("{what} {} on {on}", c["name"].as_str().unwrap()), c.clone()));
        }
        let net = |i: &pcb::Item| {
            let (mut i, mut nets) = (i.clone(), vec![]);
            i.each_net(|n| nets.push(n.take().map(|n| b.nets[n.0 as usize].name.clone())));
            nets
        };
        for c in &b.components {
            let mut pads: Vec<_> = c.footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(format!("{} {:?}", p.name, net(i))) } else { None }).collect();
            pads.sort();
            for (k, v) in [("place", value(&c.placement)), ("locked", json!(c.locked)), ("footprint", json!([c.footprint.name, c.footprint.items.len()])), ("nets", json!(pads))] {
                put(&mut out, format!("{} on {on} {k}", c.designator), v);
            }
        }
        for i in b.items.iter().chain(&b.shelved) {
            let mut bare = (**i).clone();
            bare.each_net(|n| *n = None);
            if let pcb::Kind::Pour(p) = &mut bare.kind {
                p.fill = Default::default();
            }
            put(&mut out, format!("{} on {on} at {}", coppercraft_vcs::pcb_object(&i.kind), at(i.kind.anchor())), json!([net(i), value(&bare)]));
        }
    }
    out
}

/// What is not the same in `a` and `b`.
fn differ(a: &Facts, b: &Facts) -> BTreeSet<String> {
    a.keys().chain(b.keys()).filter(|k| a.get(*k) != b.get(*k)).cloned().collect()
}

fn told(a: &Facts, b: &Facts) -> String {
    differ(a, b).iter().map(|k| format!("\n  {k}\n    is  {}\n    not {}", a.get(k).map_or("nothing", |v| v), b.get(k).map_or("nothing", |v| v))).collect()
}

/// The parameters of a command that places something new, for the `n`th thing.
type Place = (&'static str, fn(i64) -> Value);

/// Where on a sheet and on a board the `n`th thing goes.
fn y(n: i64) -> String { mil(5000 + 300 * n) }
fn up(n: i64) -> String { mil(2000 + 60 * n) }

const PLACE: &[Place] = &[
    ("sch.place.part", |n| json!({"sheet": n % 2, "part": (["RES-0603", "CAP-0805", "LED-0603", "ATTINY85-20SU"][n as usize / 2 % 3]), "at": ["2000mil", y(n)], "designator": format!("X{n}"), "value": format!("{n}k")})),
    ("sch.place.net_label", |n| json!({"sheet": 0, "at": ["500mil", y(n)], "text": format!("N{n}")})),
    ("sch.place.wire", |n| json!({"sheet": 0, "points": [["500mil", y(n)], ["900mil", y(n)]]})),
    ("sch.place.port", |n| json!({"sheet": n % 2, "at": ["3000mil", y(n)], "io": "bidirectional", "name": format!("P{n}")})),
    ("sch.place.power_port", |n| json!({"sheet": 0, "at": ["500mil", y(n)], "net": "GND", "style": "power_ground"})),
    ("sch.place.bus", |n| json!({"sheet": 0, "points": [["4000mil", y(n)], ["4500mil", y(n)]]})),
    ("sch.place.bus_entry", |n| json!({"sheet": 0, "at": ["4600mil", y(n)], "dir": "down_right"})),
    ("sch.place.manual_junction", |n| json!({"sheet": 0, "at": ["4800mil", y(n)]})),
    ("sch.place.text", |n| json!({"sheet": 0, "at": ["5000mil", y(n)], "text": format!("Text {n}")})),
    ("sch.place.drawing_tools.line", |n| json!({"sheet": 0, "points": [["5500mil", y(n)], ["5700mil", y(n)]]})),
    ("sch.place.drawing_tools.rectangle", |n| json!({"sheet": 0, "a": ["5800mil", y(n)], "b": ["6000mil", y(n + 1)]})),
    ("sch.place.drawing_tools.text_frame", |n| json!({"sheet": 0, "a": ["6100mil", y(n)], "b": ["6500mil", y(n + 1)], "text": format!("Frame {n}")})),
    ("sch.place.drawing_tools.note", |n| json!({"sheet": 0, "a": ["6600mil", y(n)], "b": ["7000mil", y(n + 1)], "text": format!("Note {n}"), "author": "Sam"})),
    ("sch.place.drawing_tools.arc", |n| json!({"sheet": 0, "centre": ["7300mil", y(n)], "radius": "100mil", "start": 0, "end": 180})),
    ("sch.place.directives.parameter_set", |n| json!({"sheet": 0, "at": ["7500mil", y(n)], "params": {"ClassName": format!("C{n}")}})),
    ("sch.place.directives.compile_mask", |n| json!({"sheet": 0, "a": ["7800mil", y(n)], "b": ["8000mil", y(n + 1)]})),
    ("sch.place.sheet_symbol", |n| json!({"sheet": 0, "at": ["9000mil", y(3 * n)], "child_sheet": "Channel"})),
    ("sch.sheet.add", |n| json!({"name": format!("New{n}"), "size": "A4"})),
    ("sch.erc.set_level", |n| json!({"kind": "single_pin_net", "level": (["No Report", "Warning", "Error"][n as usize % 3])})),
    ("sch.erc.set_matrix", |n| json!({"a": "Output", "b": "Power", "level": (["No Report", "Warning", "Error"][n as usize % 3])})),
    ("sch.set_net_naming", |n| json!({"power_ports_first": n % 2 == 0, "sheet_numbers": n % 3 == 0})),
    ("sch.sheet.set", |n| json!({"sheet": n % 2, "title": format!("Title {n}")})),
    ("sch.sheet.set", |n| json!({"sheet": n % 2, "size": (["A4", "A3", "A2"][n as usize % 3])})),
    ("project.variant.add", |n| json!({"name": format!("V{n}")})),
    ("pcb.place.via", |n| json!({"board": 0, "at": ["100mil", up(n)], "diameter": "24mil", "hole": "12mil"})),
    ("pcb.place.pad", |n| json!({"board": 0, "at": ["300mil", up(n)], "hole": "0.8mm", "name": format!("T{n}"), "shape": "round", "size": ["1.2mm", "1.2mm"]})),
    ("pcb.place.line", |n| json!({"board": 0, "layer": 0, "points": [["500mil", up(n)], ["600mil", up(n)]], "width": "10mil"})),
    ("pcb.place.arc", |n| json!({"board": 0, "centre": ["800mil", up(n)], "start": 0, "end": 180, "layer": "top_silk", "radius": "20mil", "width": "0.2mm"})),
    ("pcb.place.fill", |n| json!({"board": 0, "a": ["1000mil", up(n)], "b": ["1100mil", mil(2030 + 60 * n)], "layer": "top"})),
    ("pcb.place.text", |n| json!({"board": 0, "at": ["1200mil", up(n)], "height": "1mm", "layer": "top_silk", "text": format!("B{n}")})),
    ("pcb.place.region", |n| json!({"board": 0, "kind": "copper", "layer": "top", "points": [["1500mil", up(n)], ["1600mil", up(n)], ["1600mil", mil(2030 + 60 * n)]]})),
    ("pcb.place.keepout", |n| json!({"board": 0, "a": ["1700mil", up(n)], "b": ["1800mil", mil(2030 + 60 * n)], "layer": "top"})),
    ("pcb.pour.add", |n| json!({"board": 0, "layer": "bottom", "net": "GND", "points": [["2000mil", up(3 * n)], ["2300mil", up(3 * n)], ["2300mil", up(3 * n + 2)], ["2000mil", up(3 * n + 2)]]})),
    ("pcb.board.cutout", |n| json!({"board": 0, "points": [["400mil", up(3 * n)], ["450mil", up(3 * n)], ["450mil", up(3 * n + 2)], ["400mil", up(3 * n + 2)]]})),
    ("rules.set", |n| json!({"board": 0, "kind": "Clearance", "name": format!("Gap{n}"), "scope1": "InNet('GND')", "scope2": "All", "values": {"GAP": format!("0.{}mm", 1 + n % 8)}})),
    ("pcb.class.set", |n| json!({"board": 0, "name": format!("K{n}"), "nets": ["SCK"]})),
    ("pcb.component_class.set", |n| json!({"board": 0, "name": format!("KC{n}"), "components": ["R1"]})),
    ("pcb.diff_pair.set", |n| json!({"board": 0, "name": format!("D{n}"), "positive": "SCK", "negative": "CLK"})),
    ("pcb.stackup.layer", |n| json!({"board": 0, "layer": 1, "thickness": format!("1.{}mm", 1 + n % 8)})),
    ("pcb.outline.rect", |n| json!({"board": 0, "a": [0, 0], "b": [format!("{}mm", 60 + n % 9), "40mm"]})),
];

/// One edit, the `n`th, of nothing in `busy`. Says what it was; None when it was refused or there
/// is nothing to do it to.
fn edit_at_random(s: &mut Session, r: &mut Random, n: i64) -> Option<String> {
    let place = |s: &mut Session, id: &str, p: Value| s.run(id, p.clone()).ok().map(|_| format!("{id} {p}"));
    if r.below(3) == 0 {
        let (id, p) = PLACE[r.below(PLACE.len())];
        return place(s, id, p(n));
    }
    // Something that is there.
    let mut items = vec![];
    let mut parts = vec![];
    for (k, sh) in s.project.sheets.iter().enumerate() {
        items.extend(sh.items.iter().map(|i| (json!({"in": "sheet", "sheet": k, "id": i.id}), coppercraft_vcs::sch_object(&i.kind))));
        parts.extend(sh.items.iter().filter_map(|i| if let Kind::Component(c) = &i.kind { Some(c.designator.clone()) } else { None }));
    }
    let on_sheets = items.len();
    if let Some(b) = s.project.boards.first() {
        items.extend(b.items.iter().map(|i| (json!({"in": "board", "board": 0, "id": i.id}), coppercraft_vcs::pcb_object(&i.kind))));
    }
    let on_board: Vec<String> = s.project.boards.first().map(|b| b.components.iter().map(|c| c.designator.clone()).collect()).unwrap_or_default();
    let d = r.one(&parts)?;
    let variant = s.project.variants.first().map(|v| v.name.clone());
    let k = r.below(items.len());
    let (item, what) = items[k].clone();
    let (id, p) = match r.below(20) {
        0 | 1 => ("edit.delete", json!({"items": [item]})),
        2 | 3 => ("edit.move", json!({"dx": "100mil", "dy": 0, "items": [item]})),
        4 => ("edit.rotate", json!({"angle": 90, "items": [item]})),
        5 => ("edit.mirror", json!({"axis": "x", "items": [item]})),
        6 => ("sch.set_param", json!({"designator": d, "name": "Value", "value": format!("{n}M")})),
        7 => ("sch.component.set_param", json!({"designator": d, "name": "Tolerance", "value": format!("{n}%"), "visible": n % 2 == 0})),
        8 => ("sch.component.remove_param", json!({"designator": d, "name": "Tolerance"})),
        9 => ("sch.set_param", json!({"designator": d, "name": "Designator", "value": format!("Y{n}")})),
        10 => ("sch.component.set_pin", json!({"designator": d, "pin": "1", "hidden": n % 2 == 0})),
        11 => ("sch.component.replace", json!({"designator": d, "part": (["RES-0603", "RES-0805", "RES-1206"][n as usize % 3]), "connections": "leave"})),
        12 => ("project.variant.fit", json!({"designators": [d], "fitted": false, "variant": variant?})),
        13 => ("project.variant.set_param", json!({"designator": d, "name": "Value", "value": format!("{n}R"), "variant": variant?})),
        14 => ("pcb.component.set", json!({"board": 0, "designator": r.one(&on_board)?, "x": mil(100 * (n % 20)), "y": up(n), "rotation": 90 * (n % 4)})),
        15 => ("pcb.component.set", json!({"board": 0, "designator": r.one(&on_board)?, "locked": n % 2 == 0})),
        16 => ("pcb.component.place", json!({"board": 0, "designator": r.one(&on_board)?, "at": [mil(100 * (n % 20)), up(n)], "bottom": n % 2 == 0})),
        _ if k < on_sheets => {
            let (name, v) = match what {
                "net_label" | "text" | "text_frame" => ("text", json!(format!("S{n}"))),
                "power_port" => ("net", json!(format!("S{n}"))),
                "port" | "sheet_symbol" => ("name", json!(format!("S{n}"))),
                _ => ("locked", json!(true)),
            };
            ("sch.set_property", json!({"sheet": item["sheet"], "id": item["id"], "name": name, "value": v}))
        }
        _ => {
            let set = match what {
                "track" | "arc" => json!({"width": format!("0.{}mm", 2 + n % 7)}),
                "via" => json!({"diameter": format!("0.{}mm", 5 + n % 5), "mask": (["covered", "open"][n as usize % 2])}),
                "pad" => json!({"size": [format!("1.{}mm", 1 + n % 8), "1.5mm"]}),
                _ => json!({"net": "SCK"}),
            };
            let mut p = json!({"items": [item]});
            p.as_object_mut().unwrap().extend(set.as_object().unwrap().clone());
            ("pcb.items.set", p)
        }
    };
    place(s, id, p).map(|p| format!("{p} ({what})"))
}

struct Trip {
    s: Session,
    dir: PathBuf,
    r: Random,
    n: i64,
    /// Whether the board is updated from the sheets before each export.
    update: bool,
    log: Vec<String>,
}

impl Trip {
    fn new(seed: u64, update: bool, lost: bool) -> Trip {
        let (mut s, dir) = drawn(&format!("wide-{update}-{lost}-{seed}"));
        run(&mut s, "project.variant.add", json!({"name": "Lite"}));
        imported(&mut s, &dir);
        Trip { s: opened(&dir), dir, r: Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15)), n: 0, update, log: vec![] }
    }

    fn edits(&mut self, times: usize) {
        for _ in 0..times {
            self.n += 1;
            let (was, before) = (facts(&self.s.project), self.s.project.clone());
            let Some(said) = edit_at_random(&mut self.s, &mut self.r, self.n) else { continue };
            self.log.push(said);
            // An edit that changes nothing is no step to undo.
            if self.r.below(8) == 0 && self.s.project != before {
                let now = facts(&self.s.project);
                run(&mut self.s, "edit.undo", json!({}));
                assert_eq!(told(&facts(&self.s.project), &was), "", "undone");
                self.log.push("undone".into());
                if self.r.below(2) == 0 {
                    run(&mut self.s, "edit.redo", json!({}));
                    assert_eq!(told(&facts(&self.s.project), &now), "", "done again");
                    self.log.push("done again".into());
                }
            }
        }
    }

    /// Saved, closed and opened again.
    fn reopen(&mut self) {
        let file = self.dir.join("cc/S.ccprj");
        let was = facts(&self.s.project);
        run(&mut self.s, "project.save", json!({"path": file, "overwrite": true}));
        let mut s = coppercraft_engine::session();
        s.altium_originals = Some(self.dir.join("kept"));
        run(&mut s, "project.open", json!({"path": file}));
        self.log.push("saved and opened".into());
        assert_eq!(told(&facts(&s.project), &was), "", "opened again");
        self.s = s;
    }

    /// The design in the files where Altium has them.
    fn files(&self) -> Session {
        let mut s = coppercraft_engine::session();
        run(&mut s, "project.import_altium", json!({"path": self.dir.join("altium/S.PrjPcb")}));
        s
    }

    fn send(&mut self) {
        // Refused, for one, when a part has no number: then the board stays behind.
        if self.update {
            _ = self.s.run(UPDATE, json!({}));
        }
        let ours = facts(&self.s.project);
        let theirs = self.files();
        let (back, warnings) = sent_back(&mut self.s, &self.dir);
        assert_eq!(told(&facts(&self.s.project), &ours), "", "an export changes nothing here");
        let back = facts(&back.project);
        // One warning must have both: what it is, and what of it.
        let words = |k: &str| -> [String; 2] {
            let k = k.to_lowercase().replace('_', " ");
            if let Some(name) = k.strip_prefix("project parameter ") {
                let name = if name == "ercmatrix" { "connection matrix" } else { name };
                return [name.rsplit('.').next().unwrap().into(), String::new()];
            }
            let mut w = k.split(' ');
            let (kind, name) = (w.next().unwrap(), w.next().unwrap_or_default());
            match kind {
                "part" => [name.into(), match w.next().unwrap_or_default() { "parameter" => "parameter", "shown" => "text", "place" => "", "locked" => "lock", x => x }.into()],
                "board" | "sheet" if k.contains(": ") => [name.trim_end_matches(':').into(), k.rsplit(": ").next().unwrap().into()],
                "text" if !k.starts_with("text on board ") => ["text \"".into(), "justification".into()],
                "text" => ["net of text".into(), String::new()],
                "rule" | "class" | "variant" => [name.into(), String::new()],
                _ => [kind.trim_end_matches(':').into(), String::new()],
            }
        };
        let list: Vec<String> = serde_json::from_str::<Vec<String>>(&warnings).unwrap().iter().map(|w| w.to_lowercase().replace('_', " ")).collect();
        // One value of a sheet that is used twice can be written for each of the two.
        let [back, ours] = [back, ours].map(|mut f| {
            for v in f.iter_mut().filter(|(k, _)| k.starts_with("variant ")).map(|x| x.1) {
                let mut lists: [Vec<String>; 2] = serde_json::from_str(v).unwrap();
                lists.iter_mut().for_each(Vec::dedup);
                *v = json!(lists).to_string();
            }
            f
        });
        let unsaid: Vec<String> = differ(&back, &ours).into_iter().filter(|k| { let w = words(k); !list.iter().any(|l| w.iter().all(|w| l.contains(w.as_str()))) }).collect();
        // Without sheet symbols the file spells out what Automatic is here.
        let scope = format!("NetIdentifierScope={}", coppercraft_connect::effective_scope(&self.s.project).name());
        let unsaid: Vec<String> = unsaid.into_iter().filter(|k| k != "project parameter NetIdentifierScope" || back.get(k) != Some(&json!(scope).to_string())).collect();
        let only = |f: &Facts| f.iter().filter(|(k, _)| unsaid.contains(k)).map(|(k, v)| (k.clone(), v.clone())).collect::<Facts>();
        assert_eq!(told(&only(&back), &only(&ours)), "", "in the files, and not said; {warnings}");
        _ = theirs;
        over_the_originals(&self.dir);
        self.log.push("sent".into());
    }

    /// Some edits in Altium. Gives what they made of the files.
    fn in_altium(&mut self, times: usize) -> (Facts, Facts) {
        let mut a = self.files();
        let was = facts(&a.project);
        for _ in 0..times {
            self.n += 1;
            if let Some(said) = edit_at_random(&mut a, &mut self.r, self.n) {
                self.log.push(format!("in Altium: {said}"));
            }
        }
        let out = self.dir.join("edited");
        _ = std::fs::remove_dir_all(&out);
        run(&mut a, "export.altium", json!({"dir": out}));
        for f in std::fs::read_dir(&out).unwrap().map(|f| f.unwrap().path()) {
            std::fs::copy(&f, self.dir.join("altium").join(f.file_name().unwrap())).unwrap();
        }
        (was, facts(&self.files().project))
    }

    fn reload(&mut self, (was, now): (Facts, Facts)) {
        if run(&mut self.s, "project.altium_changes", json!({}))["state"] != "changed" {
            return;
        }
        // A document that is byte for byte as it was imported was not taken from the export, for
        // all that can be told. No Altium saves one like that.
        let link = self.s.project.altium.clone().unwrap();
        let as_imported = |dir: &str, f: &str| std::fs::read(self.dir.join(dir).join(f)).is_ok_and(|b| link.files.get(f) == Some(&coppercraft_model::file::sha256_hex(&b)));
        if link.files.keys().any(|f| as_imported("altium", f) && !as_imported("out", f)) {
            self.log.push("one is as it was imported".into());
            run(&mut self.s, "project.reload_altium", json!({"keep": false}));
            assert_eq!(told(&facts(&self.s.project), &now), "", "Altium's version");
            return;
        }
        // A colleague opens the design on a computer that does not know what was sent.
        let elsewhere = self.r.below(10) == 0;
        if elsewhere {
            _ = std::fs::remove_dir_all(self.dir.join("kept"));
            self.log.push("on another computer".into());
        }
        let ours = facts(&self.s.project);
        let before = self.s.project.clone();
        let mut r = self.s.run("project.reload_altium", json!({"keep": true}));
        if r.as_ref().is_err_and(|e| e.to_string().contains("from_export")) {
            r = self.s.run("project.reload_altium", json!({"keep": true, "from_export": true}));
        }
        // What was removed there and may never have been there is kept and named.
        if r.as_ref().is_ok_and(|r| r["warnings"].to_string().contains("from_export")) {
            self.log.push(format!("said {}", r.unwrap()["warnings"]));
            run(&mut self.s, "edit.undo", json!({}));
            r = self.s.run("project.reload_altium", json!({"keep": true, "from_export": true}));
        }
        // What an export could not write is still a change here.
        let (there, here) = (differ(&was, &now), differ(&was, &ours));
        if let Err(e) = r {
            assert!(self.s.project == before, "refused, and not as it was");
            let e = e.to_string();
            assert!(!e.contains("This is a fault"), "{e}");
            assert!(elsewhere || !here.is_empty() && !there.is_empty(), "refused with changes on one side ({there:?}): {e}");
            // Both changed one thing. Altium's stands.
            self.log.push(format!("refused: {e}"));
            run(&mut self.s, "project.reload_altium", json!({"keep": false}));
            assert_eq!(told(&facts(&self.s.project), &now), "", "Altium's version");
            return;
        }
        // What both changed is one of the refusals above.
        // A part that is gone there, or has another number, took its lock along, and both can say
        // the same of one that has another number on one side.
        let same = |k: &str| k.ends_with(" locked") && !now.contains_key(k) || k.starts_with("variant ") && variant_by(&now, &was, k) == variant_by(&ours, &was, k);
        // A variant that only calls a part by its new number is as it was.
        let only_renamed = |f: &Facts, k: &str| k.starts_with("variant ") && f.contains_key(k) && variant_by(f, &was, k) == variant_by(&was, &was, k);
        // What was saved here after the import and taken away again before the export leaves a file
        // as it was imported. Nothing says that it came from the export, so what was saved stays.
        let same_file = [before.clone(), self.files().project].map(|mut p| {
            p.sheets.retain(|s| as_imported("altium", &s.file));
            p.boards.retain(|b| as_imported("altium", &b.file));
            facts(&Project { sheets: p.sheets, boards: p.boards, ..Default::default() })
        });
        let there: BTreeSet<String> = there.into_iter().filter(|k| !only_renamed(&now, k) && !same_file.iter().any(|f| f.contains_key(k))).collect();
        // A text turned here in a way that the file cannot hold, and removed there: that is said.
        let said = r.as_ref().map_or(String::new(), |r| r["loaded"].to_string());
        let loaded = said.clone();
        let removed = |k: &str| k.starts_with("text on ") && !now.contains_key(k) && said.contains("\\\" removed from ");
        let both: Vec<_> = there.iter().filter(|k| here.contains(*k) && !removed(k) && !only_renamed(&ours, k) && now.get(*k) != ours.get(*k) && !same(k)).collect();
        assert_eq!(both, Vec::<&String>::new(), "changed on both sides, and Altium's stands without a word");
        let mut want = ours.clone();
        for k in &there {
            match now.get(k) {
                Some(v) => {
                    // Of a part with a new number in Altium, what is otherwise here stays.
                    let own = renamed(&was, &now, k).filter(|old| was.get(old) == Some(v)).and_then(|old| ours.get(&old));
                    want.insert(k.clone(), own.unwrap_or(v).clone());
                }
                None => _ = want.remove(k),
            }
        }
        // With a part that was deleted there goes what a variant says of it here, and not there.
        let gone: Vec<String> = there.iter().filter(|k| k.starts_with("part ") && k.split(' ').count() == 2 && !now.contains_key(*k)).map(|k| k[5..].to_string()).filter(|d| new_number(&was, &now, d) == *d).collect();
        for (k, v) in want.iter_mut().filter(|(k, _)| k.starts_with("variant ")) {
            let stays: [Vec<String>; 2] = now.get(k).map_or_else(Default::default, |v| serde_json::from_str(v).unwrap());
            let mut lists: [Vec<String>; 2] = serde_json::from_str(v).unwrap();
            lists.iter_mut().for_each(|l| l.retain(|x| stays.iter().any(|l| l.contains(x)) || !gone.iter().any(|g| x.split(' ').next() == Some(g))));
            *v = json!(lists).to_string();
        }
        // A part that got another number on one side has it on the other too.
        let new = |d: &str| new_number(&was, &now, &new_number(&was, &ours, d));
        for v in want.iter_mut().filter(|(k, _)| k.starts_with("variant ")).map(|x| x.1) {
            let mut lists: [Vec<String>; 2] = serde_json::from_str(v).unwrap();
            for l in &mut lists {
                l.iter_mut().for_each(|x| *x = x.split_once(' ').map_or_else(|| new(x), |(d, rest)| format!("{} {rest}", new(d))));
                l.sort();
            }
            // Two of one name with one value are two parts: see `facts` for the first list.
            lists[0].dedup();
            *v = json!(lists).to_string();
        }
        let is = facts(&self.s.project);
        // A design that says nothing of the scope has the one that follows from its sheets, which an
        // export writes down.
        let scope = json!(format!("NetIdentifierScope={}", coppercraft_connect::effective_scope(&self.s.project).name())).to_string();
        if !is.contains_key("project parameter NetIdentifierScope") && want.get("project parameter NetIdentifierScope") == Some(&scope) {
            want.remove("project parameter NetIdentifierScope");
        }
        // A rule more or less on each side: the priorities are those of the two together.
        let (mut said, all) = (is.clone(), |f: &Facts| f.keys().filter(|k| k.starts_with("rule ")).cloned().collect::<BTreeSet<_>>());
        if all(&was) != all(&now) && all(&was) != all(&ours) {
            for (_, v) in said.iter_mut().chain(&mut want).filter(|(k, _)| k.starts_with("rule ")) {
                let mut words: Vec<String> = serde_json::from_str(v).unwrap();
                words.retain(|w| !w.starts_with("PRIORITY="));
                *v = json!(words).to_string();
            }
        }
        // A computer that did not send it cannot tell a deletion here from work that was never saved,
        // when nothing else of that export is left. It is back then, and that is said.
        for (k, v) in is.iter().filter(|(k, _)| elsewhere && was.contains_key(*k) && !ours.contains_key(*k) && !want.contains_key(*k)) {
            assert!(loaded.contains(" added on "), "{k} is back, and not said: {loaded}");
            said.remove(k);
            self.log.push(format!("{k} is back: {v}"));
        }
        assert_eq!(told(&said, &want), "", "loaded again");
        self.log.push("loaded again".into());
        if self.r.below(3) == 0 {
            run(&mut self.s, "edit.undo", json!({}));
            assert_eq!(told(&facts(&self.s.project), &ours), "", "the load undone");
            run(&mut self.s, "edit.redo", json!({}));
            assert_eq!(told(&facts(&self.s.project), &is), "", "loaded again once more");
        }
    }

    /// A round in which what is sent is lost here, as the design is closed without a save.
    fn lost_round(&mut self, k: usize) {
        self.log.push(format!("-- round {k}, not saved"));
        let times = self.r.below(4);
        self.edits(times);
        self.reopen();
        // The saved design as Altium's files would have it.
        let mut saved = coppercraft_engine::session();
        saved.project = self.s.project.clone();
        let was = facts(&sent_back(&mut saved, &self.dir).0.project);
        let times = 1 + self.r.below(5);
        self.edits(times);
        self.send();
        let mut s = coppercraft_engine::session();
        s.altium_originals = Some(self.dir.join("kept"));
        run(&mut s, "project.open", json!({"path": self.dir.join("cc/S.ccprj")}));
        self.s = s;
        self.log.push("closed without a save".into());
        let times = self.r.below(3);
        let (_, now) = self.in_altium(times);
        self.reload((was, now));
    }

    fn round(&mut self, k: usize) {
        self.log.push(format!("-- round {k}"));
        let times = 1 + self.r.below(5);
        self.edits(times);
        if self.r.below(3) == 0 {
            self.reopen();
        }
        self.send();
        let times = self.r.below(4);
        let theirs = self.in_altium(times);
        let times = self.r.below(3);
        self.edits(times);
        if self.r.below(3) == 0 {
            self.reopen();
        }
        self.reload(theirs);
        if self.r.below(3) == 0 {
            self.reopen();
        }
    }
}

impl Drop for Trip {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("{}: {:#?}", self.dir.display(), self.log);
        }
        _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn trips(seeds: impl IntoIterator<Item = u64>, rounds: usize, update: bool, lost: bool) {
    let seeds = std::sync::Mutex::new(seeds.into_iter().collect::<Vec<_>>());
    let bad = std::sync::Mutex::new(vec![]);
    std::thread::scope(|t| for _ in 0..8 {
        t.spawn(|| while let Some(seed) = { seeds.lock().unwrap().pop() } {
            let done = std::panic::catch_unwind(|| {
                let mut c = Trip::new(seed, update, lost);
                (1..=rounds).for_each(|k| if lost && k % 2 == 1 { c.lost_round(k) } else { c.round(k) });
            });
            if done.is_err() {
                bad.lock().unwrap().push(seed);
            }
        });
    });
    let mut bad = bad.into_inner().unwrap();
    bad.sort();
    assert_eq!(bad, [0; 0], "seeds that failed");
}

/// Seeds that found a fault once, and some more.
const FOUND: [u64; 42] = [31, 33, 44, 125, 138, 187, 191, 209, 213, 252, 253, 274, 287, 292, 309, 311, 312, 362, 377, 426, 427, 584, 613, 630, 794, 833, 912, 944, 1310, 1354, 1877, 2243, 2270, 3546, 4156, 4167, 4348, 4731, 5058, 6740, 7042, 7145];

#[test]
fn no_trip_loses_anything() {
    trips((1..=10).chain(FOUND), 4, true, false);
}

/// The same when the board is not updated before the files are sent.
#[test]
fn no_trip_loses_anything_with_a_board_left_behind() {
    trips((1..=8).chain([24, 169, 4411, 4519, 5562]), 4, false, false);
}

/// Seeds of the next test that found a fault once.
const LOST: [u64; 48] = [26, 54, 57, 72, 111, 159, 178, 182, 201, 221, 240, 264, 284, 298, 307, 312, 343, 383, 391, 462, 806, 1048, 1124, 1518, 1766, 1944, 2229, 2494, 2859, 2908, 3024, 3056, 3058, 3303, 3382, 3387, 3468, 3535, 3688, 4346, 5106, 5312, 6099, 6293, 6455, 6879, 7042, 7145];

/// The same when every other time what was sent is not saved here: it is Altium's then.
#[test]
fn no_trip_loses_what_was_not_saved_here() {
    trips((1..=6).chain(LOST), 4, true, true);
}
