//! Smart Paste and Paste Array on a sheet, as Altium's: rows down a column and columns across, the
//! pitch fitted to what was copied (labels included) unless typed, and every object the click will
//! put down following the cursor before it.

use super::{ARRAY_DIRECTION, Tool};
use crate::shell::{Shell, prop_rows as rows};
use crate::view;
use coppercraft_engine::commands::PASTE_ARRAY_LIMIT;
use coppercraft_model::geom::{Coord, Point, Rect, pt};
use coppercraft_model::sch;
use egui::Ui;
use serde_json::{Value, json};

const MIL: Coord = 25_400;

/// Each copied item's box, relative to the clipboard's reference point. A part's box takes in its
/// designator and comment, so fitted copies never print over each other.
pub fn boxes(clip: &Value) -> Vec<Rect> {
    let at = super::paste::clip_at(clip);
    let Ok(items) = serde_json::from_value::<Vec<sch::Item>>(clip["sheet_items"].clone()) else { return vec![] };
    let back = |r: Rect| Rect { min: r.min - at, max: r.max - at };
    items
        .iter()
        .map(|i| {
            let mut r = view::sheet_item_box(i);
            if let sch::Kind::Component(p) = &i.kind {
                let (d, v) = sch::component_labels(p);
                for l in std::iter::once(d).chain(v).filter(|l| !l.text.is_empty()) {
                    r = r.union(sch::label_rect(&l));
                }
            }
            back(r)
        })
        .collect()
}

/// The row step (down) and column step (right) in mil that clear the copy by one 100 mil grid.
pub fn fit(boxes: &[Rect]) -> ([i64; 2], i64) {
    let Some(r) = boxes.iter().copied().reduce(Rect::union) else { return ([0, -100], 100) };
    let up = |l: Coord| (l + 100 * MIL - 1) / (100 * MIL) * 100 + 100;
    ([0, -up(r.height())], up(r.width()))
}

pub fn steps_nm(step: [i64; 2], col_step: i64) -> Option<(Point, Point)> {
    Some((pt(step[0].checked_mul(MIL)?, step[1].checked_mul(MIL)?), pt(col_step.checked_mul(MIL)?, 0)))
}

/// Smart Paste's options: what the names become, and the array the whole list is repeated in.
pub struct Smart {
    /// Names typed or pasted (empty: the names in the last copy).
    pub names: String,
    /// Index into `PASTE_AS`.
    pub kind: usize,
    /// Between one name and the next, in mil.
    step: i64,
    rows: u32,
    cols: u32,
    /// Row and column steps in mil, 0 to clear the copy before.
    row_step: i64,
    col_step: i64,
    increment: i64,
    direction: usize,
}

impl Default for Smart {
    fn default() -> Self {
        Self { names: String::new(), kind: 0, step: 100, rows: 1, cols: 1, row_step: 0, col_step: 0, increment: 1, direction: 0 }
    }
}

/// What the names can become: (engine key, label).
const PASTE_AS: [(&str, &str); 5] = [("automatic", "Automatic"), ("net_labels", "Net labels"), ("ports", "Ports"), ("power_ports", "Power ports"), ("text", "Text")];

/// The choices of `ARRAY_DIRECTION`, in its order.
const DIRECTION: [(usize, &str, &str); 3] = [
    (0, "Vertical", "Down each column first, then across"),
    (1, "Horizontal", "Across each row first, then down"),
    (2, "None", "The copies keep the same number"),
];

impl Smart {
    /// The edit.smart_paste parameters, or None when there are no names to paste.
    pub fn params(&self, clip: Option<&Value>, sheet: usize, at: Point) -> Option<Value> {
        let mut p = json!({"sheet": sheet, "at": [at.x, at.y], "step": self.step * MIL, "rows": self.rows, "columns": self.cols, "increment": self.increment, "increment_direction": ARRAY_DIRECTION[self.direction.min(2)].1});
        match clip {
            _ if !self.names.trim().is_empty() => p["text"] = json!(self.names),
            Some(clip) => p["clipboard"] = clip.clone(),
            None => return None,
        }
        if self.kind > 0 {
            p["as"] = json!(PASTE_AS[self.kind].0);
        }
        for (key, v) in [("row_step", self.row_step), ("column_step", self.col_step)] {
            if v != 0 {
                p[key] = json!(v * MIL);
            }
        }
        Some(p)
    }

    /// The options as rows of the tool's panel.
    pub fn ui(&mut self, ui: &mut Ui) {
        rows::row(ui, "Names", "One name per line; empty uses the names in the last copy", |ui| {
            rows::lines(ui, &mut self.names, "One per line, or empty for the last copy");
        });
        rows::row(ui, "Paste as", "What each name becomes", |ui| {
            rows::dropdown(ui, ui.available_width(), PASTE_AS[self.kind].1, |ui| {
                for (i, (_, label)) in PASTE_AS.iter().enumerate() {
                    if ui.selectable_label(i == self.kind, *label).clicked() {
                        self.kind = i;
                    }
                }
            });
        });
        let number = |ui: &mut Ui, label: &str, tip: &str, v: egui::DragValue| {
            rows::row(ui, label, tip, |ui| rows::number(ui, v));
        };
        let step = |v| egui::DragValue::new(v).speed(10).range(0..=1_000_000).custom_formatter(|n, _| if n == 0.0 { "Automatic".into() } else { format!("{n:.0} mil") }).custom_parser(|t| t.trim().trim_end_matches("mil").trim().parse().ok());
        number(ui, "Name step", "From one name to the next", egui::DragValue::new(&mut self.step).speed(10).range(10..=1_000_000).suffix(" mil"));
        number(ui, "Rows", "How many times the whole list is repeated downwards", egui::DragValue::new(&mut self.rows).range(1..=PASTE_ARRAY_LIMIT as u32));
        number(ui, "Row step", "From one copy of the list to the one below; 0 just clears it", step(&mut self.row_step));
        number(ui, "Columns", "How many times the whole list is repeated to the right", egui::DragValue::new(&mut self.cols).range(1..=100));
        number(ui, "Col step", "From one copy of the list to the one beside it; 0 just clears it", step(&mut self.col_step));
        increment_ui(ui, &mut self.increment, &mut self.direction);
    }
}

/// Text increment and its Direction, for both arrays.
pub fn increment_ui(ui: &mut Ui, increment: &mut i64, direction: &mut usize) {
    rows::row(ui, "Increment", "How much the trailing number of each copy counts up", |ui| rows::number(ui, egui::DragValue::new(increment)));
    rows::row(ui, "Direction", "Which way the trailing number counts when the array repeats", |ui| {
        if let Some(i) = rows::segmented(ui, ui.available_width(), (*direction).min(2), &DIRECTION) {
            *direction = i;
        }
    });
}

/// What an array command would put on the sheet, drawn at the cursor before the click.
pub struct Ghost {
    command: &'static str,
    params: Value,
    /// The objects with the first copy at 0, 0, or why the command refuses.
    pub view: Result<view::SheetGhost, String>,
}

impl Ghost {
    /// Run the command on an empty sheet of its own: the preview is then exactly what a click gives.
    fn new(command: &'static str, params: Value, font: sch::Font) -> Self {
        let mut s = coppercraft_engine::session();
        let run = s.run("sch.sheet.add", json!({"name": "Preview"})).and_then(|_| s.run(command, params.clone()));
        let view = run.map_err(|e| e.to_string()).map(|_| view::SheetGhost::new(s.project.sheets[0].items.iter().map(|i| (**i).clone()).collect(), font));
        Self { command, params, view }
    }
}

impl Shell {
    /// The command and parameters a click with Smart Paste or Paste Array runs.
    pub(super) fn array_command(&self, sheet: usize, at: Point) -> Option<(&'static str, Value)> {
        match self.st.tool {
            Some(Tool::SmartPaste) => self.st.smart.params(self.keys.clip.as_ref(), sheet, at).map(|p| ("edit.smart_paste", p)),
            Some(Tool::PasteArray) => {
                let clip = self.keys.clip.as_ref()?;
                let (step, col_step) = self.array_steps(clip);
                let (step, across) = steps_nm(step, col_step)?;
                Some(("edit.paste_array", json!({"sheet": sheet, "clipboard": clip, "at": [at.x, at.y], "count": self.st.count, "step": [step.x, step.y], "columns": self.st.cols, "column_step": [across.x, across.y], "increment": self.st.increment, "direction": ARRAY_DIRECTION[self.st.direction.min(2)].1, "inline": true, "keep_designators": !crate::shell::prefs::reset_designators()})))
            }
            _ => None,
        }
    }

    /// Build the array's preview when its options changed, or drop it when the tool is not in use.
    pub(in crate::shell) fn array_ghost_sync(&mut self) {
        let Some((command, params)) = self.array_command(0, Point::ZERO) else {
            self.st.array_ghost = None;
            return;
        };
        if self.st.array_ghost.as_ref().is_some_and(|g| g.command == command && g.params == params) {
            return;
        }
        let font = self.sheet_index().and_then(|i| self.session.project.sheets.get(i)).map(|s| s.system_font.clone()).unwrap_or_default();
        self.st.array_ghost = Some(Ghost::new(command, params, font));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn copies_are_spaced_by_their_box_and_go_down_each_column_first() {
        let r = |w: Coord, h: Coord| Rect::new(pt(0, 0), pt(w * MIL, h * MIL));
        assert_eq!(fit(&[r(250, 300)]), ([0, -400], 400));
        assert_eq!(fit(&[r(50, 10), r(400, 10)]), ([0, -200], 500));
        assert_eq!(fit(&[]), ([0, -100], 100));
        assert!(boxes(&json!({"kind": "board"})).is_empty());
        assert!(steps_nm([i64::MAX, 0], 0).is_none(), "a step beyond the coordinate range has no preview");
    }

    /// One frame of the schematic canvas, which is what builds the preview.
    fn frame(s: &mut Shell) {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let xf = view::Xf { screen: rect.center(), centre: egui::Pos2::ZERO, zoom: 0.1 };
        let mut out = egui::Context::default().run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
            let response = ui.interact(rect, egui::Id::unique("canvas"), egui::Sense::click_and_drag());
            s.sch_tool_frame(&response, ui.painter(), xf);
        });
        out.textures_delta.clear();
    }

    /// The names and places (mil) of the net labels in a preview.
    fn labels(s: &mut Shell) -> Vec<(String, i64, i64)> {
        frame(s);
        s.st.array_ghost.as_ref().unwrap().view.as_ref().unwrap().items().filter_map(|i| if let sch::Kind::NetLabel(l) = &i.kind { Some((l.text.clone(), l.at.x / MIL, l.at.y / MIL)) } else { None }).collect()
    }

    #[test]
    fn the_preview_is_what_the_click_puts_down() {
        let mut session = coppercraft_engine::session();
        session.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [0, 0], "designator": "R1"})).unwrap();
        session.run("sch.place.net_label", json!({"sheet": 0, "at": ["500mil", "500mil"], "text": "D0"})).unwrap();
        let all: Vec<_> = session.project.sheets[0].items.iter().map(|i| coppercraft_engine::Sel::Sheet { sheet: 0, id: i.id.0 }).collect();
        session.run("edit.select", json!({"items": all})).unwrap();
        let mut s = Shell::new(&egui::Context::default(), None);
        s.np_use(session, String::new());
        s.pn_open_doc(crate::shell::DocKind::Schematic, 0);
        s.dispatch("edit.copy");
        s.dispatch("edit.paste_array");
        (s.st.count, s.st.cols) = (2, 2);
        assert_eq!(labels(&mut s).iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["D0", "D1", "D2", "D3"]);
        // The parts themselves, not boxes, named as Reset Parts Designators On Paste says.
        for (reset, want) in [(false, "R1"), (true, "R?")] {
            crate::shell::prefs::set_reset_designators(reset).unwrap();
            frame(&mut s);
            assert_eq!(s.st.array_ghost.as_ref().unwrap().view.as_ref().unwrap().designators(), [want; 4], "reset {reset}");
            assert_eq!(s.array_command(0, Point::ZERO).unwrap().1["keep_designators"], !reset);
        }
        crate::shell::prefs::set_reset_designators(false).unwrap();
        assert_eq!(s.session.project.sheets[0].items.len(), 2, "the preview is not on the sheet");

        s.dispatch("edit.smart_paste");
        s.st.smart = Smart { names: "A0\nB0".into(), rows: 2, row_step: 500, direction: 0, ..Default::default() };
        let shown = labels(&mut s);
        assert_eq!(shown, [("A0", 0, 0), ("B0", 0, -100), ("A1", 0, -500), ("B1", 0, -600)].map(|(n, x, y)| (n.to_string(), x, y)));
        s.any_click(pt(2000 * MIL, 3000 * MIL), crate::shell::tools::Click::Left, MIL);
        let placed: Vec<_> = s.session.project.sheets[0].items.iter().skip(2).filter_map(|i| if let sch::Kind::NetLabel(l) = &i.kind { Some((l.text.clone(), l.at.x / MIL - 2000, l.at.y / MIL - 3000)) } else { None }).collect();
        assert_eq!(placed, shown);

        // Too many copies: the preview says why, as the click would.
        s.st.smart.rows = 400;
        frame(&mut s);
        assert!(s.st.array_ghost.as_ref().unwrap().view.as_ref().is_err_and(|e| e.contains("500")));
        s.st.tool = None;
        frame(&mut s);
        assert!(s.st.array_ghost.is_none(), "gone with the tool");
    }
}
