//! Edits of the rules, net classes and layer stack saved back into a KiCad project: only the changed
//! lines differ, and reading the files again gives what is here.

mod common;
#[path = "common/case.rs"]
mod case;
#[path = "common/ruled.rs"]
mod ruled;
#[path = "common/small.rs"]
mod small;

use case::Case;
use common::*;
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::save::{Extra, Saved, save_into};
use coppercraft_model::pcb::{Board, FabSpec, Layer, NetClass, Rule, RuleKind, StackKind, StackLayer};
use ruled::{DRU, PRO, four};
use std::collections::BTreeSet;

/// The lines taken out of `a` and put in in `b`.
fn differ(a: &str, b: &str) -> (Vec<String>, Vec<String>) {
    let lines = |t: &str| t.lines().map(|l| l.trim().to_string()).collect::<Vec<_>>();
    let (mut a, mut b) = (lines(a), lines(b));
    a.retain(|l| if let Some(i) = b.iter().position(|m| m == l) { b.remove(i); false } else { true });
    (a, b)
}

/// What the rules say, in the order in which they decide.
fn rules(b: &Board) -> BTreeSet<String> {
    let mut seen: Vec<(RuleKind, usize)> = vec![];
    let mut all: Vec<&Rule> = b.rules.iter().collect();
    all.sort_by_key(|r| r.priority());
    all.iter().map(|r| {
        let at = match seen.iter_mut().find(|s| s.0 == r.kind()) {
            Some(s) => { s.1 += 1; s.1 }
            None => { seen.push((r.kind(), 0)); 0 }
        };
        let (a, b) = r.queries();
        format!("{:?} {at} {} {:?} {:?} {:?} {:?}", r.kind(), r.name(), a.expr, b.expr, r.values(), r.get("DRCCHECK") == Some("FALSE"))
    }).collect()
}

fn classes(b: &Board) -> BTreeSet<(String, BTreeSet<String>)> {
    b.classes.iter().map(|c| (c.name.clone(), c.nets.iter().cloned().collect())).collect()
}

struct Out {
    saved: Saved,
    pro: (Vec<String>, Vec<String>),
    dru: (Vec<String>, Vec<String>),
    pcb: (Vec<String>, Vec<String>),
}

impl Out {
    fn unwritten(&self) -> String {
        self.saved.unwritten.iter().map(|u| format!("{} {}: {}", u.file, u.object, u.what)).collect::<Vec<_>>().join("; ")
    }
}

/// The texts of the settings, the custom rules and the board; no text is no file.
type Texts<'a> = [Option<&'a str>; 3];
const FILES: [&str; 3] = ["kicad_pro", "kicad_dru", "kicad_pcb"];

fn case(texts: Texts) -> Case {
    let mut c = Case::new();
    for (ext, text) in FILES.iter().zip(texts) {
        let to = c.from.with_extension(ext);
        match text {
            Some(t) => std::fs::write(to, t).unwrap(),
            None if to.exists() => std::fs::remove_file(to).unwrap(),
            None => {}
        }
    }
    c.from.set_extension("kicad_pcb");
    let i = import_project(&c.from).unwrap();
    (c.p, c.read) = (i.project, i.read);
    c
}

/// Saves the project after `edit`, and gives the lines that differ. KiCad has to open it.
fn save(edit: &dyn Fn(&mut Board)) -> Out {
    save_from([Some(PRO), Some(DRU), Some(&four())], edit).unwrap()
}

fn save_from(texts: Texts, edit: &dyn Fn(&mut Board)) -> Result<Out, String> {
    let mut c = case(texts);
    edit(c.board());
    let to = c.dir.join("out");
    let saved = save_into(&c.p, &c.from, &c.read, &to).inspect_err(|_| std::fs::remove_dir_all(&c.dir).unwrap())?;
    let text = |dir: &std::path::Path, of: &str| std::fs::read_to_string(dir.join("small").with_extension(of)).unwrap_or_default();
    let from = c.from.parent().unwrap();
    let [pro, dru, pcb] = FILES.map(|ext| {
        let (a, b) = (text(from, ext), text(&to, ext));
        assert_eq!(a != b, saved.changed.contains(&format!("small.{ext}")), "{ext}: {:?}", saved.changed);
        differ(&a, &b)
    });
    if saved.unwritten.is_empty() {
        let again = import_project(&to.join("small.kicad_pcb")).unwrap().project;
        let (file, here) = (rules(&again.boards[0]), rules(&c.p.boards[0]));
        assert!(file == here, "only in the file: {:#?}\nonly here: {:#?}\n{}\n{}", file.difference(&here).collect::<Vec<_>>(), here.difference(&file).collect::<Vec<_>>(), text(&to, "kicad_dru"), text(&to, "kicad_pro"));
        assert_eq!(classes(&again.boards[0]), classes(&c.p.boards[0]));
    }
    accepted(&to);
    std::fs::remove_dir_all(&c.dir).unwrap();
    Ok(Out { saved, pro, dru, pcb })
}

/// KiCad's design check opens the saved files, and reads the custom rules.
fn accepted(to: &std::path::Path) {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("save_rules: the check in KiCad", "kicad-cli");
        return;
    };
    let report = to.join("drc.json");
    let (_, said) = drc_report_output(&cli, &to.join("small.kicad_pcb"), &report, &["--severity-all"]);
    assert!(!said.to_lowercase().contains("error"), "{said}\n{}", std::fs::read_to_string(to.join("small.kicad_dru")).unwrap());
}

fn none() -> (Vec<String>, Vec<String>) {
    Default::default()
}

fn lines(a: &[&str], b: &[&str]) -> (Vec<String>, Vec<String>) {
    let all = |v: &[&str]| v.iter().map(|s| s.to_string()).collect();
    (all(a), all(b))
}

fn rule<'a>(b: &'a mut Board, name: &str) -> &'a mut Rule {
    let all = b.rules.iter().map(|r| r.name().to_string()).collect::<Vec<_>>();
    b.rules.iter_mut().find(|r| r.name() == name).unwrap_or_else(|| panic!("no rule {name} in {all:?}"))
}

/// Puts a rule above all others.
fn above(b: &mut Board, kind: RuleKind, name: &str, scopes: [&str; 2], values: &[(&str, &str)]) {
    b.rules.iter_mut().for_each(|r| { let p = r.priority(); r.set_priority(p + 1) });
    let mut r = Rule::new(kind, name, 1);
    r.set_scope1(scopes[0]);
    if r.kind().is_binary() {
        r.set_scope2(scopes[1]);
    }
    values.iter().for_each(|(k, v)| r.set(k, *v));
    b.rules.insert(0, r);
}

#[test]
fn nothing_changed_keeps_every_byte() {
    let o = save(&|_| {});
    assert!(o.saved.changed.is_empty() && o.saved.unwritten.is_empty(), "{:?} {}", o.saved.changed, o.unwritten());
}

/// The least values of the board and the values of a net class.
#[test]
fn values_of_the_settings() {
    let check = |edit: &dyn Fn(&mut Board), a: &[&str], b: &[&str]| {
        let o = save(edit);
        assert_eq!(o.unwritten(), "");
        assert_eq!((o.pro, o.dru, o.pcb), (lines(a, b), none(), none()));
    };
    check(&|b| rule(b, "MinimumAnnularRing").set("MINIMUMRING", "0.13mm"), &["\"min_via_annular_width\": 0.1,"], &["\"min_via_annular_width\": 0.13,"]);
    check(&|b| rule(b, "HoleToHoleClearance").set("GAP", "0.3mm"), &["\"min_hole_to_hole\": 0.25,"], &["\"min_hole_to_hole\": 0.3,"]);
    check(&|b| rule(b, "BoardOutlineClearance").set("GAP", "0.2mm"), &["\"min_copper_edge_clearance\": 0.5,"], &["\"min_copper_edge_clearance\": 0.2,"]);
    check(&|b| rule(b, "HoleSize").set("MINLIMIT", "0.2mm"), &["\"min_through_hole_diameter\": 0.3,"], &["\"min_through_hole_diameter\": 0.2,"]);
    check(&|b| rule(b, "Clearance_Power").set_gap("0.45mm"), &["\"clearance\": 0.4,"], &["\"clearance\": 0.45,"]);
    check(&|b| rule(b, "RoutingVias").set("WIDTH", "0.7mm"), &["\"via_diameter\": 0.6,"], &["\"via_diameter\": 0.7,"]);
    check(&|b| rule(b, "HoleToHoleClearance").set("GAP", "0mm"), &["\"min_hole_to_hole\": 0.25,"], &["\"min_hole_to_hole\": 0.0,"]);
    check(&|b| rule(b, "SilkToSilkClearance").set("DRCCHECK", "TRUE"), &["\"silk_overlap\": \"ignore\""], &["\"silk_overlap\": \"warning\""]);
}

/// A check that is off for some rules of a kind has no place in KiCad.
#[test]
fn checks_turned_off() {
    let o = save(&|b| b.rules.iter_mut().filter(|r| r.kind() == RuleKind::Clearance).for_each(|r| r.set("DRCCHECK", "FALSE")));
    assert_eq!((o.unwritten(), o.pro), (String::new(), lines(&["\"clearance\": \"error\","], &["\"clearance\": \"ignore\","])));
    let o = save(&|b| rule(b, "apart").set("DRCCHECK", "FALSE"));
    assert_eq!(o.unwritten(), "small.kicad_pro rule apart: KiCad turns a check on or off for all rules of a kind only, so it is still on for this one there");
}

/// The solder mask's values are in the board file.
#[test]
fn values_of_the_boards_setup() {
    let o = save(&|b| rule(b, "SolderMaskExpansion").set("EXPANSION", "0.05mm"));
    assert_eq!(o.unwritten(), "");
    assert_eq!((o.pro, o.dru, o.pcb), (none(), none(), lines(&["(pad_to_mask_clearance 0)"], &["(pad_to_mask_clearance 0.05)"])));
}

#[test]
fn custom_rules_changed_renamed_and_deleted() {
    let check = |edit: &dyn Fn(&mut Board), a: &[&str], b: &[&str]| {
        let o = save(edit);
        assert_eq!(o.unwritten(), "");
        assert_eq!((o.dru, o.pro, o.pcb), (lines(a, b), none(), none()));
    };
    check(&|b| rule(b, "apart").set_gap("0.4mm"), &["(constraint clearance (min 0.35mm)))"], &["(constraint clearance (min 0.4mm)))"]);
    check(&|b| rule(b, "apart").set_name("further"), &["(rule \"apart\""], &["(rule \"further\""]);
    check(&|b| rule(b, "wide").set("PREFEREDWIDTH", "0.8mm"), &["(constraint track_width (min 0.3mm) (opt 0.6mm)))"], &["(constraint track_width (min 0.3mm) (opt 0.8mm)))"]);
    check(&|b| b.rules.retain(|r| r.name() != "apart"), &["(rule \"apart\"", "(severity warning)", "(condition \"A.NetName == 'GND' && B.NetName == '/A'\")", "(constraint clearance (min 0.35mm)))"], &[]);
}

/// One rule changes: the save and reopen keep every other rule, what we do not read, and opaque settings.
#[test]
fn one_rule_edit_keeps_opaque_settings_and_other_rules() {
    let mut c = case([Some(PRO), Some(DRU), Some(&four())]);
    rule(c.board(), "apart").set_gap("0.4mm");
    let to = c.dir.join("out");
    let saved = save_into(&c.p, &c.from, &c.read, &to).unwrap();
    let read = |ext: &str| std::fs::read_to_string(to.join("small").with_extension(ext)).unwrap();
    assert!(saved.unwritten.is_empty(), "{:?}", saved.unwritten);
    assert_eq!(saved.changed, vec!["small.kicad_dru".to_string()]);
    assert_eq!(read("kicad_pro"), PRO, "the project's opaque keys stay");
    assert_eq!(read("kicad_dru"), DRU.replace("(constraint clearance (min 0.35mm)))", "(constraint clearance (min 0.4mm)))"), "only the edited rule changes");
    assert_eq!(read("kicad_pcb"), four());
    let mut again = import_project(&to.join("small.kicad_pcb")).unwrap().project;
    let changed = rule(c.board(), "apart").get("GAP").map(str::to_string);
    assert_eq!(rule(&mut again.boards[0], "apart").get("GAP").map(str::to_string), changed);
    assert_eq!(rules(&again.boards[0]), rules(&c.p.boards[0]));
    assert_eq!(classes(&again.boards[0]), classes(&c.p.boards[0]));
    accepted(&to);
    std::fs::remove_dir_all(&c.dir).unwrap();
}

/// Changing a rule's scope keeps its unknown fields, the other rules and the opaque settings.
#[test]
fn a_scope_edit_keeps_unknown_rule_fields_and_other_rules() {
    let mut c = case([Some(PRO), Some(DRU), Some(&four())]);
    rule(c.board(), "apart").set_scope1("InNetClass('Power')");
    let to = c.dir.join("out");
    let saved = save_into(&c.p, &c.from, &c.read, &to).unwrap();
    let read = |ext: &str| std::fs::read_to_string(to.join("small").with_extension(ext)).unwrap();
    assert!(saved.unwritten.is_empty(), "{:?}", saved.unwritten);
    assert_eq!(saved.changed, vec!["small.kicad_dru".to_string()]);
    assert_eq!(read("kicad_pro"), PRO, "the project's opaque keys stay");
    assert_eq!(read("kicad_pcb"), four());
    let was = "(rule \"apart\"\n\t(severity warning)\n\t(condition \"A.NetName == 'GND' && B.NetName == '/A'\")\n\t(constraint clearance (min 0.35mm)))";
    let now = "(rule \"apart\"\n\t(severity warning)\n\t(constraint clearance (min 0.35mm))\n\t(constraint hole_clearance (min 0.35mm))\n\t(condition \"A.hasNetclass('Power') && B.NetName == '/A'\"))";
    assert!(DRU.contains(was));
    assert_eq!(read("kicad_dru"), DRU.replacen(was, now, 1), "only the edited rule changes");
    let mut i = import_project(&to.join("small.kicad_pcb")).unwrap();
    let scopes = {
        let apart = rule(&mut i.project.boards[0], "apart");
        (apart.scope1().to_string(), apart.scope2().to_string())
    };
    assert_eq!((scopes.0.as_str(), scopes.1.as_str()), ("InNetClass('Power')", "InNet('/A')"));
    assert_eq!(rules(&i.project.boards[0]), rules(&c.p.boards[0]));
    assert_eq!(classes(&i.project.boards[0]), classes(&c.p.boards[0]));
    let twice = save_into(&i.project, &to.join("small.kicad_pcb"), &i.read, &c.dir.join("twice")).unwrap();
    assert!(twice.changed.is_empty() && twice.unwritten.is_empty(), "{:?} {:?}", twice.changed, twice.unwritten);
    accepted(&to);
    std::fs::remove_dir_all(&c.dir).unwrap();
}

/// A scope KiCad has no words for is named, and its rule is not rewritten with a wider scope.
#[test]
fn an_unrepresentable_scope_is_named_and_not_broadened() {
    let mut c = case([Some(PRO), Some(DRU), Some(&four())]);
    rule(c.board(), "apart").set_scope1("InNetClass('Power') and InComponent('R1')");
    let to = c.dir.join("out");
    let saved = save_into(&c.p, &c.from, &c.read, &to).unwrap();
    let read = |ext: &str| std::fs::read_to_string(to.join("small").with_extension(ext)).unwrap();
    assert!(saved.changed.is_empty(), "{:?}", saved.changed);
    let told: Vec<String> = saved.unwritten.iter().map(|u| format!("{} {}: {}", u.file, u.object, u.what)).collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].starts_with("small.kicad_pro rule apart: ") && told[0].contains("another scope"), "{told:?}");
    assert_eq!(read("kicad_pro"), PRO);
    assert_eq!(read("kicad_dru"), DRU, "the unrepresentable scope is not written as a wider one");
    assert_eq!(read("kicad_pcb"), four());
    let mut again = import_project(&to.join("small.kicad_pcb")).unwrap().project;
    assert_eq!(rule(&mut again.boards[0], "apart").scope1(), "InNet('GND')");
    std::fs::remove_dir_all(&c.dir).unwrap();
}

#[test]
fn a_new_rule_is_a_custom_one() {
    let o = save(&|b| above(b, RuleKind::Clearance, "vias", ["IsVia", "InNet('/A')"], &[("GAP", "0.5mm"), ("GENERICCLEARANCE", "0.5mm")]));
    assert_eq!(o.unwritten(), "");
    assert_eq!((&o.pro, &o.pcb, &o.dru.0), (&none(), &none(), &vec![]));
    let new = o.dru.1.join(" ");
    assert!(new.contains("(rule \"vias\"") && new.contains("A.Type == 'Via' && B.NetName == '/A'"), "{new}");
    assert!(new.contains("(constraint clearance (min 0.5mm)) (constraint hole_clearance (min 0.5mm))"), "{new}");
}

#[test]
fn net_classes_added_renamed_deleted_and_filled() {
    let of = |b: &mut Board, net: &str| b.nets.iter().find(|n| n.name.ends_with(net)).unwrap().name.clone();
    // A new class with a net and a width of its own.
    let o = save(&|b| {
        let net = of(b, "A");
        b.classes.push(NetClass { name: "Fast".into(), nets: vec![net] });
    });
    assert_eq!(o.unwritten(), "");
    let new = o.pro.1.join(" ");
    assert!(new.contains("\"name\": \"Fast\"") && new.contains("/A"), "{new}");
    assert_eq!((&o.dru, &o.pcb), (&none(), &none()));

    let o = save(&|b| {
        b.classes.iter_mut().find(|c| c.name == "Power").unwrap().name = "Supply".into();
        for r in &mut b.rules {
            let (s, n) = (r.scope1().replace("'Power'", "'Supply'"), r.name().replace("_Power", "_Supply"));
            r.set_scope1(&s);
            r.set_name(&n);
        }
    });
    assert_eq!(o.unwritten(), "");
    assert_eq!(o.pro, lines(&["\"name\": \"Power\",", "\"netclass\": \"Power\","], &["\"name\": \"Supply\",", "\"netclass\": \"Supply\","]));
    assert_eq!(o.dru, lines(&["(condition \"A.hasNetclass('Power')\")"], &["(condition \"A.hasNetclass('Supply')\")"]));

    let o = save(&|b| {
        b.classes.retain(|c| c.name != "Power");
        b.rules.retain(|r| !r.scope1().contains("Power"));
    });
    assert_eq!(o.unwritten(), "");
    assert!(o.pro.0.iter().any(|l| l == "\"name\": \"Power\",") && o.pro.1.iter().all(|l| l == "\"netclass_patterns\": []"), "{:?}", o.pro);
    // The comment in the rule goes with it, and no other.
    assert!(!o.dru.0.iter().any(|l| l.contains('#') && l != "# like this"), "{:?}", o.dru);

    let o = save(&|b| {
        let net = of(b, "A");
        b.classes.iter_mut().find(|c| c.name == "Power").unwrap().nets.push(net);
    });
    assert_eq!(o.unwritten(), "");
    assert!(o.pro.0.is_empty() || o.pro.0.iter().all(|l| l == "}"), "{:?}", o.pro);
    assert_eq!((o.dru, o.pcb), (none(), none()));
}

/// A rule that KiCad has no words for is named, and the rest is written.
#[test]
fn a_rule_kicad_cannot_say_is_named() {
    let o = save(&|b| {
        above(b, RuleKind::Clearance, "near R1", ["InComponent('R1')", "All"], &[("GAP", "0.5mm")]);
        rule(b, "MinimumAnnularRing").set("MINIMUMRING", "0.13mm");
    });
    assert!(o.unwritten().contains("small.kicad_pro rule near R1: ") && o.saved.unwritten.len() == 1, "{}", o.unwritten());
    assert_eq!(o.pro.1, ["\"min_via_annular_width\": 0.13,"]);
}

fn layer<'a>(b: &'a mut Board, is: &dyn Fn(&StackLayer) -> bool) -> &'a mut StackLayer {
    b.stack.layers.iter_mut().find(|l| is(l)).unwrap()
}

#[test]
fn the_layer_stack() {
    let check = |edit: &dyn Fn(&mut Board), a: &[&str], b: &[&str]| {
        let o = save(edit);
        assert_eq!(o.unwritten(), "");
        assert_eq!((o.pcb, o.pro, o.dru), (lines(a, b), none(), none()));
    };
    let core = |l: &StackLayer| l.kind == StackKind::Dielectric && l.thickness > 1_000_000;
    let copper = |k: u8| move |l: &StackLayer| l.layer == Some(Layer::Copper(k));
    check(&|b| layer(b, &core).thickness = 1_140_000, &["(thickness 1.6)", "(thickness 1.24)"], &["(thickness 1.5)", "(thickness 1.14)"]);
    let locked = |t: &str| t.replace("(thickness 1.24)", "(thickness 1.24 locked)");
    let o = save_from([Some(PRO), Some(DRU), Some(&locked(&four()))], &|b| layer(b, &core).thickness = 1_140_000).unwrap();
    assert_eq!((o.unwritten(), o.pcb), (String::new(), lines(&["(thickness 1.6)", "(thickness 1.24 locked)"], &["(thickness 1.5)", "(thickness 1.14 locked)"])));
    check(&|b| layer(b, &core).material = "Rogers 4350B".into(), &["(material \"FR4\")"], &["(material \"Rogers 4350B\")"]);
    check(&|b| layer(b, &core).dielectric_constant = Some(3.66), &["(epsilon_r 4.5)"], &["(epsilon_r 3.66)"]);
    check(&|b| layer(b, &copper(1)).name = "Ground".into(), &["(4 \"In1.Cu\" power)"], &["(4 \"In1.Cu\" power \"Ground\")"]);
    check(&|b| b.fab.get_or_insert_with(FabSpec::default).finish = "HAL lead-free".into(), &["(copper_finish \"ENIG\")"], &["(copper_finish \"HAL lead-free\")"]);
}

#[test]
fn layers_removed() {
    // Two layers less: those that are left keep their places from the top.
    let o = save(&two_less);
    assert_eq!(o.unwritten(), "");
    assert!(o.pcb.0.iter().any(|l| l.starts_with("(4 \"In1.Cu\"")) && o.pcb.0.iter().any(|l| l.starts_with("(6 \"In2.Cu\"")), "{:?}", o.pcb);
}

/// Takes out the first inner layer and what is around it.
fn two_less(b: &mut Board) {
    let at = |b: &Board, k: u8| b.stack.layers.iter().position(|l| l.layer == Some(Layer::Copper(k))).unwrap();
    let (a, z) = (at(b, 1), at(b, 3));
    b.stack.layers.drain(a..z);
    b.stack.layers[a].layer = Some(Layer::Copper(1));
    for i in &mut b.items {
        i.kind = one_less(&i.kind);
    }
    for c in &mut b.components {
        c.footprint.items.iter_mut().for_each(|i| i.kind = one_less(&i.kind));
    }
}

/// Two layers more, under all others but the bottom.
#[test]
fn layers_added() {
    let o = save(&|b| deeper(b, 2));
    assert_eq!(o.unwritten(), "");
    assert!(o.saved.warnings.iter().any(|w| w.contains("loss tangent")), "{:?}", o.saved.warnings);
    assert!(["(8 \"In3.Cu\"", "(10 \"In4.Cu\""].iter().all(|r| o.pcb.1.iter().any(|l| l.starts_with(r))) && o.pcb.0.iter().all(|l| l.starts_with("(thickness") || l.starts_with("(loss_tangent")), "{:?}", o.pcb);
}

/// A thing on a layer that is taken out would leave a board KiCad cannot open.
#[test]
fn a_thing_on_a_removed_layer_is_refused() {
    let hidden = format!("\t(gr_text_unknown\n\t\t(layer \"In2.Cu\")\n\t\t(uuid \"{}\")\n\t)\n)\n", small::uid(990));
    let text = four();
    let text = format!("{}{hidden}", text.trim_end().strip_suffix(')').unwrap());
    let e = refused([Some(PRO), Some(DRU), Some(&text)], &two_less);
    assert!(e.contains("In2.Cu") && e.contains("no layer of the board here"), "{e}");
}

fn one_less(k: &coppercraft_model::pcb::Kind) -> coppercraft_model::pcb::Kind {
    let json = serde_json::to_string(k).unwrap();
    serde_json::from_str(&json.replace("{\"copper\":3}", "{\"copper\":1}")).unwrap()
}

/// What the save says when it writes nothing.
fn refused(texts: Texts, edit: &dyn Fn(&mut Board)) -> String {
    save_from(texts, edit).err().expect("it was saved")
}

/// Puts `n` copper layers, each with a dielectric above it, over the bottom of the board.
fn deeper(b: &mut Board, n: u8) {
    let at = b.stack.layers.iter().rposition(|l| l.layer.is_some_and(|l| l.is_copper())).unwrap();
    let ply = b.stack.layers[at - 1].clone();
    for k in 0..n {
        let mut copper = b.stack.layers[at].clone();
        (copper.name, copper.layer) = (format!("Mid {}", k + 3), Some(Layer::Copper(k + 3)));
        b.stack.layers.splice(at..at, [copper, ply.clone()]);
    }
    let mut inner = 0;
    for l in b.stack.layers.iter_mut().filter(|l| matches!(l.layer, Some(Layer::Copper(k)) if k > 0)) {
        inner += 1;
        l.layer = Some(Layer::Copper(inner));
    }
}

#[test]
fn an_odd_number_of_layers_is_refused() {
    let four = four();
    let e = refused([Some(PRO), Some(DRU), Some(&four)], &|b| deeper(b, 1));
    assert!(e.contains("5 copper layers here") && e.contains("Layer Stack Manager"), "{e}");
}

/// A project with no custom rules gets the file only for a rule that needs it.
#[test]
fn a_project_with_no_custom_rules() {
    let four = four();
    let with = |edit: &dyn Fn(&mut Board)| save_from([Some(PRO), None, Some(&four)], edit).unwrap();
    let o = with(&|b| rule(b, "MinimumAnnularRing").set("MINIMUMRING", "0.13mm"));
    assert_eq!((o.unwritten(), o.dru, o.saved.changed), (String::new(), none(), vec!["small.kicad_pro".to_string()]));
    let o = with(&|b| above(b, RuleKind::Clearance, "vias", ["IsVia", "All"], &[("GAP", "0.5mm"), ("GENERICCLEARANCE", "0.5mm")]));
    assert_eq!((o.unwritten(), &o.pro, &o.dru.1[0]), (String::new(), &none(), &"(version 1)".to_string()));
}

/// A board alone, with no settings: what has no place there is written or named.
#[test]
fn a_project_with_no_settings() {
    let four = four();
    let o = save_from([None, None, Some(&four)], &|_| {}).unwrap();
    assert!(o.saved.changed.is_empty() && o.saved.unwritten.is_empty(), "{:?} {}", o.saved.changed, o.unwritten());
    let o = save_from([None, None, Some(&four)], &|b| above(b, RuleKind::Clearance, "vias", ["IsVia", "All"], &[("GAP", "0.5mm"), ("GENERICCLEARANCE", "0.5mm")])).unwrap();
    assert_eq!(o.unwritten(), "");
}

/// Classes that say little: one with a name only, and no Default at all.
#[test]
fn classes_that_say_little() {
    let four = four();
    let bare = PRO.replace("        \"clearance\": 0.4,\n", "").replace("\"priority\": 0,\n        \"track_width\": 0.5\n", "\"priority\": 0\n");
    assert!(!bare.contains("\"track_width\": 0.5"));
    let a = bare.find("      {\n        \"clearance\": 0.2,").unwrap();
    let z = a + bare[a..].find("},\n").unwrap() + 3;
    let no_default = format!("{}{}", &bare[..a], &bare[z..]);
    for pro in [&bare, &no_default] {
        let with = |edit: &dyn Fn(&mut Board)| save_from([Some(pro), None, Some(&four)], edit).unwrap();
        let o = with(&|b| rule(b, "MinimumAnnularRing").set("MINIMUMRING", "0.13mm"));
        assert_eq!((o.unwritten(), o.pro), (String::new(), lines(&["\"min_via_annular_width\": 0.1,"], &["\"min_via_annular_width\": 0.13,"])));
        let o = with(&|b| b.classes.iter_mut().find(|c| c.name == "Power").unwrap().nets.clear());
        assert_eq!(o.unwritten(), "");
        let o = with(&|b| above(b, RuleKind::Clearance, "Clearance_Power", ["InNetClass('Power')", "All"], &[("GAP", "0.3mm"), ("GENERICCLEARANCE", "0.3mm")]));
        assert_eq!(o.unwritten(), "");
        assert!(o.pro.1.iter().any(|l| l.starts_with("\"clearance\": 0.3")) || !o.dru.1.is_empty(), "{:?}", o.pro);
    }
}

/// KiCad writes a slash in a net's name as `{slash}`.
#[test]
fn a_net_with_a_slash_in_its_name() {
    let four = four().replace("\"/A\"", "\"/D{slash}C\"");
    let o = save_from([Some(PRO), None, Some(&four)], &|b| {
        let net = b.nets.iter().find(|n| n.name.contains("/D")).unwrap().name.clone();
        let of = format!("InNet('{net}')");
        above(b, RuleKind::Clearance, "data", [&of, "All"], &[("GAP", "0.5mm"), ("GENERICCLEARANCE", "0.5mm")]);
        b.classes.push(NetClass { name: "Data".into(), nets: vec![net] });
    }).unwrap();
    assert_eq!(o.unwritten(), "");
    assert!(o.dru.1.join(" ").contains("{slash}") && o.pro.1.join(" ").contains("{slash}"), "{:?} {:?}", o.dru, o.pro);
}

/// Gives the class `Power` another name, with the rules that name it, as the app does.
fn renamed(b: &mut Board, new: &str) {
    b.classes.iter_mut().find(|c| c.name == "Power").unwrap().name = new.into();
    let quoted = format!("'{}'", new.replace('\'', "''"));
    for r in &mut b.rules {
        let (s, n) = (r.scope1().replace("'Power'", &quoted), r.name().replace("_Power", &format!("_{new}")));
        r.set_scope1(&s);
        r.set_name(&n);
    }
}

/// What a save wrote of the custom rules, and what it said.
fn dru_after(dru: &str, edit: &dyn Fn(&mut Board)) -> (String, Saved) {
    let mut c = case([Some(PRO), Some(dru), Some(&four())]);
    edit(c.board());
    let to = c.dir.join("out");
    let saved = save_into(&c.p, &c.from, &c.read, &to).unwrap();
    let text = std::fs::read_to_string(to.join("small.kicad_dru")).unwrap();
    accepted(&to);
    std::fs::remove_dir_all(&c.dir).unwrap();
    (text, saved)
}

/// KiCad drops all custom rules when a condition cannot be read, so no such name is written in one.
#[test]
fn a_class_name_that_a_condition_cannot_hold() {
    let dru = format!("{DRU}\n(rule \"area\"\n\t(condition \"A.hasNetclass('Power') && A.insideArea('x')\")\n\t(constraint clearance (min 1mm)))\n");
    for name in ["Bob's", "a\"b"] {
        let (text, saved) = dru_after(&dru, &|b| renamed(b, name));
        let said = if name.contains('"') { "a?b" } else { "Bob?s" };
        assert_eq!(text, dru.replace("'Power'", &format!("'{said}'")), "{name}");
        assert!(saved.warnings.iter().any(|w| w.contains("`?`")), "{name}: {:?}", saved.warnings);
        assert!(saved.unwritten.is_empty(), "{name}: {:?}", saved.unwritten);
    }
    for name in ["${X}", "A*"] {
        let (text, saved) = dru_after(&dru, &|b| renamed(b, name));
        assert_eq!(text, dru, "{name}");
        let told: Vec<&str> = saved.unwritten.iter().filter(|u| u.what.contains("Power")).map(|u| &*u.object).collect();
        assert_eq!(told, [format!("net class {name}"), "rule wide".into(), "rule area".into()], "{:?}", saved.unwritten);
    }
}

/// A rule that is not read stays the one that decides: what is new goes in front of it in the file,
/// and the comment on it stays with it.
#[test]
fn a_new_rule_does_not_beat_one_that_is_not_read() {
    let area = "# the high voltage part\n(rule \"hv area\"\n\t(condition \"A.insideArea('HV')\")\n\t(constraint clearance (min 3mm)))\n";
    for dru in [format!("(version 1)\n{area}"), format!("{DRU}\n{area}")] {
        let (text, saved) = dru_after(&dru, &|b| above(b, RuleKind::Clearance, "vias", ["IsVia", "All"], &[("GAP", "0.5mm"), ("GENERICCLEARANCE", "0.5mm")]));
        let at = |w: &str| text.find(w).unwrap_or_else(|| panic!("no {w} in {text}"));
        assert!(at("(rule \"vias\"") < at("# the high voltage part") && text.contains(area), "{text}\n{:?}", saved.unwritten);
    }
}

/// Our export says a clearance for holes too, and both change.
#[test]
fn a_clearance_and_its_hole_clearance() {
    let dru = "(version 1)\n(rule \"gap\"\n\t(condition \"A.NetClass == 'Power'\")\n\t(constraint clearance (min 0.3mm))\n\t(constraint hole_clearance (min 0.3mm)))\n";
    let o = save_from([Some(PRO), Some(dru), Some(&four())], &|b| {
        let r = rule(b, "gap");
        r.set("GAP", "0.6mm");
        r.set("GENERICCLEARANCE", "0.6mm");
    })
    .unwrap();
    assert_eq!(o.unwritten(), "");
    assert_eq!(o.dru, lines(&["(constraint clearance (min 0.3mm))", "(constraint hole_clearance (min 0.3mm)))"], &["(constraint clearance (min 0.6mm))", "(constraint hole_clearance (min 0.6mm)))"]));
    let o = save_from([Some(PRO), Some(dru), Some(&four())], &|b| b.rules.retain(|r| r.name() != "gap")).unwrap();
    assert_eq!((o.unwritten(), o.dru.1.len()), (String::new(), 0));
}

/// Two layers more, under the top one. Those that were inner keep their names and their copper.
fn on_top(b: &mut Board) {
    let at = b.stack.layers.iter().position(|l| l.layer == Some(Layer::Copper(1))).unwrap();
    let ply = b.stack.layers[at - 1].clone();
    let mut new = vec![];
    for k in 0..2 {
        let mut copper = b.stack.layers[at].clone();
        (copper.name, copper.layer) = (format!("New {k}"), Some(Layer::Copper(k + 1)));
        new.extend([copper, ply.clone()]);
    }
    for l in &mut b.stack.layers {
        if let Some(Layer::Copper(k)) = l.layer
            && k > 0
        {
            l.layer = Some(Layer::Copper(k + 2));
        }
    }
    b.stack.layers.splice(at..at, new);
    let moved = |k: &coppercraft_model::pcb::Kind| {
        let json = (1..4).rev().fold(serde_json::to_string(k).unwrap(), |s, i| s.replace(&format!("{{\"copper\":{i}}}"), &format!("{{\"copper\":{}}}", i + 2)));
        serde_json::from_str(&json).unwrap()
    };
    b.items.iter_mut().for_each(|i| i.kind = moved(&i.kind));
    for c in &mut b.components {
        c.footprint.items.iter_mut().for_each(|i| i.kind = moved(&i.kind));
    }
}

/// A rule of an inner layer goes with its copper; one that is not read is named.
#[test]
fn inner_layers_that_move_take_their_rules_along() {
    let dru = "(version 1)\n(rule inner (layer \"In1.Cu\") (constraint track_width (min 0.4mm)))\n(rule spare (condition \"A.Layer == 'In2.Cu'\") (constraint track_width (min 0.4mm)))\n";
    let (text, saved) = dru_after(dru, &on_top);
    assert_eq!(text, dru.replace("(layer \"In1.Cu\")", "(layer \"In3.Cu\")"), "{:?}", saved.unwritten);
    let told: Vec<String> = saved.unwritten.iter().map(|u| format!("{}: {}", u.object, u.what)).collect();
    assert!(told.len() == 1 && told[0].starts_with("rule spare: it names In2.Cu"), "{told:?}");
    assert!(saved.warnings.iter().any(|w| w.starts_with("rule inner: ") && w.contains("'Mid-Layer 3'")), "{:?}", saved.warnings);
    let o = save(&on_top);
    // It had no name of its own, and gets none where it is now.
    assert!(o.pcb.1.iter().any(|l| l == "(8 \"In3.Cu\" signal)"), "{:?}", o.pcb);
    assert_eq!(o.unwritten(), "");
}

/// A rule or a class that gets another name is written anew: what does not come along is named.
#[test]
fn what_a_new_name_leaves_behind_is_named() {
    let dru = DRU.replace("\t(severity warning)\n", "\t(severity warning)\n\t# keep me\n");
    let (text, saved) = dru_after(&dru, &|b| {
        let r = rule(b, "apart");
        r.set_name("other");
        r.set_scope2("IsVia");
    });
    let told: Vec<String> = saved.unwritten.iter().map(|u| format!("{}: {}", u.object, u.what)).collect();
    assert!(told.iter().any(|t| t.starts_with("rule apart: ") && t.contains("# keep me") && t.contains("(severity warning)")), "{told:?}\n{text}");
}

/// Other rows of the stackup keep the colour and the lock of those like them, or they are named.
#[test]
fn new_stackup_rows_keep_what_the_old_ones_had() {
    let pcb = four().replacen("(thickness 1.24)", "(thickness 1.24 locked)", 1).replacen("(type \"core\")", "(type \"core\")\n\t\t\t\t(color \"#112233FF\")", 1);
    let texts = [Some(PRO), Some(DRU), Some(&*pcb)];
    let lost = |o: &Out| o.pcb.0.iter().any(|l| l.contains("locked") || l.contains("#112233FF"));
    let named = |o: &Out| o.saved.warnings.iter().any(|w| w.contains("the colour #112233FF of a dielectric") && w.contains("the locked thickness"));
    let o = save_from(texts, &on_top).unwrap();
    assert!(!lost(&o) && !named(&o), "{:?} {:?}", o.pcb, o.saved.warnings);
    let o = save_from(texts, &|b| {
        on_top(b);
        b.stack.layers.iter_mut().filter(|l| l.thickness == 1_240_000).for_each(|l| l.thickness = 1_000_000);
    }).unwrap();
    assert!(named(&o), "{:?}", o.saved.warnings);
}

/// A class that gets another name and another net is still the same one; where that cannot be told,
/// what goes with the old one is named.
#[test]
fn a_class_renamed_with_other_nets() {
    let pro = PRO.replace("rgba(0, 0, 0, 0.000)", "rgba(255, 0, 0, 1.000)").replace("\"pattern\": \"GND\"", "\"pattern\": \"GN*\"");
    let texts = [Some(&*pro), Some(DRU), Some(&*four())];
    let grown = |b: &mut Board| {
        renamed(b, "Supply");
        b.classes.iter_mut().find(|c| c.name == "Supply").unwrap().nets.push("/A".into());
    };
    let o = save_from(texts, &grown).unwrap();
    assert!(!o.pro.0.iter().any(|l| l.contains("rgba(255") || l.contains("GN*")), "{:?}", o.pro);
    let o = save_from(texts, &|b| {
        renamed(b, "Supply");
        b.classes.iter_mut().find(|c| c.name == "Supply").unwrap().nets = vec!["/A".into()];
    }).unwrap();
    assert!(o.unwritten().contains("net class Power: ") && o.unwritten().contains("pcb color"), "{}", o.unwritten());
    assert!(o.saved.warnings.iter().any(|w| w.starts_with("net class Power: its pattern GN*")), "{:?}", o.saved.warnings);
}

/// Names of layers that KiCad has no place for are told of.
#[test]
fn a_name_for_a_printed_layer_is_named() {
    let o = save(&|b| b.stack.layers.iter_mut().find(|l| l.layer == Some(Layer::TopOverlay)).expect("a top overlay").name = "Legend".into());
    assert!(o.unwritten().contains("layer Legend: the KiCad file has another name"), "{}", o.unwritten());
}

/// A rule as CopperCraft's export writes it, with a hole clearance beside its clearance, can be raised.
#[test]
fn a_clearance_that_was_exported_can_be_raised() {
    let mut c = case([Some(PRO), Some(DRU), Some(&four())]);
    above(c.board(), RuleKind::Clearance, "keepoff", ["InNet('GND')", "All"], &[("GAP", "0.6mm"), ("GENERICCLEARANCE", "0.6mm")]);
    let ours = c.dir.join("ours");
    std::fs::create_dir_all(&ours).unwrap();
    coppercraft_kicad::write_project(&c.p, &ours, "small").unwrap();
    let text = |dir: &std::path::Path| std::fs::read_to_string(dir.join("small.kicad_dru")).unwrap();
    let said = |v: &str| [format!("(constraint clearance (min {v}mm))"), format!("(constraint hole_clearance (min {v}mm))")];
    assert!(said("0.6").iter().all(|w| text(&ours).contains(w)), "{}", text(&ours));
    // The export and the board here are both as KiCad 10 saves them.
    let exported = [std::fs::read_to_string(ours.join("small.kicad_pro")).unwrap(), text(&ours)];
    std::fs::remove_dir_all(&c.dir).unwrap();
    let mut c = case([Some(&exported[0]), Some(&exported[1]), Some(&four())]);
    rule(c.board(), "keepoff").set_gap("0.9mm");
    let to = c.dir.join("out");
    let saved = save_into(&c.p, &c.from, &c.read, &to).unwrap();
    assert!(saved.unwritten.is_empty(), "{:?}", saved.unwritten.iter().map(|u| &u.what).collect::<Vec<_>>());
    assert!(said("0.9").iter().all(|w| text(&to).contains(w)), "{}", text(&to));
    let mut again = import_project(&to.join("small.kicad_pcb")).unwrap().project;
    assert_eq!(rule(&mut again.boards[0], "keepoff").get("GAP").map(str::to_string), rule(c.board(), "keepoff").get("GAP").map(str::to_string));
    accepted(&to);
    std::fs::remove_dir_all(&c.dir).unwrap();
}

/// A via close to the ground pour, in a rule area called HV.
fn hv() -> String {
    let via = format!("\t(via\n\t\t(at 117.5 107)\n\t\t(size 0.6)\n\t\t(drill 0.3)\n\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t(net \"GND\")\n\t\t(uuid \"{}\")\n\t)\n", small::uid(901));
    let area = format!("\t(zone\n\t\t(net \"\")\n\t\t(layers \"F.Cu\" \"B.Cu\")\n\t\t(uuid \"{}\")\n\t\t(name \"HV\")\n\t\t(hatch edge 0.5)\n\t\t(connect_pads\n\t\t\t(clearance 0)\n\t\t)\n\t\t(min_thickness 0.25)\n\t\t(keepout\n\t\t\t(tracks allowed)\n\t\t\t(vias allowed)\n\t\t\t(pads allowed)\n\t\t\t(copperpour allowed)\n\t\t\t(footprints allowed)\n\t\t)\n\t\t(fill\n\t\t\t(thermal_gap 0.5)\n\t\t\t(thermal_bridge_width 0.5)\n\t\t)\n\t\t(polygon\n\t\t\t(pts\n\t\t\t\t(xy 99 99) (xy 131 99) (xy 131 121) (xy 99 121)\n\t\t\t)\n\t\t)\n\t)\n", small::uid(902));
    let t = four();
    format!("{}{via}{area})\n", t.trim_end().strip_suffix(')').unwrap())
}

/// The board with a track on an inner layer.
fn inner() -> String {
    let track = format!("\t(segment\n\t\t(start 105 110)\n\t\t(end 107 110)\n\t\t(width 0.25)\n\t\t(layer \"In1.Cu\")\n\t\t(net \"/A\")\n\t\t(uuid \"{}\")\n\t)\n", small::uid(910));
    let t = four();
    format!("{}{track})\n", t.trim_end().strip_suffix(')').unwrap())
}

/// How often KiCad finds each of the `rules` broken, before the save of `edit` and after it.
fn broken(cli: &std::path::Path, texts: Texts, rules: &[&str], edit: &dyn Fn(&mut Board)) -> [Vec<usize>; 2] {
    let mut c = case(texts);
    edit(c.board());
    let to = c.dir.join("out");
    save_into(&c.p, &c.from, &c.read, &to).unwrap();
    let found = |dir: &std::path::Path| {
        let report = c.dir.join("drc.json");
        let v = drc_report(cli, &dir.join("small.kicad_pcb"), &report, &["--severity-all"]);
        rules.iter().map(|r| v["violations"].as_array().unwrap().iter().filter(|x| x["description"].as_str().is_some_and(|d| d.contains(r))).count()).collect()
    };
    let out = [found(c.from.parent().unwrap()), found(&to)];
    std::fs::remove_dir_all(&c.dir).unwrap();
    out
}

#[test]
fn kicad_checks_as_much_after_a_save() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("save_rules: violations before and after", "kicad-cli");
        return;
    };
    let same = |texts: Texts, rules: &[&str], edit: &dyn Fn(&mut Board)| {
        let [before, after] = broken(&cli, texts, rules, edit);
        assert!(before.iter().all(|n| *n > 0), "KiCad does not check {rules:?}: {before:?}");
        assert!(after.iter().zip(&before).all(|(a, b)| a >= b), "{rules:?}: {before:?} before, {after:?} after");
    };
    // A class name that a condition cannot hold.
    let far = DRU.replace("min 0.35mm", "min 3mm");
    same([Some(PRO), Some(&far), Some(&four())], &["'apart'"], &|b| renamed(b, "H'${V}"));
    same([Some(PRO), Some(&far), Some(&four())], &["'apart'"], &|b| renamed(b, "H'V"));
    // A new rule, under one that is not read.
    let area = "(version 1)\n(rule \"hv area\"\n\t(condition \"A.insideArea('HV')\")\n\t(constraint clearance (min 3mm)))\n";
    same([Some(PRO), Some(area), Some(&hv())], &["'hv area'"], &|b| above(b, RuleKind::Clearance, "vias", ["IsVia", "All"], &[("GAP", "0.5mm"), ("GENERICCLEARANCE", "0.5mm")]));
    // Inner layers that are numbered anew.
    let wide = "(version 1)\n(rule \"inner\" (layer \"In1.Cu\") (constraint track_width (min 1mm)))\n(rule \"spare\" (condition \"A.Layer == 'In1.Cu'\") (constraint length (max 0.1mm)))\n";
    same([Some(PRO), Some(wide), Some(&inner())], &["'inner'"], &on_top);
}

/// A pattern that a net is taken out of gives way to names, and later nets no longer join by it.
#[test]
fn a_net_taken_out_of_a_pattern_is_told() {
    let pro = PRO.replace("\"pattern\": \"GND\"", "\"pattern\": \"*\"");
    let o = save_from([Some(&pro), Some(DRU), Some(&four())], &|b| {
        let class = b.classes.iter_mut().find(|c| c.name == "Power").unwrap();
        assert!(class.nets.iter().any(|n| n == "GND") && class.nets.len() > 1, "{:?}", class.nets);
        class.nets.retain(|n| n != "GND");
    }).unwrap();
    assert!(o.saved.warnings.iter().any(|w| w.starts_with("net class Power: its pattern * ")), "{:?}", o.saved.warnings);
}

/// A rule KiCad cannot express is named, kept in the .ccset file with the other settings, and put
/// back exactly when the project is opened again. Saving twice changes nothing.
#[test]
fn an_unsupported_rule_survives_the_ccset_and_a_save_again() {
    let mut c = case([Some(PRO), Some(DRU), Some(&four())]);
    let mut tall = Rule::new(RuleKind::Height, "Tall", 1);
    tall.set("MAXHEIGHT", "5mm");
    c.board().rules.insert(0, tall);
    let wanted = c.board().rules.clone();
    let file = "small.kicad_pcb";

    let mut extra = Extra::default();
    extra.set("gone-uuid", file, "mystery", serde_json::json!({"keep": true}));
    let held = extra.take(c.board(), file);
    assert!(held.len() == 1 && held[0].contains("rule Tall") && held[0].contains("kept"), "{held:?}");
    let first = extra.text().unwrap();
    assert!(first.contains("\"what\":\"mystery\"") && first.contains("\"what\":\"rules\""), "{first}");

    let to = c.dir.join("out");
    let saved = save_into(&c.p, &c.from, &c.read, &to).unwrap();
    assert_eq!(saved.changed, ["small.ccset"], "only the .ccset changes: {:?}", saved.changed);
    for ext in ["kicad_pcb", "kicad_pro", "kicad_dru"] {
        let (a, b) = (std::fs::read(c.from.with_extension(ext)).unwrap(), std::fs::read(to.join("small").with_extension(ext)).unwrap());
        assert_eq!(a, b, "the KiCad {ext} text changed");
    }
    assert!(saved.unwritten.iter().any(|u| u.object.contains("Tall")), "{:?}", saved.unwritten);
    let set = to.join("small.ccset");
    std::fs::write(&set, &first).unwrap();

    let mut reopened = import_project(&to.join(file)).unwrap();
    let mut on_disk = Extra::read(&set).unwrap();
    let warned = on_disk.put_into(&mut reopened.project.boards[0], file);
    assert!(warned.iter().any(|w| w.contains("mystery") && w.contains("matches nothing")), "{warned:?}");
    assert_eq!(reopened.project.boards[0].rules, wanted, "the rule and the board's other rules come back as they were");
    assert_eq!(reopened.project.boards[0].rules.iter().filter(|r| r.name() == "Tall").count(), 1);
    let again = on_disk.put_into(&mut reopened.project.boards[0], file);
    assert_eq!(reopened.project.boards[0].rules.iter().filter(|r| r.name() == "Tall").count(), 1, "a second open does not duplicate it: {again:?}");

    let held = on_disk.take(&reopened.project.boards[0], file);
    assert!(held.len() == 1 && held[0].contains("rule Tall"), "{held:?}");
    assert_eq!(on_disk.text().as_deref(), Some(first.as_str()), "saving again writes the same .ccset");
    let to_again = c.dir.join("out-again");
    let saved = save_into(&reopened.project, &to.join(file), &reopened.read, &to_again).unwrap();
    assert!(saved.changed.is_empty(), "saving again changes no KiCad text: {:?}", saved.changed);
    for ext in ["kicad_pcb", "kicad_pro", "kicad_dru"] {
        let (a, b) = (std::fs::read(to.join("small").with_extension(ext)).unwrap(), std::fs::read(to_again.join("small").with_extension(ext)).unwrap());
        assert_eq!(a, b, "the KiCad {ext} text changed on the second save");
    }
    std::fs::remove_dir_all(&c.dir).unwrap();
}

/// A conflicting same-name KiCad rule keeps its definition, the old .ccset rule stays unused beside it,
/// and a newly authored unsupported rule goes in without losing either or changing the KiCad text.
#[test]
fn a_conflicting_native_rule_and_a_new_rule_survive_a_second_save() {
    let mut c = case([Some(PRO), Some(DRU), Some(&four())]);
    let mut tall = Rule::new(RuleKind::Height, "Tall", 1);
    tall.set("MAXHEIGHT", "5mm");
    c.board().rules.insert(0, tall.clone());
    let file = "small.kicad_pcb";

    let mut extra = Extra::default();
    extra.set("gone-uuid", file, "mystery", serde_json::json!({"keep": true}));
    extra.take(c.board(), file);
    let mut rules = extra.get("board", file, "rules").unwrap().clone();
    for item in rules.as_array_mut().unwrap() {
        item.as_object_mut().unwrap().insert("future".into(), serde_json::json!({"keep": true}));
    }
    extra.set("board", file, "rules", rules.clone());
    let item = rules.as_array().unwrap()[0].clone();
    let first = extra.text().unwrap();
    assert!(first.contains("\"future\"") && first.contains("\"mystery\""), "{first}");

    let to = c.dir.join("out");
    let saved = save_into(&c.p, &c.from, &c.read, &to).unwrap();
    assert_eq!(saved.changed, ["small.ccset"], "{:?}", saved.changed);
    let set = to.join("small.ccset");
    std::fs::write(&set, &first).unwrap();

    let mut reopened = import_project(&to.join(file)).unwrap();
    let mut native = Rule::new(RuleKind::Height, "Tall", 1);
    native.set("MAXHEIGHT", "9mm");
    reopened.project.boards[0].rules.insert(0, native.clone());
    let mut capped = Rule::new(RuleKind::Height, "Capped", 2);
    capped.set("MAXHEIGHT", "3mm");
    reopened.project.boards[0].rules.push(capped.clone());
    let mut on_disk = Extra::read(&set).unwrap();
    let warned = on_disk.put_into(&mut reopened.project.boards[0], file);
    assert!(warned.iter().any(|w| w.contains("Tall") && w.contains("another definition")), "{warned:?}");
    assert_eq!(reopened.project.boards[0].rules.iter().filter(|r| r.name() == "Tall").count(), 1);
    assert_eq!(reopened.project.boards[0].rules.iter().find(|r| r.name() == "Tall"), Some(&native));

    let held = on_disk.take(&reopened.project.boards[0], file);
    assert!(held.iter().any(|h| h.contains("Tall") && h.contains("another definition")), "{held:?}");
    assert!(held.iter().any(|h| h.contains("Capped") && h.contains("kept")), "{held:?}");
    let kept = on_disk.get("board", file, "rules").unwrap().as_array().unwrap();
    assert!(kept.contains(&item), "the conflicting rule item was changed: {kept:?}");
    assert!(kept.iter().any(|i| i.to_string().contains("Capped")), "{kept:?}");
    assert_eq!(on_disk.get("gone-uuid", file, "mystery"), Some(&serde_json::json!({"keep": true})));
    std::fs::write(&set, on_disk.text().unwrap()).unwrap();
    let second = std::fs::read_to_string(&set).unwrap();
    assert!(second.contains("\"future\"") && second.contains("\"mystery\""), "{second}");

    let to_again = c.dir.join("out-again");
    let saved = save_into(&reopened.project, &to.join(file), &reopened.read, &to_again).unwrap();
    assert_eq!(saved.changed, ["small.ccset"], "the second save changes only the .ccset: {:?}", saved.changed);
    for ext in ["kicad_pcb", "kicad_pro", "kicad_dru"] {
        let (a, b) = (std::fs::read(to.join("small").with_extension(ext)).unwrap(), std::fs::read(to_again.join("small").with_extension(ext)).unwrap());
        assert_eq!(a, b, "the KiCad {ext} text changed on the second save");
    }

    let mut again = import_project(&to_again.join(file)).unwrap();
    let mut native_again = Rule::new(RuleKind::Height, "Tall", 1);
    native_again.set("MAXHEIGHT", "9mm");
    again.project.boards[0].rules.insert(0, native_again.clone());
    let read = Extra::read(&set).unwrap();
    let warned = read.put_into(&mut again.project.boards[0], file);
    assert!(warned.iter().any(|w| w.contains("Tall") && w.contains("another definition")), "{warned:?}");
    assert_eq!(again.project.boards[0].rules.iter().filter(|r| r.name() == "Tall").count(), 1);
    assert_eq!(again.project.boards[0].rules.iter().find(|r| r.name() == "Tall"), Some(&native_again));
    assert_eq!(again.project.boards[0].rules.iter().filter(|r| r.name() == "Capped").count(), 1);
    assert_eq!(again.project.boards[0].rules.iter().find(|r| r.name() == "Capped"), Some(&capped));
    std::fs::remove_dir_all(&c.dir).unwrap();
}

/// A changed value of an unsupported rule that came from the .ccset is saved back, not taken for a
/// conflict with KiCad's files, and saving again changes nothing.
#[test]
fn a_changed_rule_from_the_ccset_saves_its_new_value() {
    let mut c = case([Some(PRO), Some(DRU), Some(&four())]);
    let mut tall = Rule::new(RuleKind::Height, "Tall", 1);
    tall.set("MAXHEIGHT", "5mm");
    c.board().rules.insert(0, tall.clone());
    let file = "small.kicad_pcb";

    let mut extra = Extra::default();
    extra.take(c.board(), file);
    let first = extra.text().unwrap();
    let to = c.dir.join("out");
    let saved = save_into(&c.p, &c.from, &c.read, &to).unwrap();
    assert_eq!(saved.changed, ["small.ccset"], "{:?}", saved.changed);
    let set = to.join("small.ccset");
    std::fs::write(&set, &first).unwrap();

    let mut reopened = import_project(&to.join(file)).unwrap();
    let loaded = Extra::read(&set).unwrap();
    loaded.put_into(&mut reopened.project.boards[0], file);
    assert_eq!(reopened.project.boards[0].rules.iter().find(|r| r.name() == "Tall"), Some(&tall));

    let mut edited = tall.clone();
    edited.set("MAXHEIGHT", "7mm");
    assert_eq!(edited.unique_id(), tall.unique_id(), "the name and id stay the same");
    *rule(&mut reopened.project.boards[0], "Tall") = edited.clone();

    let mut saving = Extra::read(&set).unwrap();
    let held = saving.take(&reopened.project.boards[0], file);
    assert!(held.iter().any(|h| h.contains("Tall") && h.contains("kept")), "{held:?}");
    assert!(!held.iter().any(|h| h.contains("Tall") && h.contains("another definition")), "{held:?}");
    let second = saving.text().unwrap();
    std::fs::write(&set, &second).unwrap();
    let read = Extra::read(&set).unwrap();
    let stored = read.get("board", file, "rules").unwrap().as_array().unwrap();
    assert!(stored.iter().any(|i| i.get("rule") == Some(&serde_json::to_value(&edited).unwrap())), "the new value was not saved: {second}");

    let mut reloaded = import_project(&to.join(file)).unwrap();
    read.put_into(&mut reloaded.project.boards[0], file);
    assert_eq!(reloaded.project.boards[0].rules.iter().find(|r| r.name() == "Tall"), Some(&edited));

    let to_again = c.dir.join("out-again");
    let saved = save_into(&reloaded.project, &to.join(file), &reloaded.read, &to_again).unwrap();
    assert!(saved.changed.is_empty(), "the second save changes KiCad text: {:?}", saved.changed);
    for ext in ["kicad_pcb", "kicad_pro", "kicad_dru"] {
        let (a, b) = (std::fs::read(to.join("small").with_extension(ext)).unwrap(), std::fs::read(to_again.join("small").with_extension(ext)).unwrap());
        assert_eq!(a, b, "the KiCad {ext} text changed on the second save");
    }
    let mut again = Extra::read(&set).unwrap();
    let held = again.take(&reloaded.project.boards[0], file);
    assert!(held.iter().any(|h| h.contains("Tall") && h.contains("kept")), "{held:?}");
    assert_eq!(again.text().as_deref(), Some(second.as_str()), "saving again changes the .ccset");
    std::fs::remove_dir_all(&c.dir).unwrap();
}

/// Unreadable rules are kept exactly when an unsupported rule is saved again; the new rule is reported
/// not saved and the KiCad text does not change.
#[test]
fn unreadable_rules_stay_unchanged_and_a_new_rule_is_reported_not_saved() {
    let c = case([Some(PRO), Some(DRU), Some(&four())]);
    let file = "small.kicad_pcb";
    let mut extra = Extra::default();
    extra.set("gone-uuid", file, "mystery", serde_json::json!({"keep": true}));
    let old = serde_json::json!([{"at": 0, "rule": ["bad"], "future": {"keep": true}}]);
    extra.set("board", file, "rules", old.clone());
    let first = extra.text().unwrap();

    let to = c.dir.join("out");
    let saved = save_into(&c.p, &c.from, &c.read, &to).unwrap();
    assert!(saved.changed.is_empty(), "{:?}", saved.changed);
    let set = to.join("small.ccset");
    std::fs::write(&set, &first).unwrap();

    let mut reopened = import_project(&to.join(file)).unwrap();
    let mut tall = Rule::new(RuleKind::Height, "Tall", 1);
    tall.set("MAXHEIGHT", "5mm");
    reopened.project.boards[0].rules.insert(0, tall);
    let mut on_disk = Extra::read(&set).unwrap();
    let held = on_disk.take(&reopened.project.boards[0], file);
    assert!(held.iter().any(|h| h.contains("Tall") && h.contains("not saved")), "{held:?}");
    assert!(!held.iter().any(|h| h.contains("Tall") && h.contains("is kept in the .ccset file")), "{held:?}");
    assert_eq!(on_disk.get("board", file, "rules"), Some(&old));
    assert_eq!(on_disk.get("gone-uuid", file, "mystery"), Some(&serde_json::json!({"keep": true})));
    let again = on_disk.take(&reopened.project.boards[0], file);
    assert!(again.iter().any(|h| h.contains("Tall") && h.contains("not saved")), "{again:?}");
    assert_eq!(on_disk.get("board", file, "rules"), Some(&old));
    std::fs::write(&set, on_disk.text().unwrap()).unwrap();
    let second = std::fs::read_to_string(&set).unwrap();
    assert!(second.contains("\"mystery\"") && second.contains("\"future\""), "{second}");
    let read = Extra::read(&set).unwrap();
    assert_eq!(read.get("board", file, "rules"), Some(&old));
    let mut board = reopened.project.boards[0].clone();
    let warned = read.put_into(&mut board, file);
    assert!(warned.iter().any(|w| w.contains("`rules`") && w.contains("cannot be read")), "{warned:?}");
    assert_eq!(board.rules.iter().filter(|r| r.name() == "Tall").count(), 1);

    let to_again = c.dir.join("out-again");
    let saved = save_into(&reopened.project, &to.join(file), &reopened.read, &to_again).unwrap();
    assert!(saved.changed.is_empty(), "the second save changes KiCad text: {:?}", saved.changed);
    for ext in ["kicad_pcb", "kicad_pro", "kicad_dru"] {
        let (a, b) = (std::fs::read(to.join("small").with_extension(ext)).unwrap(), std::fs::read(to_again.join("small").with_extension(ext)).unwrap());
        assert_eq!(a, b, "the KiCad {ext} text changed on the second save");
    }
    std::fs::remove_dir_all(&c.dir).unwrap();
}

/// A save keeps an unchanged or unreadable sidecar byte for byte, and keeps unknown header and
/// entry keys when it edits the sidecar.
#[test]
fn save_into_keeps_sidecar_bytes_and_unknown_keys_when_editing() {
    let c = case([Some(PRO), Some(DRU), Some(&four())]);
    let sidecar = c.from.with_extension("ccset");
    let header_only = "{\"format\": \"ccset 1\", \"future\": {\"keep\": true}}\n\n";
    std::fs::write(&sidecar, header_only).unwrap();
    let to = c.dir.join("out");
    let saved = save_into(&c.p, &c.from, &c.read, &to).unwrap();
    assert!(saved.changed.is_empty(), "{:?}", saved.changed);
    assert_eq!(std::fs::read_to_string(to.join("small.ccset")).unwrap(), header_only, "a header-only formatted sidecar changed");
    assert!(saved.warnings.is_empty(), "{:?}", saved.warnings);

    let bare = "{\"format\":\"ccset 1\"}\n";
    std::fs::write(&sidecar, bare).unwrap();
    let to_bare = c.dir.join("out-bare");
    let saved = save_into(&c.p, &c.from, &c.read, &to_bare).unwrap();
    assert!(saved.changed.is_empty(), "{:?}", saved.changed);
    assert!(!to_bare.join("small.ccset").exists(), "a bare canonical header-only sidecar stayed: {:?}", saved.files);
    assert!(saved.warnings.is_empty(), "{:?}", saved.warnings);

    let malformed = "{\"format\":\"ccset 1\"}\n{\"on\":\"board\",\"file\":\"small.kicad_pcb\",\"what\":\"rules\",\"value\":}\n";
    std::fs::write(&sidecar, malformed).unwrap();
    let to_again = c.dir.join("out-again");
    let saved = save_into(&c.p, &c.from, &c.read, &to_again).unwrap();
    assert!(saved.warnings.iter().any(|w| w.contains("small.ccset") && w.contains("kept verbatim") && w.contains("cannot be merged")), "{:?}", saved.warnings);
    assert_eq!(std::fs::read_to_string(to_again.join("small.ccset")).unwrap(), malformed, "a malformed sidecar changed");

    let invalid: &[u8] = b"{\"format\":\"ccset 1\"}\n{\"on\":\"board\",\"file\":\"small.kicad_pcb\",\"what\":\"mystery\",\"value\":\"\xff\"}\n";
    std::fs::write(&sidecar, invalid).unwrap();
    let to_invalid = c.dir.join("out-invalid");
    let saved = save_into(&c.p, &c.from, &c.read, &to_invalid).unwrap();
    assert!(saved.warnings.iter().any(|w| w.contains("small.ccset") && w.contains("not text") && w.contains("kept verbatim") && w.contains("cannot be merged")), "{:?}", saved.warnings);
    assert_eq!(std::fs::read(to_invalid.join("small.ccset")).unwrap(), invalid, "an invalid UTF-8 sidecar changed");
    std::fs::remove_dir_all(&c.dir).unwrap();

    let mut c = case([Some(PRO), Some(DRU), Some(&four())]);
    let mut tall = Rule::new(RuleKind::Height, "Tall", 1);
    tall.set("MAXHEIGHT", "5mm");
    c.board().rules.push(tall);
    let sidecar = c.from.with_extension("ccset");
    let with_unknowns = "{\"format\":\"ccset 1\",\"future\":{\"keep\":true}}\n{\"on\":\"gone-uuid\",\"file\":\"small.kicad_pcb\",\"what\":\"mystery\",\"value\":{\"x\":1},\"note\":\"keep\"}\n";
    std::fs::write(&sidecar, with_unknowns).unwrap();
    let to = c.dir.join("out");
    let saved = save_into(&c.p, &c.from, &c.read, &to).unwrap();
    assert!(saved.changed.iter().any(|f| f == "small.ccset"), "{:?}", saved.changed);
    let written = std::fs::read_to_string(to.join("small.ccset")).unwrap();
    let head: serde_json::Value = serde_json::from_str(written.lines().next().unwrap()).unwrap();
    assert_eq!(head.get("future"), Some(&serde_json::json!({"keep": true})), "an unknown header key was lost: {written}");
    let mystery: serde_json::Value = serde_json::from_str(written.lines().find(|l| l.contains("\"mystery\"")).unwrap()).unwrap();
    assert_eq!(mystery.get("note"), Some(&serde_json::json!("keep")), "an unknown entry key was lost: {written}");
    assert!(written.contains("\"what\":\"rules\""), "the new rule was not saved: {written}");
    std::fs::remove_dir_all(&c.dir).unwrap();
}
