//! Net and component classes (Design > Classes) and the PCB Filter: select board objects with a
//! rule query.

use super::board_mut;
use crate::{Command, Error, Sel, params};
use coppercraft_model::{Project, Shared};
use coppercraft_drc::ItemRef;
use coppercraft_model::pcb;
use coppercraft_model::rules::query::{rename_component_class, rename_net_class};
use coppercraft_model::rules::{Query, RuleKind};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_CLASS_SET, &PCB_CLASS_DELETE, &PCB_COMPONENT_CLASS_SET, &PCB_COMPONENT_CLASS_DELETE, &PCB_SELECT_QUERY]
}

fn describe(b: &pcb::Board) -> Value {
    json!({"classes": b.classes.iter().map(|c| json!({"name": c.name, "nets": c.nets})).collect::<Vec<_>>()})
}

cmd!(PCB_CLASS_SET, "pcb.class.set", "Net Class", "Create net class `name` or change it: `nets` replaces its nets, `add` and `remove` change some, `rename` gives it a new name. Rules use a class with InNetClass('Power'), so a wider track or bigger clearance can cover every net in it. Nets must be on the board (Update PCB first). With only `board` it lists the classes.", edits: true,
    example: json!({"board": 0, "name": "Power", "nets": ["GND", "VCC"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, name: Option<String>, nets: Option<Vec<String>>, #[serde(default)] add: Vec<String>, #[serde(default)] remove: Vec<String>, rename: Option<String> }
        let a: A = params("pcb.class.set", v)?;
        let b = board_mut(s, a.board)?;
        let Some(name) = a.name.map(|n| n.trim().to_string()) else { return Ok(describe(b)) };
        if name.is_empty() {
            return Err(Error::Refused("a net class needs a name, such as \"Power\"".into()));
        }
        not_built_in(&name, &ALL_NETS)?;
        for n in a.nets.iter().flatten().chain(&a.add) {
            if b.net(n).is_none() {
                return Err(Error::Refused(format!("the board has no net {n} (Design > Update PCB brings the schematic's nets across)")));
            }
        }
        let i = match b.classes.iter().position(|c| c.name.eq_ignore_ascii_case(&name)) {
            Some(i) => i,
            None => {
                b.classes.push(pcb::NetClass { name: name.clone(), nets: vec![] });
                b.classes.len() - 1
            }
        };
        let original_name = b.classes[i].name.clone();
        let replace = a.nets.is_some() || a.rename.is_some();
        let mut new_class = None;
        if let Some(r) = a.rename.map(|r| r.trim().to_string()) {
            let to = new_name(&name, r, &ALL_NETS, b.classes.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, c)| c.name.as_str()))?;
            b.classes[i].name = to.clone();
            new_class = Some(to);
        }
        if let Some(to) = new_class {
            for rule in &mut b.rules {
                if let Some(q) = rename_net_class(rule.scope1(), &original_name, &to) { rule.set_scope1(&q) }
                if let Some(q) = rename_net_class(rule.scope2(), &original_name, &to) { rule.set_scope2(&q) }
            }
        }
        let c = &mut b.classes[i];
        change(&mut c.nets, a.nets, &a.add, &a.remove);
        c.nets.sort(); // net classes stay sorted, as they always were
        if let Some(owned) = b.schematic_constraints.members.iter_mut().find(|owned| owned.name == original_name) {
            owned.nets.retain(|n| !replace && !a.add.contains(n) && !a.remove.contains(n));
        }
        b.schematic_constraints.members.retain(|owned| !owned.nets.is_empty());
        Ok(json!({"name": c.name, "nets": c.nets}))
    });

cmd!(PCB_CLASS_DELETE, "pcb.class.delete", "Delete Net Class", "Delete net class `name`. Its nets stay; rules that name the class stop matching them, so pcb.drc may report rules with an empty scope.", edits: true,
    example: json!({"board": 0, "name": "Power"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, name: String }
        let a: A = params("pcb.class.delete", v)?;
        let b = board_mut(s, a.board)?;
        remove_class(&mut b.classes, &a.name, "net", |c| &c.name)?;
        b.schematic_constraints.members.retain(|c| !c.name.eq_ignore_ascii_case(&a.name));
        Ok(describe(b))
    });

/// The classes Altium keeps itself: every net, and every part, by side and by whether it is
/// inside the board shape. Its files hold the last four as classes with members.
const ALL_NETS: [&str; 1] = ["All Nets"];
const ALTIUMS_OWN: [&str; 5] = ["All Components", "Top Side Components", "Bottom Side Components", "Inside Board Components", "Outside Board Components"];

/// Refuse `name` for a class made or renamed here when it is one of the `built_in` ones.
fn not_built_in(name: &str, built_in: &[&str]) -> Result<(), Error> {
    match built_in.iter().find(|b| b.eq_ignore_ascii_case(name)) {
        Some(b) => Err(Error::Refused(format!("\"{b}\" is built in: its members are worked out, not set (Altium keeps this class itself); pick another name"))),
        None => Ok(()),
    }
}

/// The name `rename` asks for class `name`, refused when it is empty, built in or one of
/// `others` has it.
fn new_name<'a>(name: &str, rename: String, built_in: &[&str], mut others: impl Iterator<Item = &'a str>) -> Result<String, Error> {
    not_built_in(&rename, built_in)?;
    if rename.is_empty() || others.any(|o| o.eq_ignore_ascii_case(&rename)) {
        return Err(Error::Refused(format!("cannot rename {name} to \"{rename}\": the name is empty or another class has it")));
    }
    Ok(rename)
}

/// Drop the class called `name` (a "net" or "component" class), or refuse naming the ones there are.
fn remove_class<T>(classes: &mut Vec<T>, name: &str, what: &str, name_of: impl Fn(&T) -> &String) -> Result<(), Error> {
    let before = classes.len();
    classes.retain(|c| !name_of(c).eq_ignore_ascii_case(name));
    if classes.len() == before {
        let have: Vec<&str> = classes.iter().map(|c| name_of(c).as_str()).collect();
        return Err(Error::Refused(format!("no {what} class {name} (the board has: {})", if have.is_empty() { "none".into() } else { have.join(", ") })));
    }
    Ok(())
}

/// Change a class's members: `all` replaces them, then `add` and `remove` change some. The
/// members that stay keep their order and new ones go on the end, each once, so a class from an
/// Altium file is written back changed as little as can be.
fn change(members: &mut Vec<String>, all: Option<Vec<String>>, add: &[String], remove: &[String]) {
    let had = std::mem::take(members);
    for m in all.unwrap_or(had).into_iter().chain(add.iter().cloned()) {
        if !remove.contains(&m) && !members.contains(&m) {
            members.push(m);
        }
    }
}

fn describe_parts(b: &pcb::Board) -> Value {
    json!({"classes": b.component_classes.iter().map(|c| json!({"name": c.name, "components": c.components})).collect::<Vec<_>>()})
}

/// After an edit, keep each board's component and pad classes on their parts, and its polygon
/// classes on their pours: a renamed one stays in its classes and a deleted one leaves them. Then
/// the impedance rules', the variants' and the split planes' own upkeep.
pub(crate) fn after_edit(before: &Project, after: &mut Project, result: &mut Value) {
    let names = |b: &pcb::Board| b.components.iter().map(|c| (c.id, c.designator.clone())).collect::<Vec<_>>();
    for b in &mut after.boards {
        let Some(old) = before.boards.iter().find(|o| o.id == b.id) else { continue };
        if Shared::same(b, old) {
            continue;
        }
        if !b.pad_classes.is_empty() || (!b.component_classes.is_empty() && names(b) != names(old)) {
            b.follow_components(old);
        }
        if !b.polygon_classes.is_empty() && b.polygon_names() != old.polygon_names() {
            b.follow_polygons(old);
        }
    }
    super::impedance::after_edit(before, after, result);
    super::variants::after_edit(before, after, result);
    super::pour::after_edit(before, after, result);
    super::tuning::after_edit(before, after, result);
}

/// The designators of the board parts selected in `free` and `locked`, sorted.
fn designators(b: &pcb::Board, free: &[Sel], locked: &[Sel]) -> Vec<String> {
    let ids: Vec<u64> = free.iter().chain(locked).filter_map(|s| if let Sel::Board { id, .. } = s { Some(*id) } else { None }).collect();
    let mut parts: Vec<String> = b.components.iter().filter(|c| ids.contains(&c.id.0)).map(|c| c.designator.clone()).collect();
    parts.sort();
    parts
}

fn sorted(parts: &[String]) -> Vec<String> {
    let mut parts = parts.to_vec();
    parts.sort();
    parts
}

/// Arrange By Sheet: the name of the room and class for a sheet's parts. A class that already
/// holds exactly those parts gives its name, so a board from Altium keeps the class Altium made
/// for the sheet (it names one after the sheet symbol); otherwise `sheet`, the sheet's own name.
pub(crate) fn room_name(b: &pcb::Board, sheet: String, free: &[Sel], locked: &[Sel]) -> String {
    let parts = designators(b, free, locked);
    b.component_classes.iter().find(|c| sorted(&c.components) == parts).map_or(sheet, |c| c.name.clone())
}

/// Arrange By Sheet: make each sheet's component class hold that sheet's parts on the board
/// (`groups` is the room name with its free and its locked parts), as Altium's class for a
/// sheet does, so the room of the same name checks them. Returns the classes made or changed.
/// A class of that name with other parts is only changed when a room is scoped to it (it came
/// from arranging before); one made by hand is refused, as are two sheets that would share one.
pub(crate) fn hold_sheets(b: &mut pcb::Board, groups: &[(String, Vec<Sel>, Vec<Sel>)]) -> Result<Vec<String>, Error> {
    let mut set = vec![];
    for (i, (name, free, locked)) in groups.iter().enumerate() {
        let rename = format!("pcb.component_class.set {{\"name\": \"{name}\", \"rename\": \"{name} parts\"}}");
        if groups[..i].iter().any(|g| g.0.eq_ignore_ascii_case(name)) {
            return Err(Error::Refused(format!("two sheets would share the room and component class {name}: one sheet is called {name}, and component class {name} already holds exactly another sheet's parts; rename the class ({rename}), then run this again")));
        }
        let parts = designators(b, free, locked);
        let scope = format!("InComponentClass('{}')", name.replace('\'', "''"));
        let has_room = b.rules.iter().any(|r| r.kind() == RuleKind::RoomDefinition && r.scope1().eq_ignore_ascii_case(&scope));
        match b.component_classes.iter_mut().find(|c| c.name.eq_ignore_ascii_case(name)) {
            Some(c) if sorted(&c.components) == parts => continue,
            Some(c) if has_room => c.components = parts,
            Some(c) => {
                return Err(Error::Refused(format!("component class {} holds other parts than sheet {name} does, and the room for that sheet would use it; rename the class ({rename}) or delete it (pcb.component_class.delete {{\"name\": \"{name}\"}}), then run this again", c.name)));
            }
            None => b.component_classes.push(pcb::ComponentClass { name: name.clone(), components: parts }),
        }
        set.push(name.clone());
    }
    Ok(set)
}

cmd!(PCB_COMPONENT_CLASS_SET, "pcb.component_class.set", "Component Class", "Create component class `name` or change it: `components` replaces its parts (designators), `add` and `remove` change some, `rename` gives it a new name and moves rule scopes that name the class with it. Rules use a class with InComponentClass('Power'), so a clearance, a height limit or a room can cover every part in it. Parts must be on the board (Update PCB first). Members keep their order and new ones go on the end. A part that is renamed stays in its classes and a deleted one leaves them. Altium's own class names (All Components, Top Side Components and the like) are refused. With only `board`, lists the classes.", edits: true,
    example: json!({"board": 0, "name": "Power", "components": []}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, name: Option<String>, components: Option<Vec<String>>, #[serde(default)] add: Vec<String>, #[serde(default)] remove: Vec<String>, rename: Option<String> }
        let mut a: A = params("pcb.component_class.set", v)?;
        let b = board_mut(s, a.board)?;
        let Some(name) = a.name.map(|n| n.trim().to_string()) else { return Ok(describe_parts(b)) };
        if name.is_empty() {
            return Err(Error::Refused("a component class needs a name, such as \"Power\"".into()));
        }
        not_built_in(&name, &ALTIUMS_OWN)?;
        // Members are kept as the board spells the designator.
        let spelt = |d: &str| b.components.iter().find(|c| c.designator.eq_ignore_ascii_case(d.trim())).map(|c| c.designator.clone());
        for d in a.components.iter_mut().flatten().chain(&mut a.add) {
            *d = spelt(d).ok_or_else(|| Error::Refused(format!("no component {d} on the board (update the PCB first)")))?;
        }
        for d in &mut a.remove {
            *d = spelt(d).unwrap_or_else(|| d.trim().to_string());
        }
        let i = match b.component_classes.iter().position(|c| c.name.eq_ignore_ascii_case(&name)) {
            Some(i) => i,
            None => {
                b.component_classes.push(pcb::ComponentClass { name: name.clone(), components: vec![] });
                b.component_classes.len() - 1
            }
        };
        let original_name = b.component_classes[i].name.clone();
        if let Some(r) = a.rename.map(|r| r.trim().to_string()) {
            let to = new_name(&name, r, &ALTIUMS_OWN, b.component_classes.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, c)| c.name.as_str()))?;
            b.component_classes[i].name = to.clone();
            for rule in &mut b.rules {
                if let Some(q) = rename_component_class(rule.scope1(), &original_name, &to) { rule.set_scope1(&q) }
                if let Some(q) = rename_component_class(rule.scope2(), &original_name, &to) { rule.set_scope2(&q) }
            }
        }
        let c = &mut b.component_classes[i];
        change(&mut c.components, a.components, &a.add, &a.remove);
        Ok(json!({"name": c.name, "components": c.components}))
    });

cmd!(PCB_COMPONENT_CLASS_DELETE, "pcb.component_class.delete", "Delete Component Class", "Delete component class `name`. Its parts stay; rules and rooms that name the class stop matching them, and pcb.drc reports each one as unchecked_scope.", edits: true,
    example: json!({"board": 0, "name": "Power"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, name: String }
        let a: A = params("pcb.component_class.delete", v)?;
        let b = board_mut(s, a.board)?;
        remove_class(&mut b.component_classes, &a.name, "component", |c| &c.name)?;
        Ok(describe_parts(b))
    });

/// Whether a board text is drawn: it has words and is not on a layer the board opens hidden.
fn text_shown(b: &pcb::Board, t: &pcb::Text, part: Option<&pcb::Component>) -> bool {
    let layer = if part.is_some_and(|c| c.placement.mirror) { t.layer.other_side(b.flip()) } else { t.layer };
    !t.text.trim().is_empty() && b.options.as_ref().is_none_or(|o| !o.hidden_layers.contains(&layer))
}

struct Found {
    items: Vec<Sel>,
    pads: Vec<String>,
    parts: usize,
    hidden: usize,
}

/// Sort what a filter query found: free objects, components, pads and part texts become items,
/// other parts of footprints count as primitives, and hidden texts are left out.
fn sort_found(b: &pcb::Board, board: usize, found: &[ItemRef], select: bool) -> Found {
    let mut out = Found { items: vec![], pads: vec![], parts: 0, hidden: 0 };
    let mut whole = std::collections::HashSet::new();
    // The first of a name, should two parts share it.
    let by_name: std::collections::HashMap<&str, &pcb::Component> = b.components.iter().rev().map(|c| (c.designator.as_str(), &**c)).collect();
    let unseen: std::collections::HashSet<_> = b.items.iter().filter(|i| matches!(&i.kind, pcb::Kind::Text(t) if !text_shown(b, t, None))).map(|i| i.id).collect();
    for r in found {
        match r {
            ItemRef::Item(id) => {
                if unseen.contains(id) {
                    out.hidden += 1;
                } else {
                    out.items.push(Sel::Board { board, id: id.0 });
                }
            }
            ItemRef::Pad { designator, pad } => {
                out.pads.push(format!("{designator}.{pad}"));
                if !select && let Some(c) = by_name.get(designator.as_str()) {
                    let same = c.footprint.items.iter().filter(|i| matches!(&i.kind, pcb::Kind::Pad(p) if p.name == *pad));
                    out.items.extend(same.map(|i| Sel::Part { board, id: c.id.0, item: i.id.0 }));
                }
            }
            ItemRef::Part { designator, id } => match by_name.get(designator.as_str()) {
                Some(c) if c.id == *id => {
                    whole.insert(c.id);
                    out.items.push(Sel::Board { board, id: id.0 });
                }
                Some(c) => {
                    let text = c.footprint.items.iter().find(|i| i.id == *id).and_then(|i| match &i.kind {
                        pcb::Kind::Text(t) => Some(t),
                        _ => None,
                    });
                    match text {
                        Some(t) if !text_shown(b, t, Some(c)) => out.hidden += 1,
                        Some(_) if whole.contains(&c.id) => out.parts += 1,
                        Some(_) => out.items.push(Sel::Part { board, id: c.id.0, item: id.0 }),
                        None => out.parts += 1,
                    }
                }
                None => out.parts += 1,
            },
        }
    }
    // Pads of one part with the same name were each found under that name.
    let mut seen = std::collections::HashSet::new();
    out.items.retain(|i| seen.insert(*i));
    out
}

cmd!(PCB_SELECT_QUERY, "pcb.select.query", "PCB Filter", "Select the board objects a rule query matches, such as InNet('GND') and IsVia, or IsComponent and OnLayer('Bottom Layer'). Free objects, components and a part's designator, comment or other text become the selection (a text as `{in: part, board, id, item}`); matching component pads are listed in `pads` (\"U1.3\"). Other graphics inside parts, such as silkscreen lines, are not selected and are counted in `footprint_primitives`. Hidden texts are not selected. `select: false` selects nothing and returns every match in `items`, a component's pad as `{in: part, board, id, item}`; `add: true` keeps the current selection. The query language is the one design rules use for their scope.", edits: false, effect: Selects,
    example: json!({"board": 0, "query": "InNet('GND') and IsVia"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] board: usize, query: String, #[serde(default = "yes")] select: bool, #[serde(default)] add: bool }
        fn yes() -> bool { true }
        let a: A = params("pcb.select.query", v)?;
        let q = Query::parse(&a.query).map_err(|e| Error::Refused(format!("{e}. Write queries like InNet('GND') and IsVia, InNetClass('Power'), OnLayer('Top Layer'), IsComponent")))?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
        let found = coppercraft_drc::query(b, &q);
        let Found { items, pads, parts, hidden } = sort_found(b, a.board, &found, a.select);
        let mut out = json!({"count": found.len() - parts - hidden, "pads": pads, "footprint_primitives": parts, "warnings": q.warnings});
        if a.select {
            if a.add {
                let had: std::collections::HashSet<Sel> = s.selection.iter().copied().collect();
                s.selection.extend(items.into_iter().filter(|i| !had.contains(i)));
            } else {
                s.selection = items;
            }
            out["selected"] = json!(s.selection.len());
        } else {
            (out["selected"], out["items"]) = (json!(0), json!(items));
        }
        Ok(out)
    });

#[cfg(test)]
mod tests {
    use crate::Sel;
    use serde_json::json;

    #[test]
    fn classes_are_made_renamed_and_deleted_and_the_filter_selects_by_class() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        let via = s.run("pcb.place.via", json!({"board": 0, "at": [0, 0], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        s.run("pcb.place.via", json!({"board": 0, "at": ["2mm", 0], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        s.run("pcb.set_net", json!({"items": [{"in": "board", "board": 0, "id": via["id"]}], "net": "VCC"})).unwrap();
        let e = s.run("pcb.class.set", json!({"board": 0, "name": "Power", "nets": ["VBAT"]})).unwrap_err().to_string();
        assert!(e.contains("VBAT") && e.contains("Update PCB"), "{e}");
        s.run("pcb.class.set", json!({"board": 0, "name": "Power", "nets": ["VCC"]})).unwrap();
        s.run("rules.set", json!({"board": 0, "name": "Scoped", "kind": "Clearance", "scope1": "InNetClass('Power') and InComponentClass('Power')", "scope2": "NetClass = 'Power'", "values": {"GAP": "0.3mm"}})).unwrap();
        let r = s.run("pcb.select.query", json!({"board": 0, "query": "InNetClass('Power') and IsVia"})).unwrap();
        assert_eq!(r["selected"], 1);
        assert_eq!(s.selection.len(), 1);
        // Without select, every match comes back and the selection stays; add keeps what is selected.
        s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["9mm", "9mm"], "designator": "R1"})).unwrap();
        let had = s.selection.clone();
        let r = s.run("pcb.select.query", json!({"board": 0, "query": "IsPad", "select": false})).unwrap();
        assert_eq!((&r["count"], r["items"].as_array().unwrap().len(), &r["items"][0]["in"]), (&json!(2), 2, &json!("part")), "{r}");
        assert_eq!(s.selection, had);
        assert_eq!(s.run("pcb.select.query", json!({"board": 0, "query": "IsVia", "add": true})).unwrap()["selected"], 2);
        s.run("pcb.class.set", json!({"board": 0, "name": "power", "rename": "Supplies"})).unwrap();
        assert_eq!(s.project.boards[0].classes[0].name, "Supplies");
        let scoped = s.project.boards[0].rules.iter().find(|r| r.name() == "Scoped").unwrap();
        assert_eq!((scoped.scope1(), scoped.scope2()), ("InNetClass('Supplies') and InComponentClass('Power')", "NetClass = 'Supplies'"));
        assert!(s.run("pcb.select.query", json!({"board": 0, "query": "InNet('GND' and"})).unwrap_err().to_string().contains("InNet('GND')"));
        s.run("pcb.class.delete", json!({"board": 0, "name": "Supplies"})).unwrap();
        assert!(s.project.boards[0].classes.is_empty());
        assert!(s.run("pcb.class.delete", json!({"board": 0, "name": "Supplies"})).is_err());
    }

    #[test]
    fn the_filter_selects_free_and_part_texts_and_skips_hidden_ones() {
        use coppercraft_model::pcb;
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R1"})).unwrap();
        s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["20mm", "10mm"], "designator": "R2"})).unwrap();
        let free = s.run("pcb.place.text", json!({"board": 0, "at": ["5mm", "5mm"], "text": "NOTE"})).unwrap()["id"].as_u64().unwrap();
        let designator_item = |c: &pcb::Component| c.footprint.items.iter().find_map(|i| match &i.kind {
            pcb::Kind::Text(t) if t.text == c.designator || t.text == ".Designator" => Some(i.id.0),
            _ => None,
        }).unwrap();
        let (r1_id, r1_text, r2_id, r2_text) = {
            let b = &s.project.boards[0];
            let r1 = b.components.iter().find(|c| c.designator == "R1").unwrap();
            let r2 = b.components.iter().find(|c| c.designator == "R2").unwrap();
            (r1.id.0, designator_item(r1), r2.id.0, designator_item(r2))
        };
        {
            let b = &mut s.project.boards[0];
            let r2 = b.components.iter_mut().find(|c| c.id.0 == r2_id).unwrap();
            if let pcb::Kind::Text(t) = &mut r2.footprint.items.iter_mut().find(|i| i.id.0 == r2_text).unwrap().kind {
                t.layer = pcb::Layer::Mechanical(13);
            }
            b.options.get_or_insert_default().hidden_layers.push(pcb::Layer::Mechanical(13));
        }
        let had = s.selection.clone();
        let r = s.run("pcb.select.query", json!({"board": 0, "query": "IsText", "select": false})).unwrap();
        assert_eq!((&r["count"], &r["footprint_primitives"]), (&json!(2), &json!(0)), "{r}");
        let items = r["items"].as_array().unwrap();
        assert_eq!(items.len(), 2, "{r}");
        assert!(items.iter().any(|i| i["in"] == "board" && i["id"].as_u64() == Some(free)), "{r}");
        assert!(items.iter().any(|i| i["in"] == "part" && i["id"].as_u64() == Some(r1_id) && i["item"].as_u64() == Some(r1_text)), "{r}");
        assert!(!items.iter().any(|i| i["in"] == "part" && i["id"].as_u64() == Some(r2_id)), "hidden designator: {r}");
        assert_eq!(s.selection, had);
        let r = s.run("pcb.select.query", json!({"board": 0, "query": "IsText"})).unwrap();
        assert_eq!(r["count"], 2, "{r}");
        assert_eq!(s.selection.len(), 2);
        assert!(s.selection.contains(&Sel::Part { board: 0, id: r1_id, item: r1_text }));
        assert!(s.selection.contains(&Sel::Board { board: 0, id: free }));
    }

    #[test]
    fn the_filter_leaves_part_lines_unselected_and_delete_after_text_keeps_parts() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R1"})).unwrap();
        let track = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", "0mm"], ["5mm", "0mm"]], "width": "0.25mm"})).unwrap()["ids"][0].as_u64().unwrap();
        let r = s.run("pcb.select.query", json!({"board": 0, "query": "IsTrack"})).unwrap();
        assert!(r["footprint_primitives"].as_u64().unwrap() > 0, "the part has silkscreen and courtyard tracks: {r}");
        assert_eq!(r["count"], 1, "{r}");
        assert_eq!(s.selection, [Sel::Board { board: 0, id: track }]);
        let r = s.run("pcb.select.query", json!({"board": 0, "query": "IsText"})).unwrap();
        assert!(r["count"].as_u64().unwrap() > 0, "{r}");
        assert!(s.selection.iter().any(|x| matches!(x, Sel::Part { .. })), "a part's text is selected");
        let parts = s.project.boards[0].components.len();
        let _ = s.run("edit.delete", json!({}));
        assert_eq!(s.project.boards[0].components.len(), parts, "delete keeps the part");
    }
}
