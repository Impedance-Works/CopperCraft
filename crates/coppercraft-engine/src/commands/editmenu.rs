//! Edit menu items: Change, Copy as Text, Select > Selected Net Labels, Deselect > All on Current
//! Document / All Open Documents, and Bring To Front Of / Send To Back Of.

use crate::{no_params, Command, Error, Result, Sel, Session, params};
use coppercraft_connect::spelling::same;
use coppercraft_model::{pcb, sch};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub fn all() -> Vec<&'static Command> {
    vec![&EDIT_CHANGE, &EDIT_COPY_AS_TEXT, &SEL_NET_LABELS, &DESEL_DOC, &DESEL_OPEN, &TO_FRONT_OF, &TO_BACK_OF]
}

/// The words an object shows: a part's designator, a label's, port's or text's text.
fn words(s: &Session, sel: Sel) -> Option<String> {
    match sel {
        Sel::Sheet { sheet, id } => {
            let i = s.project.sheets.get(sheet)?.items.iter().find(|i| i.id.0 == id)?;
            Some(match &i.kind {
                sch::Kind::Component(c) => c.designator.clone(),
                sch::Kind::NetLabel(l) => l.text.clone(),
                sch::Kind::PowerPort(p) => p.net.clone(),
                sch::Kind::Port(p) => p.name.clone(),
                sch::Kind::SheetSymbol(x) => x.name.clone(),
                sch::Kind::Text(t) => t.text.clone(),
                sch::Kind::TextFrame(t) => t.text.clone(),
                _ => return None,
            })
        }
        Sel::Board { board, id } => {
            let b = s.project.boards.get(board)?;
            if let Some(c) = b.components.iter().find(|c| c.id.0 == id) {
                return Some(c.designator.clone());
            }
            if let Some(a) = super::array(s, sel) {
                return Some(a.child.clone());
            }
            match &b.items.iter().find(|i| i.id.0 == id)?.kind {
                pcb::Kind::Text(t) => Some(t.text.clone()),
                _ => None,
            }
        }
        Sel::Part { board, id, item } => match super::part_kind(s, board, id, item).ok()? {
            pcb::Kind::Text(t) => Some(t.text),
            pcb::Kind::Pad(p) => Some(p.name),
            _ => None,
        },
    }
}

cmd!(EDIT_CHANGE, "edit.change", "Change", "Edit > Change: pick the object under the point `at` on `sheet` (or `board`), or `item`, to edit it in Properties. It becomes the only selection; returns its `item`, `kind` and `text`.", edits: false, effect: Selects,
    example: json!({"sheet": 0, "at": ["1000mil", "1000mil"]}),
    run: |s, v| {
        let sel = super::select::object_at(s, "edit.change", &v)?;
        s.selection = vec![sel];
        let kind = match sel {
            Sel::Sheet { sheet, id } => s.project.sheets[sheet].items.iter().find(|i| i.id.0 == id).map(|i| i.kind.title()),
            Sel::Board { board, id } => s.project.boards[board].components.iter().any(|c| c.id.0 == id).then_some("Component").or(super::array(s, sel).map(|_| "Embedded Board Array")).or(Some("Object")),
            Sel::Part { .. } => Some("Object"),
        };
        Ok(json!({"item": sel, "kind": kind, "text": words(s, sel)}))
    });

cmd!(EDIT_COPY_AS_TEXT, "edit.copy_as_text", "Copy as Text", "Copy the words of `items` (or the selection) as plain text, one per line: part designators, net label, port and power port names, and texts. Returns `text`; the app puts it on the clipboard.", edits: false, effect: Reads,
    example: json!({"items": [{"in": "sheet", "sheet": 0, "id": 12}]}),
    run: |s, v| {
        let t: super::Targets = params("edit.copy_as_text", v)?;
        let items = super::targets(s, t)?;
        let lines: Vec<String> = items.iter().filter_map(|i| words(s, *i)).collect();
        if lines.is_empty() {
            return Err(Error::Refused("none of the selected objects has text: select parts, net labels, ports or texts".into()));
        }
        Ok(json!({"text": lines.join("\n"), "lines": lines.len()}))
    });

cmd!(SEL_NET_LABELS, "edit.select.selected_net_labels", "Selected Net Labels", "Select every net label, on every sheet, named like a selected net label or on the net of a selected wire, port or pin owner. Adds them to the selection; returns how many are selected.", edits: false, effect: Selects,
    example: json!({}),
    run: |s, v| {
        no_params("edit.select.selected_net_labels", v)?;
        let nl = coppercraft_connect::netlist(&s.project);
        let names: BTreeSet<String> = s.selection.iter().filter_map(|sel| match *sel {
            Sel::Sheet { sheet, id } => {
                let item = s.project.sheets.get(sheet)?.items.iter().find(|i| i.id.0 == id)?;
                match &item.kind {
                    sch::Kind::NetLabel(l) => Some(l.text.clone()),
                    _ => nl.items.get(&(sheet, item.id)).cloned(),
                }
            }
            Sel::Board { .. } | Sel::Part { .. } => None,
        }).collect();
        if names.is_empty() {
            return Err(Error::Refused("select a net label (or a wire on a named net) first".into()));
        }
        for (si, sh) in s.project.sheets.iter().enumerate() {
            for i in &sh.items {
                if let sch::Kind::NetLabel(l) = &i.kind && names.iter().any(|n| same(n, &l.text)) {
                    let sel = Sel::Sheet { sheet: si, id: i.id.0 };
                    if !s.selection.contains(&sel) {
                        s.selection.push(sel);
                    }
                }
            }
        }
        Ok(json!({"nets": names, "selected": s.selection.len()}))
    });

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Docs {
    #[serde(default)]
    sheets: Vec<usize>,
    #[serde(default)]
    boards: Vec<usize>,
    sheet: Option<usize>,
    board: Option<usize>,
}

fn deselect(s: &mut Session, id: &str, v: Value) -> Result<Value> {
    let d: Docs = params(id, v)?;
    let sheets: Vec<usize> = d.sheets.into_iter().chain(d.sheet).collect();
    let boards: Vec<usize> = d.boards.into_iter().chain(d.board).collect();
    if sheets.is_empty() && boards.is_empty() {
        return Err(Error::Refused(format!("{id}: name the document, `sheet` or `board`")));
    }
    let before = s.selection.len();
    s.selection.retain(|x| match *x {
        Sel::Sheet { sheet, .. } => !sheets.contains(&sheet),
        Sel::Board { board, .. } | Sel::Part { board, .. } => !boards.contains(&board),
    });
    Ok(json!({"deselected": before - s.selection.len(), "selected": s.selection.len()}))
}

cmd!(DESEL_DOC, "edit.deselect.all_on_current_document", "All on Current Document", "Deselect everything on one document, schematic `sheet` or `board`, and keep what is selected on the others.", edits: false, effect: Selects,
    example: json!({"sheet": 0}),
    run: |s, v| deselect(s, "edit.deselect.all_on_current_document", v));

cmd!(DESEL_OPEN, "edit.deselect.all_open_documents", "All Open Documents", "Deselect everything on the open documents: the schematic `sheets` and `boards` listed.", edits: false, effect: Selects,
    example: json!({"sheets": [0], "boards": [0]}),
    run: |s, v| deselect(s, "edit.deselect.all_open_documents", v));

/// Move `items` (or the selection) to just above (`front`) or below the object picked by `at` or `of`.
fn restack_of(s: &mut Session, v: Value, id: &str, front: bool) -> Result<Value> {
    let mut pick = v.clone();
    if let Some(o) = pick.as_object_mut() {
        o.remove("items");
        if let Some(of) = o.remove("of") {
            o.insert("item".into(), of);
        }
    }
    let of = super::select::object_at(s, id, &pick)?;
    let Sel::Sheet { sheet, id: of_id } = of else { return Err(Error::Refused(format!("{id}: pick a schematic object; board objects have no drawing order"))) };
    let items = match v.get("items") {
        Some(i) => serde_json::from_value::<Vec<Sel>>(i.clone()).map_err(|e| Error::Refused(format!("{id}: {e}")))?,
        None => s.selection.clone(),
    };
    let ids: Vec<u64> = items.iter().filter_map(|x| match *x { Sel::Sheet { sheet: si, id } if si == sheet && id != of_id => Some(id), _ => None }).collect();
    if ids.is_empty() {
        return Err(Error::Refused(format!("{id}: select the objects to move first (on the same sheet as the one you click, and not that one)")));
    }
    let sh = &mut s.project.sheets[sheet];
    let (picked, mut rest): (Vec<coppercraft_model::Shared<sch::Item>>, Vec<coppercraft_model::Shared<sch::Item>>) = std::mem::take(&mut sh.items).into_iter().partition(|i| ids.contains(&i.id.0));
    let at = rest.iter().position(|i| i.id.0 == of_id).unwrap_or(0) + usize::from(front);
    let moved = picked.len();
    rest.splice(at..at, picked);
    sh.items = rest;
    Ok(json!({"moved": moved, "of": of}))
}

cmd!(TO_FRONT_OF, "edit.move.bring_to_front_of", "Bring To Front Of", "Draw `items` (or the selected schematic objects) just above one other object, picked by the point `at` on `sheet` or by `of`, and below anything already above it.", edits: true,
    example: json!({"sheet": 0, "at": ["1000mil", "1000mil"]}),
    run: |s, v| restack_of(s, v, "edit.move.bring_to_front_of", true));

cmd!(TO_BACK_OF, "edit.move.send_to_back_of", "Send To Back Of", "Draw `items` (or the selected schematic objects) just below one other object, picked by the point `at` on `sheet` or by `of`, and above anything already below it.", edits: true,
    example: json!({"sheet": 0, "at": ["1000mil", "1000mil"]}),
    run: |s, v| restack_of(s, v, "edit.move.send_to_back_of", false));

#[cfg(test)]
mod tests {
    use crate::{Sel, Session};
    use serde_json::json;

    fn order(s: &Session) -> Vec<u64> {
        s.project.sheets[0].items.iter().map(|i| i.id.0).collect()
    }

    #[test]
    fn edit_menu_change_copy_labels_deselect_and_restack() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "B"})).unwrap();
        let id = |v: serde_json::Value| v["id"].as_u64().unwrap();
        // The wire reaches R1.1: the netlist names only nets that have pins.
        let rp = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "2000mil"], "designator": "R1"})).unwrap();
        let (r, pin) = (id(rp.clone()), &rp["pins"][0]["at"]);
        let w = id(s.run("sch.place.wire", json!({"sheet": 0, "points": [[0, 0], [pin["x"], 0], [pin["x"], pin["y"]]]})).unwrap());
        let l1 = id(s.run("sch.place.net_label", json!({"sheet": 0, "at": [0, 0], "text": "SDA"})).unwrap());
        let l2 = id(s.run("sch.place.net_label", json!({"sheet": 1, "at": [0, 0], "text": "SDA"})).unwrap());
        id(s.run("sch.place.net_label", json!({"sheet": 1, "at": ["1000mil", 0], "text": "SCL"})).unwrap());

        // Change picks the label under the cursor for Properties.
        let c = s.run("edit.change", json!({"sheet": 0, "at": [0, 0]})).unwrap();
        assert_eq!((c["kind"].as_str(), c["text"].as_str()), (Some("Net Label"), Some("SDA")), "{c:#}");
        assert_eq!(s.selection, vec![Sel::Sheet { sheet: 0, id: l1 }]);

        // Selected Net Labels: SDA on both sheets, not SCL.
        let n = s.run("edit.select.selected_net_labels", json!({})).unwrap();
        assert_eq!(n["selected"], 2, "{n:#}");
        assert!(s.selection.contains(&Sel::Sheet { sheet: 1, id: l2 }));

        // From a wire on the net, too.
        s.run("edit.select", json!({"items": [{"in": "sheet", "sheet": 0, "id": w}]})).unwrap();
        assert_eq!(s.run("edit.select.selected_net_labels", json!({})).unwrap()["selected"], 3);

        // Copy as Text.
        let t = s.run("edit.copy_as_text", json!({"items": [{"in": "sheet", "sheet": 0, "id": r}, {"in": "sheet", "sheet": 0, "id": l1}]})).unwrap();
        assert_eq!(t["text"], "R1\nSDA");

        // Deselect on the current document only, then on every open one.
        let d = s.run("edit.deselect.all_on_current_document", json!({"sheet": 0})).unwrap();
        assert_eq!((d["deselected"].as_u64(), s.selection.len()), (Some(2), 1));
        s.run("edit.deselect.all_open_documents", json!({"sheets": [0, 1]})).unwrap();
        assert!(s.selection.is_empty());

        // R1 is placed first (the wire runs to its pin), so it starts at the back. Bring it to
        // just above the wire, then send it back below the wire again.
        assert_eq!(order(&s), vec![r, w, l1]);
        s.run("edit.select", json!({"items": [{"in": "sheet", "sheet": 0, "id": r}]})).unwrap();
        s.run("edit.move.bring_to_front_of", json!({"sheet": 0, "at": ["450mil", 0]})).unwrap();
        assert_eq!(order(&s), vec![w, r, l1]);
        s.run("edit.move.send_to_back_of", json!({"of": {"in": "sheet", "sheet": 0, "id": w}})).unwrap();
        assert_eq!(order(&s), vec![r, w, l1]);
        let e = s.run("edit.move.send_to_back_of", json!({"of": {"in": "sheet", "sheet": 0, "id": r}})).unwrap_err().to_string();
        assert!(e.contains("select the objects to move"), "{e}");
    }
}
