//! A rule area's footprint setting is not part of a design here, so a save leaves it as the file
//! has it.

mod common;
#[path = "common/ruled.rs"]
mod ruled;
#[path = "common/small.rs"]
mod small;

use common::*;
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::save::{Saved, save_into};
use coppercraft_kicad::sexpr::Doc;
use coppercraft_model::pcb::{KeepOutKinds, KeptOut, Kind, Layer, RegionKind};
use coppercraft_model::{Id, Project};

fn zone(n: u32, tracks: &str, footprints: &str) -> String {
    format!(
        "\t(zone\n\t\t(net 0)\n\t\t(net_name \"\")\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"{}\")\n\t\t(hatch edge 0.5)\n\t\t(connect_pads\n\t\t\t(clearance 0)\n\t\t)\n\t\t(min_thickness 0.25)\n\t\t(keepout\n\t\t\t(tracks {tracks})\n\t\t\t(vias allowed)\n\t\t\t(pads allowed)\n\t\t\t(copperpour allowed)\n\t\t\t(footprints {footprints})\n\t\t)\n\t\t(polygon\n\t\t\t(pts\n\t\t\t\t(xy 120 120) (xy 124 120) (xy 124 124) (xy 120 124)\n\t\t\t)\n\t\t)\n\t)\n",
        small::uid(n)
    )
}

#[test]
fn a_moved_rule_area_keeps_its_footprint_setting() {
    for footprints in ["not_allowed", "allowed"] {
        let dir = temp_dir(&format!("keepout-{footprints}"));
        let from = small::project(&dir);
        let board = std::fs::read_to_string(&from.with_extension("kicad_pcb")).unwrap();
        let end = board.rfind(')').unwrap();
        std::fs::write(from.with_extension("kicad_pcb"), format!("{}{}{})\n", &board[..end], zone(900, "not_allowed", footprints), zone(901, "allowed", "not_allowed"))).unwrap();

        let imported = import_project(&from).unwrap();
        // The area that forbids parts alone is not in the design, and the import says so.
        assert!(imported.warnings.iter().any(|w| w.contains("keeps out only footprints is not in this design")), "{:?}", imported.warnings);
        let mut p = imported.project;
        let mut moved = 0;
        for it in &mut p.boards[0].items {
            if let Kind::Region { polygon, kind: RegionKind::KeepOut, .. } = &mut it.kind {
                polygon.outline.iter_mut().for_each(|q| q.x += 1_000_000);
                moved += 1;
            }
        }
        assert_eq!(moved, 1);
        save_into(&p, &from, &imported.read, &dir.join("out")).unwrap();
        let saved = std::fs::read_to_string(dir.join("out/small.kicad_pcb")).unwrap();
        assert!(saved.contains("(xy 121 120)"), "{saved}");
        assert!(saved.contains(&format!("(tracks not_allowed)\n\t\t\t(vias allowed)\n\t\t\t(pads allowed)\n\t\t\t(copperpour allowed)\n\t\t\t(footprints {footprints})")), "{saved}");
        // The other one is as it was, to the byte.
        assert!(saved.contains(&zone(901, "allowed", "not_allowed")), "{saved}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

fn rule_area(n: u32, keepout: &str) -> String {
    format!(
        "\t(zone\n\t\t(net 0)\n\t\t(net_name \"\")\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"{}\")\n\t\t(name \"Rule {n}\")\n\t\t(hatch edge 0.5)\n\t\t(connect_pads\n\t\t\t(clearance 0)\n\t\t)\n\t\t(min_thickness 0.25)\n\t\t(keepout\n{keepout}\t\t)\n\t\t(polygon\n\t\t\t(pts\n\t\t\t\t(xy 120 120) (xy 124 120) (xy 124 124) (xy 120 124)\n\t\t\t)\n\t\t)\n\t)\n",
        small::uid(n)
    )
}

fn keepout_id(p: &Project, n: u32) -> Id {
    p.boards[0]
        .items
        .iter()
        .find_map(|it| match &it.kind {
            Kind::Region { kind: RegionKind::KeepOut, .. } if it.origin.as_ref().is_some_and(|o| o.stream == small::uid(n)) => Some(it.id),
            _ => None,
        })
        .expect("the imported keepout")
}

fn keepout_kinds(p: &Project, n: u32) -> Vec<KeptOut> {
    let id = keepout_id(p, n);
    p.boards[0].keepout_kinds.iter().find(|k| k.id == id).map(|k| k.kinds.clone()).unwrap_or_default()
}

fn keepout_fields(text: &str, n: u32, head: &str) -> Vec<String> {
    let uid = small::uid(n);
    let doc = Doc::parse(text).unwrap();
    let mut out = vec![];
    for o in doc.root().lists().filter(|o| o.value("uuid").as_deref() == Some(&*uid)) {
        if let Some(k) = o.find("keepout") {
            out.extend(k.find_all(head).map(|f| f.raw().to_string()));
        }
    }
    out
}

fn assert_fields(text: &str, n: u32, head: &str, want: &[&str]) {
    assert_eq!(keepout_fields(text, n, head), want.iter().map(|s| s.to_string()).collect::<Vec<_>>(), "keepout {head}");
}

fn save_keepout_edit(n: u32, keepout: &str, edit: &dyn Fn(&mut Project, Id)) -> (Saved, String, Project, Saved, String) {
    let dir = temp_dir(&format!("keepout-perm-{n}"));
    let from = small::project(&dir);
    let board = std::fs::read_to_string(&from.with_extension("kicad_pcb")).unwrap();
    let end = board.rfind(')').unwrap();
    let read = format!("{}{})\n", &board[..end], rule_area(n, keepout));
    std::fs::write(from.with_extension("kicad_pcb"), &read).unwrap();
    let imported = import_project(&from).unwrap();
    let id = keepout_id(&imported.project, n);
    let mut p = imported.project;
    edit(&mut p, id);
    let to = dir.join("out");
    let s = save_into(&p, &from, &imported.read, &to).unwrap();
    assert_eq!(std::fs::read_to_string(from.with_extension("kicad_pcb")).unwrap(), read, "the source was written");
    let text = std::fs::read_to_string(to.join("small.kicad_pcb")).unwrap();
    let again = import_project(&to.join("small.kicad_pro")).unwrap();
    let to2 = dir.join("again");
    let s2 = save_into(&again.project, &to.join("small.kicad_pro"), &again.read, &to2).unwrap();
    let stable = std::fs::read_to_string(to2.join("small.kicad_pcb")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    (s, text, again.project, s2, stable)
}

#[test]
fn a_permission_only_edit_keeps_raw_keepout_fields() {
    let keepout = "\t\t\t(tracks not_allowed)\n\t\t\t(footprints allowed)\n\t\t\t(placement (enabled yes))\n\t\t\t(mystery \"inside\")\n";
    let (s, text, again, s2, stable) = save_keepout_edit(902, keepout, &|p, id| {
        let entry = p.boards[0].keepout_kinds.iter_mut().find(|k| k.id == id).expect("its keepout kinds");
        assert_eq!(entry.kinds, vec![KeptOut::Track]);
        entry.kinds = vec![KeptOut::Track, KeptOut::Via];
    });
    assert!(s.unwritten.is_empty(), "{:?}", s.unwritten);
    assert_eq!(s.changed, ["small.kicad_pcb"]);
    assert!(s2.changed.is_empty(), "{:?}", s2.changed);
    assert!(s2.unwritten.is_empty(), "{:?}", s2.unwritten);
    assert_eq!(stable, text, "a second save writes the same bytes");
    assert_fields(&text, 902, "tracks", &["(tracks not_allowed)"]);
    assert_fields(&text, 902, "vias", &["(vias not_allowed)"]);
    assert_fields(&text, 902, "footprints", &["(footprints allowed)"]);
    assert_fields(&text, 902, "placement", &["(placement (enabled yes))"]);
    assert_fields(&text, 902, "mystery", &["(mystery \"inside\")"]);
    assert_fields(&text, 902, "pads", &[]);
    assert_fields(&text, 902, "copperpour", &[]);
    let reopened = keepout_kinds(&again, 902);
    assert_eq!(reopened.len(), 2, "{reopened:?}");
    assert!(reopened.contains(&KeptOut::Track) && reopened.contains(&KeptOut::Via), "{reopened:?}");
}

#[test]
fn an_unrepresentable_keepout_edit_is_refused_without_changing_the_file() {
    let keepout = "\t\t\t(tracks not_allowed)\n\t\t\t(footprints allowed)\n\t\t\t(placement (enabled yes))\n";
    let (s, text, _again, s2, stable) = save_keepout_edit(903, keepout, &|p, id| {
        let entry = p.boards[0].keepout_kinds.iter_mut().find(|k| k.id == id).expect("its keepout kinds");
        assert_eq!(entry.kinds, vec![KeptOut::Track]);
        // KiCad has one setting for both sorts of pad, so a keepout for SMD pads alone cannot be written.
        entry.kinds = vec![KeptOut::SmdPad];
    });
    assert!(s.unwritten.iter().any(|u| u.object == "keepouts"), "{:?}", s.unwritten);
    assert!(s.changed.is_empty(), "{:?}", s.changed);
    assert_fields(&text, 903, "tracks", &["(tracks not_allowed)"]);
    assert_fields(&text, 903, "footprints", &["(footprints allowed)"]);
    assert_fields(&text, 903, "placement", &["(placement (enabled yes))"]);
    assert_fields(&text, 903, "pads", &[]);
    assert!(s2.changed.is_empty() && s2.unwritten.is_empty(), "{:?} {:?}", s2.changed, s2.unwritten);
    assert_eq!(stable, text);
}

#[test]
fn smd_and_through_pads_to_smd_pads_alone_is_refused_without_changing_the_file() {
    let keepout = "\t\t\t(pads not_allowed)\n\t\t\t(footprints allowed)\n\t\t\t(placement (enabled yes))\n\t\t\t(mystery \"inside\")\n";
    let (s, text, again, s2, stable) = save_keepout_edit(908, keepout, &|p, id| {
        let entry = p.boards[0].keepout_kinds.iter_mut().find(|k| k.id == id).expect("its keepout kinds");
        assert_eq!(entry.kinds, vec![KeptOut::SmdPad, KeptOut::ThroughPad]);
        entry.kinds = vec![KeptOut::SmdPad];
    });
    assert!(s.unwritten.iter().any(|u| u.object == "keepouts"), "{:?}", s.unwritten);
    assert!(s.changed.is_empty(), "{:?}", s.changed);
    assert_fields(&text, 908, "pads", &["(pads not_allowed)"]);
    assert_fields(&text, 908, "footprints", &["(footprints allowed)"]);
    assert_fields(&text, 908, "placement", &["(placement (enabled yes))"]);
    assert_fields(&text, 908, "mystery", &["(mystery \"inside\")"]);
    assert_fields(&text, 908, "tracks", &[]);
    assert_fields(&text, 908, "vias", &[]);
    assert_fields(&text, 908, "copperpour", &[]);
    let reopened = keepout_kinds(&again, 908);
    assert_eq!(reopened.len(), 2, "{reopened:?}");
    assert!(reopened.contains(&KeptOut::SmdPad) && reopened.contains(&KeptOut::ThroughPad), "{reopened:?}");
    assert!(s2.changed.is_empty() && s2.unwritten.is_empty(), "{:?} {:?}", s2.changed, s2.unwritten);
    assert_eq!(stable, text);
}

#[test]
fn smd_pads_to_through_pads_alone_is_refused_without_changing_the_file() {
    let keepout = "\t\t\t(pads not_allowed)\n\t\t\t(footprints allowed)\n\t\t\t(placement (enabled yes))\n\t\t\t(mystery \"inside\")\n";
    let (s, text, again, s2, stable) = save_keepout_edit(909, keepout, &|p, id| {
        let entry = p.boards[0].keepout_kinds.iter_mut().find(|k| k.id == id).expect("its keepout kinds");
        assert_eq!(entry.kinds, vec![KeptOut::SmdPad, KeptOut::ThroughPad]);
        entry.kinds = vec![KeptOut::SmdPad];
        assert_eq!(entry.kinds, vec![KeptOut::SmdPad]);
        entry.kinds = vec![KeptOut::ThroughPad];
    });
    assert!(s.unwritten.iter().any(|u| u.object == "keepouts"), "{:?}", s.unwritten);
    assert!(s.changed.is_empty(), "{:?}", s.changed);
    assert_fields(&text, 909, "pads", &["(pads not_allowed)"]);
    assert_fields(&text, 909, "footprints", &["(footprints allowed)"]);
    assert_fields(&text, 909, "placement", &["(placement (enabled yes))"]);
    assert_fields(&text, 909, "mystery", &["(mystery \"inside\")"]);
    assert_fields(&text, 909, "tracks", &[]);
    assert_fields(&text, 909, "vias", &[]);
    assert_fields(&text, 909, "copperpour", &[]);
    let reopened = keepout_kinds(&again, 909);
    assert_eq!(reopened.len(), 2, "{reopened:?}");
    assert!(reopened.contains(&KeptOut::SmdPad) && reopened.contains(&KeptOut::ThroughPad), "{reopened:?}");
    assert!(s2.changed.is_empty() && s2.unwritten.is_empty(), "{:?} {:?}", s2.changed, s2.unwritten);
    assert_eq!(stable, text);
}

#[test]
fn all_five_keepout_permissions_are_written_and_reopen_as_all_five() {
    let keepout = "\t\t\t(tracks not_allowed)\n\t\t\t(footprints allowed)\n\t\t\t(placement (enabled yes))\n\t\t\t(mystery \"inside\")\n";
    let (s, text, again, s2, stable) = save_keepout_edit(910, keepout, &|p, id| {
        let entry = p.boards[0].keepout_kinds.iter_mut().find(|k| k.id == id).expect("its keepout kinds");
        assert_eq!(entry.kinds, vec![KeptOut::Track]);
        // All five forbidden is how the model reads a keepout with no kinds entry.
        p.boards[0].keepout_kinds.retain(|k| k.id != id);
    });
    assert!(s.unwritten.is_empty(), "{:?}", s.unwritten);
    assert_eq!(s.changed, ["small.kicad_pcb"]);
    assert!(s2.changed.is_empty(), "{:?}", s2.changed);
    assert!(s2.unwritten.is_empty(), "{:?}", s2.unwritten);
    assert_eq!(stable, text, "a second save writes the same bytes");
    assert_fields(&text, 910, "tracks", &["(tracks not_allowed)"]);
    assert_fields(&text, 910, "vias", &["(vias not_allowed)"]);
    assert_fields(&text, 910, "pads", &["(pads not_allowed)"]);
    assert_fields(&text, 910, "copperpour", &["(copperpour not_allowed)"]);
    assert_fields(&text, 910, "footprints", &["(footprints allowed)"]);
    assert_fields(&text, 910, "placement", &["(placement (enabled yes))"]);
    assert_fields(&text, 910, "mystery", &["(mystery \"inside\")"]);
    assert!(keepout_kinds(&again, 910).is_empty(), "all five reopens with no kinds entry");
}

#[test]
fn duplicate_keepout_permissions_are_deduplicated_when_written_and_compared() {
    let keepout = "\t\t\t(tracks not_allowed)\n\t\t\t(footprints allowed)\n\t\t\t(placement (enabled yes))\n\t\t\t(mystery \"inside\")\n";
    let (s, text, again, s2, stable) = save_keepout_edit(911, keepout, &|p, id| {
        let entry = p.boards[0].keepout_kinds.iter_mut().find(|k| k.id == id).expect("its keepout kinds");
        assert_eq!(entry.kinds, vec![KeptOut::Track]);
        entry.kinds = vec![KeptOut::Track, KeptOut::Track, KeptOut::Via, KeptOut::Via];
    });
    assert!(s.unwritten.is_empty(), "{:?}", s.unwritten);
    assert_eq!(s.changed, ["small.kicad_pcb"]);
    assert!(s2.changed.is_empty(), "{:?}", s2.changed);
    assert!(s2.unwritten.is_empty(), "{:?}", s2.unwritten);
    assert_eq!(stable, text, "a second save writes the same bytes");
    assert_fields(&text, 911, "tracks", &["(tracks not_allowed)"]);
    assert_fields(&text, 911, "vias", &["(vias not_allowed)"]);
    assert_fields(&text, 911, "footprints", &["(footprints allowed)"]);
    assert_fields(&text, 911, "placement", &["(placement (enabled yes))"]);
    assert_fields(&text, 911, "mystery", &["(mystery \"inside\")"]);
    let reopened = keepout_kinds(&again, 911);
    assert_eq!(reopened.len(), 2, "{reopened:?}");
    assert!(reopened.contains(&KeptOut::Track) && reopened.contains(&KeptOut::Via), "{reopened:?}");
}

fn multilayer_area(n: u32, keepout: &str) -> String {
    format!(
        "\t(zone\n\t\t(net 0)\n\t\t(net_name \"\")\n\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t(uuid \"{}\")\n\t\t(name \"Rule {n}\")\n\t\t(hatch edge 0.5)\n\t\t(connect_pads\n\t\t\t(clearance 0)\n\t\t)\n\t\t(min_thickness 0.25)\n\t\t(keepout\n{keepout}\t\t)\n\t\t(note \"outside\")\n\t\t(polygon\n\t\t\t(pts\n\t\t\t\t(xy 120 120) (xy 124 120) (xy 124 124) (xy 120 124)\n\t\t\t)\n\t\t)\n\t)\n",
        small::uid(n)
    )
}

fn multilayer_zone_layers(text: &str, n: u32) -> Vec<Vec<String>> {
    let uid = small::uid(n);
    let doc = Doc::parse(text).unwrap();
    doc.root()
        .find_all("zone")
        .filter(|z| z.value("uuid").as_deref() == Some(&*uid))
        .map(|z| {
            z.find("layers")
                .or_else(|| z.find("layer"))
                .map(|l| l.children().skip(1).filter_map(|c| c.text().map(|t| t.into_owned())).collect())
                .unwrap_or_default()
        })
        .collect()
}

fn assert_single_multilayer_zone(text: &str, n: u32, what: &str) {
    assert_eq!(
        multilayer_zone_layers(text, n),
        vec![vec!["F.Cu".to_string(), "B.Cu".to_string()]],
        "{what}: the zone stayed one object: {text}",
    );
}

fn multilayer_source(n: u32, keepout: &str) -> String {
    let board = ruled::four();
    let end = board.rfind(')').unwrap();
    let text = format!("{}{})\n", &board[..end], multilayer_area(n, keepout));
    assert_single_multilayer_zone(&text, n, "the fixture has one source zone");
    text
}

fn save_multilayer_keepout_edit(n: u32, keepout: &str, edit: &dyn Fn(&mut Project, u32)) -> (Saved, String, Project, Saved, String) {
    let dir = temp_dir(&format!("keepout-multi-{n}"));
    let from = small::project(&dir);
    let read = multilayer_source(n, keepout);
    std::fs::write(from.with_extension("kicad_pcb"), &read).unwrap();
    std::fs::write(from.with_extension("kicad_pro"), ruled::PRO).unwrap();
    std::fs::write(from.with_extension("kicad_dru"), ruled::DRU).unwrap();
    let imported = import_project(&from).unwrap();
    let mut p = imported.project;
    edit(&mut p, n);
    let to = dir.join("out");
    let s = save_into(&p, &from, &imported.read, &to).unwrap();
    assert_eq!(std::fs::read_to_string(from.with_extension("kicad_pcb")).unwrap(), read, "the source was written");
    let text = std::fs::read_to_string(to.join("small.kicad_pcb")).unwrap();
    let again = import_project(&to.join("small.kicad_pro")).unwrap();
    let to2 = dir.join("again");
    let s2 = save_into(&again.project, &to.join("small.kicad_pro"), &again.read, &to2).unwrap();
    let stable = std::fs::read_to_string(to2.join("small.kicad_pcb")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    (s, text, again.project, s2, stable)
}

fn set_keepout_layers(p: &mut Project, n: u32, kinds: impl Fn(Layer) -> Vec<KeptOut>) {
    let uid = small::uid(n);
    let targets: Vec<(Id, Layer)> = p.boards[0].items.iter().filter_map(|it| match &it.kind {
        Kind::Region { layer, kind: RegionKind::KeepOut, .. } if it.origin.as_ref().is_some_and(|o| o.stream == uid) => Some((it.id, *layer)),
        _ => None,
    }).collect();
    assert_eq!(targets.len(), 2, "{n}: a keepout on two layers");
    for (id, layer) in targets {
        let want = kinds(layer);
        match p.boards[0].keepout_kinds.iter_mut().find(|k| k.id == id) {
            Some(entry) => entry.kinds = want,
            None => p.boards[0].keepout_kinds.push(KeepOutKinds { id, kinds: want, owner: coppercraft_model::pcb::KeepOutOwner::Board }),
        }
    }
}

fn keepout_layers(p: &Project, n: u32) -> Vec<(Layer, Vec<KeptOut>)> {
    let uid = small::uid(n);
    let mut out: Vec<(Layer, Vec<KeptOut>)> = p.boards[0].items.iter().filter_map(|it| {
        let Kind::Region { layer, kind: RegionKind::KeepOut, .. } = &it.kind else { return None };
        if !it.origin.as_ref().is_some_and(|o| o.stream == uid) {
            return None;
        }
        let kinds = p.boards[0].keepout_kinds.iter().find(|k| k.id == it.id).map(|k| k.kinds.clone()).unwrap_or_default();
        Some((*layer, kinds))
    }).collect();
    out.sort_by_key(|(layer, _)| match layer {
        Layer::Copper(c) => *c,
        _ => 255,
    });
    out
}

/// A rule area's one KiCad keepout cannot hold different permissions on its layers: edits that
/// disagree or cannot be written refuse the whole zone before changing any node.
#[test]
fn multilayer_keepout_permission_edits_must_agree_on_every_layer_and_be_writable() {
    let keepout = "\t\t\t(tracks not_allowed)\n\t\t\t(footprints allowed)\n\t\t\t(placement (enabled yes))\n\t\t\t(mystery \"inside\")\n";
    let cases: [(u32, &str, Vec<(Layer, Vec<KeptOut>)>); 3] = [
        (904, "layers disagree", vec![(Layer::Copper(0), vec![KeptOut::Track, KeptOut::Via]), (Layer::Copper(3), vec![KeptOut::Track])]),
        (905, "both layers keep out SMD pads only", vec![(Layer::Copper(0), vec![KeptOut::SmdPad]), (Layer::Copper(3), vec![KeptOut::SmdPad])]),
        (906, "B.Cu keeps out SMD pads only and F.Cu tracks and vias", vec![(Layer::Copper(0), vec![KeptOut::Track, KeptOut::Via]), (Layer::Copper(3), vec![KeptOut::SmdPad])]),
    ];
    for (n, what, layers) in cases {
        let edit = |p: &mut Project, n: u32| {
            set_keepout_layers(p, n, |layer| layers.iter().find(|(l, _)| *l == layer).map(|(_, k)| k.clone()).unwrap_or_else(|| panic!("{what}: no kinds for {layer:?}")));
        };
        let (s, text, again, s2, stable) = save_multilayer_keepout_edit(n, keepout, &edit);
        assert!(s.unwritten.iter().any(|u| u.object == "keepouts"), "{what}: {:?}", s.unwritten);
        assert!(s.changed.is_empty(), "{what}: {:?}", s.changed);
        assert_eq!(text, multilayer_source(n, keepout), "{what}: the file is left as it was");
        assert_single_multilayer_zone(&text, n, what);
        assert_fields(&text, n, "tracks", &["(tracks not_allowed)"]);
        assert_fields(&text, n, "vias", &[]);
        assert_fields(&text, n, "pads", &[]);
        assert_fields(&text, n, "footprints", &["(footprints allowed)"]);
        assert_fields(&text, n, "placement", &["(placement (enabled yes))"]);
        assert_fields(&text, n, "mystery", &["(mystery \"inside\")"]);
        assert!(text.contains("(note \"outside\")"), "{what}: {text}");
        assert!(s2.changed.is_empty() && s2.unwritten.is_empty(), "{what}: {:?} {:?}", s2.changed, s2.unwritten);
        assert_eq!(stable, text, "{what}: a second save writes the same bytes");
        let reopened = keepout_layers(&again, n);
        assert_eq!(reopened.len(), 2, "{what}: {reopened:?}");
        assert!(reopened.iter().all(|(_, kinds)| *kinds == [KeptOut::Track]), "{what}: {reopened:?}");
    }
}

#[test]
fn a_multilayer_keepout_permission_edit_on_both_layers_keeps_raw_unknown_fields() {
    let n = 907;
    let keepout = "\t\t\t(tracks not_allowed)\n\t\t\t(footprints allowed)\n\t\t\t(placement (enabled yes))\n\t\t\t(mystery \"inside\")\n";
    let (s, text, again, s2, stable) = save_multilayer_keepout_edit(n, keepout, &|p, n| {
        set_keepout_layers(p, n, |_| vec![KeptOut::Track, KeptOut::Via]);
    });
    assert!(s.unwritten.is_empty(), "{:?}", s.unwritten);
    assert_eq!(s.changed, ["small.kicad_pcb"]);
    assert!(s2.changed.is_empty(), "{:?}", s2.changed);
    assert!(s2.unwritten.is_empty(), "{:?}", s2.unwritten);
    assert_eq!(stable, text, "a second save writes the same bytes");
    assert_single_multilayer_zone(&text, n, "both layers agree on one edit");
    assert_fields(&text, n, "tracks", &["(tracks not_allowed)"]);
    assert_fields(&text, n, "vias", &["(vias not_allowed)"]);
    assert_fields(&text, n, "pads", &[]);
    assert_fields(&text, n, "footprints", &["(footprints allowed)"]);
    assert_fields(&text, n, "placement", &["(placement (enabled yes))"]);
    assert_fields(&text, n, "mystery", &["(mystery \"inside\")"]);
    assert!(text.contains("(note \"outside\")"), "{text}");
    let reopened = keepout_layers(&again, n);
    assert_eq!(reopened.len(), 2, "{reopened:?}");
    for ((layer, kinds), expected) in reopened.iter().zip([Layer::Copper(0), Layer::Copper(3)]) {
        assert_eq!(*layer, expected, "{reopened:?}");
        assert_eq!(kinds.len(), 2, "{reopened:?}");
        assert!(kinds.contains(&KeptOut::Track) && kinds.contains(&KeptOut::Via), "{reopened:?}");
    }
}
