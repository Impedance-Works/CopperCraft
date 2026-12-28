//! git with Coppercraft's merge driver: two branches moving neighbouring components (one line
//! apart in the .ccpcb, which plain git calls a conflict) merge cleanly, and what each branch
//! adds keeps its nets and its sheets.

use coppercraft_engine::Session;
use coppercraft_model::pcb;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).current_dir(dir).output().unwrap()
}

fn open(file: &Path) -> Session {
    let mut s = coppercraft_engine::session();
    s.run("project.open", json!({"path": file})).unwrap();
    s
}

fn nudge(s: &mut Session, designator: &str, dx: i64) {
    let c = s.project.boards[0].components.iter().find(|c| c.designator == designator).unwrap();
    let (x, y) = (c.placement.at.x + dx, c.placement.at.y);
    s.run("pcb.component.place", json!({"board": 0, "designator": designator, "at": [x, y]})).unwrap();
}

fn x_of(s: &Session, designator: &str) -> i64 {
    s.project.boards[0].components.iter().find(|c| c.designator == designator).unwrap().placement.at.x
}

/// The LED board saved and committed in a new repository whose merge driver is this build's
/// binary (the app finds the one beside itself). None when git is not installed.
fn led_repo(tag: &str) -> Option<(PathBuf, PathBuf, String, Session)> {
    if Command::new("git").arg("--version").output().is_err() {
        return None;
    }
    let dir = std::env::temp_dir().join(format!("coppercraft-cli-merge-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("LED Board.ccprj");
    let script: Value = serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap();
    let mut s = coppercraft_engine::session();
    s.run_script(&script).unwrap();
    s.run("project.save", json!({"path": file})).unwrap();
    assert!(std::fs::read_to_string(dir.join(".gitattributes")).unwrap().contains("*.ccpcb merge=coppercraft"));
    let driver = format!("'{}' merge-driver %O %A %B", env!("CARGO_BIN_EXE_coppercraft-cli"));
    assert!(git(&dir, &["config", "merge.coppercraft.driver", &driver]).status.success());
    s.run("vcs.commit", json!({"message": "LED board"})).unwrap();
    let base = String::from_utf8(git(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]).stdout).unwrap().trim().to_string();
    Some((dir, file, base, s))
}

fn checkout(dir: &Path, args: &[&str]) {
    let o = git(dir, &[&["checkout", "-q"], args].concat());
    assert!(o.status.success(), "checkout {args:?}: {}", String::from_utf8_lossy(&o.stderr));
}

/// `git merge branch`, settling conflicts one way when `prefer` is given (as vcs.pull does).
fn merge(dir: &Path, branch: &str, prefer: Option<&str>) -> std::process::Output {
    let mut c = Command::new("git");
    c.args(["-c", "user.name=t", "-c", "user.email=t@t", "merge", "--no-edit", branch]).current_dir(dir);
    if let Some(p) = prefer {
        c.env("COPPERCRAFT_MERGE_PREFER", p);
    }
    c.output().unwrap()
}

fn said(o: &std::process::Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

/// The net each piece of copper is on, by name: tracks and vias by their shape, pads as `R1.2`.
fn copper(s: &Session) -> BTreeMap<String, String> {
    let b = &s.project.boards[0];
    let name = |n: Option<pcb::NetId>| n.map(|n| b.net_name(n).unwrap_or("(a net the board does not have)").to_string()).unwrap_or_default();
    let mut out = BTreeMap::new();
    for i in b.items.iter() {
        out.insert(serde_json::to_string(&i.kind).unwrap(), name(i.net));
    }
    for c in b.components.iter() {
        for i in &c.footprint.items {
            if let pcb::Kind::Pad(p) = &i.kind {
                out.insert(format!("{}.{}", c.designator, p.name), name(p.net.or(i.net)));
            }
        }
    }
    out
}

fn track(s: &mut Session, net: &str, y_mm: i64) {
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["2mm", format!("{y_mm}mm")], ["6mm", format!("{y_mm}mm")]], "width": "0.2mm", "net": net})).unwrap();
}

fn netlist(s: &mut Session) -> Value {
    s.run("design.netlist", json!({})).unwrap()
}

/// Issue 679.1: both branches add a net and copper on it. Nets are numbered by their place in
/// the file, so each side's new copper holds the same number for a different net.
#[test]
fn two_branches_each_adding_a_net_keep_their_copper_on_it() {
    let Some((dir, file, base, mut s)) = led_repo("nets") else {
        coppercraft_skips::skip("two_branches_each_adding_a_net_keep_their_copper_on_it", "git");
        return;
    };
    let schematic = netlist(&mut s);
    let mut want = copper(&s);

    checkout(&dir, &["-b", "a"]);
    let mut a = open(&file);
    a.run("pcb.design.netlist.edit_nets", json!({"board": 0, "add": ["SENSE_A"]})).unwrap();
    track(&mut a, "SENSE_A", 13);
    a.run("vcs.commit", json!({"message": "SENSE_A"})).unwrap();
    want.extend(copper(&a));

    checkout(&dir, &[&base]);
    let mut b = open(&file);
    b.run("pcb.design.netlist.edit_nets", json!({"board": 0, "add": ["SENSE_B"]})).unwrap();
    track(&mut b, "SENSE_B", 14);
    b.run("vcs.commit", json!({"message": "SENSE_B"})).unwrap();
    want.extend(copper(&b));

    let m = merge(&dir, "a", None);
    assert!(m.status.success(), "merge: {}", said(&m));
    let mut merged = open(&file);
    assert_eq!(copper(&merged), want, "every piece of copper is on the net its branch put it on");
    let names: Vec<&str> = merged.project.boards[0].nets.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names.iter().filter(|n| n.starts_with("SENSE_")).count(), 2, "{names:?}");
    assert_eq!(netlist(&mut merged), schematic);
    assert!(git(&dir, &["status", "--porcelain"]).stdout.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue 679.1: one branch deletes a net, which moves every later net up one place; the other
/// adds copper on a later net. The new copper stays on the net it was drawn on.
#[test]
fn a_net_removed_on_one_branch_does_not_move_the_other_branchs_copper() {
    let Some((dir, file, base, s)) = led_repo("net-removed") else {
        coppercraft_skips::skip("a_net_removed_on_one_branch_does_not_move_the_other_branchs_copper", "git");
        return;
    };
    let nets: Vec<String> = s.project.boards[0].nets.iter().map(|n| n.name.clone()).collect();
    assert!(nets.len() >= 2, "{nets:?}");
    let (first, last) = (nets[0].clone(), nets[nets.len() - 1].clone());

    checkout(&dir, &["-b", "a"]);
    let mut a = open(&file);
    a.run("pcb.design.netlist.edit_nets", json!({"board": 0, "delete": [first]})).unwrap();
    a.run("vcs.commit", json!({"message": "Delete the first net"})).unwrap();
    let mut want = copper(&a);

    checkout(&dir, &[&base]);
    let mut b = open(&file);
    track(&mut b, &last, 13);
    b.run("vcs.commit", json!({"message": "More copper on the last net"})).unwrap();
    let added: BTreeMap<String, String> = copper(&b).into_iter().filter(|(k, _)| !want.contains_key(k)).collect();
    assert_eq!(added.values().collect::<Vec<_>>(), [&last]);
    want.extend(added);

    let m = merge(&dir, "a", None);
    assert!(m.status.success(), "merge: {}", said(&m));
    let merged = open(&file);
    assert_eq!(copper(&merged), want);
    assert!(merged.project.boards[0].net(&first).is_none(), "the deleted net stays deleted");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A sheet with one resistor between two labelled nets.
fn add_sheet(s: &mut Session, name: &str, designator: &str) {
    let sheet = s.project.sheets.len();
    s.run("sch.sheet.add", json!({"name": name})).unwrap();
    s.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": ["2000mil", "2000mil"], "designator": designator})).unwrap();
    for (x0, x1, net) in [(1800, 1500, "IN"), (2200, 2500, "OUT")] {
        s.run("sch.place.wire", json!({"sheet": sheet, "points": [[format!("{x0}mil"), "2000mil"], [format!("{x1}mil"), "2000mil"]]})).unwrap();
        s.run("sch.place.net_label", json!({"sheet": sheet, "at": [format!("{x1}mil"), "2000mil"], "text": format!("{name}_{net}")})).unwrap();
    }
}

fn net_names(netlist: &Value) -> BTreeSet<String> {
    netlist["nets"].as_array().unwrap().iter().map(|n| format!("{} {}", n["name"], n["pins"])).collect()
}

/// Issue 679.2: each branch adds a sheet. Both get the project's next id, so their lines in the
/// .ccprj collide; whichever way conflicts are settled, both sheets stay in the project.
#[test]
fn two_branches_each_adding_a_sheet_keep_both() {
    for prefer in [None, Some("ours"), Some("theirs")] {
        let Some((dir, file, base, _)) = led_repo(&format!("sheets-{}", prefer.unwrap_or("none"))) else {
            coppercraft_skips::skip("two_branches_each_adding_a_sheet_keep_both", "git");
            return;
        };
        checkout(&dir, &["-b", "a"]);
        let mut a = open(&file);
        add_sheet(&mut a, "Power", "R10");
        a.run("vcs.commit", json!({"message": "Power sheet"})).unwrap();
        let mut want = net_names(&netlist(&mut a));

        checkout(&dir, &[&base]);
        let mut b = open(&file);
        add_sheet(&mut b, "Sensor", "R20");
        b.run("vcs.commit", json!({"message": "Sensor sheet"})).unwrap();
        want.extend(net_names(&netlist(&mut b)));
        assert!(want.iter().any(|n| n.contains("Power_IN")) && want.iter().any(|n| n.contains("Sensor_OUT")), "{want:?}");

        let m = merge(&dir, "a", prefer);
        assert!(m.status.success(), "merge preferring {prefer:?}: {}", said(&m));
        let mut merged = open(&file);
        let mut sheets: Vec<&str> = merged.project.sheets.iter().map(|s| s.name.as_str()).collect();
        sheets.sort_unstable();
        assert_eq!(sheets, ["Main", "Power", "Sensor"], "preferring {prefer:?}");
        assert_eq!(net_names(&netlist(&mut merged)), want, "preferring {prefer:?}");
        // No two objects of the merged project share an id, so each can be told apart.
        let ids: Vec<u64> = merged.project.sheets.iter().flat_map(|s| std::iter::once(s.id.0).chain(s.items.iter().map(|i| i.id.0))).collect();
        assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len(), "preferring {prefer:?}");
        // Saving again keeps it that way and loses nothing.
        merged.run("project.save", json!({})).unwrap();
        assert_eq!(net_names(&netlist(&mut open(&file))), want);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Two different sheets saved under one file name cannot both live in that file: the merge stops
/// and says how to go on, whichever side is preferred.
#[test]
fn two_branches_adding_a_sheet_of_the_same_name_are_told_to_rename_one() {
    for prefer in [None, Some("theirs")] {
        let Some((dir, file, base, _)) = led_repo(&format!("same-sheet-{}", prefer.unwrap_or("none"))) else {
            coppercraft_skips::skip("two_branches_adding_a_sheet_of_the_same_name_are_told_to_rename_one", "git");
            return;
        };
        checkout(&dir, &["-b", "a"]);
        let mut a = open(&file);
        add_sheet(&mut a, "Power", "R10");
        a.run("vcs.commit", json!({"message": "Power sheet"})).unwrap();
        checkout(&dir, &[&base]);
        let mut b = open(&file);
        add_sheet(&mut b, "Power", "R20");
        b.run("sch.place.wire", json!({"sheet": 1, "points": [["3000mil", "3000mil"], ["3500mil", "3000mil"]]})).unwrap();
        b.run("vcs.commit", json!({"message": "Another Power sheet"})).unwrap();
        let ours = std::fs::read_to_string(dir.join("Power.ccsch")).unwrap();

        let m = merge(&dir, "a", prefer);
        assert!(!m.status.success(), "preferring {prefer:?}: two sheets were folded into one file");
        assert!(said(&m).contains("rename"), "{}", said(&m));
        assert_eq!(std::fs::read_to_string(dir.join("Power.ccsch")).unwrap(), ours, "our sheet is left as it was");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Issue 679.3: a through-hole part has one removed-pad line per pad, all under the part's id.
#[test]
fn removed_pad_shapes_of_both_branches_survive() {
    let Some((dir, file, base, mut s)) = led_repo("stripped") else {
        coppercraft_skips::skip("removed_pad_shapes_of_both_branches_survive", "git");
        return;
    };
    s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
    s.run("vcs.commit", json!({"message": "Four layers"})).unwrap();
    let stripped = |s: &Session| -> BTreeSet<String> { s.project.boards[0].stripped.iter().map(|x| serde_json::to_string(x).unwrap()).collect() };
    let j1 = s.project.boards[0].components.iter().find(|c| c.designator == "J1").unwrap().id.0;
    let via = s.project.boards[0].items.iter().find(|i| matches!(i.kind, pcb::Kind::Via(_))).unwrap().id.0;

    checkout(&dir, &["-b", "a"]);
    let mut a = open(&file);
    a.run("pcb.tools.remove_unused_pad_shapes", json!({"board": 0, "items": [j1]})).unwrap();
    a.run("vcs.commit", json!({"message": "J1 inner pads"})).unwrap();
    let mut want = stripped(&a);
    assert_eq!(want.len(), 2, "one entry per pad of J1: {want:?}");

    checkout(&dir, &[&base]);
    let mut b = open(&file);
    b.run("pcb.tools.remove_unused_pad_shapes", json!({"board": 0, "items": [via]})).unwrap();
    b.run("vcs.commit", json!({"message": "Via inner pads"})).unwrap();
    want.extend(stripped(&b));
    assert_eq!(want.len(), 3);

    let m = merge(&dir, "a", None);
    assert!(m.status.success(), "merge: {}", said(&m));
    assert_eq!(stripped(&open(&file)), want);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn neighbouring_components_merge_with_the_driver() {
    let Some((dir, file, base, s)) = led_repo("neighbours") else {
        coppercraft_skips::skip("neighbouring_components_merge_with_the_driver", "git");
        return;
    };

    // C1 and D1 are on neighbouring lines (the board takes parts in designator order).
    let pcb = std::fs::read_to_string(dir.join("LED Board.ccpcb")).unwrap();
    let line = |d: &str| pcb.lines().position(|l| l.starts_with("{\"component\":") && l.contains(&format!("\"designator\":\"{d}\""))).unwrap();
    assert_eq!(line("D1"), line("C1") + 1);
    let (c1, d1) = (x_of(&s, "C1"), x_of(&s, "D1"));

    assert!(git(&dir, &["checkout", "-q", "-b", "move-c1"]).status.success());
    let mut a = open(&file);
    nudge(&mut a, "C1", 1_000_000);
    a.run("vcs.commit", json!({"message": "Move C1"})).unwrap();

    assert!(git(&dir, &["checkout", "-q", &base]).status.success());
    let mut b = open(&file);
    nudge(&mut b, "D1", -2_000_000);
    b.run("vcs.commit", json!({"message": "Move D1"})).unwrap();

    let m = git(&dir, &["merge", "--no-edit", "move-c1"]);
    assert!(m.status.success(), "merge: {}{}", String::from_utf8_lossy(&m.stdout), String::from_utf8_lossy(&m.stderr));
    let merged = open(&file);
    assert_eq!((x_of(&merged, "C1"), x_of(&merged, "D1")), (c1 + 1_000_000, d1 - 2_000_000));
    let st = git(&dir, &["status", "--porcelain"]);
    assert!(st.stdout.is_empty(), "{}", String::from_utf8_lossy(&st.stdout));

    // The same component moved differently on both sides is a real conflict.
    assert!(git(&dir, &["checkout", "-q", "-b", "other"]).status.success());
    let mut a = open(&file);
    nudge(&mut a, "D1", 1_000_000);
    a.run("vcs.commit", json!({"message": "D1 right"})).unwrap();
    assert!(git(&dir, &["checkout", "-q", &base]).status.success());
    let mut b = open(&file);
    nudge(&mut b, "D1", -1_000_000);
    b.run("vcs.commit", json!({"message": "D1 left"})).unwrap();
    let m = git(&dir, &["merge", "--no-edit", "other"]);
    assert!(!m.status.success());
    let text = std::fs::read_to_string(dir.join("LED Board.ccpcb")).unwrap();
    assert_eq!(text.matches("<<<<<<< ours").count(), 1, "one marked conflict, the rest merged");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue 679: both branches add a sheet and put its part on the board. The parts have the same
/// ids on both sides; each board part stays the one on its own sheet, and so do variant entries.
#[test]
fn a_part_added_on_a_new_sheet_of_each_branch_keeps_its_place_on_the_board() {
    let Some((dir, file, base, mut s)) = led_repo("sheet-parts") else {
        coppercraft_skips::skip("a_part_added_on_a_new_sheet_of_each_branch_keeps_its_place_on_the_board", "git");
        return;
    };
    s.run("project.variant.add", json!({"name": "Lite"})).unwrap();
    s.run("vcs.commit", json!({"message": "Variant"})).unwrap();
    let side = |branch: &str, sheet: &str, part: &str| {
        checkout(&dir, &["-B", branch, &base]);
        let mut s = open(&file);
        add_sheet(&mut s, sheet, part);
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        s.run("vcs.commit", json!({"message": sheet})).unwrap();
        s
    };
    let mut a = side("a", "Power", "R10");
    a.run("project.variant.fit", json!({"variant": "Lite", "designators": ["R10"], "fitted": false})).unwrap();
    a.run("vcs.commit", json!({"message": "Lite has no R10"})).unwrap();
    let b = side("b", "Sensor", "R20");
    let m = merge(&dir, "a", None);
    assert!(m.status.success(), "merge: {}", said(&m));
    let mut merged = open(&file);
    let mut want = copper(&b);
    want.extend(copper(&a));
    assert_eq!(copper(&merged), want);
    // Every board part names the schematic part of its own designator.
    let drawn: BTreeMap<String, String> = merged.project.sch_components().map(|(_, c)| c.designator.clone()).zip(merged.project.sheets.iter().flat_map(|s| s.items.iter()).filter(|i| matches!(i.kind, coppercraft_model::sch::Kind::Component(_))).map(|i| i.id.0.to_string())).collect();
    for c in merged.project.boards[0].components.iter() {
        assert_eq!(c.part, drawn[&c.designator], "{}", c.designator);
    }
    let lite = coppercraft_connect::variants::view(&merged.project, Some("Lite"), None).unwrap();
    assert_eq!(lite.not_fitted, ["R10"]);
    // The board already matches the schematic, and saving keeps it so.
    merged.run("pcb.update_from_schematic", json!({})).unwrap();
    merged.run("project.save", json!({})).unwrap();
    assert_eq!(copper(&open(&file)), want);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The designator of the schematic part each board part is linked to; empty when it has no link.
fn links(s: &Session) -> BTreeMap<String, String> {
    let parts = || s.project.sheets.iter().flat_map(|s| s.items.iter()).filter_map(|i| if let coppercraft_model::sch::Kind::Component(c) = &i.kind { Some((i.id.0.to_string(), c.designator.clone())) } else { None });
    let drawn: BTreeMap<String, String> = parts().collect();
    s.project.boards[0].components.iter().map(|c| (c.designator.clone(), if c.part.is_empty() { String::new() } else { drawn.get(&c.part).cloned().unwrap_or_else(|| format!("no part {}", c.part)) })).collect()
}

/// Two branches, `a` merged into `b`, that each add a part to the one sheet. Only one of them puts
/// its part on the board, so git takes that board as it is.
fn one_side_placed(tag: &str, (a, b): (&str, &str), a_placed: bool) -> Option<(PathBuf, Session)> {
    let (dir, file, base, _) = led_repo(tag)?;
    for (branch, part, placed, x) in [("a", a, a_placed, "7000mil"), ("b", b, !a_placed, "8000mil")] {
        checkout(&dir, &["-B", branch, &base]);
        let mut s = open(&file);
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, "4000mil"], "designator": part})).unwrap();
        if placed {
            s.run("pcb.update_from_schematic", json!({})).unwrap();
        }
        s.run("vcs.commit", json!({"message": part})).unwrap();
    }
    let m = merge(&dir, "a", None);
    assert!(m.status.success(), "merge: {}", said(&m));
    Some((dir, open(&file)))
}

/// Both parts get the same id, and the one from `a` a new one, which the board file does not have.
#[test]
fn a_part_only_one_branch_placed_stays_linked_to_its_own_schematic_part() {
    for a_placed in [true, false] {
        let Some((dir, mut s)) = one_side_placed(&format!("placed-{a_placed}"), ("R10", "R20"), a_placed) else {
            coppercraft_skips::skip("a_part_only_one_branch_placed_stays_linked_to_its_own_schematic_part", "git");
            return;
        };
        for (part, linked) in links(&s) {
            assert_eq!(part, linked, "a placed: {a_placed}");
        }
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        s.run("project.save", json!({})).unwrap();
        let again = open(&dir.join("LED Board.ccprj"));
        assert_eq!(links(&again), links(&s));
        assert!(!std::fs::read_to_string(dir.join("Main.ccsch")).unwrap().contains("\"was\""), "a save settles it");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Both branches call their part R10: which of the two is on the board is not known, so it is
/// linked to neither.
#[test]
fn a_placed_part_whose_designator_both_branches_used_is_linked_to_neither() {
    for a_placed in [true, false] {
        let Some((dir, mut s)) = one_side_placed(&format!("same-name-{a_placed}"), ("R10", "R10"), a_placed) else {
            coppercraft_skips::skip("a_placed_part_whose_designator_both_branches_used_is_linked_to_neither", "git");
            return;
        };
        assert_eq!(links(&s)["R10"], "", "a placed: {a_placed}");
        assert_eq!(links(&s)["R1"], "R1");
        let erc = s.run("sch.erc", json!({})).unwrap().to_string();
        assert!(erc.contains("R10"), "the check names the parts: {erc}");
        // Updating the board refuses instead of guessing, and a variant entry by that name is left out.
        let e = s.run("pcb.update_from_schematic", json!({})).unwrap_err().to_string();
        assert!(e.contains("two parts are called R10"), "{e}");
        assert_eq!(links(&s)["R10"], "");
        s.project.variants.push(serde_json::from_value(json!({"name": "Lite", "not_fitted": ["R10"], "overrides": []})).unwrap());
        assert_eq!(coppercraft_connect::variants::load(&mut s.project), [("Lite".to_string(), "R10".to_string())]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Each branch gives another part a 3D model, and both models get the same id. A board body names
/// its model by id only, so dropping either would show it on the other's part.
#[test]
fn two_branches_each_adding_a_3d_model_never_lose_or_swap_one() {
    for prefer in [None, Some("ours"), Some("theirs")] {
        let Some((dir, file, base, _)) = led_repo(&format!("models-{}", prefer.unwrap_or("none"))) else {
            coppercraft_skips::skip("two_branches_each_adding_a_3d_model_never_lose_or_swap_one", "git");
            return;
        };
        for (branch, part, model) in [("a", "R1", "A.step"), ("b", "D1", "B.step")] {
            checkout(&dir, &["-B", branch, &base]);
            let mut s = open(&file);
            let id = s.project.new_id();
            s.project.models.push(coppercraft_model::Model::new(id, model.into(), format!("ISO-10303-21; {model}").into_bytes()));
            let c = s.project.boards.iter_mut().flat_map(|b| b.components.iter_mut()).find(|c| c.designator == part).unwrap();
            coppercraft_engine::commands::part_3d::link_model(&mut c.footprint, id);
            s.run("vcs.commit", json!({"message": model})).unwrap();
        }
        let m = merge(&dir, "a", prefer);
        assert!(!m.status.success(), "preferring {prefer:?} settled it: {}", said(&m));
        assert!(said(&m).contains("A.step") && said(&m).contains("B.step"), "{}", said(&m));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("A.step") && text.contains("B.step"), "both are in the file to settle: {text}");

        // What the message says to do works.
        assert!(git(&dir, &["merge", "--abort"]).status.success());
        let id = said(&m).split_once("both have id ").unwrap().1.split(',').next().unwrap().to_string();
        checkout(&dir, &["a"]);
        for (file, old, new) in [("LED Board.ccprj", format!("{{\"model\":{{\"id\":{id},"), "{\"model\":{\"id\":900,"), ("LED Board.ccpcb", format!("\"model\":{id},"), "\"model\":900,")] {
            let text = std::fs::read_to_string(dir.join(file)).unwrap();
            assert_eq!(text.matches(&old).count(), 1, "{file}");
            std::fs::write(dir.join(file), text.replace(&old, new)).unwrap();
        }
        assert!(git(&dir, &["commit", "-qam", "Another id"]).status.success());
        checkout(&dir, &["b"]);
        let m = merge(&dir, "a", prefer);
        assert!(m.status.success(), "{}", said(&m));
        let s = open(&file);
        let model = |part: &str| {
            let c = s.project.boards[0].components.iter().find(|c| c.designator == part).unwrap();
            let id = c.footprint.bodies.iter().find_map(|b| b.model).unwrap();
            s.project.models.iter().find(|m| m.id == id).unwrap().name.clone()
        };
        assert_eq!((model("R1").as_str(), model("D1").as_str()), ("A.step", "B.step"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Each branch places a part the library does not have yet, and git merges the library too.
#[test]
fn a_library_part_added_on_each_branch_is_kept_whole() {
    for prefer in [None, Some("ours"), Some("theirs")] {
        let Some((dir, file, base, _)) = led_repo(&format!("library-{}", prefer.unwrap_or("none"))) else {
            coppercraft_skips::skip("a_library_part_added_on_each_branch_is_kept_whole", "git");
            return;
        };
        for (branch, part, x) in [("a", "RES-0402", "7000mil"), ("b", "RES-0805", "8000mil")] {
            checkout(&dir, &["-B", branch, &base]);
            let mut s = open(&file);
            s.run("sch.place.part", json!({"sheet": 0, "part": part, "at": [x, "4000mil"]})).unwrap();
            s.run("vcs.commit", json!({"message": part})).unwrap();
        }
        let m = merge(&dir, "a", prefer);
        assert!(m.status.success(), "preferring {prefer:?}: {}", said(&m));
        let text = std::fs::read_to_string(dir.join("LED Board.cclib")).unwrap();
        let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        let has = |kind: &str, id: &Value| lines.iter().any(|l| l[kind]["id"] == *id);
        for part in ["RES-0402", "RES-0805"] {
            assert!(has("part", &part.into()), "{part} preferring {prefer:?}");
        }
        for p in lines.iter().map(|l| &l["part"]).filter(|p| !p.is_null()) {
            assert!(has("symbol", &p["symbol"]) && has("footprint", &p["footprint"]), "{p}");
        }
        open(&file).run("project.save", json!({})).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
