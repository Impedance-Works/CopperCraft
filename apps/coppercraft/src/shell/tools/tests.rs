use super::super::part_item::tests::{board_with_covered_designator, designator};
use super::*;

#[test]
fn shift_click_toggles_items_on_schematics_and_boards() {
    use coppercraft_model::geom::mil;
    let mut session = coppercraft_engine::session();
    session.run("sch.sheet.add", json!({"name": "Test Sheet"})).unwrap();
    session.run("pcb.board.add", json!({"name": "Test Board"})).unwrap();
    let x = [mil(1000.0), mil(2000.0)];
    let y = mil(1000.0);
    for x in x {
        session.run("sch.place.net_label", json!({"sheet": 0, "at": [x, y], "text": "NET"})).unwrap();
        session.run("pcb.place.via", json!({"board": 0, "at": [x, y], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
    }
    let mut shell = Shell::new(&egui::Context::default(), None);
    shell.np_use(session, String::new());
    for kind in [DocKind::Schematic, DocKind::Pcb] {
        shell.pn_open_doc(kind, 0);
        shell.opts.shift = false;
        shell.tool_click(pt(x[0], y), Click::Left, mil(5.0));
        let first = shell.session.selection[0];
        shell.opts.shift = true;
        shell.tool_click(pt(x[1], y), Click::Left, mil(5.0));
        assert_eq!(shell.session.selection.len(), 2);
        let second = shell.session.selection[1];
        shell.tool_click(pt(x[1], y), Click::Double, mil(5.0));
        shell.tool_click(pt(0, 0), Click::Left, mil(5.0));
        assert_eq!(shell.session.selection, [first]);
        shell.opts.shift = false;
        shell.tool_click(pt(x[1], y), Click::Left, mil(5.0));
        assert_eq!(shell.session.selection, [second]);
    }
}

#[test]
fn place_part_waits_for_an_explicit_component_choice() {
    let mut shell = Shell::new(&egui::Context::default(), None);
    shell.active = shell.docs.iter().position(|doc| doc.kind == DocKind::Schematic).unwrap();
    // Reopening search also puts down a previously chosen part.
    for _ in 0..2 {
        shell.dispatch("sch.place.part");
        assert_eq!(shell.tool, Tool::Select);
        assert!(shell.opts.search_focus);
        shell.pick_part("RES-0603".into());
        assert!(matches!(&shell.tool, Tool::PlacePart { part, rotation } if part == "RES-0603" && *rotation == 0.0));
    }
    shell.active = shell.docs.iter().position(|doc| doc.kind == DocKind::Pcb).unwrap();
    shell.dispatch("pcb.place.component");
    assert_eq!(shell.tool, Tool::Select);
    assert!(shell.opts.search_focus);
    shell.pick_part("RES-0603".into());
    assert!(matches!(shell.tool, Tool::PlacePart { .. }));
}

/// #128: a resistor put down or dropped on a wire sits in line with it, and one undo puts
/// the wire back. A wire drawn through a resistor stops at its pins the same way.
#[test]
fn a_resistor_lands_in_line_with_the_wire_under_it() {
    use coppercraft_model::{geom::mil, sch};
    let at = |x: f64, y: f64| pt(mil(x), mil(y));
    let wires = |s: &Shell| s.session.project.sheets[0].items.iter().filter(|i| matches!(i.kind, sch::Kind::Wire { .. })).count();
    let parts = |s: &Shell| s.session.project.sheets[0].items.iter().filter(|i| matches!(i.kind, sch::Kind::Component(_))).count();
    let mut s = Shell::new(&egui::Context::default(), None);
    s.active = s.docs.iter().position(|doc| doc.kind == DocKind::Schematic).unwrap();
    let line = |y: f64| json!({"sheet": 0, "points": [[mil(1000.0), mil(y)], [mil(4000.0), mil(y)]]});
    s.session.run("sch.place.wire", line(3000.0)).unwrap();
    // Put down.
    s.tool = Tool::PlacePart { part: "RES-0603".into(), rotation: 0.0 };
    s.tool_click(at(2500.0, 3000.0), Click::Left, mil(5.0));
    assert_eq!((parts(&s), wires(&s)), (1, 2));
    s.dispatch("edit.undo");
    assert_eq!((parts(&s), wires(&s)), (0, 1), "one undo step");
    // Dropped, with its wires left behind and with them kept on.
    let id = s.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [mil(2500.0), mil(2000.0)]})).unwrap()["id"].as_u64().unwrap();
    s.tool = Tool::Select;
    for keep in [false, true] {
        s.ssnap.keep = keep;
        s.session.run("edit.select", json!({"items": [Sel::Sheet { sheet: 0, id }]})).unwrap();
        s.drag_begin(at(2500.0, 2000.0), mil(5.0));
        s.drag_end(at(2500.0, 3000.0));
        assert_eq!(wires(&s), 2, "keep {keep}");
        s.dispatch("edit.undo");
        assert_eq!(wires(&s), 1, "keep {keep}");
    }
    // Drawn through it.
    s.tool = Tool::Wire { points: vec![at(1000.0, 2000.0), at(4000.0, 2000.0)] };
    s.finish();
    assert_eq!(wires(&s), 3);
    s.dispatch("edit.undo");
    assert_eq!(wires(&s), 1);
}

/// #791: a part that starts off the grid lands on it, where the preview showed it; the rest of
/// a group keeps its place beside the part that was grabbed. So does a part placed or pasted.
#[test]
fn a_dragged_part_lands_its_origin_on_the_board_grid() {
    let mut s = Shell::new(&egui::Context::default(), None);
    s.active = s.docs.iter().position(|doc| doc.kind == DocKind::Pcb).unwrap();
    let g = s.grid();
    let on = |p: Point| p.x % g == 0 && p.y % g == 0;
    let (a, b) = (pt(20_033_000, 20_041_000), pt(30_012_345, 20_054_321));
    let ids = [("R1", a), ("R2", b)].map(|(d, at)| s.session.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": [at.x, at.y], "designator": d})).unwrap()["id"].as_u64().unwrap());
    let at = |s: &Shell, i: usize| s.session.project.boards[0].components[i].placement.at;
    // Grabbed off its middle, and dropped anywhere.
    let (press, end) = (a + pt(120_000, 90_000), a + pt(3_141_592, -2_718_281));
    s.drag_begin(press, 1_000);
    s.drag_preview(end);
    let shown = s.drag_view.as_ref().expect("a preview").1.boards[0].components[0].placement.at;
    s.drag_end(end);
    assert_eq!(at(&s, 0), shown, "it lands where the preview was");
    assert!(on(shown) && shown.distance(a + (end - press)) <= g as f64, "{shown:?}");
    assert_eq!(at(&s, 1), b, "the other part stays");
    // Both, grabbed by R2: R2 lands on the grid and R1 keeps its place beside it.
    s.session.run("edit.select", json!({"items": ids.map(|id| Sel::Board { board: 0, id })})).unwrap();
    let apart = b - at(&s, 0);
    s.drag_begin(b, 1_000);
    s.drag_end(b + pt(1_234_567, 987_654));
    assert!(on(at(&s, 1)), "{:?}", at(&s, 1));
    assert_eq!(at(&s, 1) - at(&s, 0), apart);
    // The command itself stays exact.
    s.session.run("pcb.drag", json!({"items": [Sel::Board { board: 0, id: ids[1] }], "dx": 7, "dy": 11})).unwrap();
    assert!(!on(at(&s, 1)));
    // Placing, and pasting a copy whose reference point is not on the grid.
    s.pick_part("RES-0603".into());
    s.tool_click(pt(5_017_000, 6_029_000), Click::Left, 1_000);
    assert!(on(at(&s, 2)), "placed at {:?}", at(&s, 2));
    let clip = s.session.run("edit.copy", json!({"items": [Sel::Board { board: 0, id: ids[1] }]})).unwrap()["clipboard"].clone();
    s.tool = Tool::Paste { clip };
    s.tool_click(pt(8_017_000, 6_029_000), Click::Left, 1_000);
    assert!(on(at(&s, 3)), "pasted at {:?}", at(&s, 3));
}

#[test]
fn a_board_paste_lands_where_its_ghost_is_drawn() {
    let ctx = egui::Context::default();
    let mut s = Shell::new(&ctx, None);
    s.active = s.docs.iter().position(|doc| doc.kind == DocKind::Pcb).unwrap();
    let g = s.grid();
    // R1's pad is not whole grid steps from its middle, so a copy held by the pad is nudged
    // onto the grid, except on the via, where the pad goes exactly.
    let (part, held, via) = (pt(20_000_000, 20_000_000), pt(20_812_345, 20_023_456), pt(30_012_345, 30_023_456));
    s.session.run("pcb.place.via", json!({"board": 0, "at": [via.x, via.y], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
    let id = s.session.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": [part.x, part.y], "designator": "R1"})).unwrap()["id"].as_u64().unwrap();
    let mut clip = s.session.run("edit.copy", json!({"items": [Sel::Board { board: 0, id }]})).unwrap()["clipboard"].clone();
    clip["at"] = json!([held.x, held.y]);
    // The boxes round what `draw` paints, in pixels, with 1 mil as 10 of them.
    let xf = view::Xf { screen: egui::pos2(500.0, 500.0), centre: egui::pos2(1000.0, 1000.0), zoom: 10.0 };
    let boxes = |draw: &dyn Fn(&egui::Painter)| {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| draw(&ui.ctx().layer_painter(egui::LayerId::background()).with_clip_rect(egui::Rect::EVERYTHING)));
        out.textures_delta.clear();
        out.shapes.iter().map(|c| c.shape.visual_bounding_rect()).collect::<Vec<_>>()
    };
    for (click, nudged) in [(pt(200 * g, 150 * g), true), (via, false)] {
        s.tool = Tool::Paste { clip: clip.clone() };
        s.board_ghost_sync();
        let at = s.tool_point(click, 1_000);
        assert_eq!(at, click);
        let shown = boxes(&|p| s.draw_tool(p, &xf, at));
        let ghost = s.bpaste.ghost.take().unwrap().2;
        s.tool_click(click, Click::Left, 1_000);
        let by = s.session.project.boards[0].components.iter().last().unwrap().placement.at - part;
        assert_eq!(by != click - held, nudged);
        let landed = boxes(&|p| ghost.draw(p, &xf, by));
        assert!(!landed.is_empty() && shown.len() > landed.len());
        for (a, b) in shown.iter().zip(&landed) {
            assert!((a.min - b.min).length() < 0.5 && (a.max - b.max).length() < 0.5, "click {click:?}: drawn at {a:?}, landed at {b:?}");
        }
    }
}

/// #801: what is dragged goes onto the pad, via or track end under the pointer by its own
/// centre, end or nearest pad, as the preview shows, and never onto what comes along with it.
#[test]
fn a_drag_lands_on_the_pad_or_via_under_the_pointer() {
    let mut s = Shell::new(&egui::Context::default(), None);
    s.active = s.docs.iter().position(|doc| doc.kind == DocKind::Pcb).unwrap();
    let mut run = |cmd: &str, v: serde_json::Value| s.session.run(cmd, v).unwrap();
    let mut via = |at: Point| run("pcb.place.via", json!({"board": 0, "at": [at.x, at.y], "diameter": "0.6mm", "hole": "0.3mm"}))["id"].as_u64().unwrap();
    let (from, fixed) = (pt(10_000_000, 10_000_000), pt(20_012_345, 20_023_456));
    let (moved, _) = (via(from), via(fixed));
    let pad = pt(30_011_111, 10_022_222);
    run("pcb.place.pad", json!({"board": 0, "at": [pad.x, pad.y], "size": ["1mm", "1mm"]}));
    run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[from.x, from.y], [from.x, from.y - 5_000_000]], "width": "0.25mm"}));
    let lone = run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[25_000_000, 30_000_000], [35_000_000, 30_000_000]], "width": "0.25mm"}))["ids"][0].as_u64().unwrap();
    let part = run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": [50_000_000, 50_000_000], "designator": "R1"}))["id"].as_u64().unwrap();
    let off = pt(120_000, -90_000);
    let mut drag = |id: u64, start: Point, end: Point| {
        s.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id }]})).unwrap();
        s.drag_begin(start, 1_000);
        s.drag_preview(end);
        let shown = s.drag_view.as_ref().map(|v| v.0);
        s.drag_end(end);
        let b = s.session.project.boards[0].clone();
        s.dispatch("edit.undo");
        (shown, b)
    };
    let end_of = |b: &pcb::Board, id: u64| b.items.iter().find_map(|i| match &i.kind {
        pcb::Kind::Track { a, .. } if i.id.0 == id => Some(*a),
        pcb::Kind::Via(v) if i.id.0 == id => Some(v.at),
        _ => None,
    }).unwrap();
    // A via, pressed off its middle, onto another via and onto a pad; its track still
    // reaches it, in pieces at multiples of 45 degrees.
    for to in [fixed, pad] {
        let (shown, b) = drag(moved, from + pt(50_000, 60_000), to + off);
        assert_eq!((shown, end_of(&b, moved)), (Some(to - from), to));
        let tracks: Vec<_> = b.items.iter().filter_map(|i| if let pcb::Kind::Track { a, b, .. } = i.kind { Some((a, b)) } else { None }).collect();
        assert!(tracks.iter().any(|(a, b)| *a == to || *b == to), "no track reaches {to:?}");
        assert!(tracks.iter().map(|(a, b)| *b - *a).all(|d| d.x == 0 || d.y == 0 || d.x.abs() == d.y.abs()), "{tracks:?}");
    }
    // A short way: neither the via itself nor the end of its track holds it back.
    let g = super::super::board_props::step();
    let near = pt((from.x / g + 1) * g, (from.y / g + 1) * g);
    assert_eq!(end_of(&drag(moved, from, near).1, moved), near);
    // A track slides until it runs through the pad.
    assert_eq!(end_of(&drag(lone, pt(28_000_000, 30_000_000), pad + off).1, lone).y, pad.y);
    // A part puts the pad it was held by there.
    let pad_at = |b: &pcb::Board| view::pads(b, &|id| id.0 == part, &|_| true)[1].0;
    let held = pad_at(&s.session.project.boards[0]);
    s.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id: part }]})).unwrap();
    s.drag_begin(held + pt(40_000, 30_000), 1_000);
    s.drag_end(fixed + off);
    assert_eq!(pad_at(&s.session.project.boards[0]), fixed);
    // Pressed where it lies over a via, a part does not jump onto that via.
    let origin = |s: &Shell| s.session.project.boards[0].components.iter().find(|c| c.id.0 == part).unwrap().placement.at;
    let before = origin(&s);
    let over = before + pt(300_000, 0);
    s.session.run("pcb.place.via", json!({"board": 0, "at": [over.x, over.y], "diameter": "0.4mm", "hole": "0.2mm"})).unwrap();
    s.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id: part }]})).unwrap();
    for nudge in [Point::ZERO, pt(1, 0)] {
        s.drag_begin(over, 1_000);
        s.drag_end(over + nudge);
        assert_ne!(origin(&s), over, "{nudge:?}");
        assert!(nudge != Point::ZERO || origin(&s) == before);
    }
    // A via that sat on an off-grid centre goes back to it when dropped near it.
    let centre = pt(90_012_345, 90_023_456);
    let mut via = || s.session.run("pcb.place.via", json!({"board": 0, "at": [centre.x, centre.y], "diameter": "0.8mm", "hole": "0.4mm"})).unwrap()["id"].as_u64().unwrap();
    let (_, top) = (via(), via());
    s.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id: top }]})).unwrap();
    s.drag_begin(centre, 1_000);
    s.drag_end(centre + pt(50_000, 0));
    let at = s.session.project.boards[0].items.iter().find_map(|i| if let coppercraft_model::pcb::Kind::Via(v) = &i.kind { (i.id.0 == top).then_some(v.at) } else { None });
    assert_eq!(at, Some(centre));
    // A thermal via in the middle of a large pad still moves about inside that pad.
    let mid = pt(110_000_000, 90_000_000);
    s.session.run("pcb.place.pad", json!({"board": 0, "at": [mid.x, mid.y], "size": ["5mm", "5mm"]})).unwrap();
    let thermal = s.session.run("pcb.place.via", json!({"board": 0, "at": [mid.x, mid.y], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap()["id"].as_u64().unwrap();
    s.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id: thermal }]})).unwrap();
    s.drag_begin(mid, 1_000);
    s.drag_end(mid + pt(1_000_000, 0));
    assert!((end_of(&s.session.project.boards[0], thermal).x - mid.x - 1_000_000).abs() <= g);
    // Away from any object, the grid as before.
    let c = s.session.project.boards[0].components[0].placement.at;
    s.drag_begin(c, 1_000);
    s.drag_end(pt(60_123_456, 60_234_567));
    let c = s.session.project.boards[0].components[0].placement.at;
    assert_eq!((c.x % g, c.y % g), (0, 0));
}

#[test]
fn dragging_a_via_picks_it_over_a_newer_track() {
    let mut s = Shell::new(&egui::Context::default(), None);
    s.active = s.docs.iter().position(|doc| doc.kind == DocKind::Pcb).unwrap();
    let board = s.board_index().unwrap();
    let start = pt(10_000_000, 10_000_000);
    let delta = pt(0, s.grid() * 2);
    let via = s.session.run("pcb.place.via", json!({"board": board, "at": [start.x, start.y], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap()["id"].as_u64().unwrap();
    let track = s.session.run("pcb.place.line", json!({"board": board, "layer": 0, "points": [[start.x, start.y], ["15mm", start.y]], "width": "0.25mm"})).unwrap()["ids"][0].as_u64().unwrap();

    assert_eq!(s.pick_at(start + pt(400_000, 0), 150_000), Some(Sel::Board { board, id: track }));
    s.drag_begin(start, 150_000);
    assert_eq!(s.session.selection, [Sel::Board { board, id: via }]);
    s.drag_preview(start + delta);
    s.drag_end(start + delta);

    let b = &s.session.project.boards[board];
    assert!(b.items.iter().any(|i| i.id.0 == via && matches!(&i.kind, pcb::Kind::Via(v) if v.at == start + delta)));
    // The track stays level, and a short piece joins it to the via's new centre.
    assert!(b.items.iter().any(|i| i.id.0 == track && matches!(i.kind, pcb::Kind::Track { a, b, .. } if a.y == start.y && b.y == start.y)));
    assert!(b.items.iter().any(|i| matches!(i.kind, pcb::Kind::Track { a, b, .. } if a == start + delta || b == start + delta)));
}

/// Push Obstacles: a via pushed on the way is back in its place when the pointer goes back, and
/// the drop is the same whichever way the pointer came.
#[test]
fn a_pushed_via_comes_back_when_the_pointer_does() {
    let mm = |x: i64, y: i64| pt(x * 1_000_000, y * 1_000_000);
    let drop_by = |way: &[Point]| {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|doc| doc.kind == DocKind::Pcb).unwrap();
        s.opts.route_mode = 1;
        let board = s.board_index().unwrap();
        for (at, net) in [(mm(10, 10), "A"), (mm(12, 10), "B")] {
            s.session.run("pcb.place.via", json!({"board": board, "at": [at.x, at.y], "diameter": "0.6mm", "hole": "0.3mm", "net": net})).unwrap();
        }
        let vias = |p: &coppercraft_model::Project| p.boards[board].items.iter().filter_map(|i| if let pcb::Kind::Via(v) = &i.kind { Some(v.at) } else { None }).collect::<Vec<_>>();
        s.drag_begin(mm(10, 10), 150_000);
        let seen: Vec<_> = way.iter().map(|&q| {
            s.drag_preview(q);
            vias(s.drag_view.as_ref().map_or(&s.session.project, |v| &v.1))
        }).collect();
        s.drag_end(way[way.len() - 1]);
        (seen, vias(&s.session.project))
    };
    let (seen, end) = drop_by(&[mm(12, 10), mm(10, 10), mm(10, 12)]);
    assert_ne!(seen[0][1], mm(12, 10), "pushed out of the way");
    assert_eq!(seen[1], [mm(10, 10), mm(12, 10)], "back at the start");
    assert_eq!(end, [mm(10, 12), mm(12, 10)], "dropped clear of it");
    assert_eq!(end, drop_by(&[mm(10, 12)]).1);
    // Right past it: it was never in the way of where the drag ended.
    assert_eq!(drop_by(&[mm(12, 10), mm(14, 10)]).1, [mm(14, 10), mm(12, 10)]);
}

/// Two vias dragged together, one coming down on the loose end of the other's track: the picture
/// waits at the last good place, goes on past the bad one, and a drop there lands where it waits.
#[test]
fn a_group_drag_passes_a_place_where_it_would_short_itself() {
    let mm = |x: i64, y: i64| pt(x * 1_000_000, y * 1_000_000);
    let mut s = Shell::new(&egui::Context::default(), None);
    s.active = s.docs.iter().position(|doc| doc.kind == DocKind::Pcb).unwrap();
    s.opts.route_mode = 1;
    let board = s.board_index().unwrap();
    let mut ids = vec![];
    for (at, net) in [(mm(10, 20), "A"), (mm(14, 20), "B")] {
        s.session.run("pcb.place.via", json!({"board": board, "at": [at.x, at.y], "diameter": "0.6mm", "hole": "0.3mm", "net": net})).unwrap();
        ids.push(s.session.project.boards[board].items.last().unwrap().id);
    }
    s.session.run("pcb.place.line", json!({"board": board, "layer": 0, "points": [["14mm", "20mm"], ["12mm", "16mm"]], "width": "0.25mm", "net": "B"})).unwrap();
    let start = s.session.project.clone();
    s.session.run("edit.select", json!({"items": ids.iter().map(|&id| Sel::Board { board, id: id.0 }).collect::<Vec<_>>()})).unwrap();
    s.drag_begin(mm(10, 20), 150_000);
    let mut shown = |q: Point| {
        s.drag_preview(q);
        (s.drag_view.as_ref().map(|v| v.0), s.opts.drag_refused)
    };
    assert_eq!(shown(mm(10, 19)), (Some(mm(0, -1)), None));
    assert_eq!(shown(mm(12, 16)), (Some(mm(0, -1)), Some(mm(2, -4))), "A would be on B's track");
    assert_eq!(shown(mm(13, 14)), (Some(mm(3, -6)), None), "past it");
    assert_eq!(shown(mm(12, 16)), (Some(mm(3, -6)), Some(mm(2, -4))));
    assert_eq!(shown(mm(13, 14)), (Some(mm(3, -6)), None), "back where it was shown, it is not refused");
    assert_eq!(shown(mm(12, 16)), (Some(mm(3, -6)), Some(mm(2, -4))));
    s.drag_end(mm(12, 16));
    let at = |p: &coppercraft_model::Project, id| p.boards[board].items.iter().find_map(|i| if let pcb::Kind::Via(v) = &i.kind && i.id == id { Some(v.at) } else { None });
    assert_eq!(at(&s.session.project, ids[0]), Some(mm(13, 14)), "dropped where it was shown");
    s.session.undo();
    assert!(s.session.project.boards[board] == start.boards[board], "undo is exact");
}

#[test]
fn a_designator_over_its_part_drags_alone_until_the_part_is_selected() {
    let (mut s, board, part) = board_with_covered_designator();
    let on_text = pt(10_000_000, 9_900_000);
    let places = |s: &Shell| {
        let c = &s.session.project.boards[board].components[0];
        (c.placement.at, view::part_item(&s.session.project.boards[board], c.id.0, designator(s, 0).2).map(|k| if let pcb::Kind::Text(t) = k.1 { t.at } else { unreachable!() }).unwrap())
    };
    let (at, text) = places(&s);
    let d = pt(2_000_000, 0);
    s.drag_begin(on_text, 50_000);
    assert!(s.part_text(&s.session.selection[0]));
    s.drag_end(on_text + d);
    assert_eq!(places(&s), (at, text + d));
    s.dispatch("edit.undo");
    s.session.run("edit.select", json!({"items": [part]})).unwrap();
    s.drag_begin(on_text, 50_000);
    s.drag_end(on_text + d);
    assert_eq!(places(&s), (at + d, text + d), "a selected part is what drags");
}

#[test]
fn a_second_click_in_the_same_spot_takes_the_next_object() {
    let (mut s, board, part) = board_with_covered_designator();
    let track = s.session.run("pcb.place.line", json!({"board": board, "layer": 0, "points": [["8mm", "10mm"], ["12mm", "10mm"]], "width": "0.25mm"})).unwrap()["ids"][0].as_u64().unwrap();
    let track = Sel::Board { board, id: track };
    let q = pt(10_000_000, 10_000_000);
    let (_, id, item) = designator(&s, 0);
    let text = Sel::Part { board, id, item };
    assert_eq!(s.picks_at(q, 50_000), [track, text, part]);
    for want in [track, text, part, track] {
        s.tool_click(q, Click::Left, 50_000);
        assert_eq!(s.session.selection, [want]);
    }
    // A double-click keeps what its first click took, and a click elsewhere starts again.
    s.tool_click(q, Click::Double, 50_000);
    assert_eq!(s.session.selection, [track]);
    s.tool_click(q + pt(500_000, 0), Click::Left, 50_000);
    assert_eq!(s.session.selection, [track]);
    // Hidden things are never picked.
    let top = s.layers.iter().position(|l| l.id == pcb::Layer::Copper(0)).unwrap();
    s.layers[top].visible = false;
    assert_eq!(s.picks_at(q, 50_000), [text, part]);
}

#[test]
fn power_presets_place_with_the_chosen_net_and_style() {
    let mut shell = Shell::new(&egui::Context::default(), None);
    shell.active = shell.docs.iter().position(|doc| doc.kind == DocKind::Schematic).unwrap();
    let sheet = shell.sheet_index().unwrap();
    for (command, net, style) in [
        ("sch.place.power.plus_12", "+12", sch::PowerStyle::Bar),
        ("sch.place.power.earth", "GND", sch::PowerStyle::Earth),
        ("sch.place.power.arrow", "GND", sch::PowerStyle::Arrow),
    ] {
        shell.opts.power_net = "GND".into();
        shell.dispatch(command);
        shell.tool_click(pt(5 * SHEET_GRID, 5 * SHEET_GRID), Click::Left, 100_000);
        assert!(shell.session.project.sheets[sheet].items.iter().any(|item| {
            matches!(&item.kind, sch::Kind::PowerPort(port) if port.net == net && port.style == style)
        }), "{command}");
        shell.dispatch("edit.undo");
        assert!(!shell.session.project.sheets[sheet].items.iter().any(|item| matches!(item.kind, sch::Kind::PowerPort(_))));
    }
}

#[test]
fn net_labels_count_up_only_when_enabled() {
    let mut shell = Shell::new(&egui::Context::default(), None);
    shell.active = shell.docs.iter().position(|doc| doc.kind == DocKind::Schematic).unwrap();
    let sheet = shell.sheet_index().unwrap();
    let labels = |shell: &Shell| shell.session.project.sheets[sheet].items.iter().filter_map(|i| if let sch::Kind::NetLabel(l) = &i.kind { Some(l.text.clone()) } else { None }).collect::<Vec<_>>();
    assert!(!shell.opts.increment_label);
    for (increment, first, want) in [(false, "D01", ["D01", "D01", "D01"]), (true, "D01", ["D01", "D02", "D03"]), (true, "VCC", ["VCC", "VCC", "VCC"])] {
        shell.opts.label = first.into();
        shell.opts.increment_label = increment;
        shell.dispatch("sch.place.net_label");
        for y in 1..=3 {
            shell.tool_click(pt(5 * SHEET_GRID, y * 4 * SHEET_GRID), Click::Left, 100_000);
        }
        assert_eq!(labels(&shell), want);
        for _ in 0..3 {
            shell.dispatch("edit.undo");
        }
    }
}

#[test]
fn a_route_started_near_copper_snaps_to_it() {
    let mut b = pcb::Board { nets: vec![pcb::Net { name: "GND".into() }], ..Default::default() };
    let via = pcb::Via { at: pt(0, 0), diameter: 600_000, hole: 300_000, from: pcb::Layer::Copper(0), to: pcb::Layer::Copper(1), mask: Default::default() };
    b.items.push(pcb::Item { id: coppercraft_model::Id(1), origin: None, net: Some(pcb::NetId(0)), kind: pcb::Kind::Via(via) }.into());
    // Two grid steps off the via: past the pick tolerance, but it still starts on GND.
    let near = pt(2 * BOARD_GRID, 0);
    assert_eq!(board_snap(&b, near, 100_000, BOARD_GRID, &|_| true).1, None);
    assert_eq!(route_start(&b, near, 100_000, BOARD_GRID, &|_| true), (pt(0, 0), Some(Some("GND".into())), None));
    // Far from any copper it is a free track at the grid point.
    assert_eq!(route_start(&b, pt(5_000_000, 260_000), 100_000, BOARD_GRID, &|_| true), (pt(5_000_000, 250_000), None, None));
}

#[test]
fn a_route_starts_anywhere_along_a_track() {
    let mut b = pcb::Board { nets: vec![pcb::Net { name: "SDA".into() }], ..Default::default() };
    let track = pcb::Kind::Track { layer: pcb::Layer::Copper(1), a: pt(0, 0), b: pt(20_000_000, 0), width: 250_000 };
    b.items.push(pcb::Item { id: coppercraft_model::Id(1), origin: None, net: Some(pcb::NetId(0)), kind: track }.into());
    // Mid-track, a little off its centre line: it starts on the centre line, on SDA, on the
    // track's layer (as in Altium), not as a free track on no net.
    let (at, copper, layer) = route_start(&b, pt(7_333_000, 90_000), 100_000, BOARD_GRID, &|_| true);
    assert_eq!((at, copper, layer), (pt(7_333_000, 0), Some(Some("SDA".into())), Some(pcb::Layer::Copper(1))));
}

#[test]
fn snaps_to_grid() {
    assert_eq!(snap(pt(2_600_000, -1_300_000), SHEET_GRID), pt(2_540_000, -2_540_000));
    assert_eq!(snap(pt(124_999, 125_000), BOARD_GRID), pt(0, 250_000));
}

#[test]
fn wire_corners_are_horizontal_first() {
    assert_eq!(l_path(pt(0, 0), pt(10, 5)), vec![pt(10, 0), pt(10, 5)]);
    assert_eq!(l_path(pt(0, 0), pt(0, 5)), vec![pt(0, 5)]);
}

#[test]
fn tidy_drops_repeats_and_straight_middles() {
    let t = tidy(&[pt(0, 0), pt(0, 0), pt(5, 0), pt(10, 0), pt(10, 5), pt(10, 5)]);
    assert_eq!(t, vec![pt(0, 0), pt(10, 0), pt(10, 5)]);
    // A path that doubles back keeps its turn.
    assert_eq!(tidy(&[pt(0, 0), pt(10, 0), pt(5, 0)]).len(), 3);
}

#[test]
fn clicking_a_tuning_pattern_selects_its_tracks_and_arcs_and_shift_click_toggles_it() {
    let mut s = Shell::new(&egui::Context::default(), None);
    s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).unwrap();
    for (name, x) in [("a", "0mm"), ("b", "20mm")] {
        s.session.run("pcb.place.pad", json!({"board": 0, "name": name, "at": [x, "0mm"], "size": ["0.25mm", "0.25mm"], "shape": "round", "net": "A"})).unwrap();
    }
    s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", "0mm"], ["20mm", "0mm"]], "width": "0.2mm", "net": "A"})).unwrap();
    let r = s.session.run("pcb.route.tune_length", json!({"board": 0, "net": "A", "target": "26mm", "amplitude": "1mm", "spacing": "0.4mm"})).unwrap();
    let pid = r["tuned"][0]["patterns"][0].as_u64().unwrap();
    let (want, points) = {
        let b = &s.session.project.boards[0];
        let t = b.tuning(coppercraft_model::Id(pid)).unwrap();
        let mut want: Vec<u64> = t.members().map(|m| m.0).collect();
        want.sort_unstable();
        let mut points = vec![];
        let (mut tracks, mut arcs) = (0, 0);
        for i in &b.items {
            if !t.owns(i.id) {
                continue;
            }
            match &i.kind {
                pcb::Kind::Track { a, b, .. } if a != b => {
                    tracks += 1;
                    points.push((i.id.0, pt((a.x + b.x) / 2, (a.y + b.y) / 2)));
                }
                pcb::Kind::Arc { arc, .. } => {
                    arcs += 1;
                    points.push((i.id.0, arc.mid_point()));
                }
                _ => {}
            }
        }
        assert!(tracks > 0 && arcs > 0, "the pattern has tracks and arcs: {tracks}, {arcs}");
        (want, points)
    };
    let selected = |s: &Shell| {
        let mut ids: Vec<u64> = s.session.selection.iter().filter_map(|x| match *x {
            Sel::Board { board: 0, id } => Some(id),
            _ => None,
        }).collect();
        ids.sort_unstable();
        ids
    };
    for (member, q) in points {
        s.opts.shift = false;
        s.tool_click(q, Click::Left, 50_000);
        assert_eq!(selected(&s), want, "clicking member {member}");
        s.opts.shift = true;
        s.tool_click(q, Click::Left, 50_000);
        assert!(s.session.selection.is_empty(), "shift-clicking member {member} off");
        s.tool_click(q, Click::Left, 50_000);
        assert_eq!(selected(&s), want, "shift-clicking member {member} on");
    }
    // An ordinary track picks and toggles on its own.
    let plain = s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", "6mm"], ["10mm", "6mm"]], "width": "0.2mm", "net": "B"})).unwrap()["ids"][0].as_u64().unwrap();
    let q = pt(5_000_000, 6_000_000);
    s.opts.shift = false;
    s.tool_click(q, Click::Left, 50_000);
    assert_eq!(s.session.selection, [Sel::Board { board: 0, id: plain }]);
    s.opts.shift = true;
    s.tool_click(q, Click::Left, 50_000);
    assert!(s.session.selection.is_empty());
}
