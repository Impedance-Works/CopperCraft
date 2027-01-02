//! What Properties shows of the objects on a sheet.

use super::super::Shell;
use super::super::panels::{sch_fields_in, waived};
use super::super::prop_rows as rows;
use super::view::{Extra, Group, Run, View};
use super::{Ed, Field, Lists, Look, merged};
use coppercraft_engine::Sel;
use coppercraft_model::{Id, Shared, sch};
use egui::Ui;
use serde_json::json;
use std::collections::HashMap;

const ENTRY_IO: &[(&str, &str)] = &[("Unspecified", "\"unspecified\""), ("Input", "\"input\""), ("Output", "\"output\""), ("Bidirectional", "\"bidirectional\""), ("Off Sheet", "\"off_sheet\"")];

impl Shell {
    /// The view of a selection on sheets.
    pub(super) fn sheet_view(&mut self, sel: &[Sel]) -> Option<View> {
        let mm = self.units_mm;
        // Where each item is, so a large selection does not search the sheet once an object.
        let mut at: HashMap<usize, HashMap<Id, &Shared<sch::Item>>> = HashMap::new();
        let mut kinds: Vec<(&'static str, Vec<Sel>, Vec<&sch::Item>)> = vec![];
        for &s in sel {
            let Sel::Sheet { sheet, id } = s else { continue };
            let Some(on) = self.session.project.sheets.get(sheet) else { continue };
            let Some(item) = at.entry(sheet).or_insert_with(|| on.items.iter().map(|i| (i.id, i)).collect()).get(&Id(id)) else { continue };
            let title = item.kind.title();
            match kinds.iter_mut().find(|k| k.0 == title) {
                Some(k) => (k.1.push(s), k.2.push(item)).0,
                None => kinds.push((title, vec![s], vec![item])),
            }
        }
        let one = sel.len() == 1;
        let marked = kinds.iter().any(|k| matches!(k.2[0].kind, sch::Kind::NoErc { .. }));
        let groups = kinds.into_iter().map(|(title, items, all)| Group {
            one: title,
            items,
            rows: merged(all.into_iter().map(|i| sch_fields_in(&self.session.project, i, mm, one))),
            run: Run::Sheet,
        }).collect();
        let mut v = View { groups, lists: Lists { waived: if marked { waived() } else { vec![] }, ..Default::default() }, ..Default::default() };
        if let [Sel::Sheet { sheet, id }] = *sel {
            self.one_on_sheet(&mut v, sheet, id);
        }
        super::super::panels::generic_props::finish_sheet(self, &mut v, sel);
        Some(v)
    }

    fn one_on_sheet(&mut self, v: &mut View, sheet: usize, id: u64) {
        let Some(on) = self.session.project.sheets.get(sheet) else { return };
        let Some(item) = on.items.iter().find(|i| i.id.0 == id).cloned() else { return };
        v.title = item.kind.title().into();
        v.under = format!("On sheet {}", on.name);
        if let sch::Kind::Component(c) = &item.kind {
            let unit = if c.part_count > 1 { format!(", part {} of {}", c.part, c.part_count) } else { String::new() };
            let generic = coppercraft_parts::generics::of_part(&c.lib_ref).map(|(g, _)| g.name.as_str());
            (v.title, v.under) = (c.designator.clone(), format!("{}, on sheet {}{unit}", generic.unwrap_or(c.design_item_id()), on.name));
            v.trust(coppercraft_model::param(&c.params, "Verified"));
            v.extra = Extra::Part { sheet, item };
        } else if self.covered(sheet).is_some() {
            v.extra = Extra::Cover { sheet };
        } else {
            self.sheet_netlist();
            let Some((_, netlist)) = &self.cross.netlist else { return };
            if let Some(net) = coppercraft_engine::commands::net_info(&self.session.project, netlist, sheet, Id(id)) {
                v.extra = Extra::SheetNet { sheet, id, net };
            }
        }
    }

    /// Properties of the sheet entry picked on a sheet symbol. False when none is.
    pub(super) fn sheet_entry_props(&mut self, ui: &mut Ui) -> bool {
        let Some((sheet, symbol, index, _, entry)) = self.selected_sheet_entry() else { return false };
        let row = |label: &str, prop: &str, ed, now| Field { section: "General", label: label.into(), prop: prop.into(), ed, now, choices: vec![] };
        let fields = [row("Name", "name", Ed::Text, entry.name.clone()), row("I/O Type", "io", Ed::Pick(ENTRY_IO), json!(entry.io).to_string())];
        rows::header(ui, "Sheet Entry", &entry.name, None);
        let id = format!("sheet_entry:{sheet}:{symbol}:{index}");
        let sets = Look { group: 0, id: &id, lists: &Lists::default(), mm: self.units_mm, note: None, notes: &[] }.sections(ui, &mut self.pn.cells, fields.iter());
        for s in sets {
            let name = (s.prop == "name").then(|| s.value.as_str().unwrap_or_default().to_string());
            let io = if s.prop == "io" { serde_json::from_value(s.value).ok() } else { None };
            self.update_selected_sheet_entry(name, io);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::sch::PortIo;

    #[test]
    fn the_sheet_entry_io_picker_covers_every_port_direction() {
        for (io, label) in [
            (PortIo::Unspecified, "Unspecified"),
            (PortIo::Input, "Input"),
            (PortIo::Output, "Output"),
            (PortIo::Bidirectional, "Bidirectional"),
            (PortIo::OffSheet, "Off Sheet"),
        ] {
            let now = json!(io).to_string();
            let found = ENTRY_IO.iter().find(|(_, v)| *v == now);
            assert_eq!(found.map(|(l, _)| *l), Some(label), "{io:?} is in the picker as {label}");
        }
    }
}
