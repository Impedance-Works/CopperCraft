//! The document tabs above the editor, as Altium's: a project opens with none, the Projects tree
//! opens them, and closing one (its x, Cmd+W on macOS or Ctrl+F4) keeps the document in the project. When the
//! tabs no longer fit, the ones of each document type fold into one tab with a count and a list,
//! and only the active document keeps a tab of its own.

use super::footprint_tools::save::Then;
use super::{Doc, DocKey, DocKind, Page, Shell, doc_windows, icons, popout, tools};
use egui::{Color32, Response, Sense, Ui, Vec2};
use serde_json::json;

/// The document types, by icon name (see [`icons::doc`]), with their grouped tab label.
const TYPES: [(&str, &str); 9] = [("schematic", "Schematic"), ("pcb", "PCB"), ("panel", "Panel"), ("symbol", "Symbol"), ("footprint", "Footprint"), ("bom", "Bill of Materials"), ("outjob", "Export Set"), ("gerber", "Gerber"), ("drc", "DRC Report")];

/// What a click on the tabs asked for, done after they are drawn.
pub(super) enum Act {
    Show(usize),
    Close(CloseTabs, usize),
    Move { from: DocKey, target: usize, after: bool },
    /// Open it in a window of its own.
    Out(usize, popout::Out),
}

#[derive(Clone, Copy)]
pub(super) enum CloseTabs { One, Others, All, Type }

struct DragTab(DocKey);

/// The strip over the editor, or the Mac's top row, where tabs scroll rather than fold.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Style { Strip, Row }

/// How one tab is drawn: in the strip with or without the line after it, or in the top row.
#[derive(Clone, Copy)]
enum Look { Strip { sep: bool }, Row { dirty: bool } }

/// The menu of a tab; `out` when it can have a window of its own, `moves` the other windows it can go to.
fn close_menu(resp: &Response, tab: usize, key: &DocKey, count: usize, same_type: usize, group: bool, out: bool, moves: &[(String, usize)], act: &mut Option<Act>) {
    resp.context_menu(|ui| {
        if out && ui.button("Open in Its Own Window").clicked() {
            *act = Some(Act::Out(tab, doc_windows::beside(ui.ctx())));
            ui.close();
        }
        if !group {
            for (label, target) in moves {
                if ui.button(label).clicked() {
                    *act = Some(Act::Move { from: key.clone(), target: *target, after: false });
                    ui.close();
                }
            }
        }
        if out || !group && !moves.is_empty() {
            ui.separator();
        }
        let mut item = |label: &str, command, enabled| {
            if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                *act = Some(Act::Close(command, tab));
                ui.close();
            }
        };
        if !group {
            item("Close", CloseTabs::One, true);
            item("Close Others", CloseTabs::Others, count > 1);
        }
        item("Close All", CloseTabs::All, count > 0);
        if group {
            item("Close Group", CloseTabs::Type, same_type > 0);
        } else {
            item("Close All of This Type", CloseTabs::Type, same_type > 1);
        }
    });
}

fn reorder_on_drop(resp: &Response, ui: &Ui, i: usize, key: &DocKey, horizontal: bool, act: &mut Option<Act>) {
    resp.dnd_set_drag_payload(DragTab(key.clone()));
    let Some(payload) = resp.dnd_hover_payload::<DragTab>() else { return };
    if payload.0 == *key {
        return;
    }
    let pointer = ui.input(|input| input.pointer.interact_pos()).unwrap_or(resp.rect.center());
    let rect = resp.rect;
    let after = if horizontal { pointer.x > rect.center().x } else { pointer.y > rect.center().y };
    let stroke = egui::Stroke::new(2.0, ui.visuals().selection.stroke.color);
    if horizontal {
        ui.painter().vline(if after { rect.right() } else { rect.left() }, rect.y_range(), stroke);
    } else {
        ui.painter().hline(rect.x_range(), if after { rect.bottom() } else { rect.top() }, stroke);
    }
    if resp.dnd_release_payload::<DragTab>().is_some() {
        *act = Some(Act::Move { from: payload.0.clone(), target: i, after });
    }
}

/// A folder tab: one shape with rounded top corners standing on the strip's bottom edge, holding
/// the type icon, the name and (when `close`) an x that shows on the active and hovered tab. The
/// active tab takes the editor's colour `fill`, so it runs on into the document; `sep` draws the
/// thin line between two inactive tabs. Middle click closes. In the top row it is rounded all
/// round, with a dot for unsaved changes.
/// Returns (the tab response, shown, closed).
fn tab(ui: &mut Ui, icon: &str, name: &str, on: bool, fill: Color32, close: bool, look: Look) -> (egui::Response, bool, bool) {
    let (sep, dot) = match look {
        Look::Strip { sep } => (sep, None),
        Look::Row { dirty } => (false, Some(dirty)),
    };
    let t = solidcraft_theme::Tokens::get();
    let font = egui::TextStyle::Button.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(name.to_string(), font, Color32::WHITE);
    let (pad, gap, x) = (10.0, 6.0, if close { 16.0 } else { 0.0 });
    let changed = if dot == Some(true) { 13.0 } else { 0.0 };
    let size = egui::vec2(pad + 16.0 + gap + galley.size().x + changed + if close { gap + x } else { 0.0 } + pad, TAB_HEIGHT);
    let sense = if close { Sense::click_and_drag() } else { Sense::click() };
    let (r, resp) = ui.allocate_exact_size(size, sense);
    let xr = egui::Rect::from_center_size(egui::pos2(r.max.x - pad - x / 2.0, r.center().y), Vec2::splat(x));
    let xresp = close.then(|| ui.interact(xr, resp.id.with("x"), Sense::click()).on_hover_text("Close (the project keeps the document)"));
    let hovered = resp.hovered() || xresp.as_ref().is_some_and(|x| x.hovered());
    let p = ui.painter();
    let foot = if dot.is_some() { 6 } else { 0 };
    let corners = egui::CornerRadius { nw: 6, ne: 6, sw: foot, se: foot };
    let ink = if on {
        p.rect_filled(r, corners, fill);
        // The top row is nearly the editor's colour in the light theme: an edge keeps the tab seen.
        if dot.is_some() {
            p.rect_stroke(r, corners, ui.visuals().widgets.noninteractive.bg_stroke, egui::StrokeKind::Inside);
        }
        if fill.r() as u32 + fill.g() as u32 + fill.b() as u32 > 3 * 128 { Color32::from_gray(0x20) } else { Color32::from_gray(0xF0) }
    } else {
        if hovered {
            p.rect_filled(r, corners, t.hover);
        } else if sep {
            p.vline(r.max.x, r.y_range().shrink(7.0), egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color));
        }
        if hovered { ui.visuals().text_color() } else { ui.visuals().weak_text_color() }
    };
    let icon_r = egui::Rect::from_min_size(egui::pos2(r.min.x + pad, r.center().y - 8.0), Vec2::splat(16.0));
    icons::doc(p, icon_r, icon_of(icon));
    let end = icon_r.max.x + gap + galley.size().x;
    p.galley_with_override_text_color(egui::pos2(icon_r.max.x + gap, r.center().y - galley.size().y / 2.0), galley, ink);
    if changed > 0.0 {
        p.circle_filled(egui::pos2(end + 9.0, r.center().y), 3.5, ink);
    }
    if let Some(dirty) = dot {
        let said = if dirty { format!("{name}, unsaved changes") } else { name.to_string() };
        resp.widget_info(|| egui::WidgetInfo::selected(egui::accesskit::Role::Tab, true, on, &said));
    }
    if let Some(xresp) = xresp.as_ref().filter(|_| on || hovered) {
        if xresp.hovered() {
            p.circle_filled(xr.center(), x / 2.0, if on { ink.gamma_multiply(0.15) } else { t.hover.gamma_multiply(1.6) });
        }
        let (c, d) = (xr.center(), 3.5);
        let stroke = egui::Stroke::new(1.2, if xresp.hovered() { ink } else { ink.gamma_multiply(0.7) });
        p.line_segment([c + egui::vec2(-d, -d), c + egui::vec2(d, d)], stroke);
        p.line_segment([c + egui::vec2(-d, d), c + egui::vec2(d, -d)], stroke);
    }
    let closed = xresp.is_some_and(|x| x.clicked()) || (close && resp.middle_clicked());
    let shown = resp.clicked() && !closed;
    (resp, shown, closed)
}

/// A document in a grouped tab's list: icon, name and close button. Returns (shown, closed).
fn row(ui: &mut Ui, icon: &str, name: &str, on: bool) -> (Response, bool, bool) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    icons::doc(ui.painter(), r, icon_of(icon));
    let response = ui.add(egui::Button::selectable(on, name).sense(Sense::click_and_drag()));
    let shown = response.clicked();
    let closed = ui.add(egui::Button::new("x").small().frame(false)).on_hover_text("Close (the project keeps the document)").clicked();
    (response, shown, closed)
}

/// The height of a document tab.
const TAB_HEIGHT: f32 = 28.0;

/// The icon file for a document type; part editor documents use the library icon.
fn icon_of(ty: &str) -> &str {
    match ty {
        "symbol" | "footprint" => "library",
        "drc" => "rules",
        "bom" => "outjob",
        _ => ty,
    }
}

impl Shell {
    pub(super) fn doc_key(&self, kind: DocKind, page: Page) -> Option<DocKey> {
        match page {
            Page::Design(i) => self.pn_doc_id(kind, i).map(|id| DocKey::Design(kind, id)),
            Page::Part(i) => self.session.editing.get(i).map(|p| DocKey::Part(kind, p.key())),
            Page::Bom => Some(DocKey::Bom),
            Page::Stack(i) => self.pn.stacks.get(i).map(|&id| DocKey::Stack(id)),
            Page::Report(i) => {
                let report = self.check_reports.get(i)?;
                Some(if report.erc { DocKey::Erc } else { DocKey::Drc(report.board_id) })
            }
            Page::Gerber(_) => self.gv.gv_path(page).map(DocKey::Gerber),
            Page::OutputJob(_) => self.oj.oj_path(page).map(DocKey::OutputJob),
        }
    }

    /// The id of the open part with editor key `key`.
    pub(super) fn part_id_of(&self, key: u64) -> Option<&str> {
        self.session.editing.iter().find(|p| p.key() == key).map(|p| p.id.as_str())
    }

    /// Where a part open in the editor comes from, for its tab's tooltip.
    pub(super) fn doc_origin(&self, i: usize) -> Option<String> {
        let doc = self.docs.get(i)?;
        let p = self.session.editing.get(doc.page.part()?)?;
        let s = &self.session;
        let say = |from: String| {
            Some(match self.pn.fp_from.get(&p.id) {
                Some(part) => format!("{from}, opened from {part}"),
                None => from,
            })
        };
        if s.copied_from.contains_key(&p.id) {
            return say("Built-in".into());
        }
        if let Some((lib, _)) = s.pinned.get(&p.id) {
            return say(lib.clone());
        }
        if s.project_parts.iter().any(|id| id.eq_ignore_ascii_case(&p.id)) {
            return say("Project".into());
        }
        if let Some(file) = s.part_files.get(&p.id) {
            let same = |a: &std::path::Path, b: &std::path::Path| a.canonicalize().unwrap_or_else(|_| a.to_path_buf()) == b.canonicalize().unwrap_or_else(|_| b.to_path_buf());
            if let Some((lib, _)) = s.pinned.values().find(|(_, f)| same(f, file)) {
                return say(lib.clone());
            }
            if s.project_lib_path().is_some_and(|own| same(&own, file)) {
                return say("Project".into());
            }
            if let Some(stem) = file.file_stem() {
                return say(stem.to_string_lossy().into_owned());
            }
        }
        say("Project".into())
    }

    /// The document type of the tab at `i` (a key of [`TYPES`]).
    fn dt_type(&self, i: usize) -> &'static str {
        let d = &self.docs[i];
        let other = if d.kind == DocKind::Schematic { "symbol" } else { "footprint" };
        match d.page {
            Page::OutputJob(_) => if self.oj_is(i) { "outjob" } else { other },
            Page::Report(_) => if self.dr_is(i) { "drc" } else { other },
            Page::Gerber(_) => if self.gv_is(i) { "gerber" } else { other },
            Page::Stack(_) => if self.st_is(i) { "pcb" } else { other },
            Page::Bom => if self.bom_is(i) { "bom" } else { other },
            Page::Part(_) => other,
            Page::Design(_) => match d.kind {
                DocKind::Schematic => "schematic",
                DocKind::Pcb => {
                    if d.board().and_then(|i| self.session.project.boards.get(i)).is_some_and(|b| !b.arrays.is_empty()) {
                        "panel"
                    } else {
                        "pcb"
                    }
                }
            },
        }
    }

    pub(super) fn update_document_changes(&mut self) {
        let revision = self.session.document_change_revision();
        if self.document_change_revision != Some(revision) {
            self.document_changes = self.session.document_changes();
            self.document_change_revision = Some(revision);
            self.fp_forget_closed();
        }
    }

    pub(super) fn document_changed(&self, kind: DocKind, page: Page) -> bool {
        match page {
            Page::Stack(_) => self.st_board_of(page).and_then(|b| self.document_changes.boards.get(b)).copied().unwrap_or(false),
            Page::Part(i) => self.document_changes.parts.get(i).is_some_and(|&(symbol, footprint)| {
                if kind == DocKind::Schematic { symbol } else { footprint }
            }),
            Page::Design(i) => match kind {
                DocKind::Schematic => self.document_changes.sheets.get(i),
                DocKind::Pcb => self.document_changes.boards.get(i),
            }.copied().unwrap_or(false),
            Page::Bom | Page::Report(_) | Page::Gerber(_) | Page::OutputJob(_) => false,
        }
    }

    /// The strip of document tabs above the editor; the tabs stand on its bottom edge.
    pub(super) fn doc_tab_strip(&mut self, ui: &mut Ui) {
        if super::top_row::used(ui.ctx()) {
            return self.top_row(ui);
        }
        self.update_document_changes();
        let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin { left: 6, right: 6, top: 4, bottom: 0 });
        egui::Panel::top("doc_tabs").frame(frame).show_separator_line(false).show(ui, |ui| self.doc_tabs(ui));
    }

    /// The colour of the editor of document `i` (the main window's when None), which its tab takes.
    pub(super) fn dt_fill_for(&self, i: Option<usize>) -> Color32 {
        let i = i.unwrap_or(self.active);
        match (self.docs.get(i).map(|d| d.kind), self.oj_is(i) || self.gv_is(i) || self.dr_is(i) || self.st_is(i) || self.bom_is(i)) {
            (Some(DocKind::Schematic), false) => Color32::from_gray(0xD8),
            (Some(DocKind::Pcb), false) => crate::view::palette().workspace(),
            _ => solidcraft_theme::Tokens::get().file_background,
        }
    }

    /// Draw the tabs `here`, with `shown` the one in front, and say what a click asked for. Returns the rectangles of the tabs drawn.
    pub(super) fn doc_tabs_row(&self, ui: &mut Ui, here: &[usize], shown: Option<usize>, fill: Color32, style: Style, act: &mut Option<Act>) -> Vec<egui::Rect> {
        let on = |i: usize| Some(i) == shown;
        let types: Vec<&str> = (0..self.docs.len()).map(|i| self.dt_type(i)).collect();
        ui.spacing_mut().item_spacing.x = if style == Style::Row { 4.0 } else { 0.0 };
        // Each tab is its padding, icon, name and close button.
        let font = egui::TextStyle::Button.resolve(ui.style());
        let labels: Vec<_> = self.docs.iter().map(|doc| {
            if style == Style::Strip && self.document_changed(doc.kind, doc.page) { format!("{} *", doc.name) } else { doc.name.clone() }
        }).collect();
        let width: f32 = here.iter().map(|&i| &labels[i]).map(|name| 64.0 + ui.painter().layout_no_wrap(name.clone(), font.clone(), Color32::WHITE).size().x).sum();
        let count = types.len();
        let mut tab_rects = Vec::new();
        {
            let mut draw_tab = |ui: &mut Ui, i: usize, sep: bool, act: &mut Option<Act>| {
                let look = match style {
                    Style::Strip => Look::Strip { sep },
                    Style::Row => Look::Row { dirty: self.document_changed(self.docs[i].kind, self.docs[i].page) },
                };
                let (resp, shown, closed) = tab(ui, types[i], &labels[i], on(i), fill, true, look);
                let resp = match resp.hovered().then(|| self.doc_origin(i)).flatten() {
                    Some(from) => resp.on_hover_text(format!("{}\nFrom {from}", self.docs[i].name)),
                    None => resp,
                };
                tab_rects.push(resp.rect);
                if style == Style::Row && on(i) {
                    // Brought into view when it comes to the front, not while the row is scrolled.
                    let key = egui::Id::unique(("top-row-shown", ui.ctx().viewport_id()));
                    if ui.data_mut(|d| d.get_temp::<DocKey>(key)).as_ref() != Some(&self.docs[i].key) {
                        resp.scroll_to_me(None);
                        ui.data_mut(|d| d.insert_temp(key, self.docs[i].key.clone()));
                    }
                }
                if closed {
                    *act = Some(Act::Close(CloseTabs::One, i));
                } else if shown {
                    *act = Some(Act::Show(i));
                }
                reorder_on_drop(&resp, ui, i, &self.docs[i].key, true, act);
                let out = self.out_on_drop(&resp, i, act);
                let same = types.iter().filter(|&&ty| ty == types[i]).count();
                let moves = self.window_moves(&self.docs[i].key);
                close_menu(&resp, i, &self.docs[i].key, count, same, false, out, &moves, act);
            };
            // Leave room for the variant list or the window's panel buttons at the end of the row.
            if style == Style::Row || width <= ui.available_width() - 160.0 {
                for (at, &i) in here.iter().enumerate() {
                    let sep = !on(i) && !here.get(at + 1).is_some_and(|&next| on(next));
                    draw_tab(ui, i, sep, act);
                }
            } else {
                if let Some(i) = shown {
                    draw_tab(ui, i, false, act);
                }
                for (ty, label) in TYPES {
                    let of: Vec<usize> = here.iter().copied().filter(|&i| types[i] == ty).collect();
                    if of.is_empty() {
                        continue;
                    }
                    let dirty = of.iter().any(|&i| self.document_changed(self.docs[i].kind, self.docs[i].page));
                    let marker = if dirty { " *" } else { "" };
                    // Room at the end of the name for the arrow, which is drawn: the font may have no such letter.
                    let (resp, ..) = tab(ui, ty, &format!("{label} ({}){marker}     ", of.len()), false, fill, false, Look::Strip { sep: true });
                    super::prop_rows::chevron(ui, egui::pos2(resp.rect.max.x - 15.0, resp.rect.center().y), true, ui.visuals().weak_text_color());
                    let resp = resp.on_hover_text(format!("{} open {label} documents", of.len()));
                    close_menu(&resp, of[0], &self.docs[of[0]].key, count, of.len(), true, false, &[], act);
                    egui::Popup::menu(&resp).show(|ui| {
                        for &i in &of {
                            ui.horizontal(|ui| {
                                let (resp, shown, closed) = row(ui, ty, &labels[i], on(i));
                                if closed {
                                    *act = Some(Act::Close(CloseTabs::One, i));
                                } else if shown {
                                    *act = Some(Act::Show(i));
                                }
                                reorder_on_drop(&resp, ui, i, &self.docs[i].key, false, act);
                                let out = self.out_on_drop(&resp, i, act);
                                let moves = self.window_moves(&self.docs[i].key);
                                close_menu(&resp, i, &self.docs[i].key, count, of.len(), false, out, &moves, act);
                            });
                        }
                        if act.is_some() {
                            ui.close();
                        }
                    });
                }
            }
        }
        // The free part of the row takes a tab dropped on it at the end.
        if let Some(&last) = here.last() {
            let free = ui.available_width().min(ui.clip_rect().right() - ui.cursor().left()).max(1.0);
            let rect = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(free, TAB_HEIGHT));
            let resp = ui.interact(rect, ui.id().with("tabs_end"), Sense::hover());
            if let Some(payload) = resp.dnd_hover_payload::<DragTab>()
                && payload.0 != self.docs[last].key
                && resp.dnd_release_payload::<DragTab>().is_some()
            {
                *act = Some(Act::Move { from: payload.0.clone(), target: last, after: true });
            }
        }
        ui.spacing_mut().item_spacing.x = 8.0;
        tab_rects
    }

    /// Do what a click on a tab asked for; `window` is the window whose tabs these are, None for main.
    pub(super) fn tab_act(&mut self, ctx: &egui::Context, act: Act, window: Option<u64>) {
        match act {
            Act::Show(i) => if window.is_some() { self.work_in(ctx, i) } else { self.show_doc(i) },
            Act::Close(what, i) => self.dt_close_requested(what, i),
            Act::Out(i, out) => self.window_open(i, out),
            Act::Move { from, target, after } => {
                if let Some(key) = self.docs.get(target).map(|d| d.key.clone()) {
                    self.tabs_move(&from, &key, after);
                }
            }
        }
    }

    fn doc_tabs(&mut self, ui: &mut Ui) {
        let mut act = None;
        let fill = self.dt_fill_for(self.main_doc());
        ui.horizontal(|ui| {
            self.home_tab(ui);
            if !self.pn_none_open() {
                // The tabs are the documents that have no window of their own.
                let main = self.main_doc().filter(|_| !self.home.active);
                let here: Vec<usize> = (0..self.docs.len()).filter(|&i| !self.is_out(i)).collect();
                let _ = self.doc_tabs_row(ui, &here, main, fill, Style::Strip, &mut act);
            }
            if !self.home.active {
                self.variant_combo(ui);
            }
        });
        if let Some(act) = act {
            let ctx = ui.ctx().clone();
            self.tab_act(&ctx, act, None);
        }
    }

    /// A tab let go outside the main window opens there. Returns whether this tab can.
    fn out_on_drop(&self, resp: &Response, i: usize, act: &mut Option<Act>) -> bool {
        if !self.can_leave(&resp.ctx, i) {
            return false;
        }
        if let Some(out) = popout::dragged_out(&resp.ctx, resp, doc_windows::size(&resp.ctx)) {
            *act = Some(Act::Out(i, out));
        }
        true
    }

    pub(super) fn dt_move(&mut self, from: usize, target: usize, after: bool) {
        if from == target || from >= self.docs.len() || target >= self.docs.len() {
            return;
        }
        let (from_key, target_key) = (self.docs[from].key.clone(), self.docs[target].key.clone());
        if self.win_index_of(&from_key) != self.win_index_of(&target_key) {
            return self.tabs_move(&from_key, &target_key, after);
        }
        let slot = target + usize::from(after);
        let to = slot - usize::from(from < slot);
        let doc = self.docs.remove(from);
        self.docs.insert(to, doc);
        self.active = if self.active == from {
            to
        } else {
            let active = self.active - usize::from(from < self.active);
            active + usize::from(to <= active)
        };
    }

    /// Make tab `i` the active document.
    pub(super) fn show_doc(&mut self, i: usize) {
        if self.active != i {
            self.st.selected_entry = None;
        }
        self.activate_doc(i);
        self.home.active = false;
        self.tool = tools::Tool::Select;
        self.pe_keep_tool();
    }

    pub(super) fn dt_close_requested(&mut self, what: CloseTabs, i: usize) {
        if self.pn_none_open() {
            return;
        }
        let docs: Vec<_> = self.docs.iter().enumerate().filter(|(at, _)| match what {
            CloseTabs::One => *at == i,
            CloseTabs::Others => *at != i,
            CloseTabs::All => true,
            CloseTabs::Type => self.dt_type(*at) == self.dt_type(i),
        }).map(|(_, doc)| doc.key.clone()).collect();
        self.dt_close_docs(docs);
    }

    /// Close these documents, asking first when one has changes to save.
    pub(super) fn dt_close_docs(&mut self, docs: Vec<DocKey>) {
        if self.typing() {
            return self.close_after_typing(docs);
        }
        self.dt_close_now(docs);
    }

    pub(super) fn dt_close_now(&mut self, docs: Vec<DocKey>) {
        if self.dt_need_save(&docs) && !super::recovery::automated() {
            self.guard(super::recovery::After::Tabs(docs));
        } else {
            self.dt_finish_close(docs);
        }
    }

    pub(in crate::shell) fn dt_request_single_close(&mut self, i: usize) {
        self.dt_close_requested(CloseTabs::One, i);
    }

    pub(super) fn dt_is_dirty(&self, doc: &Doc) -> bool {
        self.document_changed(doc.kind, doc.page)
            || matches!(&doc.key, DocKey::Part(_, key) if self.closed_part_tabs.iter().any(|(k, kind)| k == key && self.document_changed(*kind, doc.page)))
    }

    pub(super) fn dt_need_save(&mut self, keys: &[DocKey]) -> bool {
        !self.closing_changed(keys).is_empty()
    }

    /// Save what the tabs `keys` show, then `then`: what could not be saved is still changed.
    pub(super) fn dt_save_before_close(&mut self, keys: &[DocKey], then: impl FnOnce(&mut Shell) + 'static) {
        if self.job_refuses("Save") {
            return self.not_saved();
        }
        let mut save_project = false;
        let mut parts = std::collections::BTreeSet::new();
        for i in self.closing_changed(keys) {
            match &self.docs[i].key {
                DocKey::Design(..) | DocKey::Stack(_) => save_project = true,
                DocKey::Part(_, key) => if let Some(id) = self.part_id_of(*key) { parts.insert(id.to_string()); },
                _ => {}
            }
        }
        if self.fp_ask_first(&parts, Then::Close) {
            return then(self);
        }
        // A new part's library is beside the project file, so an unsaved project is saved first.
        save_project |= self.session.path.is_none() && parts.iter().any(|p| !self.session.part_files.contains_key(p));
        let save_parts = move |shell: &mut Shell| {
            if let Err(e) = coppercraft_engine::commands::part::save_for_tab_close(&mut shell.session, &parts) {
                shell.messages.push(e.to_string());
                shell.not_saved();
            }
            then(shell);
        };
        if !save_project {
            return save_parts(self);
        }
        self.save_design(false, |shell, saved| if saved { save_parts(shell) });
    }

    pub(super) fn dt_finish_close(&mut self, keys: Vec<DocKey>) {
        for key in keys {
            if let Some(i) = self.docs.iter().position(|doc| doc.key == key) {
                self.dt_close(i);
            }
        }
    }

    /// Close the tab at `i`; a sheet or board stays in the project, a part closes its editor.
    fn dt_close(&mut self, i: usize) {
        let Some(d) = self.docs.get(i) else { return };
        let (kind, page, design) = (d.kind, d.page, d.sheet().or(d.board()));
        if self.oj_is(i) {
            self.oj_close(i);
        } else if self.gv_is(i) {
            self.gv_close(i);
        } else if self.dr_is(i) {
            self.dr_close(i);
        } else if self.st_is(i) {
            self.st_close(i);
        } else if self.bom_is(i) {
            self.bom_close();
        } else {
            match page {
                Page::Design(_) => if let Some(index) = design { self.pn_close_doc(kind, index) },
                Page::Part(index) => {
                    if let Some(part) = self.session.editing.get(index) {
                        let (key, id) = (part.key(), part.id.clone());
                        if self.docs.iter().any(|doc| doc.page == page && doc.kind != kind) {
                            self.closed_part_tabs.push((key, kind));
                            self.rebuild_docs();
                        } else {
                            self.closed_part_tabs.retain(|(k, _)| *k != key);
                            self.engine("part.close", json!({"part": id}));
                        }
                    }
                }
                Page::Bom | Page::Stack(_) | Page::Report(_) | Page::Gerber(_) | Page::OutputJob(_) => {}
            }
        }
        if self.pn_none_open() {
            self.home_show();
        }
    }

    /// Window menu and close shortcuts: close the active document, or all of them.
    pub(super) fn dt_command(&mut self, command: &str) -> bool {
        match command {
            "window.close_document" => {
                if !self.home.active && !self.pn_none_open() {
                    self.dt_close_requested(CloseTabs::One, self.active);
                }
            }
            "app.close_all_documents" | "window.close_all_documents" => {
                self.dt_close_requested(CloseTabs::All, self.active);
            }
            _ => return false,
        }
        true
    }

    /// The editor area when no document is open: a hint to open one from the Projects panel.
    pub(super) fn dt_empty(&self, ui: &mut Ui) {
        let t = solidcraft_theme::Tokens::get();
        let r = ui.available_rect_before_wrap();
        ui.painter().rect_filled(r, 0.0, t.file_background);
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "Open a document from the Projects panel", egui::FontId::proportional(14.0), ui.visuals().weak_text_color());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_a_tab_preserves_the_active_document_and_view_across_rebuilds() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.engine("sch.sheet.add", json!({"name": "Second"})).unwrap();
        let from = shell.docs.iter().position(|doc| doc.sheet() == Some(1)).unwrap();
        shell.active = from;
        shell.docs[from].zoom = 0.42;
        shell.dt_move(from, 0, false);
        shell.rebuild_docs();
        assert_eq!(shell.active, 0);
        assert_eq!(shell.docs[0].page, Page::Design(1));
        assert_eq!(shell.docs[0].zoom, 0.42);
        shell.dt_move(1, 0, false);
        assert_eq!(shell.active, 1);
        assert_eq!(shell.docs[1].page, Page::Design(1));
    }

    #[test]
    fn confirmation_never_closes_the_document_that_replaced_a_removed_tab() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.engine("sch.sheet.add", json!({"name": "Second"})).unwrap();
        let original = shell.doc_key(DocKind::Schematic, Page::Design(0)).unwrap();
        let remaining = shell.doc_key(DocKind::Schematic, Page::Design(1)).unwrap();
        shell.session.project.sheets.remove(0);
        shell.rebuild_docs();
        shell.dt_finish_close(vec![original]);
        assert!(shell.docs.iter().any(|doc| doc.key == remaining));
    }

    #[test]
    fn home_survives_closing_documents() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.home_show();
        let open = shell.docs.len();
        assert!(!shell.pn_none_open());
        assert!(shell.dt_command("window.close_document"));
        assert!(shell.home.active);
        assert_eq!(shell.docs.len(), open);

        shell.home.active = false;
        for _ in 0..open {
            assert!(shell.dt_command("window.close_document"));
            if shell.home.active {
                break;
            }
        }
        assert!(shell.home.active);
        assert!(shell.pn_none_open());

        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.home.active = false;
        shell.dispatch("app.close_all_documents");
        assert!(shell.home.active);
        assert!(shell.pn_none_open());
    }

    #[test]
    fn a_project_with_no_documents_does_not_panic_the_panels_or_view_commands() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.home.active = false;
        shell.session.project.sheets.clear();
        shell.session.project.boards.clear();
        shell.rebuild_docs();
        assert!(shell.docs.is_empty());
        for c in ["view.zoom_in", "view.zoom_out", "view.zoom_fit", "view.fit_board", "view.fit_document", "window.next_document", "window.previous_document"] {
            shell.dispatch(c);
        }
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0)));
        let mut out = ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| shell.properties(ui));
        out.textures_delta.clear();
    }

    fn part_of<'a>(s: &'a Shell, d: &Doc) -> Option<&'a str> {
        d.page.part().and_then(|i| s.session.editing.get(i)).map(|p| p.id.as_str())
    }

    fn doc_of_part(s: &Shell, id: &str, kind: DocKind) -> usize {
        s.docs.iter().position(|d| d.kind == kind && part_of(s, d) == Some(id)).unwrap_or_else(|| panic!("no {kind:?} tab for {id}"))
    }

    #[test]
    fn a_part_tool_the_new_tab_does_not_have_goes_back_to_select() {
        use crate::shell::panels::PeTool;
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.schematic_library");
        assert_eq!(s.pn.pe.tool, PeTool::Pin, "a new component starts with the Pin tool");
        let sym = s.docs.iter().position(|d| d.kind == DocKind::Schematic && d.page.part().is_some()).unwrap();
        let foot = s.docs.iter().position(|d| d.kind == DocKind::Pcb && d.page.part().is_some()).unwrap();
        s.show_doc(foot);
        assert_eq!(s.pn.pe.tool, PeTool::Select, "the footprint tab has no Pin tool");
        s.dispatch("part.tool.pad");
        assert_eq!(s.pn.pe.tool, PeTool::Pad);
        s.show_doc(foot);
        assert_eq!(s.pn.pe.tool, PeTool::Pad, "the footprint tab has the pad tool");
        s.show_doc(sym);
        assert_eq!(s.pn.pe.tool, PeTool::Select, "the symbol tab has no pad tool");
    }

    #[test]
    fn renaming_a_part_in_properties_keeps_its_tabs_active_and_undo_redoes_that() {
        let mut s = Shell::new(&egui::Context::default(), None);
        for id in ["MID", "BETA"] {
            s.engine("part.new", json!({"id": id, "prefix": "U"})).unwrap();
        }
        s.rebuild_docs();
        let at = doc_of_part(&s, "MID", DocKind::Pcb);
        s.show_doc(at);
        s.docs[at].zoom = 0.33;
        let key = s.docs[s.active].key.clone();
        let beta: Vec<_> = s.docs.iter().filter(|d| part_of(&s, d) == Some("BETA")).map(|d| (d.key.clone(), d.kind, d.page)).collect();
        assert_eq!(beta.len(), 2);
        let check = |s: &Shell, id: &str| {
            let d = &s.docs[s.active];
            assert_eq!((part_of(s, d), d.kind, &d.key, d.zoom), (Some(id), DocKind::Pcb, &key, 0.33));
            assert_eq!(d.name, format!("{id} Footprint"));
            assert_eq!(s.docs[doc_of_part(s, id, DocKind::Schematic)].name, format!("{id} Symbol"));
            for (k, kind, page) in &beta {
                assert!(s.docs.iter().any(|d| d.key == *k && d.kind == *kind && d.page == *page), "the other part's tabs stay as they were");
            }
            assert_eq!(s.docs.len(), 6);
        };
        check(&s, "MID");
        s.engine("part.set", json!({"part": "MID", "id": "ALPHA"})).unwrap();
        check(&s, "ALPHA");
        s.engine("edit.undo", json!({})).unwrap();
        check(&s, "MID");
        s.engine("edit.redo", json!({})).unwrap();
        check(&s, "ALPHA");
        s.engine("edit.undo", json!({})).unwrap();
        check(&s, "MID");
        s.engine("part.set", json!({"part": "MID", "id": "ZETA"})).unwrap();
        check(&s, "ZETA");
        s.engine("edit.undo", json!({})).unwrap();
        check(&s, "MID");
        s.engine("edit.redo", json!({})).unwrap();
        check(&s, "ZETA");
        // Typing again in Properties changes this part, not the other.
        let id = s.pe_active().unwrap().0.id;
        s.engine("part.set", json!({"part": id, "description": "typed"})).unwrap();
        assert_eq!(s.session.editing.iter().find(|p| p.id == "ZETA").unwrap().description, "typed");
        assert_eq!(s.session.editing.iter().find(|p| p.id == "BETA").unwrap().description, "");
    }

    #[test]
    fn renaming_a_part_with_part_rename_keeps_its_symbol_tab_active() {
        let mut s = Shell::new(&egui::Context::default(), None);
        for id in ["MID", "BETA"] {
            s.engine("part.new", json!({"id": id, "prefix": "U"})).unwrap();
        }
        s.rebuild_docs();
        let at = doc_of_part(&s, "MID", DocKind::Schematic);
        s.show_doc(at);
        s.docs[at].zoom = 0.25;
        let key = s.docs[s.active].key.clone();
        let beta: Vec<_> = s.docs.iter().filter(|d| part_of(&s, d) == Some("BETA")).map(|d| d.key.clone()).collect();
        let check = |s: &Shell, id: &str| {
            let d = &s.docs[s.active];
            assert_eq!((part_of(s, d), d.kind, &d.key, d.zoom), (Some(id), DocKind::Schematic, &key, 0.25));
            assert_eq!(d.name, format!("{id} Symbol"));
            assert_eq!(s.docs[doc_of_part(s, id, DocKind::Pcb)].name, format!("{id} Footprint"));
            assert!(beta.iter().all(|k| s.docs.iter().filter(|d| &d.key == k && part_of(s, d) == Some("BETA")).count() == 1));
        };
        s.engine("part.rename", json!({"part": "MID", "to": "ALPHA"})).unwrap();
        check(&s, "ALPHA");
        s.engine("edit.undo", json!({})).unwrap();
        check(&s, "MID");
        s.engine("edit.redo", json!({})).unwrap();
        check(&s, "ALPHA");
    }

    fn footprint_rename_keeps_tab(to: &str) {
        let mut s = Shell::new(&egui::Context::default(), None);
        for name in ["MID", "BETA"] {
            s.engine("footprint.new", json!({"name": name})).unwrap();
        }
        s.rebuild_docs();
        let at = doc_of_part(&s, "footprint:MID", DocKind::Pcb);
        s.show_doc(at);
        s.docs[at].zoom = 0.44;
        let key = s.docs[s.active].key.clone();
        let beta = s.docs.iter().find(|d| part_of(&s, d) == Some("footprint:BETA")).unwrap().key.clone();
        let check = |s: &Shell, name: &str| {
            let d = &s.docs[s.active];
            assert_eq!((part_of(s, d).map(str::to_string), d.kind, &d.key, d.zoom), (Some(format!("footprint:{name}")), DocKind::Pcb, &key, 0.44));
            assert_eq!(d.name, format!("{name} Footprint"));
            let b = s.docs.iter().find(|d| d.key == beta).expect("the other footprint keeps its tab");
            assert_eq!(part_of(s, b), Some("footprint:BETA"));
            assert_eq!(s.docs.len(), 4);
        };
        check(&s, "MID");
        s.engine("footprint.rename", json!({"footprint": "MID", "to": to})).unwrap();
        check(&s, to);
        s.engine("edit.undo", json!({})).unwrap();
        check(&s, "MID");
        s.engine("edit.redo", json!({})).unwrap();
        check(&s, to);
    }

    #[test]
    fn renaming_a_footprint_keeps_its_tab_active_and_undo_redoes_that() {
        footprint_rename_keeps_tab("ALPHA");
        footprint_rename_keeps_tab("ZETA");
    }

    #[test]
    fn a_closed_part_tab_stays_closed_after_a_rename() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.engine("part.new", json!({"id": "MID", "prefix": "U"})).unwrap();
        s.rebuild_docs();
        let key = s.session.editing[0].key();
        s.closed_part_tabs.push((key, DocKind::Schematic));
        s.rebuild_docs();
        assert!(s.docs.iter().all(|d| d.key != DocKey::Part(DocKind::Schematic, key)));
        s.show_doc(doc_of_part(&s, "MID", DocKind::Pcb));
        s.engine("part.set", json!({"part": "MID", "id": "ALPHA"})).unwrap();
        assert!(s.docs.iter().all(|d| d.key != DocKey::Part(DocKind::Schematic, key)), "the hidden tab stays hidden");
        assert_eq!((part_of(&s, &s.docs[s.active]), s.docs[s.active].name.as_str()), (Some("ALPHA"), "ALPHA Footprint"));
        s.engine("edit.undo", json!({})).unwrap();
        assert!(s.docs.iter().all(|d| d.key != DocKey::Part(DocKind::Schematic, key)));
        assert_eq!((part_of(&s, &s.docs[s.active]), s.docs[s.active].name.as_str()), (Some("MID"), "MID Footprint"));
    }

    #[test]
    fn renaming_sheets_and_boards_keeps_their_tab_active_and_the_other_documents() {
        let mut s = Shell::new(&egui::Context::default(), None);
        for name in ["MID", "BETA"] {
            s.engine("sch.sheet.add", json!({"name": name})).unwrap();
        }
        for name in ["MIDB", "BETAB"] {
            s.engine("pcb.board.add", json!({"name": name})).unwrap();
        }
        s.rebuild_docs();
        let sheet = s.docs.iter().position(|d| d.kind == DocKind::Schematic && d.page == Page::Design(1)).unwrap();
        s.show_doc(sheet);
        s.docs[sheet].zoom = 0.31;
        let key = s.docs[s.active].key.clone();
        let others: Vec<_> = s.docs.iter().enumerate().filter(|(i, _)| *i != s.active).map(|(_, d)| (d.key.clone(), d.kind, d.page)).collect();
        let check = |s: &Shell, page: Page, kind: DocKind, name: &str, zoom: f32, key: &DocKey| {
            let d = &s.docs[s.active];
            assert_eq!((&d.key, d.kind, d.page, d.zoom), (key, kind, page, zoom));
            assert!(d.name.contains(name), "{} does not name {name}", d.name);
            assert_eq!(s.docs.len(), others.len() + 1);
            for (k, kind, page) in &others {
                assert!(s.docs.iter().any(|d| d.key == *k && d.kind == *kind && d.page == *page));
            }
        };
        check(&s, Page::Design(1), DocKind::Schematic, "MID", 0.31, &key);
        s.engine("sch.sheet.set", json!({"sheet": 1, "name": "ALPHA"})).unwrap();
        check(&s, Page::Design(1), DocKind::Schematic, "ALPHA", 0.31, &key);
        s.engine("edit.undo", json!({})).unwrap();
        check(&s, Page::Design(1), DocKind::Schematic, "MID", 0.31, &key);
        s.engine("edit.redo", json!({})).unwrap();
        check(&s, Page::Design(1), DocKind::Schematic, "ALPHA", 0.31, &key);

        let board = s.docs.iter().position(|d| d.kind == DocKind::Pcb && d.page == Page::Design(1)).unwrap();
        s.show_doc(board);
        s.docs[board].zoom = 0.32;
        let key = s.docs[s.active].key.clone();
        check(&s, Page::Design(1), DocKind::Pcb, "MIDB", 0.32, &key);
        s.engine("pcb.board.set", json!({"board": 1, "name": "ALPHA"})).unwrap();
        check(&s, Page::Design(1), DocKind::Pcb, "ALPHA", 0.32, &key);
        s.engine("edit.undo", json!({})).unwrap();
        check(&s, Page::Design(1), DocKind::Pcb, "MIDB", 0.32, &key);
        s.engine("edit.redo", json!({})).unwrap();
        check(&s, Page::Design(1), DocKind::Pcb, "ALPHA", 0.32, &key);
    }

    #[test]
    fn deleting_or_adding_a_part_keeps_the_other_tabs_and_active_document() {
        let mut s = Shell::new(&egui::Context::default(), None);
        for id in ["MID", "BETA", "GAMMA"] {
            s.engine("part.new", json!({"id": id, "prefix": "U"})).unwrap();
        }
        s.rebuild_docs();
        let at = doc_of_part(&s, "GAMMA", DocKind::Pcb);
        s.show_doc(at);
        s.docs[at].zoom = 0.27;
        let key = s.docs[s.active].key.clone();
        let other_keys: Vec<_> = s.docs.iter().filter(|d| matches!(part_of(&s, d), Some("MID" | "BETA"))).map(|d| d.key.clone()).collect();
        assert_eq!(other_keys.len(), 4);
        s.engine("part.delete", json!({"part": "MID"})).unwrap();
        assert_eq!((part_of(&s, &s.docs[s.active]), &s.docs[s.active].key, s.docs[s.active].zoom), (Some("GAMMA"), &key, 0.27));
        assert!(s.docs.iter().all(|d| part_of(&s, d) != Some("MID")), "the removed part has no tabs");
        assert_eq!(s.docs.iter().filter(|d| part_of(&s, d) == Some("BETA")).count(), 2);
        assert_eq!(s.docs.len(), 6);
        s.engine("edit.undo", json!({})).unwrap();
        assert_eq!((part_of(&s, &s.docs[s.active]), &s.docs[s.active].key, s.docs[s.active].zoom), (Some("GAMMA"), &key, 0.27));
        assert_eq!(s.docs.iter().filter(|d| part_of(&s, d) == Some("MID")).count(), 2);
        for k in &other_keys {
            assert!(s.docs.iter().any(|d| &d.key == k), "every other part keeps its tabs");
        }
        s.engine("part.new", json!({"id": "DELTA", "prefix": "U"})).unwrap();
        assert_eq!((part_of(&s, &s.docs[s.active]), &s.docs[s.active].key, s.docs[s.active].zoom), (Some("GAMMA"), &key, 0.27));
        assert_eq!(s.docs.iter().filter(|d| part_of(&s, d) == Some("DELTA")).count(), 2);
        for k in &other_keys {
            assert!(s.docs.iter().any(|d| &d.key == k), "adding a part leaves the other tabs as they were");
        }
    }
}
