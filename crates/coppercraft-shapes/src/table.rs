//! Fab drawing tables (Place > Drill Table, Layer Stack Table): rows read from the board each time
//! it is drawn or plotted, laid out as ruled lines and stroke text on the table's layer. The drill
//! rows come from the same holes the drill files list, so the counts always agree.

use crate::{Drill, drills};
use coppercraft_geom::{Coord, Point, pt};
use coppercraft_model::pcb::{Board, FabTable, Kind, StackKind, TableKind, Text};

/// The title and the rows of `t` (the first row is the header), from `drills` (the board's holes).
fn rows_from(board: &Board, kind: TableKind, drills: &[Drill]) -> (&'static str, Vec<Vec<String>>) {
    let mm = |nm: Coord| format!("{:.2}", nm as f64 / 1e6);
    match kind {
        TableKind::Drill => {
            // One row per size, plated first, then by size; slots after round holes of a size.
            let key = |d: &Drill| (d.plated, d.span, d.dia, slot_len(d));
            let mut sizes: Vec<_> = drills.iter().map(key).collect();
            sizes.sort_by_key(|&(plated, span, dia, len)| (!plated, span, dia, len));
            sizes.dedup();
            let mut rows = vec![vec!["Size (mm)".into(), "Shape".into(), "Plated".into(), "Count".into()]];
            for (plated, span, dia, len) in sizes {
                let n = drills.iter().filter(|d| key(d) == (plated, span, dia, len)).count();
                let size = if len > 0 { format!("{} x {}", mm(dia), mm(len)) } else { mm(dia) };
                rows.push(vec![size, if len > 0 { "Slot" } else { "Round" }.into(), match span {
                    Some(s) => crate::span_name(s),
                    None => if plated { "Yes" } else { "No" }.into(),
                }, n.to_string()]);
            }
            rows.push(vec!["Total".into(), String::new(), String::new(), drills.len().to_string()]);
            ("DRILL TABLE", rows)
        }
        TableKind::LayerStack => {
            let mut rows = vec![vec!["Layer".into(), "Type".into(), "Material".into(), "Thickness (mm)".into(), "Dk".into()]];
            for l in &board.stack.layers {
                let kind = match l.kind {
                    StackKind::Signal => "Copper",
                    StackKind::Plane => "Plane",
                    StackKind::Dielectric => "Dielectric",
                    StackKind::SolderMask => "Solder mask",
                    StackKind::Overlay => "Overlay",
                    StackKind::Paste => "Paste",
                };
                let dk = l.dielectric_constant.map(|d| format!("{d:.2}")).unwrap_or_default();
                rows.push(vec![l.name.clone(), kind.into(), l.material.clone(), if l.thickness > 0 { format!("{:.4}", l.thickness as f64 / 1e6) } else { String::new() }, dk]);
            }
            let total: Coord = board.stack.layers.iter().map(|l| l.thickness).sum();
            rows.push(vec!["Total".into(), String::new(), String::new(), format!("{:.4}", total as f64 / 1e6), String::new()]);
            ("LAYER STACK", rows)
        }
    }
}

/// A slot's overall length (0 for a round hole).
fn slot_len(d: &Drill) -> Coord {
    d.slot.map_or(0, |(a, b)| ((b - a).x as f64).hypot((b - a).y as f64).round() as Coord + d.dia)
}

/// The rows of `t` as text: the header first, then one row per hole size or stack layer, then the
/// total. Agents read these; the plotted table shows the same.
pub fn rows(board: &Board, t: &FabTable) -> Vec<Vec<String>> {
    let drills = if t.kind == TableKind::Drill { drills(board) } else { vec![] };
    rows_from(board, t.kind, &drills).1
}

/// The ruled lines and text of `t`, as plain tracks and texts on its layer.
fn kinds(board: &Board, t: &FabTable, drills: &[Drill]) -> Vec<Kind> {
    let (title, rows) = rows_from(board, t.kind, drills);
    let h = t.height.max(100_000);
    let (pad, row_h, stroke) = (h / 2, 2 * h, (h / 8).max(25_000));
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    // Each column as wide as its widest text.
    let widths: Vec<Coord> = (0..cols).map(|c| rows.iter().filter_map(|r| r.get(c)).map(|s| crate::font::strokes(s, h, false).iter().flat_map(|(a, b)| [a.x, b.x]).max().unwrap_or(0)).max().unwrap_or(0) + 2 * pad).collect();
    let width: Coord = widths.iter().sum();
    let at = t.at;
    let mut out = vec![];
    let line = |a: Point, b: Point| Kind::Track { layer: t.layer, a, b, width: stroke };
    let text = |p: Point, s: &str| Kind::Text(Text { layer: t.layer, at: p, text: s.into(), height: h, width: None, stroke, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false });
    out.push(text(at + pt(0, h / 2), title));
    let bottom = at.y - row_h * rows.len() as Coord;
    for r in 0..=rows.len() {
        let y = at.y - row_h * r as Coord;
        out.push(line(pt(at.x, y), pt(at.x + width, y)));
    }
    let mut x = at.x;
    for w in widths.iter().copied().chain([0]) {
        out.push(line(pt(x, at.y), pt(x, bottom)));
        x += w;
    }
    for (r, row) in rows.iter().enumerate() {
        let y = at.y - row_h * r as Coord - row_h + (row_h - h) / 2;
        let mut x = at.x;
        for (c, s) in row.iter().enumerate() {
            if !s.is_empty() {
                out.push(text(pt(x + pad, y), s));
            }
            x += widths[c];
        }
    }
    out
}

/// The drawn pieces of every table on the board, for views that draw board primitives.
pub fn board_kinds(board: &Board) -> Vec<Kind> {
    if board.tables.is_empty() {
        return vec![];
    }
    let drills = if board.tables.iter().any(|t| t.kind == TableKind::Drill) { drills(board) } else { vec![] };
    board.tables.iter().flat_map(|t| kinds(board, t, &drills)).collect()
}
