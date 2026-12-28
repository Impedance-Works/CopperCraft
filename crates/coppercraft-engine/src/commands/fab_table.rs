//! Place > Drill Table and Place > Layer Stack Table: tables for the fab drawing that fill
//! themselves from the board. They are board objects, not drawn lines, so they follow every
//! later change to the holes or the stack; the Gerber of their layer plots them as lines and text.

use super::board::{LayerArg, layer};
use super::{Len, P, board_mut};
use crate::{Command, Error, Session, params};
use coppercraft_model::geom::{Coord, Point, mm, pt};
use coppercraft_model::pcb::{self, FabTable, TableKind};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_PLACE_DRILL_TABLE, &PCB_PLACE_LAYER_STACK_TABLE, &PCB_TABLE_LIST, &PCB_TABLE_MOVE, &PCB_TABLE_DELETE]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct A {
    #[serde(default)]
    board: usize,
    at: Option<P>,
    layer: Option<LayerArg>,
    text_height: Option<Len>,
}

/// Where a table goes when `at` is not given: right of the board outline, under any tables
/// already there.
fn free_spot(b: &pcb::Board, height: Coord) -> Point {
    let mut max = pt(0, 0);
    let mut first = true;
    for e in b.outline.iter().chain(b.cutouts.iter().flatten()) {
        let pts = match e {
            pcb::Edge::Line { a, b } => vec![*a, *b],
            pcb::Edge::Arc { arc } => {
                let r = arc.bbox();
                vec![r.min, r.max]
            }
        };
        for p in pts {
            max = if first { p } else { pt(max.x.max(p.x), max.y.max(p.y)) };
            first = false;
        }
    }
    let x = max.x + mm(5.0);
    let below = b.tables.iter().map(|t| t.at.y - 2 * t.height * (coppercraft_gerber::table::rows(b, t).len() as Coord + 1) - mm(3.0)).min();
    pt(x, below.unwrap_or(max.y).min(max.y) - height)
}

/// A layer a table may go on: anything but copper.
fn on_layer(b: &pcb::Board, arg: &LayerArg) -> crate::Result<pcb::Layer> {
    let l = layer(b, arg)?;
    if matches!(l, pcb::Layer::Copper(_) | pcb::Layer::Plane(_) | pcb::Layer::MultiLayer) {
        return Err(Error::Refused("a table on copper would be etched: put it on a mechanical layer (\"mechanical1\", the fab drawing's) or a silkscreen layer".into()));
    }
    Ok(l)
}

fn place(s: &mut Session, id_name: &str, kind: TableKind, v: Value) -> crate::Result<Value> {
    let a: A = params(id_name, v)?;
    let bd = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {} (the project has {})", a.board, s.project.boards.len())))?;
    let l = on_layer(bd, a.layer.as_ref().unwrap_or(&LayerArg::S("mechanical1".into())))?;
    let height = a.text_height.map_or(mm(1.0), |h| h.0);
    if height < mm(0.2) {
        return Err(Error::Refused("text_height must be at least 0.2mm so the fab can read it".into()));
    }
    let at = a.at.map_or_else(|| free_spot(bd, height), |p| p.pt());
    let id = s.project.new_id();
    let t = FabTable { id, kind, layer: l, at, height };
    let b = board_mut(s, a.board)?;
    let rows = coppercraft_gerber::table::rows(b, &t);
    b.tables.push(t);
    Ok(json!({"id": id.0, "at": [at.x, at.y], "rows": rows}))
}

cmd!(PCB_PLACE_DRILL_TABLE, "pcb.place.drill_table", "Drill Table", "Put a drill table on the fab drawing: one row per hole size (plated or not, round or slot) with how many there are, and the total. It reads the board's holes whenever it is drawn or plotted, so it stays right as vias and parts change. On Mechanical 1 (the fab drawing layer) unless `layer` says otherwise; `at` is its top left corner (default: right of the board). Returns its `id` and the `rows` it shows now.", edits: true,
    example: json!({"board": 0, "at": ["40mm", "30mm"]}),
    run: |s, v| place(s, "pcb.place.drill_table", TableKind::Drill, v));

cmd!(PCB_PLACE_LAYER_STACK_TABLE, "pcb.place.layer_stack_table", "Layer Stack Table", "Put the layer stack on the fab drawing as a table: every layer top to bottom with its type, material, thickness and dielectric constant, and the total thickness. It reads the board's stack whenever it is drawn or plotted, so it follows later stack changes. On Mechanical 1 (the fab drawing layer) unless `layer` says otherwise; `at` is its top left corner (default: right of the board, under any other table). Returns its `id` and the `rows` it shows now.", edits: true,
    example: json!({"board": 0, "text_height": "0.8mm"}),
    run: |s, v| place(s, "pcb.place.layer_stack_table", TableKind::LayerStack, v));

/// The index of table `id` on board `board`, or a refusal that says how to find one.
fn find(s: &Session, board: usize, id: u64) -> crate::Result<usize> {
    let b = s.project.boards.get(board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {board} (the project has {})", s.project.boards.len())))?;
    b.tables.iter().position(|t| t.id.0 == id).ok_or_else(|| {
        let ids: Vec<String> = b.tables.iter().map(|t| t.id.0.to_string()).collect();
        Error::Refused(if ids.is_empty() { format!("board {board} has no tables (place one with pcb.place.drill_table)") } else { format!("no table {id} on board {board} (its tables are {})", ids.join(", ")) })
    })
}

fn kind_name(k: TableKind) -> &'static str {
    match k {
        TableKind::Drill => "drill",
        TableKind::LayerStack => "layer_stack",
    }
}

cmd!(PCB_TABLE_LIST, "pcb.table.list", "List Tables", "List the drill and layer stack tables on a board: each one's `id`, `kind`, `layer`, top left corner `at` and the `rows` it shows now.", edits: false, effect: Reads,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct A { #[serde(default)] board: usize }
        let a: A = params("pcb.table.list", v)?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {} (the project has {})", a.board, s.project.boards.len())))?;
        let out: Vec<Value> = b.tables.iter().map(|t| json!({"id": t.id.0, "kind": kind_name(t.kind), "layer": t.layer, "at": [t.at.x, t.at.y], "rows": coppercraft_gerber::table::rows(b, t)})).collect();
        Ok(json!({"tables": out}))
    });

cmd!(PCB_TABLE_MOVE, "pcb.table.move", "Move Table", "Move a drill or layer stack table: `at` puts its top left corner there, or `dx` and `dy` shift it. `layer` moves it to another non-copper layer. Returns its new `at`.", edits: true,
    example: json!({"board": 0, "id": 120, "at": ["50mm", "30mm"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct A { #[serde(default)] board: usize, id: u64, at: Option<P>, dx: Option<Len>, dy: Option<Len>, layer: Option<LayerArg> }
        let a: A = params("pcb.table.move", v)?;
        let i = find(s, a.board, a.id)?;
        if a.at.is_none() && a.dx.is_none() && a.dy.is_none() && a.layer.is_none() {
            return Err(Error::Refused("say where: `at` for the new top left corner, or `dx` and `dy`".into()));
        }
        if a.at.is_some() && (a.dx.is_some() || a.dy.is_some()) {
            return Err(Error::Refused("give `at` or `dx`/`dy`, not both".into()));
        }
        let l = match &a.layer {
            Some(arg) => Some(on_layer(&s.project.boards[a.board], arg)?),
            None => None,
        };
        let t = &mut board_mut(s, a.board)?.tables[i];
        t.at = match a.at {
            Some(p) => p.pt(),
            None => t.at + pt(a.dx.map_or(0, |d| d.0), a.dy.map_or(0, |d| d.0)),
        };
        if let Some(l) = l {
            t.layer = l;
        }
        Ok(json!({"id": a.id, "at": [t.at.x, t.at.y]}))
    });

cmd!(PCB_TABLE_DELETE, "pcb.table.delete", "Delete Table", "Delete a drill or layer stack table by `id` (pcb.table.list shows them).", edits: true,
    example: json!({"board": 0, "id": 120}),
    run: |s, v| {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct A { #[serde(default)] board: usize, id: u64 }
        let a: A = params("pcb.table.delete", v)?;
        let i = find(s, a.board, a.id)?;
        board_mut(s, a.board)?.tables.remove(i);
        Ok(json!({"deleted": a.id}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::geom::Point;
    use coppercraft_model::pcb::Kind;
    use serde_json::json;
    use std::collections::HashSet;

    fn usb_board() -> Session {
        let mut s = crate::session();
        // Up to the save: the rest writes the project and its outputs into the working folder.
        let script: Vec<serde_json::Value> = serde_json::from_str(include_str!("../../../../examples/usb_led_board.json")).unwrap();
        let end = script.iter().position(|c| c["command"] == "project.save").unwrap_or(script.len());
        s.run_script(&serde_json::Value::Array(script[..end].to_vec())).unwrap();
        s
    }

    /// Each decoded drill feature counts once, including a slot with two endpoints.
    fn hits(drl: &str) -> usize {
        coppercraft_gerber::read::read_text("holes.drl", drl).objs.len()
    }

    /// The USB LED board's fab drawing layer Gerber carries the drill table, and its counts are
    /// the drill files' counts.
    #[test]
    fn the_drill_table_on_the_fab_drawing_gerber_counts_the_drill_files_holes() {
        let mut s = usb_board();
        let r = s.run("pcb.place.drill_table", json!({"board": 0})).unwrap();
        let rows: Vec<Vec<String>> = serde_json::from_value(r["rows"].clone()).unwrap();
        let b = &s.project.boards[0];
        let files = coppercraft_gerber::render(b, &coppercraft_gerber::Options::default());
        let file = |end: &str| files.iter().find(|f| f.0.ends_with(end)).map(|f| f.1.clone()).unwrap_or_else(|| panic!("no {end}"));
        let (pth, npth) = (hits(&file("-PTH.drl")), hits(&file("-NPTH.drl")));
        assert!(pth > 0, "the USB LED board has plated holes");
        let count = |plated: &str| rows[1..].iter().filter(|r| r[2] == plated).map(|r| r[3].parse::<usize>().unwrap()).sum::<usize>();
        assert_eq!((count("Yes"), count("No")), (pth, npth), "{rows:?}");
        assert_eq!(rows.last().unwrap()[3], (pth + npth).to_string(), "{rows:?}");
        // Every count is plotted on Mechanical 1: its strokes are in that Gerber.
        let mech = coppercraft_gerber::read::read_text("m1.gbr", &file("-Mechanical_1.gbr"));
        let mut segs: HashSet<(Point, Point)> = HashSet::new();
        for o in &mech.objs {
            if let coppercraft_gerber::read::Geom::Stroke { pts, .. } = &o.geom {
                for w in pts.windows(2) {
                    segs.extend([(w[0], w[1]), (w[1], w[0])]);
                }
            }
        }
        let texts: Vec<_> = coppercraft_gerber::table::board_kinds(b).into_iter().filter_map(|k| if let Kind::Text(t) = k { Some(t) } else { None }).collect();
        for n in rows[1..].iter().map(|r| &r[3]) {
            let t = texts.iter().find(|t| &t.text == n).unwrap_or_else(|| panic!("count {n} is not drawn"));
            for (a, q) in coppercraft_gerber::font::board_text(t).into_iter().filter(|(a, q)| a != q) {
                assert!(segs.contains(&(a, q)), "count {n}: stroke {a:?}-{q:?} is not in the Mechanical 1 Gerber");
            }
        }
    }

    /// The table is live: a new via shows up in its counts, and it survives save and load.
    #[test]
    fn the_drill_table_follows_the_board_and_is_saved() {
        let mut s = usb_board();
        let id = s.run("pcb.place.drill_table", json!({"board": 0, "at": ["60mm", "20mm"]})).unwrap()["id"].as_u64().unwrap();
        let total = |s: &Session| {
            let b = &s.project.boards[0];
            coppercraft_gerber::table::rows(b, &b.tables[0]).last().unwrap()[3].parse::<usize>().unwrap()
        };
        let before = total(&s);
        s.run("pcb.place.via", json!({"board": 0, "at": ["5mm", "5mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        assert_eq!(total(&s), before + 1);
        let dir = std::env::temp_dir().join(format!("coppercraft-fabtable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
        let mut t = crate::session();
        t.run("project.open", json!({"path": dir.join("t.ccprj")})).unwrap();
        let tb = &t.project.boards[0].tables;
        assert_eq!((tb.len(), tb[0].id.0, tb[0].at), (1, id, coppercraft_model::geom::pt(coppercraft_model::geom::mm(60.0), coppercraft_model::geom::mm(20.0))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_layer_stack_table_lists_the_stack_and_refuses_copper() {
        let mut s = usb_board();
        let r = s.run("pcb.place.layer_stack_table", json!({"board": 0})).unwrap();
        let rows = r["rows"].as_array().unwrap();
        let stack = &s.project.boards[0].stack.layers;
        assert_eq!(rows.len(), stack.len() + 2, "{r}");
        assert_eq!(rows[1][0], stack[0].name.as_str());
        let e = s.run("pcb.place.layer_stack_table", json!({"board": 0, "layer": "top"})).unwrap_err().to_string();
        assert!(e.contains("mechanical"), "{e}");
    }

    #[test]
    fn tables_list_move_and_delete_by_id() {
        let mut s = usb_board();
        let id = s.run("pcb.place.drill_table", json!({"board": 0, "at": ["60mm", "20mm"]})).unwrap()["id"].as_u64().unwrap();
        let l = s.run("pcb.table.list", json!({"board": 0})).unwrap();
        assert_eq!((l["tables"][0]["id"].as_u64(), l["tables"][0]["kind"].as_str()), (Some(id), Some("drill")), "{l}");
        let r = s.run("pcb.table.move", json!({"board": 0, "id": id, "dx": "5mm", "dy": "-2mm"})).unwrap();
        assert_eq!(r["at"], json!([coppercraft_model::geom::mm(65.0), coppercraft_model::geom::mm(18.0)]));
        s.run("pcb.table.move", json!({"board": 0, "id": id, "at": [0, 0], "layer": "mechanical2"})).unwrap();
        assert_eq!(s.project.boards[0].tables[0].layer, coppercraft_model::pcb::Layer::Mechanical(2));
        let e = s.run("pcb.table.move", json!({"board": 0, "id": id, "layer": "bottom"})).unwrap_err().to_string();
        assert!(e.contains("mechanical"), "{e}");
        let e = s.run("pcb.table.delete", json!({"board": 0, "id": id + 999})).unwrap_err().to_string();
        assert!(e.contains(&id.to_string()), "names the tables there: {e}");
        s.run("pcb.table.delete", json!({"board": 0, "id": id})).unwrap();
        assert!(s.project.boards[0].tables.is_empty());
        let e = s.run("pcb.table.delete", json!({"board": 0, "id": id})).unwrap_err().to_string();
        assert!(e.contains("no tables"), "{e}");
    }
}
