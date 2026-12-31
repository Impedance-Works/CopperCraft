//! Place > Dimension: Linear (two points, then where the line goes), Angular (the corner, a
//! point on each leg, then the arc radius), Radial (the center, a point on the edge, then where
//! the label goes) and Leader (the arrow tip, any bends, right click to finish); Baseline, Datum
//! and Ordinate (the reference, each point, then where the line goes, right click to finish), Center (the
//! center, then the edge), Coordinate, Drill Table and Layer Stack Table (one click). One engine
//! command per dimension; it lands on the active layer when that is a mechanical layer, else
//! Mechanical 1.

use super::prop_rows as rows;
use super::tool_rows;
use super::Shell;
use super::tools::{Click, Tool};
use crate::view;
use coppercraft_model::geom::Point;
use coppercraft_model::pcb;
use egui::{Color32, Stroke};
use serde_json::json;
use solidcraft_theme::Tokens;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Auto,
    Horizontal,
    Vertical,
    Aligned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Linear,
    Angular,
    Radial,
    Leader,
    Baseline,
    Datum,
    Ordinate,
    Center,
    Coordinate,
    DrillTable,
    StackTable,
}

impl Kind {
    pub(super) fn title(self) -> &'static str {
        match self {
            Kind::Linear => "Linear Dimension",
            Kind::Angular => "Angular Dimension",
            Kind::Radial => "Radial Dimension",
            Kind::Leader => "Leader Dimension",
            Kind::Baseline => "Baseline Dimension",
            Kind::Datum => "Datum Dimension",
            Kind::Ordinate => "Ordinate Dimension",
            Kind::Center => "Center Dimension",
            Kind::Coordinate => "Coordinate",
            Kind::DrillTable => "Drill Table",
            Kind::StackTable => "Layer Stack Table",
        }
    }

    fn help(self) -> &'static str {
        match self {
            Kind::Linear => "Click the two points to measure, then where the dimension line goes. Right click starts over.",
            Kind::Angular => "Click the corner, a point on each leg (counter-clockwise), then where the arc goes. Right click starts over.",
            Kind::Radial => "Click the center, a point on the edge, then where the label goes. Right click starts over.",
            Kind::Leader => "Click the arrow tip, then each bend; right click places the text at the last point.",
            Kind::Baseline => "Click the base point, each point to measure from it, then where the first dimension line goes; right click to finish.",
            Kind::Datum => "Click the datum, each point to measure from it, then where the dimension line goes; right click to finish.",
            Kind::Ordinate => "Click the origin, each point to mark, then where the values go; right click to finish.",
            Kind::Center => "Click the center of the hole or arc, then a point on its edge.",
            Kind::Coordinate => "Click a point to mark it with its x, y position.",
            Kind::DrillTable => "Click where the table's top left corner goes. It counts the board's holes and keeps counting as they change.",
            Kind::StackTable => "Click where the table's top left corner goes. It lists the layer stack and follows changes to it.",
        }
    }

    /// The prompt after `n` clicks.
    fn prompt(self, n: usize) -> &'static str {
        match (self, n) {
            (Kind::Linear, 0) => "click the first point",
            (Kind::Linear, 1) => "click the second point",
            (Kind::Linear, _) => "click where the dimension line goes",
            (Kind::Angular, 0) => "click the corner",
            (Kind::Angular, 1) => "click a point on the first leg",
            (Kind::Angular, 2) => "click a point on the second leg (counter-clockwise from the first)",
            (Kind::Angular, _) => "click where the arc goes",
            (Kind::Radial, 0) => "click the center",
            (Kind::Radial, 1) => "click a point on the edge",
            (Kind::Radial, _) => "click where the label goes",
            (Kind::Leader, 0) => "click the arrow tip",
            (Kind::Leader, _) => "click the next bend, or right click to place the text here",
            (Kind::Baseline, 0) => "click the base point",
            (Kind::Datum, 0) => "click the datum",
            (Kind::Ordinate, 0) => "click the origin",
            (Kind::Baseline | Kind::Datum | Kind::Ordinate, 1) => "click a point to measure",
            (Kind::Baseline | Kind::Datum | Kind::Ordinate, _) => "click the next point, or where the line goes and then right click",
            (Kind::Center, 0) => "click the center",
            (Kind::Center, _) => "click a point on the edge",
            (Kind::Coordinate, _) => "click the point to mark",
            (Kind::DrillTable | Kind::StackTable, _) => "click where the top left corner goes",
        }
    }
}

pub struct DimTool {
    pub kind: Kind,
    pub diameter: bool,
    pub note: String,
    pub dir: Dir,
    pub unit: &'static str,
    pub precision: usize,
}

impl Default for DimTool {
    fn default() -> Self {
        Self { kind: Kind::Linear, diameter: false, note: "NOTE".into(), dir: Dir::Auto, unit: "mm", precision: 2 }
    }
}

/// The direction measured along (a unit vector) for points `a` and `b`.
fn along(dir: Dir, a: Point, b: Point) -> (f64, f64) {
    let (dx, dy) = ((b - a).x as f64, (b - a).y as f64);
    match dir {
        Dir::Horizontal => (1.0, 0.0),
        Dir::Vertical => (0.0, 1.0),
        Dir::Auto if dx.abs() >= dy.abs() => (1.0, 0.0),
        Dir::Auto => (0.0, 1.0),
        Dir::Aligned => {
            let h = dx.hypot(dy).max(1.0);
            (dx / h, dy / h)
        }
    }
}

impl Shell {
    pub(super) fn dim_tool(&mut self, command: &str) -> bool {
        let kind = match command {
            "pcb.place.dimension" | "pcb.place.dimension.linear_dimension_quick" => {
                if self.dimtool.dir == Dir::Aligned {
                    self.dimtool.dir = Dir::Auto;
                }
                Kind::Linear
            }
            "pcb.place.dimension.angular_dimension" | "pcb.place.dimension.angular" => Kind::Angular,
            "pcb.place.dimension.radial_dimension" | "pcb.place.dimension.radial" => {
                self.dimtool.diameter = false;
                Kind::Radial
            }
            "pcb.place.dimension.aligned_dimension" | "pcb.place.dimension.aligned" => {
                self.dimtool.dir = Dir::Aligned;
                Kind::Linear
            }
            "pcb.place.dimension.diameter_dimension" | "pcb.place.dimension.diameter" => {
                self.dimtool.diameter = true;
                Kind::Radial
            }
            "pcb.place.dimension.leader_dimension" | "pcb.place.dimension.leader" => Kind::Leader,
            "pcb.place.dimension.baseline_dimension" | "pcb.place.dimension.baseline" => Kind::Baseline,
            "pcb.place.dimension.datum_dimension" | "pcb.place.dimension.datum" => Kind::Datum,
            "pcb.place.dimension.ordinate_dimension" | "pcb.place.dimension.ordinate" => Kind::Ordinate,
            "pcb.place.dimension.center_dimension" | "pcb.place.dimension.center" => Kind::Center,
            "pcb.place.coordinate" => Kind::Coordinate,
            "pcb.place.drill_table" => Kind::DrillTable,
            "pcb.place.layer_stack_table" => Kind::StackTable,
            _ => return false,
        };
        if self.board_index().is_none() {
            return false;
        }
        self.dimtool.kind = kind;
        self.show_panel("view.panel.properties");
        self.tool = Tool::Dimension { points: vec![] };
        self.messages.push(format!("{}: {}", kind.title(), kind.prompt(0)));
        true
    }

    fn dim_layer(&self) -> serde_json::Value {
        match self.layers.get(self.active_layer).map(|l| l.id) {
            Some(l @ pcb::Layer::Mechanical(_)) => self.layer_arg(l),
            _ => json!("mechanical1"),
        }
    }

    /// The offset the engine wants, for the cursor at `c`: the distance from `a` along the left normal.
    fn dim_offset(u: (f64, f64), a: Point, b: Point, c: Point) -> i64 {
        // Horizontal and vertical measure in +u whatever the click order; the engine starts from the lower point.
        let s = if (b - a).x as f64 * u.0 + (b - a).y as f64 * u.1 < 0.0 { b } else { a };
        let n = (-u.1, u.0);
        ((c - s).x as f64 * n.0 + (c - s).y as f64 * n.1).round() as i64
    }

    pub(super) fn dim_click(&mut self, at: Point, click: Click) -> bool {
        let Tool::Dimension { mut points } = self.tool.clone() else { return false };
        let Some(board) = self.board_index() else { return false };
        let kind = self.dimtool.kind;
        let p = |q: &Point| json!([q.x, q.y]);
        if click == Click::Right {
            if kind == Kind::Leader && points.len() >= 2 {
                let pts: Vec<_> = points.iter().map(p).collect();
                self.engine("pcb.place.dimension.leader_dimension", json!({"board": board, "points": pts, "text": self.dimtool.note, "layer": self.dim_layer()}));
            }
            if let (Kind::Baseline | Kind::Datum | Kind::Ordinate, [base, rest @ .., at]) = (kind, points.as_slice())
                && !rest.is_empty()
            {
                // The line goes through the last click: its distance from the reference across the measuring direction.
                let vertical = self.dimtool.dir == Dir::Vertical;
                let offset = if vertical { base.x - at.x } else { at.y - base.y };
                let id = match kind {
                    Kind::Baseline => "pcb.place.dimension.baseline_dimension",
                    Kind::Datum => "pcb.place.dimension.datum_dimension",
                    _ => "pcb.place.dimension.ordinate_dimension",
                };
                let pts: Vec<_> = rest.iter().map(p).collect();
                self.engine(id, json!({"board": board, "base": p(base), "points": pts, "direction": if vertical { "vertical" } else { "horizontal" }, "offset": offset, "layer": self.dim_layer(), "unit": self.dimtool.unit, "precision": self.dimtool.precision}));
            }
            self.tool = if points.is_empty() { Tool::Select } else { Tool::Dimension { points: vec![] } };
            return true;
        }
        if points.last() == Some(&at) {
            return true;
        }
        let (layer, unit, precision) = (self.dim_layer(), self.dimtool.unit, self.dimtool.precision);
        match (kind, points.as_slice()) {
            (Kind::Linear, [a, b]) => {
                let (a, b) = (*a, *b);
                let u = along(self.dimtool.dir, a, b);
                let dir = match self.dimtool.dir {
                    Dir::Aligned => "aligned",
                    _ if u.0 == 1.0 => "horizontal",
                    _ => "vertical",
                };
                let offset = Self::dim_offset(u, a, b, at);
                self.engine("pcb.place.dimension", json!({"board": board, "a": p(&a), "b": p(&b), "direction": dir, "offset": offset, "layer": layer, "unit": unit, "precision": precision}));
                self.tool = Tool::Dimension { points: vec![] };
            }
            (Kind::Angular, [c, a, b]) => {
                let radius = ((at - *c).x as f64).hypot((at - *c).y as f64).round() as i64;
                self.engine("pcb.place.dimension.angular_dimension", json!({"board": board, "center": p(c), "a": p(a), "b": p(b), "radius": radius, "layer": layer, "precision": precision}));
                self.tool = Tool::Dimension { points: vec![] };
            }
            (Kind::Center, [c]) => {
                self.engine("pcb.place.dimension.center_dimension", json!({"board": board, "center": p(c), "point": p(&at), "layer": layer}));
                self.tool = Tool::Dimension { points: vec![] };
            }
            (Kind::Coordinate, []) => {
                self.engine("pcb.place.coordinate", json!({"board": board, "at": p(&at), "layer": layer, "unit": unit, "precision": precision}));
            }
            (Kind::DrillTable | Kind::StackTable, []) => {
                let id = if kind == Kind::DrillTable { "pcb.place.drill_table" } else { "pcb.place.layer_stack_table" };
                self.engine(id, json!({"board": board, "at": p(&at), "layer": layer}));
            }
            (Kind::Radial, [c, e]) => {
                self.engine("pcb.place.dimension.radial_dimension", json!({"board": board, "center": p(c), "point": p(e), "at": p(&at), "diameter": self.dimtool.diameter, "layer": layer, "unit": unit, "precision": precision}));
                self.tool = Tool::Dimension { points: vec![] };
            }
            _ => {
                points.push(at);
                self.messages.push(format!("{}: {}", kind.title(), kind.prompt(points.len())));
                self.tool = Tool::Dimension { points };
            }
        }
        true
    }

    pub(super) fn dim_draw(&self, p: &egui::Painter, xf: &view::Xf, at: Point) -> bool {
        let Tool::Dimension { points } = &self.tool else { return false };
        let col = view::on_board(Color32::from_rgb(0xE0, 0x60, 0xE0));
        let st = Stroke::new(1.2, col);
        let font = egui::FontId::proportional(12.0);
        let dist = |a: Point, b: Point| ((b - a).x as f64).hypot((b - a).y as f64);
        let deg = |c: Point, q: Point| ((q - c).y as f64).atan2((q - c).x as f64);
        match (self.dimtool.kind, points.as_slice()) {
            (_, []) => {
                p.circle_stroke(xf.p(at), 4.0, st);
                return true;
            }
            (Kind::Baseline | Kind::Datum | Kind::Ordinate, pts) => {
                // The points so far, and the line through the cursor they will be measured onto.
                let vertical = self.dimtool.dir == Dir::Vertical;
                for q in pts {
                    p.circle_stroke(xf.p(*q), 3.0, st);
                }
                let (lo, hi) = pts.iter().chain([&at]).fold((i64::MAX, i64::MIN), |(lo, hi), q| {
                    let v = if vertical { q.y } else { q.x };
                    (lo.min(v), hi.max(v))
                });
                let ends = if vertical { [coppercraft_model::geom::pt(at.x, lo), coppercraft_model::geom::pt(at.x, hi)] } else { [coppercraft_model::geom::pt(lo, at.y), coppercraft_model::geom::pt(hi, at.y)] };
                p.line_segment(ends.map(|q| xf.p(q)), Stroke::new(1.0, col.gamma_multiply(0.6)));
                return true;
            }
            (Kind::Center, [c]) => {
                p.circle_stroke(xf.p(*c), xf.len(dist(*c, at) as i64), Stroke::new(1.0, col.gamma_multiply(0.5)));
                let r = dist(*c, at) as i64 + 1_000_000;
                p.line_segment([xf.p(*c + coppercraft_model::geom::pt(-r, 0)), xf.p(*c + coppercraft_model::geom::pt(r, 0))], st);
                p.line_segment([xf.p(*c + coppercraft_model::geom::pt(0, -r)), xf.p(*c + coppercraft_model::geom::pt(0, r))], st);
                return true;
            }
            (Kind::Angular, [c, rest @ ..]) => {
                for q in rest.iter().chain((rest.len() < 2).then_some(&at)) {
                    p.line_segment([xf.p(*c), xf.p(*q)], st);
                }
                if let [a, b] = rest {
                    let (sa, sb) = (deg(*c, *a), deg(*c, *b));
                    let sweep = (sb - sa).rem_euclid(std::f64::consts::TAU);
                    let r = dist(*c, at);
                    let pts: Vec<_> = (0..=48).map(|i| sa + sweep * i as f64 / 48.0).map(|t| xf.p(*c + coppercraft_model::geom::pt((r * t.cos()) as i64, (r * t.sin()) as i64))).collect();
                    p.add(egui::Shape::line(pts, st));
                    p.text(xf.p(at) + egui::vec2(10.0, -14.0), egui::Align2::LEFT_BOTTOM, format!("{:.*} deg", self.dimtool.precision, sweep.to_degrees()), font, col);
                }
                return true;
            }
            (Kind::Radial, [c, rest @ ..]) => {
                let e = rest.first().copied().unwrap_or(at);
                let r = dist(*c, e);
                p.circle_stroke(xf.p(*c), xf.len(r as i64), Stroke::new(1.0, col.gamma_multiply(0.5)));
                p.line_segment([xf.p(*c), xf.p(e)], st);
                if !rest.is_empty() {
                    p.line_segment([xf.p(e), xf.p(at)], st);
                }
                let v = if self.dimtool.diameter { 2.0 * r } else { r };
                p.text(xf.p(at) + egui::vec2(10.0, -14.0), egui::Align2::LEFT_BOTTOM, format!("{}{:.*} {}", if self.dimtool.diameter { "DIA " } else { "R" }, self.dimtool.precision, self.dim_value(v), self.dimtool.unit), font, col);
                return true;
            }
            (Kind::Leader, pts) => {
                let mut v: Vec<_> = pts.iter().map(|q| xf.p(*q)).collect();
                v.push(xf.p(at));
                p.add(egui::Shape::line(v, st));
                p.circle_filled(xf.p(pts[0]), 3.0, col);
                p.text(xf.p(at) + egui::vec2(10.0, -4.0), egui::Align2::LEFT_BOTTOM, &self.dimtool.note, font, col);
                return true;
            }
            _ => {}
        }
        match points.as_slice() {
            [a] => {
                p.line_segment([xf.p(*a), xf.p(at)], st);
                let u = along(self.dimtool.dir, *a, at);
                let l = ((at - *a).x as f64 * u.0 + (at - *a).y as f64 * u.1).abs();
                p.text(xf.p(at) + egui::vec2(10.0, -14.0), egui::Align2::LEFT_BOTTOM, format!("{:.*} {}", self.dimtool.precision, self.dim_value(l), self.dimtool.unit), font, col);
            }
            [a, b] => {
                let u = along(self.dimtool.dir, *a, *b);
                let off = Self::dim_offset(u, *a, *b, at) as f64;
                let s = if (*b - *a).x as f64 * u.0 + (*b - *a).y as f64 * u.1 < 0.0 { *b } else { *a };
                let e = if s == *a { *b } else { *a };
                let n = (-u.1, u.0);
                let l = (e - s).x as f64 * u.0 + (e - s).y as f64 * u.1;
                let w = |q: Point, d: (f64, f64), k: f64| q + coppercraft_model::geom::pt((d.0 * k) as i64, (d.1 * k) as i64);
                let p1 = w(s, n, off);
                let p2 = w(p1, u, l);
                p.line_segment([xf.p(s), xf.p(p1)], Stroke::new(1.0, col.gamma_multiply(0.6)));
                p.line_segment([xf.p(e), xf.p(p2)], Stroke::new(1.0, col.gamma_multiply(0.6)));
                p.line_segment([xf.p(p1), xf.p(p2)], st);
                let mid = xf.p(w(p1, u, l / 2.0));
                p.text(mid + egui::vec2(0.0, -6.0), egui::Align2::CENTER_BOTTOM, format!("{:.*} {}", self.dimtool.precision, self.dim_value(l), self.dimtool.unit), font, col);
            }
            _ => return false,
        }
        true
    }

    fn dim_value(&self, l: f64) -> f64 {
        match self.dimtool.unit {
            "mil" => l / 25_400.0,
            "in" => l / 25_400_000.0,
            _ => l / 1e6,
        }
    }

    pub(super) fn dim_props(&mut self, ui: &mut egui::Ui) -> bool {
        if !matches!(self.tool, Tool::Dimension { .. }) {
            return false;
        }
        let layer = match self.layers.get(self.active_layer) {
            Some(l) if matches!(l.id, pcb::Layer::Mechanical(_)) => l.name.to_string(),
            _ => "Mechanical 1".into(),
        };
        let d = &mut self.dimtool;
        let (title, next) = (d.kind.title(), d.kind.help());
        tool_rows::panel(ui, title, next, |ui| {
            rows::section(ui, |ui| {
                if matches!(d.kind, Kind::Baseline | Kind::Datum | Kind::Ordinate) {
                    let vertical = d.dir == Dir::Vertical;
                    rows::row(ui, "Direction", "The direction the dimensions measure along", |ui| {
                        let choices = [(false, "Horizontal", "Measure left to right"), (true, "Vertical", "Measure up and down")];
                        if let Some(v) = rows::segmented(ui, ui.available_width(), vertical, &choices) {
                            d.dir = if v { Dir::Vertical } else { Dir::Horizontal };
                        }
                    });
                }
                if d.kind == Kind::Linear {
                    rows::row(ui, "Direction", "The direction the dimension measures along", |ui| {
                        let choices = [(Dir::Auto, "Auto", "Pick horizontal or vertical from the two points"), (Dir::Horizontal, "Horizontal", "Measure left to right"), (Dir::Vertical, "Vertical", "Measure up and down"), (Dir::Aligned, "Aligned", "Measure along the line between the two points")];
                        if let Some(dir) = rows::segmented(ui, ui.available_width(), d.dir, &choices) {
                            d.dir = dir;
                        }
                    });
                }
                if d.kind == Kind::Radial {
                    rows::row(ui, "Measure", "Whether the value is the radius or the diameter", |ui| {
                        let choices = [(false, "Radius", "Show the radius"), (true, "Diameter", "Show the diameter")];
                        if let Some(diameter) = rows::segmented(ui, ui.available_width(), d.diameter, &choices) {
                            d.diameter = diameter;
                        }
                    });
                }
                if d.kind == Kind::Leader {
                    tool_rows::text(ui, "Text", "The text shown at the end of the leader", &mut d.note, "", false);
                }
                if matches!(d.kind, Kind::Linear | Kind::Radial | Kind::Baseline | Kind::Datum | Kind::Ordinate | Kind::Coordinate) {
                    rows::row(ui, "Unit", "The unit the value is shown in", |ui| {
                        let choices = [("mm", "mm", "Millimeters"), ("mil", "mil", "Thousandths of an inch"), ("in", "in", "Inches")];
                        if let Some(unit) = rows::segmented(ui, ui.available_width(), d.unit, &choices) {
                            d.unit = unit;
                        }
                    });
                }
                if !matches!(d.kind, Kind::Leader | Kind::Center | Kind::DrillTable | Kind::StackTable) {
                    rows::row(ui, "Decimals", "How many digits follow the decimal point", |ui| {
                        let shown = d.precision.to_string();
                        rows::dropdown(ui, ui.available_width(), &shown, |ui| {
                            for (p, label) in ["0", "1", "2", "3", "4"].into_iter().enumerate() {
                                if ui.selectable_label(d.precision == p, label).clicked() {
                                    d.precision = p;
                                }
                            }
                        });
                    });
                }
                rows::say(ui, "Layer", "Dimensions go on the active mechanical layer, or Mechanical 1", &layer, Tokens::get().text);
            });
        });
        true
    }

    /// Screenshot hooks: `dim:horizontal|vertical|aligned|auto`, `dim:mil|mm|in`, `dim:diameter`
    /// and `dim:note=TEXT`.
    pub(super) fn dim_dev(&mut self, c: &str) -> bool {
        let Some(c) = c.strip_prefix("dim:") else { return false };
        if let Some(t) = c.strip_prefix("note=") {
            self.dimtool.note = t.into();
            return true;
        }
        match c {
            "diameter" => self.dimtool.diameter = true,
            "horizontal" => self.dimtool.dir = Dir::Horizontal,
            "vertical" => self.dimtool.dir = Dir::Vertical,
            "aligned" => self.dimtool.dir = Dir::Aligned,
            "auto" => self.dimtool.dir = Dir::Auto,
            "mm" => self.dimtool.unit = "mm",
            "mil" => self.dimtool.unit = "mil",
            "in" => self.dimtool.unit = "in",
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::pt;

    fn preview_texts(shell: &Shell, at: Point) -> Vec<String> {
        let ctx = egui::Context::default();
        let xf = crate::view::Xf { screen: egui::pos2(100.0, 100.0), centre: egui::Pos2::ZERO, zoom: 0.1 };
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            shell.dim_draw(ui.painter(), &xf, at);
        });
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect()
    }

    #[test]
    fn the_one_point_preview_follows_the_unit_and_decimals() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.tool = Tool::Dimension { points: vec![pt(0, 0)] };
        shell.dimtool.dir = Dir::Horizontal;
        shell.dimtool.unit = "mil";
        shell.dimtool.precision = 2;
        let texts = preview_texts(&shell, pt(25_400_000, 0));
        assert!(texts.iter().any(|t| t == "1000.00 mil"), "{texts:?}");
    }

    #[test]
    fn a_misspelt_dim_hook_is_refused_and_leaves_the_unit_alone() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.dimtool.unit = "mil";
        assert!(shell.dim_dev("dim:mm"));
        assert_eq!(shell.dimtool.unit, "mm");
        shell.dimtool.unit = "mil";
        assert!(!shell.dim_dev("dim:horizntal"));
        assert_eq!(shell.dimtool.unit, "mil");
        assert!(!shell.dim_dev("dim:whatever"));
        assert_eq!(shell.dimtool.unit, "mil");
    }

    #[test]
    fn an_angular_dimension_previews_with_the_chosen_decimals() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.dimtool.kind = Kind::Angular;
        shell.dimtool.precision = 4;
        let (c, a, b) = (pt(0, 0), pt(10_000_000, 0), pt(0, 10_000_000));
        shell.tool = Tool::Dimension { points: vec![c, a, b] };
        let texts = preview_texts(&shell, pt(7_000_000, 7_000_000));
        assert!(texts.iter().any(|t| t == "90.0000 deg"), "{texts:?}");
    }

    #[test]
    fn an_angular_dimension_keeps_the_chosen_precision() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.session.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
        shell.rebuild_docs();
        shell.active = shell.docs.iter().position(|d| d.board().is_some()).unwrap();
        shell.dimtool.kind = Kind::Angular;
        shell.dimtool.precision = 4;
        let (c, a, b, at) = (pt(0, 0), pt(10_000_000, 0), pt(0, 10_000_000), pt(7_000_000, 7_000_000));
        shell.tool = Tool::Dimension { points: vec![c, a, b] };
        assert!(shell.dim_click(at, Click::Left));
        let dim = shell.session.project.boards[0].items.iter().find_map(|i| match &i.kind {
            coppercraft_model::pcb::Kind::Dimension(d) => Some(d),
            _ => None,
        }).expect("the dimension is placed");
        assert_eq!((dim.precision, dim.label()), (4, "90.0000 deg".to_string()));
    }
}
