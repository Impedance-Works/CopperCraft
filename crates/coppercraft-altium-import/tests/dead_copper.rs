//! A pour keeps its Altium "Remove Dead Copper" setting when exported over its original file or
//! as a new file, with a net or without one, on or off.

use coppercraft_altium::pcb::PcbDoc;
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{export_new, render, render_new};
use coppercraft_model::geom::pt;
use coppercraft_model::pcb::{Board, Kind, Layer, Net, NetId, Pour};
use coppercraft_model::{Id, Project};

const MM: i64 = 1_000_000;

/// A board with one pour, `net` or no net, whose polygon record says `dead`, imported ready to
/// export over its original.
fn board(name: &str, net: Option<&str>, dead: bool) -> (Project, std::path::PathBuf, tempfile::TempDir) {
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    let mut b = Board { name: "B".into(), file: "B.PcbDoc".into(), ..Default::default() };
    if let Some(n) = net {
        b.nets.push(Net { name: n.into() });
    }
    let net_id = net.map(|_| NetId(0));
    let outline = vec![pt(0, 0), pt(MM, 0), pt(MM, MM)];
    let pour = Pour { name: "GND".into(), layer: Layer::Copper(0), outline, net: net_id, order: 0, remove_islands: true, settings: Default::default(), fill: Default::default(), poured: 0 };
    b.items.push(coppercraft_model::pcb::Item { id: Id(9000), origin: None, net: net_id, kind: Kind::Pour(pour) }.into());
    let mut p = Project::new("P");
    p.boards.push(b.into());
    export_new(&p, dir.path()).unwrap();
    let src = dir.path().join("B.PcbDoc");
    let mut d = PcbDoc::read(&src).unwrap();
    d.polygons_mut()[0].set("REMOVEDEAD", if dead { "TRUE" } else { "FALSE" });
    d.to_compound().write(&src).unwrap();
    (import(&src).unwrap().project, src, dir)
}

fn pour(p: &mut Project) -> &mut Pour {
    p.boards[0].items.iter_mut().find_map(|i| if let Kind::Pour(p) = &mut i.kind { Some(p) } else { None }).unwrap()
}

#[test]
fn a_pour_keeps_its_dead_copper_setting() {
    for (net, dead) in [(Some("GND"), true), (Some("GND"), false), (None, true), (None, false)] {
        let name = format!("dead-{}-{}", if net.is_some() { "net" } else { "none" }, if dead { "on" } else { "off" });
        let (mut p, src, _dir) = board(&name, net, dead);
        let q = pour(&mut p);
        assert_eq!((q.remove_islands, q.settings.remove_dead), (dead, dead && net.is_none()), "{name}: the import keeps the setting");
        let (files, r) = render(&p, &src).unwrap();
        assert!(r.changed.is_empty(), "{name}: {r:?}");
        assert!(files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1 == std::fs::read(&src).unwrap(), "{name}: the untouched file changed");
        pour(&mut p).name = "GND2".into();
        let (files, r) = render(&p, &src).unwrap();
        let d = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
        assert_eq!(d.polygons()[0].get_bool("REMOVEDEAD"), Some(dead), "{name}: an edit to the pour changed REMOVEDEAD");
        assert_eq!(r.changed.get("Polygons6"), Some(&1), "{name}: {r:?}");
        let (files, _) = render_new(&p).unwrap();
        let d = PcbDoc::from_bytes(&files.iter().find(|f| f.0 == "B.PcbDoc").unwrap().1).unwrap();
        assert_eq!(d.polygons()[0].get_bool("REMOVEDEAD"), Some(dead), "{name}: a new file changed REMOVEDEAD");
    }
}

/// Turning island removal on for an imported pour of no net does not turn on dead copper removal:
/// the file had it off, and the pour keeps all its copper here either way.
#[test]
fn turning_island_removal_on_for_a_no_net_pour_keeps_dead_copper_off() {
    let (mut p, src, _dir) = board("no-net-islands-on", None, false);
    pour(&mut p).remove_islands = true;
    pour(&mut p).name = "GND2".into();
    let (files, r) = render(&p, &src).unwrap();
    let d = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    assert_eq!(d.polygons()[0].get_bool("REMOVEDEAD"), Some(false), "dead copper stays off");
    assert_eq!(r.changed.get("Polygons6"), Some(&1), "{r:?}");
}
