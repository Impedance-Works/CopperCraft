//! A keepout on a net keeps that net's restricted objects only: KiCad gets a named area and a
//! custom rule with the net exception, and reading the files again restores the net and the types.

mod common;
use common::*;
use coppercraft_model::geom::{Point, Polygon, mm, pt};
use coppercraft_model::pcb::{self, Board, Edge, KeepOutKinds, KeepOutOwner, KeptOut, Layer, Net, NetId, RegionKind};
use coppercraft_model::{Id, Project};

fn item(id: u64, net: Option<NetId>, kind: pcb::Kind) -> pcb::Item {
    pcb::Item { id: Id(id), origin: None, net, kind }
}

fn square(x: f64, y: f64, w: f64, h: f64) -> Vec<Point> {
    [(x, y), (x + w, y), (x + w, y + h), (x, y + h)].map(|(x, y)| pt(mm(x), mm(y))).to_vec()
}

fn area(id: u64, layer: Layer, net: Option<NetId>, x: f64) -> pcb::Item {
    item(id, net, pcb::Kind::Region { layer, polygon: Polygon::new(square(x, 10.0, 8.0, 8.0)), kind: RegionKind::KeepOut })
}

fn project(items: Vec<pcb::Item>, kinds: Vec<KeepOutKinds>) -> Project {
    let mut b = Board { id: Id(1), ..Default::default() };
    b.nets = vec![Net { name: "VDD".into() }, Net { name: "SIG".into() }];
    let outline = square(0.0, 0.0, 40.0, 30.0);
    b.outline = (0..4).map(|i| Edge::Line { a: outline[i], b: outline[(i + 1) % 4] }).collect();
    b.items = items.into_iter().map(Into::into).collect();
    b.keepout_kinds = kinds;
    let mut p = Project::new("keepout-nets");
    p.boards = vec![b.into()];
    p
}

/// One net-specific area on the top layer for VDD and one on the bottom for SIG, with different
/// kinds, beside an ordinary keepout for every net.
fn mixed() -> Project {
    let items = vec![
        area(7, Layer::Copper(0), Some(NetId(0)), 10.0),
        area(9, Layer::Copper(1), Some(NetId(1)), 22.0),
        area(11, Layer::Copper(0), None, 30.0),
    ];
    let kinds = vec![
        KeepOutKinds { id: Id(7), kinds: vec![KeptOut::Track], owner: KeepOutOwner::Board },
        KeepOutKinds { id: Id(9), kinds: vec![KeptOut::Via, KeptOut::Copper], owner: KeepOutOwner::Board },
    ];
    project(items, kinds)
}

#[test]
fn net_specific_keepouts_round_trip_as_named_areas_and_custom_rules() {
    let p = mixed();
    let dir = temp_dir("keepout-nets");
    let files = coppercraft_kicad::write_project(&p, &dir, "keepout").unwrap();
    let board_text = std::fs::read_to_string(&files.boards[0]).unwrap();
    let dru = std::fs::read_to_string(files.rules.as_ref().expect("the keepouts need custom rules")).unwrap();
    assert!(!files.warnings.iter().any(|w| w.contains("keepout")), "{:?}", files.warnings);
    assert!(board_text.contains("(name \"CopperCraft_Keepout_7\")"), "{board_text}");
    assert!(board_text.contains("(name \"CopperCraft_Keepout_9\")"), "{board_text}");
    assert!(board_text.contains("(name \"keepout\")"), "{board_text}");
    // KiCad's own keepout flags allow all copper for the named areas, so the allowed net is not
    // unconditionally kept out; the custom rules carry the actual types and layer scope.
    let zone_of = |name: &str| {
        let at = board_text.find(&format!("(name \"{name}\")")).expect(name);
        let start = board_text[..at].rfind("(zone").unwrap();
        let end = board_text[at..].find("\n\t)").map_or(board_text.len(), |n| at + n);
        &board_text[start..end]
    };
    for name in ["CopperCraft_Keepout_7", "CopperCraft_Keepout_9"] {
        let zone = zone_of(name);
        for flag in ["(tracks allowed)", "(vias allowed)", "(pads allowed)", "(copperpour allowed)"] {
            assert!(zone.contains(flag), "{name}: {flag}\n{zone}");
        }
    }
    assert!(zone_of("keepout").contains("(tracks not_allowed)"), "{board_text}");
    assert!(dru.contains("(rule \"CopperCraft keepout 7\""), "{dru}");
    assert!(dru.contains("\t(layer \"F.Cu\")"), "{dru}");
    assert!(dru.contains("A.intersectsArea('CopperCraft_Keepout_7') && A.NetName != 'VDD'"), "{dru}");
    assert!(dru.contains("(constraint disallow track)"), "{dru}");
    assert!(dru.contains("(rule \"CopperCraft keepout 9\""), "{dru}");
    assert!(dru.contains("\t(layer \"B.Cu\")"), "{dru}");
    assert!(dru.contains("A.intersectsArea('CopperCraft_Keepout_9') && A.NetName != 'SIG'"), "{dru}");
    assert!(dru.contains("(constraint disallow via zone)"), "{dru}");

    let back = coppercraft_kicad::project::import_project(&files.boards[0]).unwrap();
    assert!(!back.warnings.iter().any(|w| w.contains("keepout") || w.contains("custom rule")), "{:?}", back.warnings);
    let b = &back.project.boards[0];
    let areas: Vec<_> = b.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Region { kind: RegionKind::KeepOut, .. })).collect();
    assert_eq!(areas.len(), 3);
    let named: Vec<_> = areas.iter().filter(|i| i.net.is_some()).collect();
    assert_eq!(named.len(), 2);
    let one = named.iter().find(|i| b.net_name(i.net.unwrap()) == Some("VDD")).expect("the VDD keepout");
    let two = named.iter().find(|i| b.net_name(i.net.unwrap()) == Some("SIG")).expect("the SIG keepout");
    let kinds = |id: Id| b.keepout_kinds.iter().filter(|k| k.id == id).flat_map(|k| k.kinds.clone()).collect::<Vec<_>>();
    assert!(matches!(&one.kind, pcb::Kind::Region { layer, .. } if *layer == Layer::Copper(0)));
    assert!(matches!(&two.kind, pcb::Kind::Region { layer, .. } if *layer == Layer::Copper(1)));
    assert_eq!(kinds(one.id), [KeptOut::Track]);
    assert_eq!(kinds(two.id), [KeptOut::Via, KeptOut::Copper]);
    let ordinary = areas.iter().find(|i| i.net.is_none()).expect("the ordinary keepout");
    assert!(b.keepout_kinds.iter().all(|k| k.id != ordinary.id), "an ordinary keepout keeps out everything");
    std::fs::remove_dir_all(dir).ok();
}

/// The `items_not_allowed` violations kicad-cli reports for the board `p` written as `tag`.
fn kicad_not_allowed(cli: &std::path::Path, p: &Project, tag: &str) -> Vec<String> {
    let dir = temp_dir(tag);
    let files = coppercraft_kicad::write_project(p, &dir, "keepout").unwrap();
    let report = dir.join("drc.json");
    let o = run(cli, &["pcb", "drc", "--format", "json", "--severity-all", "-o", report.to_str().unwrap(), files.boards[0].to_str().unwrap()]);
    let out = out_text(&o);
    assert!(o.status.success(), "kicad-cli pcb drc failed: {out}");
    assert!(!out.contains("Failed to load"), "kicad-cli pcb drc could not load the board: {out}");
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&report).unwrap_or_else(|_| panic!("{out}"))).unwrap();
    let found = json["violations"].as_array().unwrap().iter().filter(|v| v["type"] == "items_not_allowed").map(|v| v["description"].as_str().unwrap_or("").to_string()).collect();
    std::fs::remove_dir_all(dir).ok();
    found
}

/// One keepout for VDD with one track inside, of either VDD (allowed) or SIG (forbidden).
fn one_track(net: NetId) -> Project {
    let track = item(8, Some(net), pcb::Kind::Track { layer: Layer::Copper(0), a: pt(mm(11.0), mm(14.0)), b: pt(mm(17.0), mm(14.0)), width: mm(0.25) });
    project(vec![area(7, Layer::Copper(0), Some(NetId(0)), 10.0), track], vec![KeepOutKinds { id: Id(7), kinds: vec![KeptOut::Track], owner: KeepOutOwner::Board }])
}

#[test]
fn kicad_lets_the_allowed_net_in_the_keepout_and_keeps_the_other_out() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("keepout_nets: the check in KiCad", "kicad-cli");
        return;
    };
    let allowed = kicad_not_allowed(&cli, &one_track(NetId(0)), "keepout-allowed");
    assert!(allowed.is_empty(), "VDD was kept out: {allowed:?}");
    let forbidden = kicad_not_allowed(&cli, &one_track(NetId(1)), "keepout-forbidden");
    assert!(!forbidden.is_empty(), "SIG was allowed through the keepout");
}

/// A part's keepout can have the id of a board keepout (a footprint keeps its library's item ids),
/// and copies of an imported part share their ids.
#[test]
fn a_shared_keepout_id_leaves_each_keepout_its_own_setting() {
    let part = |id: u64, x: f64, keepout: pcb::Item| {
        let footprint = pcb::Footprint { items: vec![keepout], ..Default::default() };
        let placement = coppercraft_model::geom::BoardPlacement { at: pt(mm(x), 0), ..Default::default() };
        pcb::Component { id: Id(id), origin: None, designator: format!("U{id}"), placement, footprint, params: vec![], unique_id: String::new(), locked: false, part: String::new() }
    };
    // Whether the board's keepout, then each part's, keeps tracks and vias out, as read back.
    let read_back = |p: &Project, tag: &str| {
        let dir = temp_dir(tag);
        let files = coppercraft_kicad::write_project(p, &dir, "keepout").unwrap();
        let back = coppercraft_kicad::project::import_project(&files.boards[0]).unwrap().project;
        std::fs::remove_dir_all(dir).ok();
        let b = &back.boards[0];
        let takes = |part, i: &pcb::Item| [KeptOut::Track, KeptOut::Via].map(|k| pcb::keeps_out(b.kept_out(part, i.id), k));
        let board: Vec<_> = b.items.iter().filter(|i| i.is_keepout()).map(|i| takes(None, i)).collect();
        let parts: Vec<_> = b.components.iter().flat_map(|c| c.footprint.items.iter().filter(|i| i.is_keepout()).map(move |i| takes(Some(c.id), i))).collect();
        (board, parts)
    };
    let of = |part: u64, kind| KeepOutKinds { id: Id(7), kinds: vec![kind], owner: KeepOutOwner::Component(Id(part)) };
    let shared = || area(7, Layer::Copper(0), None, 0.0);
    // The board's keeps everything out; two copies of a part, and then two other footprints, have its id.
    let mut p = project(vec![area(7, Layer::Copper(0), None, 5.0)], vec![of(20, KeptOut::Via), of(21, KeptOut::Via)]);
    p.boards[0].components = vec![part(20, 20.0, shared()).into(), part(21, 35.0, shared()).into()];
    assert_eq!(read_back(&p, "keepout-copies"), (vec![[true, true]], vec![[false, true], [false, true]]));
    p.boards[0].keepout_kinds = vec![of(20, KeptOut::Via), of(21, KeptOut::Track)];
    assert_eq!(read_back(&p, "keepout-two"), (vec![[true, true]], vec![[false, true], [true, false]]));
    // And the board's for some kinds leaves a part's for everything as it was.
    p.boards[0].keepout_kinds = vec![KeepOutKinds { owner: KeepOutOwner::Board, ..of(0, KeptOut::Via) }];
    assert_eq!(read_back(&p, "keepout-board"), (vec![[false, true]], vec![[true, true], [true, true]]));
}
