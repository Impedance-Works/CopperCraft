//! PCB Filter and SCH Filter, one design: a query, what is done with the objects it matches and
//! with the others, examples, and the queries kept and used before.

use crate::shell::panel_parts::{CONTROL, button, empty, field, fold, list, main_button, rule, section};
use crate::shell::panel_rows::{NOTE, ROW, Row, TEXT, line_text};
use crate::shell::{Shell, net_pick, prefs, prop_rows};
use crate::view::{self, Owner};
use coppercraft_engine::Sel;
use coppercraft_model::geom::Rect as GRect;
use egui::{Align, FontId, Id, Rect, Role, Sense, Stroke, Ui, WidgetInfo, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;
use std::collections::HashSet;

/// Which of the two filters, or of the two sets of [`Picks`].
pub const BOARD: usize = 0;
pub const SHEET: usize = 1;

/// How the objects that were not picked are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Others {
    Normal,
    Dim,
    Mask,
}

impl Others {
    /// How bright they are on a board.
    pub fn rest(self) -> f32 {
        match self {
            Others::Normal => 1.0,
            Others::Dim => view::DIMMED,
            Others::Mask => 0.07,
        }
    }

    /// How opaque the veil over them is on a sheet.
    pub fn veil(self) -> Option<u8> {
        match self {
            Others::Normal => None,
            Others::Dim => Some(0x80),
            Others::Mask => Some(0xC8),
        }
    }

    /// The choice of the three across `width`.
    pub fn choose(&mut self, ui: &mut Ui, width: f32) {
        let choices = [(Others::Normal, "Normal", "Draw the other objects as they are"), (Others::Dim, "Dim", "Dim the other objects"), (Others::Mask, "Mask", "Fade the other objects almost away")];
        if let Some(o) = prop_rows::segmented_in(ui, vec2(width, CONTROL), *self, &choices) {
            *self = o;
        }
    }
}

/// What picking a row of the PCB panel, or applying a filter, does.
#[derive(Clone, Copy)]
pub struct Picks {
    pub select: bool,
    pub zoom: bool,
    /// Let go of what was picked before; otherwise the new objects join it.
    pub clear: bool,
    pub others: Others,
}

impl Picks {
    /// Make sure that what is lit up differs from the rest.
    pub fn stand_out(&mut self) {
        if self.others == Others::Normal {
            self.others = Others::Mask;
        }
    }
}

/// The [`Picks`] of boards and of sheets.
pub struct Choices(pub [Picks; 2]);

impl Default for Choices {
    fn default() -> Self {
        Self([Picks { select: true, zoom: true, clear: true, others: Others::Mask }; 2])
    }
}

/// What a query found.
#[derive(Debug, PartialEq)]
pub struct Matches {
    pub count: usize,
    /// The pads of board parts it matched ("U1.3"): they light up, but only whole parts are selected.
    pads: Vec<String>,
    /// Graphics inside parts it matched but did not select, such as silkscreen lines.
    primitives: usize,
    warnings: Vec<String>,
}

/// The line that says how many objects a query matched.
fn matched_text(count: usize, primitives: usize) -> String {
    if count == 0 && primitives > 0 {
        format!("0 objects match ({} {} inside parts are not selected)", primitives, if primitives == 1 { "line" } else { "lines" })
    } else if count == 1 {
        "1 object matches".into()
    } else {
        format!("{count} objects match")
    }
}

type Answer = Result<Matches, String>;

/// One of the two filters.
#[derive(Default)]
pub struct Find {
    pub text: String,
    /// The last answer, with the edit count and the text it was for.
    pub out: Option<((u64, String), Answer)>,
    /// Apply it on the next frame.
    go: bool,
    /// Search every sheet.
    all: bool,
    /// The queries used, the newest last.
    history: Vec<String>,
}

impl Find {
    pub fn set(&mut self, text: &str, apply: bool) {
        self.text = text.into();
        self.go = apply;
    }

    fn used(&mut self, query: &str) {
        self.history.retain(|h| h != query);
        self.history.push(query.into());
        let old = self.history.len().saturating_sub(20);
        self.history.drain(..old);
    }

    /// Add `term` to what is typed.
    fn join(&mut self, term: &str) {
        let q = self.text.trim();
        self.text = if q.is_empty() { term.into() } else { format!("{q} and {term}") };
    }
}

struct Side {
    hint: &'static str,
    pick: &'static str,
    examples: &'static [(&'static str, &'static str)],
    helper: &'static [(&'static str, &'static str)],
}

const SIDES: [Side; 2] = [
    Side {
        hint: "InNet('GND') and IsVia",
        pick: "Pick from board",
        examples: &[
            ("All vias", "IsVia"),
            ("Everything on GND", "InNet('GND')"),
            ("Parts on the bottom", "IsComponent and OnLayer('Bottom Layer')"),
            ("All polygons", "IsPolygon"),
        ],
        helper: &[
            ("IsComponent", "Parts"),
            ("IsPad", "Pads"),
            ("IsSmdPad", "Surface-mount pads"),
            ("IsThruPad", "Through-hole pads"),
            ("IsComponentPad", "Pads of parts"),
            ("IsTrack", "Tracks"),
            ("IsArc", "Arcs"),
            ("IsVia", "Vias"),
            ("IsPolygon", "Polygons"),
            ("IsRegion", "Regions"),
            ("IsFill", "Fills"),
            ("IsText", "Text"),
            ("IsKeepout", "Keepouts"),
            ("InNet('GND')", "On a net"),
            ("InNetClass('Power')", "On a net of a class"),
            ("InAnyNet", "On any net"),
            ("InDifferentialPair", "In a differential pair"),
            ("InComponent('U1')", "In a part"),
            ("InComponentClass('IO')", "In a part of a class"),
            ("HasFootprint('RES-0603')", "Parts with a footprint"),
            ("OnLayer('Top Layer')", "On a layer"),
            ("InPolygon", "Inside a polygon"),
            ("InRoom('USB')", "Inside a room"),
        ],
    },
    Side {
        hint: "IsComponent and Comment = '10k'",
        pick: "Pick from sheet",
        examples: &[("All 10k resistors", "IsComponent and Comment = '10k'"), ("Everything on GND", "Net = 'GND'"), ("All ICs", "Designator Like 'U*'"), ("All net labels", "IsNetLabel")],
        helper: &[
            ("IsComponent", "Parts"),
            ("IsWire", "Wires"),
            ("IsBus", "Buses"),
            ("IsNetLabel", "Net labels"),
            ("IsPowerPort", "Power ports"),
            ("IsPort", "Ports"),
            ("IsSheetSymbol", "Sheet symbols"),
            ("IsJunction", "Junctions"),
            ("Net = 'GND'", "On a net"),
            ("Name = 'SDA'", "With a name"),
            ("Designator Like 'R*'", "Parts by designator"),
            ("Comment = '10k'", "Parts by comment or value"),
            ("LibRef = 'RES-0603'", "Parts by library reference"),
            ("Footprint = 'RES-0603'", "Parts by footprint"),
        ],
    },
];

/// What the user asked for this frame.
#[derive(PartialEq, Eq)]
enum Act {
    None,
    Apply,
    Clear,
}

/// The box the query is typed in. True when Ctrl+Enter (Cmd+Enter on a Mac) was pressed in it.
fn query_text(ui: &mut Ui, side: usize, text: &mut String) -> bool {
    let t = Tokens::get();
    let id = Id::unique(("filter query", side));
    let edge = if ui.memory(|m| m.has_focus(id)) { t.accent } else { t.control_border };
    let frame = egui::Frame::NONE.fill(t.control_fill).corner_radius(6).inner_margin(egui::Margin::symmetric(9, 6)).stroke(Stroke::new(1.0, edge));
    let edit = egui::TextEdit::multiline(text).id(id).hint_text(SIDES[side].hint).font(FontId::proportional(TEXT)).desired_rows(4).desired_width(f32::INFINITY).frame(frame);
    let r = ui.add(edit);
    r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.command)
}

/// A named query: its name over the query itself. True when it was clicked.
fn example(ui: &mut Ui, name: &str, query: &str) -> bool {
    let t = Tokens::get();
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{name}, {query}")));
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(r.expand2(vec2(4.0, 0.0)), t.radius_sm, t.hover);
    }
    let line = |top: f32| Rect::from_min_size(pos2(r.left(), r.top() + top), vec2(r.width(), 16.0));
    line_text(ui, line(2.0), Align::Min, name, FontId::proportional(TEXT), t.form_ink);
    line_text(ui, line(17.0), Align::Min, query, FontId::proportional(NOTE), t.form_dim);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Use this query and apply it").clicked()
}

/// How many are in a fold, at its right.
fn count(ui: &mut Ui, n: usize) {
    let t = Tokens::get();
    ui.add_space(4.0);
    ui.label(egui::RichText::new(n.to_string()).size(NOTE).color(t.form_dim));
}

impl Find {
    /// What the last Apply found, or why it did not.
    fn answer(&self, ui: &mut Ui, edits: u64) {
        let t = Tokens::get();
        let say = |ui: &mut Ui, text: &str, ink| ui.add(egui::Label::new(egui::RichText::new(text).size(TEXT).color(ink)).wrap());
        match self.out.as_ref().filter(|(k, _)| k.0 == edits && k.1 == self.text.trim()) {
            None => {
                say(ui, "Type a query, then Apply", t.form_dim);
            }
            Some((_, Err(e))) => {
                say(ui, e, t.form_error);
            }
            Some((_, Ok(m))) => {
                say(ui, &matched_text(m.count, m.primitives), if m.count == 0 { t.form_dim } else { t.form_success });
                m.warnings.iter().for_each(|w| {
                    say(ui, w, t.form_dim);
                });
                if !m.pads.is_empty() {
                    fold(ui, "filter pads", "Pads of parts", Some(m.pads.len()), false, |_| {}, |ui| {
                        list(ui, m.pads.len(), |ui, i| {
                            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                            line_text(ui, r.translate(vec2(Row::indent(0), 0.0)), Align::Min, &m.pads[i], FontId::proportional(TEXT), t.form_ink);
                        });
                    });
                }
            }
        }
    }
}

impl Shell {
    pub(super) fn pn_filter(&mut self, ui: &mut Ui) {
        match self.board_index() {
            Some(bi) => self.pn_find_objects(ui, BOARD, bi),
            None => empty(ui, "", "Open a PCB document to find objects on it.", |_| {}),
        }
    }

    pub(super) fn pn_sch_filter(&mut self, ui: &mut Ui) {
        match self.sheet_index() {
            Some(si) => self.pn_find_objects(ui, SHEET, si),
            None => empty(ui, "", "Open a schematic document to find objects on it.", |_| {}),
        }
    }

    fn pn_find_objects(&mut self, ui: &mut Ui, side: usize, doc: usize) {
        let what = &SIDES[side];
        let mut act = Act::None;
        let find = &mut self.pn.finds[side];
        section(ui, "Find objects that match", None, None);
        if query_text(ui, side, &mut find.text) {
            act = Act::Apply;
        }
        ui.horizontal_wrapped(|ui| {
            let r = button(ui, "Query Helper", "Add a condition to the query");
            egui::Popup::menu(&r).show(|ui| {
                egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                    for (term, about) in what.helper {
                        if ui.add(egui::Button::new(*term).shortcut_text(*about)).clicked() {
                            find.join(term);
                        }
                    }
                });
            });
            let picking = find_net(ui, side, what.pick);
            if let Some(net) = picking {
                if side == BOARD {
                    net_pick::add_in_net(&mut find.text, &net);
                } else {
                    let term = format!("Net = '{}'", net.replace('\'', "''"));
                    let q = find.text.trim();
                    find.text = if q.is_empty() { term } else { format!("{q} or {term}") };
                }
            }
        });
        find.answer(ui, self.session.edits);
        rule(ui);
        let picks = &mut self.pn.picks.0[side];
        for (on, name, tip) in [
            (&mut picks.select, "Select", "Make the objects that match the selection"),
            (&mut picks.zoom, "Zoom", "Zoom to the objects that match"),
            (&mut picks.clear, "Clear existing", "Let go of what was found and selected before; off adds to it"),
        ] {
            *on = prop_rows::toggle_in(ui, CONTROL, name, tip, *on).unwrap_or(*on);
        }
        if side == SHEET {
            find.all = prop_rows::toggle_in(ui, CONTROL, "All sheets", "Search every sheet, not only this one", find.all).unwrap_or(find.all);
        }
        field(ui, "Others", "How the objects that do not match are drawn", |ui, width| picks.others.choose(ui, width));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let half = (ui.available_width() - 8.0) / 2.0;
            ui.spacing_mut().item_spacing.x = 8.0;
            let keys = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Enter));
            if main_button(ui, "Apply", &format!("Run the query ({keys})"), half) {
                act = Act::Apply;
            }
            if ui.add_sized(vec2(half, CONTROL), |ui: &mut Ui| wide(ui, half)).on_hover_text("Clear the query, the selection and what is lit up (Shift+C)").clicked() {
                act = Act::Clear;
            }
        });
        let mut used = None;
        ui.add_space(4.0);
        section(ui, "Examples", None, None);
        for (name, q) in what.examples {
            if example(ui, name, q) {
                used = Some(q.to_string());
            }
        }
        let kept = prefs::get().favorites[side].clone();
        let mut keep = None;
        fold(ui, ("filter favorites", side), "Favorites", None, false, |ui| count(ui, kept.len()), |ui| {
            let now = find.text.trim();
            if !now.is_empty() && !kept.iter().any(|q| q == now) && button(ui, "Save this query", "Keep the query above as a favorite").clicked() {
                keep = Some(kept.iter().cloned().chain([now.to_string()]).collect::<Vec<_>>());
            } else if kept.is_empty() {
                crate::shell::panel_parts::dim(ui, "Type a query, then save it here.");
            }
            for q in &kept {
                let r = Row::new(None, q).show(ui, ui.scope_id().with(("favorite", q)), || format!("{q}\nClick to use it. Right-click to remove it."));
                if r.clicked() {
                    used = Some(q.clone());
                }
                r.context_menu(|ui| {
                    if ui.button("Remove").clicked() {
                        keep = Some(kept.iter().filter(|k| *k != q).cloned().collect());
                        ui.close();
                    }
                });
            }
        });
        fold(ui, ("filter history", side), "History", None, false, |ui| count(ui, find.history.len()), |ui| {
            for q in find.history.iter().rev() {
                if Row::new(None, q).show(ui, ui.scope_id().with(("used", q)), || q.clone()).clicked() {
                    used = Some(q.clone());
                }
            }
        });
        if let Some(q) = used {
            find.text = q;
            act = Act::Apply;
        }
        if std::mem::take(&mut find.go) {
            act = Act::Apply;
        }
        if let Some(list) = keep && let Err(e) = prefs::set_favorites(side, list) {
            self.messages.push(e);
        }
        match act {
            Act::None => {}
            Act::Apply => self.pn_find_apply(side, doc),
            Act::Clear => {
                (find.out, find.text) = (None, String::new());
                self.dispatch("edit.clear_filter");
            }
        }
    }

    /// Run the query on `doc` and light up, select and zoom to what matches, as ticked.
    fn pn_find_apply(&mut self, side: usize, doc: usize) {
        let (picks, find) = (self.pn.picks.0[side], &self.pn.finds[side]);
        let q = find.text.trim().to_string();
        let mut params = json!({"query": q, "select": false});
        if side == BOARD || !find.all {
            params[["board", "sheet"][side]] = json!(doc);
        }
        let out = self.session.run(["pcb.select.query", "sch.select.query"][side], params).map_err(|e| e.to_string());
        let key = (self.session.edits, q.clone());
        let found = match out {
            Ok(v) => v,
            Err(e) => {
                self.pn.finds[side].out = Some((key, Err(e)));
                return;
            }
        };
        let texts = |k: &str| found[k].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        let items: Vec<Sel> = found["items"].as_array().into_iter().flatten().filter_map(|i| sel(side, i)).collect();
        let find = &mut self.pn.finds[side];
        find.out = Some((key, Ok(Matches { count: found["count"].as_u64().unwrap_or(0) as usize, pads: texts("pads"), primitives: found["footprint_primitives"].as_u64().unwrap_or(0) as usize, warnings: texts("warnings") })));
        find.used(&q);
        if picks.clear {
            self.set_net_hl(None);
            self.pn.unmask();
        }
        let around = if side == BOARD { self.pn_light(doc, items.iter().filter_map(owner).collect()) } else { self.pn_light_sheet(doc, &items) };
        if picks.select {
            let picked: Vec<Sel> = items.into_iter().filter(|s| !matches!(s, Sel::Part { .. }) || self.part_text(s)).collect();
            self.pn_pick(picked, picks.clear);
        }
        if picks.zoom && let Some(r) = around {
            self.pn_zoom_to(r);
        }
    }

    /// Light up `ids` on board `bi`, with what already is. Gives the box around them.
    pub(super) fn pn_light(&mut self, bi: usize, ids: HashSet<Owner>) -> Option<GRect> {
        let around = self.session.project.boards.get(bi).and_then(|b| view::owners_box(b, &ids));
        match &mut self.pn.lit {
            Some((board, lit)) if *board == bi => lit.extend(ids),
            lit => *lit = Some((bi, ids)),
        }
        around
    }

    /// [`Self::pn_light`] on a sheet.
    fn pn_light_sheet(&mut self, si: usize, items: &[Sel]) -> Option<GRect> {
        let ids: HashSet<u64> = items.iter().filter_map(|s| match *s {
            Sel::Sheet { sheet, id } if sheet == si => Some(id),
            _ => None,
        }).collect();
        let sheet = self.session.project.sheets.get(si)?;
        let around = sheet.items.iter().filter(|i| ids.contains(&i.id.0)).map(|i| view::sheet_item_box(i)).reduce(GRect::union);
        match &mut self.pn.sch_mask {
            Some((sheet, lit)) if *sheet == si => lit.extend(ids),
            lit => *lit = Some((si, ids.into_iter().collect())),
        }
        around
    }

    /// Select `items`, or with `clear` off add them to the selection.
    pub(super) fn pn_pick(&mut self, items: Vec<Sel>, clear: bool) {
        let mut all = if clear { vec![] } else { self.session.selection.clone() };
        let had: HashSet<Sel> = all.iter().copied().collect();
        all.extend(items.into_iter().filter(|i| !had.contains(i)));
        self.pn_select(all);
    }
}

/// The Clear button, as wide as Apply.
fn wide(ui: &mut Ui, width: f32) -> egui::Response {
    let t = Tokens::get();
    ui.add(egui::Button::new(egui::RichText::new("Clear").size(TEXT).color(t.form_ink)).min_size(vec2(width, CONTROL)).corner_radius(6).fill(egui::Color32::TRANSPARENT).stroke(Stroke::new(1.0, t.control_border)))
}

/// The button that takes a net from the canvas, and the net once one was clicked.
fn find_net(ui: &mut Ui, side: usize, name: &str) -> Option<String> {
    let salt = ("filter net", side);
    let mine = Id::unique(salt);
    let on = net_pick::active() && ui.data(|d| d.get_temp::<bool>(mine)).unwrap_or(false);
    let r = button(ui, if on { "Cancel picking" } else { name }, "Click copper, a pad or a wire to add its net to the query");
    if r.clicked() {
        if on { net_pick::cancel() } else { net_pick::start(salt) }
        ui.data_mut(|d| d.insert_temp(mine, !on));
    }
    net_pick::take(salt)
}

fn sel(side: usize, v: &Value) -> Option<Sel> {
    if side == BOARD {
        return serde_json::from_value(v.clone()).ok();
    }
    Some(Sel::Sheet { sheet: v["sheet"].as_u64()? as usize, id: v["id"].as_u64()? })
}

/// Whose drawing a selected thing on a board is.
pub(super) fn owner(s: &Sel) -> Option<Owner> {
    match *s {
        Sel::Board { id, .. } => Some((id, 0)),
        Sel::Part { id, item, .. } => Some((id, item)),
        Sel::Sheet { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::DocKind;

    fn shell(kind: DocKind) -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.session = crate::shell::new_project::session_from(&crate::shell::new_project::script(include_str!("../../../../../examples/led-board/design.json"))).unwrap();
        s.rebuild_docs();
        s.active = s.docs.iter().position(|d| d.kind == kind).unwrap();
        s
    }

    fn apply(s: &mut Shell, side: usize, q: &str) -> usize {
        s.pn.finds[side].text = q.into();
        s.pn_find_apply(side, 0);
        s.pn.finds[side].out.as_ref().unwrap().1.as_ref().unwrap().count
    }

    #[test]
    fn the_pcb_filter_lights_selects_and_adds() {
        let mut s = shell(DocKind::Pcb);
        let b = s.session.project.boards[0].clone();
        let tracks = apply(&mut s, BOARD, "IsTrack");
        assert!(tracks > 0);
        assert_eq!((s.session.selection.len(), s.pn.lit.as_ref().unwrap().1.len()), (tracks, tracks));
        // Clear existing off: the parts join the tracks.
        s.pn.picks.0[BOARD].clear = false;
        let parts = apply(&mut s, BOARD, "IsComponent");
        assert_eq!((parts, s.session.selection.len()), (b.components.len(), tracks + parts));
        // On: only the pads are left. A part's pad lights up and does not select the part.
        s.pn.picks.0[BOARD].clear = true;
        let pads = apply(&mut s, BOARD, "InComponent('R1') and IsPad");
        let r1 = b.components.iter().find(|c| c.designator == "R1").unwrap().id.0;
        let lit = &s.pn.lit.as_ref().unwrap().1;
        assert!(pads == 2 && lit.len() == 2 && lit.iter().all(|o| o.0 == r1 && o.1 != 0), "{lit:?}");
        assert!(s.session.selection.is_empty());
        assert_eq!(s.pn.lit(0, None).rest, Others::Mask.rest());
        s.pn.picks.0[BOARD].others = Others::Dim;
        assert_eq!(s.pn.lit(0, None).rest, view::DIMMED);
        s.pn.picks.0[BOARD].others = Others::Normal;
        assert_eq!(s.pn.lit(0, None).rest, 1.0);
        assert!(s.pn.lit(1, None).ids.is_none(), "another board is as it was");
        // Highlighting a net takes its place, and a wrong query says so and changes nothing.
        s.set_net_hl(Some("VIN".into()));
        assert!(s.pn.lit.is_none());
        s.pn.finds[BOARD].text = "InNet('GND' and".into();
        s.pn_find_apply(BOARD, 0);
        assert!(s.pn.finds[BOARD].out.as_ref().unwrap().1.is_err());
        assert_eq!(s.pn.finds[BOARD].history, ["IsTrack", "IsComponent", "InComponent('R1') and IsPad"]);
    }

    #[test]
    fn the_sch_filter_masks_the_others_as_chosen() {
        let mut s = shell(DocKind::Schematic);
        let wires = apply(&mut s, SHEET, "IsWire");
        assert!(wires > 0 && s.session.selection.len() == wires);
        assert!(s.pn.sch_masked(0).is_some_and(|m| m.0.len() == wires && m.1 == 0xC8));
        s.pn.picks.0[SHEET].others = Others::Dim;
        assert_eq!(s.pn.sch_masked(0).unwrap().1, 0x80, "no need to apply it again");
        s.pn.picks.0[SHEET].others = Others::Normal;
        assert!(s.pn.sch_masked(0).is_none());
        s.pn.mask_sheet(0, vec![1]);
        assert!(s.pn.sch_masked(0).is_some(), "asking for a mask shows one");
    }

    #[test]
    fn a_term_joins_what_is_typed() {
        let mut f = Find::default();
        f.join("IsVia");
        f.join("InNet('GND')");
        assert_eq!(f.text, "IsVia and InNet('GND')");
        (0..30).for_each(|i| f.used(&format!("q{i}")));
        f.used("q15");
        assert_eq!((f.history.len(), f.history.last().unwrap().as_str(), f.history[0].as_str()), (20, "q15", "q10"));
    }

    #[test]
    fn the_pcb_filter_selects_part_texts_and_says_when_only_lines_match() {
        let mut s = shell(DocKind::Pcb);
        let texts = apply(&mut s, BOARD, "IsText");
        assert!(texts > 0);
        assert_eq!(s.session.selection.len(), texts);
        assert!(s.session.selection.iter().any(|x| s.part_text(x)), "a part's text is selected");
        let n = apply(&mut s, BOARD, "IsTrack and InComponent('R1')");
        assert_eq!(n, 0);
        let m = s.pn.finds[BOARD].out.as_ref().unwrap().1.as_ref().unwrap();
        assert!(m.primitives > 0);
        let line = matched_text(m.count, m.primitives);
        assert!(line.contains("0 objects match") && line.contains("inside parts are not selected"), "{line}");
        assert_eq!(matched_text(0, 12), "0 objects match (12 lines inside parts are not selected)");
    }
}
