//! Designator and comment texts of parts selected on their own, one or several, and their
//! Properties, as in Altium. Every change is one `sch.label.set`.

use super::schprops::ROTATIONS;
use super::{len_text, with_unit};
use crate::shell::Shell;
use crate::shell::boxsel::{How, combine};
use crate::shell::prop_rows as rows;
use crate::shell::props::{Ed, Field, Lists, Look, Set, merged};
use coppercraft_model::geom::{Coord, Point, Rect, pt};
use coppercraft_model::part_text::{self, COMMENT_TEXT, DESIGNATOR_TEXT, PartText};
use coppercraft_model::pcb::TextFont;
use coppercraft_model::sch;
use egui::Ui;
use serde_json::{Value, json};
use std::collections::HashSet;

/// The selected texts: their sheet and their `D:U1` / `C:U1#2` names. Selecting an object forgets them.
#[derive(Clone, PartialEq)]
pub(in crate::shell) struct Picked {
    sheet: usize,
    labels: Vec<String>,
}

impl Picked {
    /// The sheet, and the names of the texts.
    pub(in crate::shell) fn parts(&self) -> (usize, &[String]) {
        (self.sheet, &self.labels)
    }
}

struct Shown {
    designator: String,
    unit: Option<u32>,
    comment: bool,
    drawn: sch::LabelPlace,
    font: TextFont,
    style: PartText,
    /// Degrees on the sheet.
    rotation: f64,
}

impl Shown {
    /// The names a command knows it by.
    fn named(&self) -> Value {
        json!({"designator": self.designator, "unit": self.unit, "which": if self.comment { "comment" } else { "designator" }})
    }

    fn rect(&self) -> Rect {
        crate::view::label_box(&self.font, &self.drawn)
    }

    fn fields(&self, mm: bool, alone: bool) -> Vec<Field> {
        let row = |section, label: &str, prop: &str, ed, now| Field { section, label: label.into(), prop: prop.into(), ed, now, choices: vec![] };
        let mut all = vec![
            row("General", "Size", "size", Ed::Len, len_text(self.drawn.size, mm)),
            row("General", "Font", "", Ed::Font("Default"), json!(self.style.font.clone().unwrap_or_else(|| self.font.clone())).to_string()),
        ];
        if alone {
            all.extend([row("Location", "X", "x", Ed::Len, len_text(self.drawn.at.x, mm)), row("Location", "Y", "y", Ed::Len, len_text(self.drawn.at.y, mm))]);
        }
        all.extend([
            row("Location", "Rotation", "rotation", Ed::Seg(ROTATIONS), self.rotation.to_string()),
            row("Location", "Autoposition", "autoposition", Ed::Check, self.style.at.is_none().to_string()),
        ]);
        all
    }
}

/// The texts of `sheet` named in `labels`, each name once.
fn shown_texts(sheet: &sch::Sheet, labels: &[String]) -> Vec<Shown> {
    if labels.is_empty() {
        return vec![];
    }
    let mut want: HashSet<&str> = labels.iter().map(|l| &**l).collect();
    let room = sch::LabelRoom::new(sheet);
    let mut out = vec![];
    for i in &sheet.items {
        let sch::Kind::Component(c) = &i.kind else { continue };
        let owner = crate::view::label_owner(c);
        for comment in [false, true] {
            if !want.remove(&*format!("{}:{owner}", if comment { 'C' } else { 'D' })) {
                continue;
            }
            let (d, k) = room.labels(c);
            let Some(drawn) = (if comment { k } else { Some(d) }) else { continue };
            let which = if comment { COMMENT_TEXT } else { DESIGNATOR_TEXT };
            let style = part_text::get(c, which);
            let rotation = style.at.map_or(drawn.angle, |_| c.placement.angle(style.angle)).rem_euclid(360.0).round();
            let font = part_text::drawn_font(c, which, &sheet.system_font.face);
            out.push(Shown { designator: c.designator.clone(), unit: (c.part_count > 1).then_some(c.part), comment, drawn, font, style, rotation });
        }
    }
    out
}

impl Shell {
    /// The part text at `q`. Other shown parameters (`P:`) are only dragged.
    fn part_text_at(&self, q: Point, tol: Coord) -> Option<String> {
        let sheet = self.session.project.sheets.get(self.sheet_index()?)?;
        crate::view::sch_label_at(sheet, q, tol).filter(|l| !l.starts_with("P:"))
    }

    /// Select these texts and nothing else.
    pub(in crate::shell) fn pick_texts(&mut self, labels: Vec<String>) {
        self.st.part_text = None;
        let Some(sheet) = self.sheet_index().filter(|_| !labels.is_empty()) else { return };
        let _ = self.session.run("edit.select", json!({"items": []}));
        self.st.selected_entry = None;
        self.st.part_text = Some(Picked { sheet, labels });
    }

    /// A click on a designator or comment text selects it alone. A miss forgets the last ones.
    pub(in crate::shell) fn select_part_text(&mut self, q: Point, tol: Coord) -> bool {
        let label = self.part_text_at(q, tol);
        let hit = label.is_some();
        self.pick_texts(label.into_iter().collect());
        hit
    }

    /// Shift+click on a part text adds it to the selected texts or takes it out. False when there
    /// is none, or while whole objects are selected.
    pub(in crate::shell) fn toggle_part_text(&mut self, q: Point, tol: Coord) -> bool {
        let Some(label) = self.part_text_at(q, tol).filter(|_| self.session.selection.is_empty()) else { return false };
        self.pick_texts(combine(self.picked_labels(), vec![label], How::Toggle));
        true
    }

    /// The names of the selected texts: none while whole objects are selected.
    pub(in crate::shell) fn picked_labels(&self) -> &[String] {
        self.st.part_text.as_ref().filter(|p| self.sheet_index() == Some(p.sheet) && self.session.selection.is_empty()).map_or(&[], |p| &p.labels)
    }

    /// The texts a drag of `label` moves: all the selected ones when it is one of them.
    pub(in crate::shell) fn held_labels(&self, label: &str) -> Vec<String> {
        let picked = self.picked_labels();
        if picked.iter().any(|l| l == label) { picked.to_vec() } else { vec![label.into()] }
    }

    fn texts_named(&self, labels: &[String]) -> Vec<Shown> {
        self.sheet_index().and_then(|i| self.session.project.sheets.get(i)).map_or(vec![], |s| shown_texts(s, labels))
    }

    /// The command that moves the text held by `label`, and those selected with it, by `d`.
    pub(in crate::shell) fn move_texts(&self, label: &str, d: Point) -> (&'static str, Value) {
        let texts: Vec<Value> = self.texts_named(&self.held_labels(label)).iter().map(Shown::named).collect();
        ("sch.label.move", json!({"texts": texts, "dx": d.x, "dy": d.y}))
    }

    pub(in crate::shell) fn has_picked_text(&self) -> bool {
        !self.texts_named(self.picked_labels()).is_empty()
    }

    /// The boxes of the texts to mark on `sheet`: the selected ones, or while a box is out those it
    /// would select.
    pub(in crate::shell) fn text_marks(&self, sheet: &sch::Sheet) -> Vec<Rect> {
        shown_texts(sheet, self.box_texts_live().unwrap_or_else(|| self.picked_labels())).iter().map(|t| crate::view::tailed_box(&t.font, &t.drawn)).collect()
    }

    /// Change `texts` as one step: `change` holds what they all get.
    fn set_part_texts(&mut self, texts: Vec<Value>, mut change: Value) {
        change["texts"] = texts.into();
        self.engine("sch.label.set", change);
    }

    /// Turn texts by `by` degrees: one where it is, several as a group about their middle.
    fn turn_texts(&mut self, labels: &[String], by: f64) -> bool {
        let all = self.texts_named(labels);
        let Some(first) = all.first() else { return false };
        if all.len() == 1 {
            let (named, rotation) = (first.named(), (first.rotation + by).rem_euclid(360.0));
            self.set_part_texts(vec![named], json!({"rotation": rotation}));
            return true;
        }
        let step = crate::shell::viewcmds::sheet_step();
        let c = all.iter().fold(Rect::EMPTY, |r, t| r.union(t.rect())).centre();
        let c = pt((c.x + step / 2).div_euclid(step) * step, (c.y + step / 2).div_euclid(step) * step);
        let texts = all.iter().map(|t| {
            let (mut named, at) = (t.named(), c + (t.drawn.at - c).rotated(by));
            named["at"] = json!([at.x, at.y]);
            named["rotation"] = json!((t.rotation + by).rem_euclid(360.0));
            named
        }).collect();
        self.set_part_texts(texts, json!({}));
        true
    }

    /// Space on part texts, held or selected: turn them by `by` degrees where they are. False when
    /// neither is there.
    pub(in crate::shell) fn turn_part_text(&mut self, by: f64) -> bool {
        let Some(label) = self.opts.drag_text.clone().filter(|_| self.drag.is_some()) else {
            let picked = self.picked_labels().to_vec();
            return self.turn_texts(&picked, by);
        };
        let Some(sheet) = self.sheet_index() else { return false };
        if let Some((id, name)) = label.strip_prefix("P:").and_then(|l| l.split_once('|')) {
            let angle = self.session.project.sheets[sheet].items.iter().find_map(|i| match &i.kind {
                sch::Kind::Component(c) if i.id.0.to_string() == id => c.shown.iter().flatten().find(|t| t.name.eq_ignore_ascii_case(name)).map(|t| c.placement.angle(t.angle)),
                _ => None,
            });
            let Some(angle) = angle else { return false };
            self.engine("sch.component.set_param", json!({"sheet": sheet, "id": id.parse::<u64>().unwrap_or(0), "name": name, "angle": (angle + by).rem_euclid(360.0)}));
        } else if !self.turn_texts(&self.held_labels(&label), by) {
            return false;
        }
        self.redo_drag_preview();
        true
    }

    pub(in crate::shell) fn pn_part_text_props(&mut self, ui: &mut Ui) -> bool {
        let all = self.texts_named(self.picked_labels());
        let Some(first) = all.first() else { return false };
        let (mm, alone) = (self.units_mm, all.len() == 1);
        let title = if !alone { format!("{} Texts", all.len()) } else if first.comment { "Comment Text".into() } else { "Designator Text".into() };
        let under = if alone { format!("{}: {}", first.designator, first.drawn.text) } else { all.iter().map(|t| &*t.drawn.text).collect::<Vec<_>>().join(", ") };
        rows::header(ui, &title, &under, None);
        let fields = merged(all.iter().map(|t| t.fields(mm, alone)));
        let id = format!("part_text:{}", self.picked_labels().join(","));
        let sets = Look { group: 0, id: &id, lists: &Lists::default(), mm, note: None, notes: &[] }.sections(ui, &mut self.pn.cells, fields.iter());
        for Set { prop, value, .. } in sets {
            let value = if matches!(&*prop, "x" | "y" | "size") { json!(with_unit(value.as_str().unwrap_or_default(), mm)) } else { value };
            let mut texts: Vec<Value> = all.iter().map(Shown::named).collect();
            let change = match &*prop {
                "x" | "y" => {
                    let at = first.drawn.at;
                    texts[0]["at"] = if prop == "x" { json!([value, at.y]) } else { json!([at.x, value]) };
                    json!({})
                }
                // The font rows say which of their parts changed.
                "" if value.is_object() => value,
                prop => json!({prop: value}),
            };
            self.set_part_texts(texts, change);
        }
        true
    }
}
