//! Writing a big board with no Altium original takes seconds, not most of an hour (#923).

use coppercraft_altium::pcb::{Data, PcbDoc};
use coppercraft_altium_import::writeback::render_new;
use coppercraft_model::geom::pt;
use coppercraft_model::pcb::{Board, Item, Kind, Layer, Text};
use coppercraft_model::{Id, Project};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

#[test]
fn forty_thousand_new_objects_are_written_in_time_with_ids_of_their_own() {
    const N: i64 = 20_000;
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), ..Default::default() };
    for n in 0..N {
        let at = pt(n * 1_000, 0);
        let track = Kind::Track { layer: Layer::Copper(0), a: at, b: pt(n * 1_000, 1_000_000), width: 200_000 };
        let text = Kind::Text(Text { layer: Layer::TopOverlay, at, text: format!("T{n}"), height: 1_000_000, width: None, stroke: 150_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false });
        for (k, kind) in [track, text].into_iter().enumerate() {
            b.items.push(Item { id: Id((2 * n + k as i64 + 1) as u64), origin: None, net: None, kind }.into());
        }
    }
    let mut p = Project::new("P");
    p.boards.push(b.into());
    let start = Instant::now();
    let (files, _) = render_new(&p).unwrap();
    let took = start.elapsed();
    let (_, bytes) = files.iter().find(|f| f.0 == "B.PcbDoc").unwrap();
    let doc = PcbDoc::from_bytes(bytes).unwrap();
    let strings: BTreeSet<u32> = doc.wide_strings().iter().map(|w| w.index()).collect();
    assert_eq!((doc.tracks().len(), doc.texts().len(), strings.len()), (N as usize, N as usize, N as usize));
    let Some(Data::Props(r)) = doc.streams.get("UniqueIDPrimitiveInformation") else { panic!("no unique ids") };
    let ids: Vec<String> = r.items.iter().filter_map(|p| p.get("UNIQUEID")).collect();
    assert_eq!(ids.len(), 2 * N as usize);
    assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len(), "an id is used twice");
    // A few seconds with an unoptimised build; the old way took minutes.
    assert!(took < Duration::from_secs(60), "{took:?}");
}
