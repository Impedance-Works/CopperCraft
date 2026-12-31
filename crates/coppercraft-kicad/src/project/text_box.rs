//! Text boxes and tables on the board and in parts.

use super::board::Cx;
use super::graphic::Frame;
use super::layers::names;
use super::text::{hidden, style, yes};
use crate::import::{child_text, num, p2, stroke_of, xy_list};
use crate::sexpr::{Node, node};
use coppercraft_model::geom::{Coord, Rect, mm, pt};
use coppercraft_model::pcb::{Item, Kind};
use coppercraft_model::stroke_font;

type Xy = (f64, f64);

/// The four corners of a box in turn, in KiCad's coordinates.
fn corners(n: &Node) -> Option<[Xy; 4]> {
    if let [a, b, c, d, ..] = xy_list(n)[..] {
        return Some([a, b, c, d]);
    }
    n.find("start").and(n.find("end"))?;
    let (s, e) = (p2(n, "start"), p2(n, "end"));
    Some([s, (e.0, s.1), e, (s.0, e.1)])
}

fn line_width(n: &Node) -> Coord {
    let width = mm(stroke_of(n).max(0.0));
    if width == 0 { mm(0.1) } else { width }
}

impl Cx<'_> {
    /// A text box `n` with its border, as text and tracks.
    pub fn text_box(&mut self, n: &Node, frame: &Frame, uuid: &str, who: &str) -> Vec<Item> {
        if hidden(n) {
            return vec![];
        }
        let Some(name) = names(n).first().map(ToString::to_string) else { return vec![] };
        let Some(layer) = (if name == "Edge.Cuts" { None } else { self.layer(&name) }) else {
            let what = if name == "Edge.Cuts" { "a text box on Edge.Cuts is left out: a fab would cut along it".to_string() } else { format!("text boxes on the KiCad layer {name}, which has no layer here, are left out") };
            self.notes.note(&what, who);
            return vec![];
        };
        let Some(local) = corners(n).map(|c| c.map(|p| frame.local(p))) else { return vec![] };
        let text = self.resolve(n.arg(0).unwrap_or(""), who);
        let mut out = vec![];
        if !text.trim().is_empty() {
            let s = style(n);
            // The angle of a box in a part is from the part's own direction.
            let [from, to] = [(0.0, 0.0), (1000.0, 0.0)].map(|p| frame.place.apply(frame.local(p)));
            let part = ((to.y - from.y) as f64).atan2((to.x - from.x) as f64).to_degrees();
            let angle = (((part + n.find("angle").map_or(0.0, |a| num(a, 0))) * 1000.0).round() / 1000.0).rem_euclid(360.0);
            self.note_upside_down(&s, angle, who);
            // The box as the text lies in it.
            let area = {
                let [a, b, c, d] = local.map(|p| frame.place.apply(p).rotated(-angle));
                Rect::new(a, b).union(Rect::new(c, d))
            };
            let [left, top, right, bottom] = [0, 1, 2, 3].map(|i| n.find("margins").map_or(0, |m| mm(num(m, i))));
            let (x0, x1, y0, y1) = (area.min.x + left, area.max.x - right, area.min.y + bottom, area.max.y - top);
            let x = match if s.mirror { -s.across } else { s.across } {
                -1 => x0,
                0 => x0.midpoint(x1),
                _ => x1,
            };
            let y = match s.up {
                -1 => y1,
                0 => y0.midpoint(y1),
                _ => y0,
            };
            let lines = coppercraft_model::sch::wrap_by(&text, (x1 - x0).max(1), |l| stroke_font::width_sized(l, s.height, s.width, false));
            let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
            out = self.lines(&lines, &s, (pt(x, y).rotated(angle), angle), None, (frame, layer), uuid);
        }
        if yes(n, "border") {
            let width = line_width(n);
            let layer = frame.layer(layer);
            for i in 0..4 {
                let (a, b) = (local[i], local[(i + 1) % 4]);
                if a != b {
                    out.push(self.item(uuid, Kind::Track { layer, a, b, width }, None));
                }
            }
        }
        out
    }

    /// A table `n`: each cell as a text box, then its frame and ruled lines as tracks.
    pub fn table(&mut self, n: &Node, frame: &Frame, uuid: &str, who: &str) -> Vec<Item> {
        let table_layer = names(n).first().map(ToString::to_string);
        let mut out = vec![];
        struct Cell {
            x0: f64,
            x1: f64,
            y0: f64,
            y1: f64,
            cols: usize,
            rows: usize,
            drawn: bool,
        }
        let mut cells = vec![];
        for c in n.find("cells").into_iter().flat_map(|cs| cs.find_all("table_cell")) {
            let span = c.find("span");
            let cols = span.map_or(1, |s| num(s, 0).round() as i64).max(0) as usize;
            let rows = span.map_or(1, |s| num(s, 1).round() as i64).max(0) as usize;
            let drawn = cols > 0 && rows > 0;
            if drawn {
                let cell = with_layer(c, table_layer.as_deref());
                let cuuid = child_text(c, "uuid").filter(|u| !u.is_empty()).unwrap_or(uuid);
                out.extend(self.text_box(&cell, frame, cuuid, who));
            }
            if c.find("start").is_some() && c.find("end").is_some() {
                let (s, e) = (p2(c, "start"), p2(c, "end"));
                cells.push(Cell { x0: s.0.min(e.0), x1: s.0.max(e.0), y0: s.1.min(e.1), y1: s.1.max(e.1), cols: cols.max(1), rows: rows.max(1), drawn });
            }
        }
        if cells.is_empty() {
            return out;
        }
        let Some(name) = table_layer else { return out };
        let Some(raw_layer) = (if name == "Edge.Cuts" { None } else { self.layer(&name) }) else {
            self.notes.note(&format!("a table on the KiCad layer {name}, which has no layer here, is left out"), who);
            return out;
        };
        let layer = frame.layer(raw_layer);
        let border = n.find("border");
        let external = border.is_some_and(|b| yes(b, "external"));
        let header = border.is_some_and(|b| yes(b, "header"));
        let separators = n.find("separators");
        let rows_sep = separators.is_some_and(|s| yes(s, "rows"));
        let cols_sep = separators.is_some_and(|s| yes(s, "cols"));
        let border_width = line_width(border.filter(|b| b.find("stroke").is_some()).unwrap_or(n));
        let sep_width = line_width(separators.filter(|s| s.find("stroke").is_some()).unwrap_or(border.unwrap_or(n)));
        let minx = cells.iter().map(|c| c.x0).fold(f64::INFINITY, f64::min);
        let maxx = cells.iter().map(|c| c.x1).fold(f64::NEG_INFINITY, f64::max);
        let miny = cells.iter().map(|c| c.y0).fold(f64::INFINITY, f64::min);
        let maxy = cells.iter().map(|c| c.y1).fold(f64::NEG_INFINITY, f64::max);
        let xs: Vec<f64> = cells.iter().flat_map(|c| [c.x0, c.x1]).collect();
        let ys: Vec<f64> = cells.iter().flat_map(|c| [c.y0, c.y1]).collect();
        let xb = boundaries(minx, maxx, &numbers(n, "column_widths"), &xs);
        let yb = boundaries(miny, maxy, &numbers(n, "row_heights"), &ys);
        if xb.len() < 2 || yb.len() < 2 {
            return out;
        }
        struct Cover {
            c0: usize,
            c1: usize,
            r0: usize,
            r1: usize,
        }
        let covers: Vec<Cover> = cells.iter().filter(|c| c.drawn).filter_map(|c| {
            let c0 = index(&xb, c.x0)?;
            let r0 = index(&yb, c.y0)?;
            let c1 = index(&xb, c.x1).unwrap_or(c0 + 1).max(c0 + c.cols).min(xb.len() - 1);
            let r1 = index(&yb, c.y1).unwrap_or(r0 + 1).max(r0 + c.rows).min(yb.len() - 1);
            Some(Cover { c0, c1, r0, r1 })
        }).collect();
        let mut track = |a: Xy, b: Xy, width: Coord| {
            let (a, b) = (frame.local(a), frame.local(b));
            self.item(uuid, Kind::Track { layer, a, b, width }, None)
        };
        if external {
            let (x0, x1, y0, y1) = (xb[0], xb[xb.len() - 1], yb[0], yb[yb.len() - 1]);
            for (a, b) in [((x0, y0), (x0, y1)), ((x1, y0), (x1, y1)), ((x0, y0), (x1, y0)), ((x0, y1), (x1, y1))] {
                if frame.local(a) != frame.local(b) {
                    out.push(track(a, b, border_width));
                }
            }
        }
        for (b, &y) in yb.iter().enumerate().take(yb.len() - 1).skip(1) {
            let heading = b == 1 && header;
            if !heading && !rows_sep {
                continue;
            }
            let width = if heading { border_width } else { sep_width };
            let mut run: Option<usize> = None;
            for c in 0..xb.len() - 1 {
                let covered = covers.iter().any(|v| v.r0 < b && b < v.r1 && v.c0 <= c && c < v.c1);
                if !covered {
                    run.get_or_insert(c);
                } else if let Some(start) = run.take() {
                    out.push(track((xb[start], y), (xb[c], y), width));
                }
            }
            if let Some(start) = run {
                out.push(track((xb[start], y), (xb[xb.len() - 1], y), width));
            }
        }
        if cols_sep {
            for (b, &x) in xb.iter().enumerate().take(xb.len() - 1).skip(1) {
                let mut run: Option<usize> = None;
                for r in 0..yb.len() - 1 {
                    let covered = covers.iter().any(|v| v.c0 < b && b < v.c1 && v.r0 <= r && r < v.r1);
                    if !covered {
                        run.get_or_insert(r);
                    } else if let Some(start) = run.take() {
                        out.push(track((x, yb[start]), (x, yb[r]), sep_width));
                    }
                }
                if let Some(start) = run {
                    out.push(track((x, yb[start]), (x, yb[yb.len() - 1]), sep_width));
                }
            }
        }
        out
    }
}

fn with_layer(n: &Node, layer: Option<&str>) -> Node {
    if n.find("layer").is_some() {
        return n.clone();
    }
    let Some(layer) = layer else { return n.clone() };
    let Node::List(mut v) = n.clone() else { return n.clone() };
    v.push(node("layer").str(layer));
    Node::List(v)
}

fn numbers(n: &Node, name: &str) -> Vec<f64> {
    match n.find(name) {
        Some(Node::List(v)) => v.iter().skip(1).filter_map(Node::text).filter_map(|t| t.parse().ok()).collect(),
        _ => vec![],
    }
}

fn boundaries(lo: f64, hi: f64, sizes: &[f64], given: &[f64]) -> Vec<f64> {
    let sum: f64 = sizes.iter().sum();
    if !sizes.is_empty() && sizes.iter().all(|s| *s > 0.0) && (sum - (hi - lo)).abs() <= 0.001 {
        let mut out = vec![lo];
        let mut x = lo;
        for size in sizes {
            x += size;
            out.push(x);
        }
        if let Some(last) = out.last_mut() {
            *last = hi;
        }
        return out;
    }
    let mut out = given.to_vec();
    out.push(lo);
    out.push(hi);
    out.sort_by(f64::total_cmp);
    out.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
    out
}

fn index(bounds: &[f64], v: f64) -> Option<usize> {
    bounds.iter().position(|b| (b - v).abs() <= 1e-3)
}
