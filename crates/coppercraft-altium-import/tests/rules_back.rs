//! Design rules: import, edit, export over the original, import again. The boards are made up here.

use coppercraft_altium::ole::{Compound, Stream};
use coppercraft_altium::pcb::{PcbDoc, PropRecord, Record, RuleRecord};
use coppercraft_altium_import::writeback::{Report, export, export_new};
use coppercraft_altium_import::{Imported, import};
use coppercraft_model::pcb::Net;
use coppercraft_model::rules::{Rule, RuleKind, query::rename_nets};
use std::path::PathBuf;

const FILE: &str = "Board.PcbDoc";

struct Dir(PathBuf);

impl Dir {
    /// A folder holding a board with a clearance and a width rule, whose batch check covers only those kinds.
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("coppercraft-rules-back-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(d.join("in")).unwrap();
        let mut c = Compound::default();
        c.storages.push("/Design Rule Checker Options6".into());
        let batch = b"|RULESETTOCHECK=0,2\0";
        let data = [&(batch.len() as u32).to_le_bytes(), &batch[..]].concat();
        c.streams.push(Stream { path: "/Design Rule Checker Options6/Data".into(), data });
        let mut doc = PcbDoc::from_compound(c);
        doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NAME", "Top Layer"), ("LAYER1NEXT", "32"), ("LAYER32NAME", "Bottom Layer"), ("LAYER32NEXT", "0")]));
        let common = [("SCOPE1EXPRESSION", "All"), ("SCOPE2EXPRESSION", "All"), ("ENABLED", "TRUE"), ("PRIORITY", "1")];
        // A key we have no meaning for stays as it is.
        let clearance: &[(&str, &str)] = &[("RULEKIND", "Clearance"), ("NAME", "Clearance"), ("UNIQUEID", "AAAAAAAA"), ("GAP", "6mil"), ("SOMETHINGNEW", "7")];
        let width: &[(&str, &str)] = &[("RULEKIND", "Width"), ("NAME", "Width"), ("UNIQUEID", "BBBBBBBB"), ("MINLIMIT", "5mil"), ("MAXLIMIT", "50mil"), ("PREFEREDWIDTH", "8mil")];
        for (code, kv) in [(0u16, clearance), (2, width)] {
            let mut raw = RuleRecord::from_pairs(&[kv, &common].concat()).raw().to_vec();
            raw[..2].copy_from_slice(&code.to_le_bytes());
            doc.rules_mut().push(RuleRecord::from_raw(raw));
        }
        doc.to_compound().write(&d.join("in").join(FILE)).unwrap();
        Dir(d)
    }
    fn source(&self) -> PathBuf {
        self.0.join("in").join(FILE)
    }
    fn export(&self, imp: &Imported, name: &str) -> (Report, PathBuf) {
        let to = self.0.join(name);
        (export(&imp.project, &self.source(), &to).unwrap(), to.join(FILE))
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn rules(imp: &mut Imported) -> &mut Vec<Rule> {
    &mut imp.project.boards[0].rules
}

fn rule<'a>(imp: &'a mut Imported, name: &str) -> &'a mut Rule {
    rules(imp).iter_mut().find(|r| r.name() == name).unwrap_or_else(|| panic!("no rule {name}"))
}

#[test]
fn untouched_rules_are_written_byte_for_byte() {
    let d = Dir::new("same");
    let original = std::fs::read(d.source()).unwrap();
    let mut imp = import(&d.source()).unwrap();
    assert!(rules(&mut imp).len() > 2, "with the disabled rules of the kinds the file has none of");
    for rev in [imp.project.boards[0].imported, 1] {
        // Older imports did not record what the batch check covers, which is no edit.
        imp.project.boards[0].imported = rev;
        let (r, file) = d.export(&imp, "out");
        assert!(r.changed.is_empty() && r.added.is_empty() && r.deleted.is_empty() && r.warnings.is_empty() && r.unwritten.is_empty(), "{r:?}");
        assert!(std::fs::read(file).unwrap() == original);
        rules(&mut imp).iter_mut().for_each(|r| r.remove("DRCCHECK"));
    }
}

#[test]
fn an_edited_rule_changes_its_record_and_comes_back() {
    let d = Dir::new("edit");
    let mut imp = import(&d.source()).unwrap();
    rule(&mut imp, "Clearance").set("GAP", "9mil");
    rule(&mut imp, "Width").set_name("Breite \u{3a9}");
    let (r, file) = d.export(&imp, "out");
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(r.changed.iter().map(|(k, n)| (k.as_str(), *n)).collect::<Vec<_>>(), [("Rules6", 2)]);
    let doc = PcbDoc::read(&file).unwrap();
    let (a, b) = (&doc.rules()[0], &doc.rules()[1]);
    assert_eq!((a.get("GAP").as_deref(), a.get("SOMETHINGNEW").as_deref()), (Some("9mil"), Some("7")));
    assert_eq!((&a.raw()[..2], &b.raw()[..2]), (&[0u8, 0][..], &[2u8, 0][..]));
    let mut back = import(&file).unwrap();
    assert_eq!(rule(&mut back, "Breite \u{3a9}").unique_id(), "BBBBBBBB");
    assert_eq!(rule(&mut back, "Clearance").get("GAP"), Some("9mil"));
    assert_eq!(rules(&mut back).len(), rules(&mut imp).len());
}

#[test]
fn rules_are_added_and_deleted() {
    let d = Dir::new("add");
    let mut imp = import(&d.source()).unwrap();
    rules(&mut imp).retain(|r| r.name() != "Width");
    let mut r = Rule::new(RuleKind::Clearance, "HV", 2);
    r.set("GAP", "40mil");
    rules(&mut imp).push(r);
    let (r, file) = d.export(&imp, "out");
    assert_eq!((r.changed.get("Rules6"), r.added.get("Rules6"), r.deleted.get("Rules6")), (None, Some(&1), Some(&1)));
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let doc = PcbDoc::read(&file).unwrap();
    assert_eq!(doc.rules().iter().filter_map(|r| r.get("NAME")).collect::<Vec<_>>(), ["Clearance", "HV"]);
    assert_eq!(doc.rules()[0], PcbDoc::read(&d.source()).unwrap().rules()[0]);
    assert!(doc.rules()[1].get("UNIQUEID").is_some_and(|u| u.len() == 8));
    assert_eq!(rule(&mut import(&file).unwrap(), "HV").get("GAP"), Some("40mil"));
}

/// A rule made here for one object has no second scope. Altium's files say `All` there, so that is
/// written for it, over an original and in a new file; the file's own rules stay as they are.
#[test]
fn a_rule_made_here_has_all_for_a_scope_it_does_not_give() {
    let d = Dir::new("scopes");
    let mut doc = PcbDoc::read(&d.source()).unwrap();
    doc.rules_mut()[1].set("SCOPE2EXPRESSION", "");
    doc.to_compound().write(&d.source()).unwrap();
    let mut imp = import(&d.source()).unwrap();
    rules(&mut imp).push(Rule::new(RuleKind::SolderMaskExpansion, "Mask", 1));
    let mut own = Rule::new(RuleKind::Clearance, "Own", 2);
    own.set_scope2("IsVia");
    rules(&mut imp).push(own);
    let scopes = |file: &PathBuf| {
        let doc = PcbDoc::read(file).unwrap();
        doc.rules().iter().map(|r| ["NAME", "SCOPE1EXPRESSION", "SCOPE2EXPRESSION"].map(|k| r.get(k).unwrap())).collect::<Vec<_>>()
    };
    let (r, file) = d.export(&imp, "over");
    assert_eq!((r.added.get("Rules6"), r.changed.get("Rules6")), (Some(&2), None));
    let written = PcbDoc::read(&file).unwrap();
    assert_eq!(written.rules()[..2], doc.rules()[..2]);
    assert_eq!(scopes(&file)[1..], [["Width", "All", ""], ["Mask", "All", "All"], ["Own", "All", "IsVia"]]);

    // The board still has it empty: over a file that says `All`, that is not an edit.
    let r = export(&imp.project, &file, &d.0.join("again")).unwrap();
    let again = d.0.join("again").join(FILE);
    assert!(r.added.is_empty() && r.deleted.is_empty(), "{r:?}");
    assert_eq!(scopes(&again), scopes(&file));

    let new = d.0.join("new");
    export_new(&imp.project, &new).unwrap();
    let file = std::fs::read_dir(&new).unwrap().map(|f| f.unwrap().path()).find(|f| f.extension().is_some_and(|e| e == "PcbDoc")).unwrap();
    let mut all: Vec<_> = scopes(&file).into_iter().filter(|[name, _, _]| !name.ends_with("_NotInAltium")).collect();
    all.sort();
    assert_eq!(all[..], [["Clearance", "All", "All"], ["Mask", "All", "All"], ["Own", "All", "IsVia"], ["Width", "All", "All"]], "{all:?}");
}

/// Rules deleted here leave gaps in the priorities of those the file keeps. New ones come after
/// them all the same, in their own order, and with no gap of their own.
#[test]
fn a_new_rule_stays_below_the_rules_it_was_below() {
    let d = Dir::new("gaps");
    let mut doc = PcbDoc::read(&d.source()).unwrap();
    for (name, id, priority) in [("C2", "CCCCCCC2", "2"), ("C3", "CCCCCCC3", "3"), ("C4", "CCCCCCC4", "4")] {
        let mut r = doc.rules()[0].clone();
        [("NAME", name), ("UNIQUEID", id), ("PRIORITY", priority)].into_iter().for_each(|(k, v)| r.set(k, v));
        doc.rules_mut().push(r);
    }
    doc.to_compound().write(&d.source()).unwrap();
    let new = |kind: RuleKind, name: &str, priority| Rule::new(kind, name, priority);
    let order = |imp: &mut Imported, kind: RuleKind| {
        let mut v: Vec<_> = rules(imp).iter().filter(|r| r.kind() == kind && !r.name().ends_with("_NotInAltium")).map(|r| (r.priority(), r.name().to_string())).collect();
        v.sort_by_key(|r| r.0);
        v
    };
    let named = |v: &[(i64, &str)]| v.iter().map(|(p, n)| (*p, n.to_string())).collect::<Vec<_>>();

    let mut imp = import(&d.source()).unwrap();
    let (_, file) = d.export(&imp, "same");
    assert!(std::fs::read(file).unwrap() == std::fs::read(d.source()).unwrap());
    rules(&mut imp).retain(|r| !["Clearance", "C2"].contains(&r.name()));
    // The last in the list is not the last in rank.
    rules(&mut imp).extend([new(RuleKind::Clearance, "Rest", 90), new(RuleKind::Clearance, "New", 5)]);
    // The file has no rule of this kind: the import's own disabled one is not written, so it does not count.
    rules(&mut imp).push(new(RuleKind::PolygonConnect, "Poly", 95));
    let (r, file) = d.export(&imp, "out");
    assert_eq!((r.added.get("Rules6"), r.deleted.get("Rules6"), r.changed.get("Rules6")), (Some(&3), Some(&2), None));
    let mut back = import(&file).unwrap();
    assert_eq!(order(&mut back, RuleKind::Clearance), named(&[(3, "C3"), (4, "C4"), (5, "New"), (6, "Rest")]));
    assert_eq!(order(&mut back, RuleKind::PolygonConnect), named(&[(1, "Poly")]));
}

#[test]
fn an_edited_rule_the_import_had_added_is_written() {
    let d = Dir::new("filler");
    let mut imp = import(&d.source()).unwrap();
    let name = rules(&mut imp).iter().find(|r| r.name().ends_with("_NotInAltium") && r.kind().rules6_code().is_some()).unwrap().name().to_string();
    // Still disabled: the edit is kept all the same.
    rule(&mut imp, &name).set_comment("Ask the fab");
    let (r, file) = d.export(&imp, "out");
    assert_eq!((r.added.get("Rules6"), r.unwritten.len()), (Some(&1), 0), "{:?}", r.warnings);
    let mut back = import(&file).unwrap();
    let back = rule(&mut back, &name);
    assert_eq!((back.comment(), back.priority()), ("Ask the fab", 1), "the only rule of its kind");
}

/// The rules the import adds are not the design's: a new file has them only once they were edited.
#[test]
fn a_new_file_has_only_the_rules_of_the_design() {
    let d = Dir::new("filler-new");
    let mut imp = import(&d.source()).unwrap();
    let before = rules(&mut imp).clone();
    let added: Vec<String> = before.iter().map(|r| r.name().to_string()).filter(|n| n.ends_with("_NotInAltium")).collect();
    assert!(added.len() > 1);
    rule(&mut imp, &added[0]).set_enabled(true);
    let to = d.0.join("new");
    export_new(&imp.project, &to).unwrap();
    let doc = PcbDoc::from_bytes(&std::fs::read(to.join(FILE)).unwrap()).unwrap();
    let names: Vec<String> = doc.rules().iter().map(|r| r.get("NAME").unwrap()).filter(|n| n.ends_with("_NotInAltium")).collect();
    assert_eq!(names, added[..1]);
    // Read again, the other kinds are still off.
    let mut back = import(&to.join(FILE)).unwrap();
    for name in &added {
        assert_eq!(rule(&mut back, name).enabled(), *name == added[0], "{name}");
    }
}

#[test]
fn a_rule_edit_the_file_cannot_hold_is_named() {
    let d = Dir::new("named");
    let original = std::fs::read(d.source()).unwrap();
    let mut imp = import(&d.source()).unwrap();
    rule(&mut imp, "Clearance").set("DRCCHECK", "FALSE");
    rule(&mut imp, "Width").set("IMPEDANCEPROFILE", "50R");
    let (r, file) = d.export(&imp, "out");
    assert_eq!(r.unwritten.iter().map(|u| (u.file.as_str(), u.object.as_str())).collect::<Vec<_>>(), [(FILE, "Clearance"), (FILE, "Width")]);
    assert!(r.warnings.len() == 1 && r.warnings[0].contains("Clearance") && r.warnings[0].contains("50R"), "{:?}", r.warnings);
    assert!(std::fs::read(file).unwrap() == original);
}

#[test]
fn a_component_boundary_check_is_reported_and_not_written() {
    let d = Dir::new("boundary");
    let mut imp = import(&d.source()).unwrap();
    let mut r = Rule::new(RuleKind::ComponentClearance, "Parts", 1);
    const OURS: [&str; 5] = ["CC_BOUNDARYCHECK", "MINIMUMENTRIES", "OVERPOUR", "CHECKBODIES", "DRCCHECK"];
    OURS.iter().for_each(|k| r.set(k, if *k == "DRCCHECK" { "FALSE" } else { "TRUE" }));
    rules(&mut imp).push(r);
    let (r, file) = d.export(&imp, "out");
    assert_eq!(r.added.get("Rules6"), Some(&1));
    assert!(r.unwritten.iter().any(|u| u.object == "Parts" && u.what.contains("component boundary")), "{:?}", r.unwritten);
    let clean = |doc: &PcbDoc| doc.rules().iter().all(|r| OURS.iter().all(|k| r.get(k).is_none()));
    assert!(clean(&PcbDoc::read(&file).unwrap()));
    // The same for a file written from nothing.
    let to = d.0.join("new");
    std::fs::create_dir_all(&to).unwrap();
    let r = export_new(&imp.project, &to).unwrap();
    assert!(r.unwritten.iter().any(|u| u.object == "Parts" && u.what.contains("component boundary")), "{:?}", r.unwritten);
    let pcb = std::fs::read_dir(&to).unwrap().map(|e| e.unwrap().path()).find(|p| p.extension().is_some_and(|e| e == "PcbDoc")).unwrap();
    let doc = PcbDoc::read(&pcb).unwrap();
    assert!(doc.rules().iter().any(|r| r.get("NAME").as_deref() == Some("Parts")));
    assert!(clean(&doc));
    assert!(r.unwritten.iter().any(|u| u.object == "Parts" && u.what.contains("batch check")), "{:?}", r.unwritten);
}

/// The warnings about nets that are not on the board.
fn astray(r: &Report) -> Vec<&String> {
    r.warnings.iter().filter(|w| w.contains("not on the board")).collect()
}

#[test]
fn a_rule_for_a_net_the_board_does_not_have_is_warned_of() {
    let d = Dir::new("missing-net");
    let mut imp = import(&d.source()).unwrap();
    imp.project.boards[0].nets.push(Net { name: "VCC".into() });
    rule(&mut imp, "Width").set_scope1("InNet('vcc') or InNet('Gone')");
    let mut r = Rule::new(RuleKind::Clearance, "HV", 2);
    r.set_scope2("InNet('Mains')");
    rules(&mut imp).push(r);
    let (r, file) = d.export(&imp, "out");
    let w = astray(&r);
    assert!(w.len() == 2 && w[0].contains("Width") && w[0].contains("Gone") && w[1].contains("HV") && w[1].contains("Mains"), "{:?}", r.warnings);
    // The scope is written as the user left it.
    let mut back = import(&file).unwrap();
    assert_eq!(rule(&mut back, "Width").scope1(), "InNet('vcc') or InNet('Gone')");
    // Once in the original, an unedited scope is not news.
    let again = export(&back.project, &file, &d.0.join("again")).unwrap();
    assert!(again.warnings.is_empty(), "{:?}", again.warnings);
}

#[test]
fn a_rule_that_followed_a_renamed_net_is_not_warned_of() {
    let d = Dir::new("renamed-net");
    let mut doc = PcbDoc::read(&d.source()).unwrap();
    doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", "VCC")]));
    doc.rules_mut()[1].set("SCOPE1EXPRESSION", "InNet('VCC')");
    doc.to_compound().write(&d.source()).unwrap();
    let mut imp = import(&d.source()).unwrap();
    // Update PCB gives the pads the new net and renames it in the rules; the file keeps the old one.
    imp.project.boards[0].nets.push(Net { name: "3V3".into() });
    let scope = rename_nets(rule(&mut imp, "Width").scope1(), |n| (n == "VCC").then(|| "3V3".into())).unwrap();
    rule(&mut imp, "Width").set_scope1(&scope);
    let (r, file) = d.export(&imp, "out");
    assert!(astray(&r).is_empty(), "{:?}", r.warnings);
    assert_eq!(rule(&mut import(&file).unwrap(), "Width").scope1(), "InNet('3V3')");
}

#[test]
fn a_rule_left_under_the_old_name_of_a_renamed_net_follows_it() {
    let d = Dir::new("left-behind");
    let mut doc = PcbDoc::read(&d.source()).unwrap();
    ["VCC", "GND"].iter().for_each(|n| doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", *n)])));
    doc.rules_mut()[0].set("SCOPE1EXPRESSION", "InNet('VCC')");
    doc.rules_mut()[1].set("SCOPE1EXPRESSION", "InNet('VCC')");
    doc.to_compound().write(&d.source()).unwrap();
    let mut imp = import(&d.source()).unwrap();
    imp.project.boards[0].nets.iter_mut().find(|n| n.name == "VCC").unwrap().name = "3V3".into();
    // Another edit of the rule does not bring the old name back; a scope edited by hand is kept.
    rule(&mut imp, "Clearance").set("GAP", "9mil");
    rule(&mut imp, "Width").set_scope1("InNet('GND')");
    let (r, file) = d.export(&imp, "out");
    assert!(astray(&r).is_empty(), "{:?}", r.warnings);
    let mut back = import(&file).unwrap();
    assert_eq!(rule(&mut back, "Clearance").scope1(), "InNet('3V3')");
    assert_eq!(rule(&mut back, "Clearance").get("GAP"), Some("9mil"));
    assert_eq!(rule(&mut back, "Width").scope1(), "InNet('GND')");
    // Edited by hand to name the net that is gone: written as it is, and told.
    rule(&mut imp, "Width").set_scope1("InNet('VCC') and IsVia");
    let (r, file) = d.export(&imp, "typed");
    assert!(astray(&r).len() == 1 && astray(&r)[0].contains("Width") && astray(&r)[0].contains("VCC"), "{:?}", r.warnings);
    assert_eq!(rule(&mut import(&file).unwrap(), "Width").scope1(), "InNet('VCC') and IsVia");
}

/// Give the file of `d` an impedance profile of Altium's, which the rule Width follows.
fn follow_a_profile(d: &Dir) {
    let mut doc = PcbDoc::read(&d.source()).unwrap();
    let board = &mut doc.board_records_mut()[0];
    for (k, v) in [("LAYER1DIELHEIGHT", "8mil"), ("LAYER1DIELCONST", "4.3"), ("V9_IMPEDANCEPROFILE0_ID", ALTIUM_ID), ("V9_IMPEDANCEPROFILE0_NAME", "50R"), ("V9_IMPEDANCEPROFILE0_IMPEDANCE", "50.000000"), ("V9_IMPEDANCEPROFILE0_ISDIFFPAIR", "FALSE")] {
        board.set(k, v);
    }
    let width = &mut doc.rules_mut()[1];
    for (k, v) in [("IMPEDANCEPROFILEDRIVEN", "TRUE"), ("IMPEDANCEPROFILEID", ALTIUM_ID), ("IMPEDANCEPROFILEVALUE", "50.000000")] {
        width.set(k, v);
    }
    doc.to_compound().write(&d.source()).unwrap();
}

const ALTIUM_ID: &str = "{BDEF7C71-D2E7-4D47-A912-49F6A8C457FD}";

#[test]
fn impedance_sizes_for_a_changed_stack_are_named_and_altiums_id_is_kept() {
    use coppercraft_model::impedance::{BASIS, Source, sources};
    let d = Dir::new("impedance");
    follow_a_profile(&d);
    let original = std::fs::read(d.source()).unwrap();
    let mut imp = import(&d.source()).unwrap();
    assert_eq!(rule(&mut imp, "Width").get("IMPEDANCEPROFILE"), Some("50R"));
    assert!(rule(&mut imp, "Width").get(BASIS).is_some());
    let (r, file) = d.export(&imp, "same");
    assert!(r.unwritten.is_empty() && r.warnings.is_empty(), "{r:?}");
    assert!(std::fs::read(file).unwrap() == original);

    let stack = &mut imp.project.boards[0].stack;
    stack.layers.iter_mut().find(|l| l.dielectric_constant.is_some()).unwrap().thickness *= 3;
    let b = &imp.project.boards[0];
    let r = b.rules.iter().find(|r| r.name() == "Width").unwrap();
    assert!(sources(r, &b.stack, &b.impedance).iter().all(|(_, s)| matches!(s, Source::Ours(..))));
    let named = |r: &Report| r.unwritten.iter().any(|u| u.object == "Width" && u.what.contains("impedance sizes") && u.what.contains("Top Layer"));
    let (r, file) = d.export(&imp, "thick");
    assert!(named(&r), "{r:?}");
    let doc = PcbDoc::read(&file).unwrap();
    assert_eq!(doc.rules()[1], PcbDoc::read(&d.source()).unwrap().rules()[1], "Altium's own record of the rule stays");
    // A file written from nothing says so too, and never holds our key.
    let to = d.0.join("new");
    std::fs::create_dir_all(&to).unwrap();
    assert!(named(&export_new(&imp.project, &to).unwrap()));
    let pcb = std::fs::read_dir(&to).unwrap().map(|e| e.unwrap().path()).find(|p| p.extension().is_some_and(|e| e == "PcbDoc")).unwrap();
    assert!(PcbDoc::read(&pcb).unwrap().rules().iter().all(|r| r.get(BASIS).is_none()));
}

/// Newer files give a connect rule values for pads and vias apart. Those are written back as they
/// were, over the original and into a new file, and an edit of one leaves the others.
#[test]
fn connect_values_for_pads_and_vias_apart_come_back() {
    let d = Dir::new("apart");
    let plane = [("PAD.PLANECONNECTSTYLE", "Relief"), ("PAD.RELIEFCONDUCTORWIDTH", "15mil"), ("PAD.RELIEFENTRIES", "2"), ("PAD.RELIEFAIRGAP", "11mil"), ("PAD.RELIEFEXPANSION", "12mil"), ("VIA.PLANECONNECTSTYLE", "Direct"), ("VIA.RELIEFCONDUCTORWIDTH", "9mil"), ("VIA.RELIEFENTRIES", "4"), ("VIA.RELIEFAIRGAP", "8mil"), ("VIA.RELIEFEXPANSION", "7mil")];
    let polygon = [("THPAD.CONNECTSTYLE", "Relief"), ("THPAD.AIRGAPWIDTH", "9mil"), ("SMDPAD.CONNECTSTYLE", "Direct"), ("SMDPAD.RELIEFENTRIES", "2"), ("VIA.CONNECTSTYLE", "NoConnect"), ("VIA.RELIEFCONDUCTORWIDTH", "13mil")];
    let mut doc = PcbDoc::read(&d.source()).unwrap();
    for (code, kind, name, values) in [(6u16, "PlaneConnect", "Planes", &plane[..]), (20, "PolygonConnect", "Polygons", &polygon[..])] {
        assert_eq!(RuleKind::parse(kind).rules6_code(), Some(code));
        let common = [("RULEKIND", kind), ("NAME", name), ("UNIQUEID", &name[..6]), ("SCOPE1EXPRESSION", "All"), ("SCOPE2EXPRESSION", "All"), ("ENABLED", "TRUE"), ("PRIORITY", "1")];
        let mut raw = RuleRecord::from_pairs(&[&common, values].concat()).raw().to_vec();
        raw[..2].copy_from_slice(&code.to_le_bytes());
        doc.rules_mut().push(RuleRecord::from_raw(raw));
    }
    doc.to_compound().write(&d.source()).unwrap();
    let mut imp = import(&d.source()).unwrap();
    rule(&mut imp, "Planes").set("VIA.RELIEFAIRGAP", "10mil");
    rule(&mut imp, "Polygons").set("THPAD.AIRGAPWIDTH", "10mil");
    let to = d.0.join("new");
    export_new(&imp.project, &to).unwrap();
    for file in [d.export(&imp, "out").1, to.join(FILE)] {
        let doc = PcbDoc::read(&file).unwrap();
        for (name, values, edited) in [("Planes", &plane[..], "VIA.RELIEFAIRGAP"), ("Polygons", &polygon[..], "THPAD.AIRGAPWIDTH")] {
            let r = doc.rules().iter().find(|r| r.get("NAME").as_deref() == Some(name)).unwrap();
            for (k, v) in values {
                assert_eq!(r.get(k).as_deref(), Some(if *k == edited { "10mil" } else { v }), "{name} {k} in {}", file.display());
            }
            for k in ["PLANECONNECTSTYLE", "CONNECTSTYLE", "RELIEFENTRIES"] {
                assert_eq!(r.get(k), None, "{name}: no value for all is made up");
            }
        }
    }
}

/// Altium numbered every rule again, last in the file first, for boards of 76 and 84 rules whose last one
/// had that number for its priority. The file has each kind numbered 1, 2, 3 and its first rule
/// last, so the same rule wins either way.
#[test]
fn a_new_file_numbers_the_rules_of_each_kind_from_one_and_has_the_first_last() {
    let d = Dir::new("order");
    let mut imp = import(&d.source()).unwrap();
    let all = rules(&mut imp);
    all.retain(|r| r.kind() != RuleKind::PolygonConnect);
    // The priorities have gaps and two alike, of which the first in the list wins.
    for (name, priority) in [("Poly_VCC", 1), ("Poly_GND", 3), ("Poly_GND2", 3), ("Poly_All", 80)] {
        all.push(Rule::new(RuleKind::PolygonConnect, name, priority));
    }
    let to = d.0.join("new");
    export_new(&imp.project, &to).unwrap();
    let file = std::fs::read_dir(&to).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "PcbDoc")).unwrap();
    let doc = PcbDoc::read(&file).unwrap();
    let mut kinds: std::collections::BTreeMap<String, Vec<(i64, String)>> = Default::default();
    for r in doc.rules() {
        kinds.entry(r.get("RULEKIND").unwrap()).or_default().push((r.get("PRIORITY").unwrap().parse().unwrap(), r.get("NAME").unwrap()));
    }
    for (kind, found) in &kinds {
        let numbers: Vec<i64> = found.iter().map(|f| f.0).collect();
        assert_eq!(numbers, (1..=numbers.len() as i64).rev().collect::<Vec<_>>(), "{kind}");
    }
    let names: Vec<&str> = kinds["PolygonConnect"].iter().rev().map(|f| f.1.as_str()).collect();
    assert_eq!(names, ["Poly_VCC", "Poly_GND", "Poly_GND2", "Poly_All"]);
}
