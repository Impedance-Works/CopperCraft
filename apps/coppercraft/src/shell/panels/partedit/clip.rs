//! Copy, cut, paste, duplicate and Select All in the symbol and footprint editor. The clipboard is
//! the sheet's and board's own, so a copy goes to another part, or another CopperCraft window.

use super::*;
use coppercraft_engine::commands::part_clip;
use coppercraft_model::geom::Rect;
use coppercraft_parts::Part;

/// Far enough to take in everything a part can hold, in nm.
const FAR: Coord = 500_000_000;

impl Shell {
    /// The Edit menu's clipboard and selection commands on the open part. False for others.
    pub(super) fn pe_clip_command(&mut self, command: &str, part: &Part, symbol: bool) -> bool {
        match command {
            "edit.copy" => drop(self.pe_copy(part, false)),
            "edit.cut" => {
                if self.pe_copy(part, true) {
                    self.pe_delete(part);
                }
            }
            "edit.rubber_stamp" => {
                if self.pe_copy(part, false) {
                    self.pe_paste_tool(symbol);
                }
            }
            "edit.paste" => self.pe_paste_tool(symbol),
            "edit.duplicate" => {
                let by = if symbol { 100 * MIL } else { 1_000_000 };
                if let Some(v) = self.pe_copied(part, "Duplicate", false) {
                    self.pe_paste(part, json!({"clipboard": v["clipboard"], "offset": [by, -by]}));
                }
            }
            "edit.select.all" => {
                let all = Rect::new(pt(-FAR, -FAR), pt(FAR, FAR));
                self.pe_put_down();
                self.pn.pe.sel = select::hits(part, symbol, self.pn.pe.unit, all, false);
            }
            "edit.deselect.all" | "edit.deselect.all_on_current_document" => self.pn.pe.sel.clear(),
            _ => return false,
        }
        true
    }

    /// The selection as `part.item.copy` returns it, or a message saying what to do.
    fn pe_copied(&mut self, part: &Part, verb: &str, cut: bool) -> Option<Value> {
        let Some(mut params) = self.pe_picked(part) else {
            self.messages.push(format!("{verb}: select pins, pads or graphics first"));
            return None;
        };
        params["cut"] = json!(cut);
        self.pe_run("part.item.copy", params)
    }

    fn pe_copy(&mut self, part: &Part, cut: bool) -> bool {
        let Some(v) = self.pe_copied(part, if cut { "Cut" } else { "Copy" }, cut) else { return false };
        self.keys.to_system = Some(v["clipboard"].to_string());
        self.keys.clip = Some(v["clipboard"].clone());
        self.messages.push(format!("Copy: {} object{}", v["count"], if v["count"] == 1 { "" } else { "s" }));
        true
    }

    /// Start pasting: the clipboard follows the cursor until a click, if it fits this editor.
    fn pe_paste_tool(&mut self, symbol: bool) {
        let want = if symbol { "symbol" } else { "footprint" };
        let copy = self.keys.shortcut_or("edit.copy", self.context(), "Ctrl+C");
        let why = match self.keys.clip.as_ref().map(|c| c["kind"].as_str().unwrap_or("")) {
            Some(kind) if kind == want => {
                self.pe_put_down();
                self.pn.pe.paste = true;
                "Paste: click to put it down (Esc cancels)".into()
            }
            Some(kind @ ("symbol" | "footprint")) => format!("Paste: the clipboard holds part of a {kind}, and this is the {want}. Open the other tab to paste it"),
            Some(_) => format!("Paste: the clipboard holds objects from a sheet or a board, not a {want}"),
            None => format!("Paste: nothing copied yet (select objects and press {copy})"),
        };
        self.messages.push(why);
    }

    /// Back to the Select tool with nothing half done.
    fn pe_put_down(&mut self) {
        let st = &mut self.pn.pe;
        st.drop_drag();
        st.points.clear();
        st.tool = PeTool::Select;
    }

    /// A click while pasting: a left one puts the clipboard down, a right one lets go of it.
    pub(super) fn pe_paste_click(&mut self, part: &Part, symbol: bool, raw: Point, primary: bool) {
        self.pn.pe.paste = false;
        if let Some(clip) = self.keys.clip.clone().filter(|_| primary) {
            let at = snap(raw, step(symbol));
            self.pe_paste(part, json!({"clipboard": clip, "at": [at.x, at.y]}));
        }
    }

    /// Paste in one undo step, and select what it made.
    fn pe_paste(&mut self, part: &Part, params: Value) {
        let params = self.pe_unit(part, params);
        let unit = self.pn.pe.unit.min(part.unit_count());
        let Some(v) = self.pe_run("part.item.paste", params) else { return };
        let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
        let pins = list("pins").into_iter().filter_map(|q| Some(PeSel::Pin { part: part.id.clone(), unit, index: q["index"].as_u64()? as usize, number: q["pin"].as_str()?.into() }));
        let shapes = list("shapes").into_iter().filter_map(|i| Some(PeSel::Shape(i.as_u64()? as usize)));
        // `pads` are names nothing else had, so each is all of theirs; a cut pad back under a
        // shared name is in `ids`.
        let (names, ids) = (list("pads"), list("ids"));
        let now = self.pe_active().map_or_else(|| part.clone(), |p| p.0);
        let made = now.footprint.items.iter().filter(|i| ids.contains(&json!(i.id.0)) || matches!(&i.kind, pcb::Kind::Pad(q) if names.contains(&json!(q.name)))).map(|i| PeSel::on_footprint(&now, i.id.0));
        self.pn.pe.sel = pins.chain(shapes).chain(made).collect();
    }

    /// `part` with the clipboard on it under the cursor, while pasting.
    pub(super) fn pe_pasting(&self, part: Part, symbol: bool, now: Option<Point>) -> Part {
        match (&self.keys.clip, now) {
            (Some(clip), Some(now)) if self.pn.pe.paste => part_clip::pasted(part, clip, snap(now, step(symbol)), self.pn.pe.unit),
            _ => part,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: Coord, y: Coord) -> Point {
        pt(x * MIL, y * MIL)
    }

    /// A new symbol with pins 1 and 2 on the left and a body.
    fn symbol(s: &mut Shell) {
        s.dispatch("app.new.library.schematic_library");
        s.dispatch("part.pin_editor.add");
        s.dispatch("part.pin_editor.add");
        s.pe_run("part.shape.add", json!({"shape": "rect", "a": ["-200mil", "100mil"], "b": ["200mil", "-200mil"]})).unwrap();
    }

    fn shell() -> Shell {
        Shell::new(&egui::Context::default(), None)
    }

    fn part(s: &Shell) -> Part {
        s.pe_active().unwrap().0
    }

    fn numbers(s: &Shell) -> Vec<String> {
        part(s).symbol.pins.iter().map(|p| p.number.clone()).collect()
    }

    #[test]
    fn copy_and_paste_put_the_selection_at_the_click_in_one_undo_step() {
        let mut s = shell();
        symbol(&mut s);
        let before = part(&s).symbol;
        s.dispatch("edit.select.all");
        assert_eq!((s.pn.pe.sel.len(), s.pn.pe.tool), (3, PeTool::Select));
        s.dispatch("edit.copy");
        assert!(s.keys.to_system.is_some(), "another window can paste it");
        s.dispatch("edit.paste");
        assert_eq!(part(&s).symbol, before, "nothing is placed until the click");
        let ghost = s.pe_pasting(part(&s), true, Some(at(0, -1000)));
        assert_eq!(ghost.symbol.pins.len(), 4, "it follows the cursor");
        s.pe_click(at(12, -1009), true, 0);
        assert_eq!(numbers(&s), ["1", "2", "3", "4"]);
        assert_eq!(part(&s).symbol, ghost.symbol, "it lands where it was shown, on the grid");
        assert_eq!((s.pn.pe.sel.len(), s.pn.pe.paste), (3, false));
        // What was pasted is selected: Delete takes just that away again.
        s.dispatch("edit.delete");
        assert_eq!(part(&s).symbol, before);
        s.dispatch("edit.undo");
        s.dispatch("edit.undo");
        assert_eq!(part(&s).symbol, before);
    }

    #[test]
    fn a_copy_pastes_into_another_part() {
        let mut s = shell();
        symbol(&mut s);
        s.dispatch("edit.select.all");
        s.dispatch("edit.copy");
        let first = part(&s);
        s.dispatch("app.new.library.schematic_library");
        assert_ne!(part(&s).id, first.id);
        s.dispatch("edit.paste");
        s.pe_click(at(0, 0), true, 0);
        assert_eq!((numbers(&s), part(&s).symbol.shapes.len()), (vec!["1".to_string(), "2".into()], first.symbol.shapes.len()));
    }

    #[test]
    fn cut_and_duplicate_are_one_undo_step_each() {
        let mut s = shell();
        symbol(&mut s);
        let before = part(&s).symbol;
        s.dispatch("edit.select.all");
        s.dispatch("edit.duplicate");
        let now = part(&s).symbol;
        assert_eq!((now.pins.len(), now.pins[2].at), (4, before.pins[0].at + at(100, -100)));
        s.dispatch("edit.undo");
        s.dispatch("edit.select.all");
        s.dispatch("edit.cut");
        assert!(part(&s).symbol.pins.is_empty() && s.pn.pe.sel.is_empty());
        s.dispatch("edit.undo");
        assert_eq!(part(&s).symbol, before);
    }

    #[test]
    fn a_cut_pad_comes_back_with_the_name_it_shares() {
        let mut s = shell();
        s.dispatch("app.new.library.pcb_library");
        for x in 0..3 {
            s.pe_run("part.pad.add", json!({"name": "17", "at": [x * 2_000_000, 0], "size": ["1mm", "1mm"]})).unwrap();
        }
        let names = |s: &Shell| part(s).footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(p.name.clone()) } else { None }).collect::<Vec<_>>();
        let f = part(&s).footprint;
        s.pn.pe.sel = vec![PeSel::on_footprint(&part(&s), f.items[2].id.0)];
        s.dispatch("edit.cut");
        assert_eq!(names(&s), ["17", "17"]);
        for all in [vec!["17"; 3], vec!["17", "17", "17", "18"]] {
            s.dispatch("edit.paste");
            s.pe_click(pt(0, 5_000_000), true, 0);
            assert_eq!((names(&s), s.pn.pe.sel.len()), (all.iter().map(ToString::to_string).collect(), 1), "only the pasted one is selected");
        }
    }

    #[test]
    fn esc_or_a_right_click_lets_go_of_a_paste() {
        let mut s = shell();
        symbol(&mut s);
        let before = part(&s).symbol;
        s.dispatch("edit.select.all");
        s.dispatch("edit.copy");
        s.dispatch("edit.paste");
        assert!(s.pn.pe.paste);
        s.dispatch("app.cancel");
        s.pe_click(at(0, -1000), true, 0);
        s.dispatch("edit.paste");
        s.pe_click(at(0, -1000), false, 0);
        s.pe_click(at(0, -1000), true, 0);
        assert_eq!(part(&s).symbol, before);
    }

    #[test]
    fn pads_and_lines_paste_on_the_footprint_and_not_on_a_symbol() {
        let mut s = shell();
        s.dispatch("app.new.library.pcb_library");
        for x in [0, 3] {
            s.pe_run("part.pad.add", json!({"at": [x * 1_000_000, 0], "size": ["1mm", "1mm"]})).unwrap();
        }
        s.pe_run("part.graphic.add", json!({"shape": "line", "a": ["0mm", "2mm"], "b": ["3mm", "2mm"], "layer": "silk"})).unwrap();
        s.dispatch("edit.select.all");
        assert_eq!(s.pn.pe.sel.len(), 3);
        s.dispatch("edit.copy");
        s.dispatch("edit.paste");
        // A smudged click, which the pointer reports as a drag, still puts it down.
        s.drag_begin(pt(1_000_000, 9_900_000), 0);
        s.drag_end(pt(1_000_000, 10_000_000));
        let f = part(&s).footprint;
        let pads: Vec<_> = f.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(p.name.as_str()) } else { None }).collect();
        assert_eq!((f.items.len(), pads), (6, vec!["1", "2", "3", "4"]));
        s.dispatch("app.new.library.schematic_library");
        s.dispatch("edit.paste");
        assert!(!s.pn.pe.paste);
        assert!(s.messages.last().unwrap().contains("footprint"), "{:?}", s.messages.last());
    }
}
