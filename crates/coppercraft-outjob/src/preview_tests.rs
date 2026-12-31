//! The Gerber preview reads back what the fab gets: the LED board's JLCPCB zip, parsed from the
//! files alone, covers the same copper as the board it came from.

use super::*;
use coppercraft_gerber::read::{self, Kind, Side};

fn zips(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            zips(&p, out);
        } else if p.extension().is_some_and(|x| x == "zip") {
            out.push(p);
        }
    }
}

#[test]
fn the_jlc_zip_reads_back_as_the_board() {
    let p = crate::tests::led_project();
    let job = OutJob::parse(include_str!("../../../templates/outjobs/JLCPCB.ccoutjob")).unwrap();
    let root = crate::tests::scratch("preview");
    run(&job, &p, 0, &root, Some("Fabrication")).unwrap();
    let mut found = vec![];
    zips(&root, &mut found);
    let zip = found.iter().find(|z| z.to_string_lossy().contains("Gerber") || found.len() == 1).unwrap_or_else(|| panic!("{found:?}"));
    let layers = read::read_path(zip).unwrap();
    for l in &layers {
        assert_eq!(l.skipped, 0, "{} has lines the reader skipped", l.name);
    }
    let names: Vec<&str> = layers.iter().map(|l| l.name.as_str()).collect();
    let top = layers.iter().find(|l| l.kind == Kind::Copper && l.side == Side::Top).unwrap_or_else(|| panic!("{names:?}"));
    assert!(layers.iter().any(|l| l.kind == Kind::Copper && l.side == Side::Bottom), "{names:?}");
    assert!(layers.iter().any(|l| l.kind == Kind::Profile), "{names:?}");

    // Copper area from the Gerber against the board's own top copper and pads, at 20 px/mm.
    let b = &p.boards[0];
    let extent = coppercraft_render::board_extent(b).inflate(1_000_000);
    let from_files = coppercraft_render::gerber::area_mm2(top, extent, 20.0);
    let (w, h) = ((extent.width() as f64 * 20e-6).ceil() as u32, (extent.height() as f64 * 20e-6).ceil() as u32);
    let mut pm = coppercraft_render::gerber::blank(w, h).unwrap();
    let mut v = coppercraft_render::View::fit(&mut pm, extent, (0.0, 0.0, w as f32, h as f32), true, false);
    let per_px = 1.0 / (v.scale * 1e6).powi(2);
    for k in coppercraft_render::primitives(b).iter().filter(|k| matches!(coppercraft_render::layer_of(k), coppercraft_model::pcb::Layer::Copper(0) | coppercraft_model::pcb::Layer::MultiLayer)) {
        coppercraft_render::draw_board_prim(&mut v, k, 0xFFFFFF, 255);
    }
    let from_board = coppercraft_render::gerber::covered(&pm) as f64 * per_px;
    assert!(from_board > 1.0, "the LED board has top copper: {from_board}");
    assert!((from_files - from_board).abs() / from_board < 0.03, "top copper {from_files:.2} mm2 in the Gerber, {from_board:.2} mm2 on the board");

    // Every plated hole on the board is in the drill file, the same size.
    let mut holes: Vec<i64> = coppercraft_render::primitives(b)
        .iter()
        .filter_map(|k| match k {
            coppercraft_model::pcb::Kind::Pad(pad) => pad.hole.as_ref().filter(|h| h.plated && h.slot.is_none()).map(|h| h.diameter),
            coppercraft_model::pcb::Kind::Via(via) => Some(via.hole),
            _ => None,
        })
        .collect();
    let mut drilled: Vec<i64> = layers
        .iter()
        .filter(|l| l.kind == Kind::Drill && l.function.starts_with("Plated"))
        .flat_map(|l| l.objs.iter())
        .filter_map(|o| match o.geom {
            read::Geom::Disc { d, .. } => Some(d),
            _ => None,
        })
        .collect();
    holes.sort_unstable();
    drilled.sort_unstable();
    assert_eq!(drilled, holes);
    let _ = std::fs::remove_dir_all(&root);
}
