//! A net tie stays one when it is copied, made or changed: without its mark its copper is a short in KiCad.

mod common;
#[path = "common/case.rs"]
mod case;
#[path = "common/small.rs"]
mod small;

use case::Case;
use common::{kicad_cli, out_text, run, temp_dir};
use coppercraft_kicad::save::save_into;
use coppercraft_kicad::sexpr::Doc;
use coppercraft_model::Param;
use coppercraft_model::pcb::{COMPONENT_KIND, Component, Kind};
use coppercraft_model::sch::PartType;
use small::uid;
use std::path::Path;

const TIE: u32 = 401;
const TOP: u32 = 100;

/// The small board with a part of four pads, of which copper joins the first two and the last two.
fn tie(mark: &str) -> Case {
    let pad = |k: u32, x: &str, y: &str, net: &str| format!("\t\t(pad \"{k}\" smd rect (at {x} {y}) (size 0.6 0.6) (layers \"F.Cu\") (net \"{net}\") (uuid \"{}\"))\n", uid(TIE + 1 + k));
    let copper = |k: u32, y: &str| format!("\t\t(fp_poly (pts (xy -1 -{y}) (xy 1 -{y}) (xy 1 {y}) (xy -1 {y})) (stroke (width 0) (type solid)) (fill yes) (layer \"F.Cu\") (uuid \"{}\"))\n", uid(TIE + k));
    let low = copper(11, "0.2").replace("-0.2", "1.8").replace(" 0.2", " 2.2");
    let part = format!("\t(footprint \"Ties:Tie4\"\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"{}\")\n\t\t(at 106 112)\n\t\t(property \"Reference\" \"NT1\" (at 0 -2 0) (layer \"F.Fab\") (uuid \"{}\") (effects (font (size 1 1) (thickness 0.15))))\n\t\t(attr exclude_from_pos_files exclude_from_bom)\n{mark}{}{}{}{}{}{low}\t\t(embedded_fonts no)\n\t)\n",
        uid(TIE), uid(TIE + 1), copper(10, "0.2"), pad(1, "-1", "0", "GND"), pad(2, "1", "0", "/A"), pad(3, "-1", "2", "GND"), pad(4, "1", "2", "/A"));
    Case::of(&small::board().replacen("\t(footprint", &format!("{part}\t(footprint"), 1))
}

const MARK: &str = "\t\t(net_tie_pad_groups \"1, 2\" \"3, 4\")\n";

fn typed(c: &mut Component, kind: PartType) {
    c.params.retain(|p| p.name != COMPONENT_KIND);
    c.params.push(Param { name: COMPONENT_KIND.into(), value: kind.label().into() });
}

/// How many times KiCad finds copper that touches another net's: between a pad and the copper with no
/// net of its own part it calls that a clearance of nothing.
fn shorts(cli: &Path, board: &Path) -> usize {
    let to = board.with_extension("drc.json");
    let o = run(cli, &["pcb", "drc", "--severity-all", "--format", "json", "-o", to.to_str().unwrap(), board.to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(to).unwrap()).unwrap();
    v["violations"].as_array().unwrap().iter().filter(|v| v["type"] == "shorting_items" || v["type"] == "clearance").count()
}

/// Save. Gives the mark of each part, and says that the parts' types are written and KiCad finds no short.
fn marks(c: &Case) -> Vec<(String, Option<String>)> {
    let to = temp_dir("tie");
    let s = save_into(&c.p, &c.from, &c.read, &to.join("out")).unwrap();
    let said: Vec<_> = s.unwritten.iter().filter(|u| u.what.contains("type") || u.what.contains("changed by the save")).collect();
    assert!(said.is_empty(), "{said:?}");
    let file = to.join("out/small.kicad_pcb");
    let text = std::fs::read_to_string(&file).unwrap();
    let marks: Vec<_> = Doc::parse(&text).unwrap().root().find_all("footprint").map(|f| {
        let name = f.find_all("property").find(|p| p.word(0) == "Reference").unwrap().word(1).into_owned();
        (name, f.find("net_tie_pad_groups").map(|g| g.raw().to_string()))
    }).collect();
    if let Some(cli) = kicad_cli() {
        assert_eq!(shorts(&cli, &file), 0, "{text}");
        // KiCad does find them without the marks.
        let mut bare = text.clone();
        marks.iter().filter_map(|m| m.1.as_ref()).for_each(|m| bare = bare.replace(m, ""));
        if bare != text {
            std::fs::write(&file, bare).unwrap();
            assert!(shorts(&cli, &file) > 0);
        }
    } else {
        coppercraft_skips::skip("save_ties: the check in KiCad", "kicad-cli");
    }
    std::fs::remove_dir_all(to).unwrap();
    std::fs::remove_dir_all(&c.dir).unwrap();
    marks
}

fn of(marks: &[(String, Option<String>)], name: &str) -> Option<String> {
    marks.iter().find(|m| m.0 == name).unwrap_or_else(|| panic!("no {name}")).1.clone()
}

#[test]
fn the_copy_of_a_net_tie_joins_the_same_pads() {
    let mut c = tie(MARK);
    let mut new = c.part(TIE).clone();
    assert!(new.is_net_tie());
    (new.id, new.origin, new.designator) = (c.p.new_id(), None, "NT2".into());
    new.placement.at.x += 8_000_000;
    for i in &mut new.footprint.items {
        (i.id, i.origin) = (c.p.new_id(), None);
    }
    c.board().components.push(new.into());
    let m = marks(&c);
    assert_eq!(of(&m, "NT1").as_deref(), Some(MARK.trim()));
    assert_eq!(of(&m, "NT2").as_deref(), Some(MARK.trim()));
    assert_eq!(of(&m, "R1"), None);
}

#[test]
fn a_net_tie_with_other_pad_names_joins_the_same_pads() {
    let mut c = tie(MARK);
    for i in &mut c.part(TIE).footprint.items {
        if let Kind::Pad(p) = &mut i.kind && p.name == "1" { p.name = "A".into() }
    }
    assert_eq!(of(&marks(&c), "NT1").as_deref(), Some("(net_tie_pad_groups \"A, 2\" \"3, 4\")"));
}

#[test]
fn the_mark_comes_and_goes_with_the_type() {
    let mut c = tie("");
    assert!(!c.part(TIE).is_net_tie());
    typed(c.part(TIE), PartType::NetTie);
    assert_eq!(of(&marks(&c), "NT1").as_deref(), Some("(net_tie_pad_groups \"1, 2, 3, 4\")"));

    let mut c = Case::with("\t\t(attr smd)\n", "\t\t(attr smd exclude_from_bom)\n\t\t(net_tie_pad_groups \"1, 2\")\n");
    assert!(c.part(TOP).is_net_tie());
    typed(c.part(TOP), PartType::Graphical);
    assert_eq!(of(&marks(&c), "R1"), None);
}
