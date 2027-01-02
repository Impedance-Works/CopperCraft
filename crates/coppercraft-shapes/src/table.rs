//! Fab drawing tables (Place > Drill Table, Layer Stack Table): rows read from the board each time
//! it is drawn or plotted, laid out as ruled lines and stroke text on the table's layer. The drill
//! rows come from the same holes the drill files list, so the counts always agree.

use crate::{Drill, drills};
use coppercraft_geom::{Coord, Point, pt};
use coppercraft_model::pcb::{Board, FabTable, Kind, StackKind, TableKind, Text};

type DrillKey = (bool, Option<(u8, u8)>, Coord, Coord);

fn drill_key(d: &Drill) -> DrillKey {
    (d.plated, d.span, d.dia, d.slot_len)
}

/// The hole sizes of `drills`, in drill table order, each with its holes.
fn drill_groups(drills: &[Drill]) -> Vec<(DrillKey, Vec<&Drill>)> {
    // Plated first, then by size; slots after round holes of a size.
    let mut keyed: Vec<(DrillKey, &Drill)> = drills.iter().map(|d| (drill_key(d), d)).collect();
    keyed.sort_by_key(|(k, _)| (!k.0, k.1, k.2, k.3));
    let mut groups: Vec<(DrillKey, Vec<&Drill>)> = vec![];
    for (key, drill) in keyed {
        if groups.last().is_some_and(|(last, _)| *last == key) {
            let last = groups.len() - 1;
            groups[last].1.push(drill);
        } else {
            groups.push((key, vec![drill]));
        }
    }
    groups
}

/// Each hole size's holes, in the order of [`drill_rows`].
pub fn drill_sizes(drills: &[Drill]) -> Vec<Vec<&Drill>> {
    drill_groups(drills).into_iter().map(|(_, g)| g).collect()
}

/// The drill table's rows: a header, one row per hole size (size, round or slot, plated or not
/// with the layers a blind or buried via joins, count), then the total. `drills` are the board's
/// holes, the same ones the drill files list.
pub fn drill_rows(drills: &[Drill]) -> Vec<Vec<String>> {
    let mm = |nm: Coord| format!("{:.2}", nm as f64 / 1e6);
    let mut rows = vec![vec!["Size (mm)".into(), "Shape".into(), "Plated".into(), "Count".into()]];
    for ((plated, span, dia, len), group) in drill_groups(drills) {
        let size = if len > 0 { format!("{} x {}", mm(dia), mm(len)) } else { mm(dia) };
        let plated = if plated { "Yes" } else { "No" };
        let layers = match span {
            Some(s) => format!("{plated} ({})", crate::span_name(s)),
            None => plated.into(),
        };
        rows.push(vec![size, if len > 0 { "Slot" } else { "Round" }.into(), layers, group.len().to_string()]);
    }
    rows.push(vec!["Total".into(), String::new(), String::new(), drills.len().to_string()]);
    rows
}

/// The title and the rows of `t` (the first row is the header), from `drills` (the board's holes).
fn rows_from(board: &Board, kind: TableKind, drills: &[Drill]) -> (&'static str, Vec<Vec<String>>) {
    match kind {
        TableKind::Drill => ("DRILL TABLE", drill_rows(drills)),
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
            let total = board.thickness();
            rows.push(vec!["Total".into(), String::new(), String::new(), format!("{:.4}", total as f64 / 1e6), String::new()]);
            ("LAYER STACK", rows)
        }
    }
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
