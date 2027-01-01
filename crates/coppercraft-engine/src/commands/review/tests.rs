use crate::Session;
use coppercraft_model::review;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir(name: &str) -> Dir {
    let d = std::env::temp_dir().join(format!("coppercraft-comments-cmd-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Dir(d)
}

/// The LED board example, saved in `at`.
fn saved(at: &Path) -> Session {
    let mut s = crate::session();
    s.run_script(&serde_json::from_str(include_str!("../../../../../examples/led-board/design.json")).unwrap()).unwrap();
    s.run("project.save", json!({"path": at.join("led.ccprj")})).unwrap();
    s
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn refusal(s: &mut Session, id: &str, params: Value) -> String {
    s.run(id, params).unwrap_err().to_string()
}

fn only(s: &mut Session) -> Value {
    run(s, "review.list", json!({}))["comments"][0].clone()
}

#[test]
fn a_comment_goes_from_open_to_closed() {
    let d = dir("flow");
    let mut s = saved(&d.0);
    let added = run(&mut s, "review.add", json!({"board": 0, "part": "R1", "text": "Closer to J1.", "author": "Reviewer"}));
    assert_eq!((&added["number"], &added["status"], &added["by"], &added["object"]["label"]), (&json!(1), &json!("open"), &json!("Reviewer"), &json!("R1")));
    let e = refusal(&mut s, "review.done", json!({"comment": 1, "note": "moved"}));
    assert!(e.contains("review.accept"), "{e}");
    let e = refusal(&mut s, "review.reopen", json!({"comment": 1}));
    assert!(e.contains("already open"), "{e}");
    run(&mut s, "review.reply", json!({"comment": 1, "text": "How close?"}));
    run(&mut s, "review.accept", json!({"comment": 1}));
    let e = refusal(&mut s, "review.accept", json!({"comment": 1}));
    assert!(e.contains("already accepted"), "{e}");
    assert!(refusal(&mut s, "review.done", json!({"comment": 1, "note": " "})).contains("`note`"));
    run(&mut s, "review.done", json!({"comment": added["id"], "note": "Moved 1 mm."}));
    assert_eq!(run(&mut s, "review.list", json!({"status": "todo"}))["comments"], json!([]));
    run(&mut s, "review.reopen", json!({"comment": "1", "note": "Still far.", "author": "Reviewer"}));
    run(&mut s, "review.decline", json!({"comment": 1, "reason": "No room."}));
    let last = run(&mut s, "review.close", json!({"comment": 1, "author": "Reviewer"}));
    assert_eq!(last["status"], "closed");
    let thread: Vec<String> = last["thread"].as_array().unwrap().iter().map(|t| format!("{} {} {}", t["by"].as_str().unwrap(), t["action"].as_str().unwrap(), t["text"].as_str().unwrap())).collect();
    assert_eq!(thread, ["Agent reply How close?", "Agent accepted ", "Agent done Moved 1 mm.", "Reviewer reopened Still far.", "Agent declined No room.", "Reviewer closed "]);
    assert!(refusal(&mut s, "review.reply", json!({"comment": 2, "text": "x"})).contains("no such comment"));
}

#[test]
fn a_comment_attaches_to_parts_pins_nets_and_spots() {
    let d = dir("attach");
    let mut s = saved(&d.0);
    let add = |s: &mut Session, w: Value| {
        let mut p = json!({"text": "look"});
        p.as_object_mut().unwrap().extend(w.as_object().unwrap().clone());
        run(s, "review.add", p)
    };
    let pin = add(&mut s, json!({"board": 0, "pin": "R1.1"}));
    assert_eq!((&pin["object"]["label"], &pin["net"]), (&json!("R1.1"), &json!("VIN")));
    let pin = add(&mut s, json!({"sheet": 0, "pin": "R1.1"}));
    assert_eq!((&pin["object"]["kind"], &pin["net"], &pin["sheet"]), (&json!("pin"), &json!("VIN"), &json!(0)));
    let net = add(&mut s, json!({"board": 0, "net": "VIN"}));
    assert_eq!(net["net"], "VIN");
    assert_eq!(add(&mut s, json!({"sheet": 0, "net": "VIN"}))["net"], "VIN");
    let spot = add(&mut s, json!({"board": 0, "at": ["1mm", "2mm"]}));
    assert_eq!((&spot["position"], spot.get("object")), (&json!([1_000_000, 2_000_000]), None));
    for (bad, says) in [
        (json!({"part": "R1"}), "`sheet` or `board`"),
        (json!({"board": 0}), "what the comment is about"),
        (json!({"board": 0, "part": "R9"}), "no part R9"),
        (json!({"board": 0, "pin": "R1.7"}), "no pad 7"),
        (json!({"sheet": 0, "pin": "R1.7"}), "no pin R1.7"),
        (json!({"board": 0, "net": "NOPE"}), "no net NOPE"),
        (json!({"board": 3, "part": "R1"}), "no board 3"),
        (json!({"board": 0, "part": "R1", "net": "VIN"}), "one of"),
    ] {
        let mut p = json!({"text": "x"});
        p.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        let e = refusal(&mut s, "review.add", p);
        assert!(e.contains(says), "{bad}: {e}");
    }
    assert_eq!(run(&mut s, "review.list", json!({}))["comments"].as_array().unwrap().len(), 5);
}

#[test]
fn a_comment_and_its_markup_follow_the_part_and_stay_when_it_goes() {
    let d = dir("follow");
    let mut s = saved(&d.0);
    let part = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap().clone();
    let at = part.placement.at;
    run(&mut s, "review.add", json!({"board": 0, "part": "R1", "text": "here", "markup": [{"type": "box", "a": [at.x, at.y], "b": [at.x + 1000, at.y + 1000]}]}));
    run(&mut s, "pcb.component.place", json!({"board": 0, "designator": "R1", "at": [at.x + 2_000_000, at.y]}));
    let moved = only(&mut s);
    assert_eq!(moved["position"], json!([at.x + 2_000_000, at.y]));
    assert_eq!(moved["markup"][0]["a"], json!([at.x + 2_000_000, at.y]));
    // A shape drawn now lands where it is drawn, and moves from there.
    let more = run(&mut s, "review.markup", json!({"comment": 1, "shapes": [{"type": "text", "at": [at.x, at.y], "text": "old place"}]}));
    assert_eq!(more["markup"][1]["at"], json!([at.x, at.y]));
    let erased = run(&mut s, "review.markup", json!({"comment": 1, "erase": [more["markup"][0]["id"]]}));
    assert_eq!(erased["markup"].as_array().unwrap().len(), 1);
    assert!(refusal(&mut s, "review.markup", json!({"comment": 1, "erase": ["nope"]})).contains("no shape"));
    // Saved, then deleted: the comment stays where the part last was.
    run(&mut s, "project.save", json!({}));
    run(&mut s, "edit.delete", json!({"items": [{"in": "board", "board": 0, "id": part.id.0}]}));
    let gone = only(&mut s);
    assert_eq!((&gone["deleted"], &gone["position"]), (&json!(true), &json!([at.x + 2_000_000, at.y])));
}

#[test]
fn a_comment_shows_the_current_name_and_net_after_a_rename_or_net_rename() {
    let d = dir("renamed");
    let mut s = saved(&d.0);
    let added = run(&mut s, "review.add", json!({"board": 0, "pin": "R1.1", "text": "wider"}));
    let sheet_added = run(&mut s, "review.add", json!({"sheet": 0, "pin": "R1.1", "text": "check"}));
    assert_eq!((&added["object"]["label"], &added["net"]), (&json!("R1.1"), &json!("VIN")));
    assert_eq!((&sheet_added["object"]["label"], &sheet_added["net"]), (&json!("R1.1"), &json!("VIN")));
    run(&mut s, "pcb.component.set", json!({"board": 0, "designator": "R1", "new_designator": "R9"}));
    run(&mut s, "pcb.design.netlist.edit_nets", json!({"board": 0, "rename": {"VIN": "POWER"}}));
    let all = run(&mut s, "review.list", json!({}));
    let comment = |n: usize| all["comments"].as_array().unwrap().iter().find(|c| c["number"] == n).unwrap().clone();
    let (board, sheet) = (comment(1), comment(2));
    assert_eq!((&board["object"]["label"], &board["net"], &board["deleted"]), (&json!("R9.1"), &json!("POWER"), &json!(false)));
    assert_eq!((&sheet["object"]["label"], &sheet["deleted"]), (&json!("R9.1"), &json!(false)));
}

#[test]
fn design_undo_leaves_comments_alone_and_they_dirty_nothing() {
    let d = dir("undo");
    let mut s = saved(&d.0);
    run(&mut s, "pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["5mm", "5mm"]}));
    run(&mut s, "project.save", json!({}));
    let design = std::fs::read(d.0.join("led.ccprj")).unwrap();
    run(&mut s, "review.add", json!({"board": 0, "part": "R1", "text": "kept"}));
    assert!(!s.dirty);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(only(&mut s)["text"], "kept");
    assert_eq!(std::fs::read(d.0.join("led.ccprj")).unwrap(), design);
    assert!(std::fs::read_to_string(d.0.join(".gitattributes")).unwrap().contains("*.ccreview merge=union"));
}

#[test]
fn two_programs_see_each_others_comments() {
    let d = dir("two");
    let mut app = saved(&d.0);
    let mut agent = crate::session();
    run(&mut agent, "project.open", json!({"path": d.0.join("led.ccprj")}));
    run(&mut app, "review.add", json!({"board": 0, "part": "R1", "text": "from the app", "author": "Reviewer"}));
    run(&mut agent, "review.accept", json!({"comment": 1}));
    run(&mut app, "review.add", json!({"board": 0, "part": "D1", "text": "another", "author": "Reviewer"}));
    run(&mut agent, "review.reply", json!({"comment": 1, "text": "on it"}));
    // Neither program's save loses a line of the other's.
    run(&mut agent, "project.save", json!({}));
    let all = run(&mut app, "review.list", json!({}));
    assert_eq!(all["comments"].as_array().unwrap().len(), 2);
    assert_eq!((&all["comments"][0]["status"], &all["comments"][0]["thread"][1]["text"]), (&json!("accepted"), &json!("on it")));
}

#[test]
fn an_unsaved_project_is_told_to_save_and_save_as_takes_comments_along() {
    let d = dir("saveas");
    let mut s = crate::session();
    s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
    for (id, p) in [("review.add", json!({"board": 0, "at": [0, 0], "text": "x"})), ("review.list", json!({}))] {
        let e = refusal(&mut s, id, p);
        assert!(e.contains("project.save_as"), "{e}");
    }
    run(&mut s, "project.save", json!({"path": d.0.join("a/one.ccprj")}));
    run(&mut s, "review.add", json!({"board": 0, "at": [0, 0], "text": "first"}));
    let moved = run(&mut s, "project.save_as", json!({"path": d.0.join("b/two.ccprj")}));
    assert!(!moved["left_behind"].to_string().contains("ccreview"), "{moved}");
    assert_eq!(only(&mut s)["text"], "first");
    run(&mut s, "project.save_copy", json!({"path": d.0.join("c/three.ccprj")}));
    assert_eq!(review::load(&d.0.join("c/three.ccprj")).unwrap().entries.len(), 1);
    // The old place keeps its own.
    assert_eq!(review::load(&d.0.join("a/one.ccprj")).unwrap().entries.len(), 1);
}

/// Every file under `at` by its path, without the lines that carry the time of writing.
fn files(at: &Path, root: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for e in std::fs::read_dir(at).unwrap().flatten() {
        let path = e.path();
        if path.is_dir() {
            files(&path, root, out);
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let kept: Vec<&[u8]> = bytes.split(|b| *b == b'\n').filter(|l| {
            let l = String::from_utf8_lossy(l).to_ascii_lowercase();
            !(l.contains("date") || l.contains("time"))
        }).collect();
        out.insert(path.strip_prefix(root).unwrap().to_path_buf(), kept.join(&b'\n'));
    }
}

#[test]
fn comments_and_markup_reach_no_output() {
    let d = dir("outputs");
    let mut s = saved(&d.0);
    let export = |s: &mut Session, to: &Path| {
        let mut said = vec![];
        for (id, p) in [
            ("export.gerbers", json!({"board": 0, "dir": to.join("gerbers")})),
            ("export.nc_drill", json!({"board": 0, "dir": to.join("drill")})),
            ("export.pick_and_place", json!({"board": 0, "dir": to.join("pnp")})),
            ("export.pdf.schematic", json!({"path": to.join("schematic.pdf")})),
            ("export.pdf.assembly", json!({"board": 0, "path": to.join("assembly.pdf")})),
            ("export.pdf.fab_drawing", json!({"board": 0, "path": to.join("fab.pdf")})),
            ("export.pdf.bom", json!({"path": to.join("bom.pdf")})),
            ("reports.export_csv", json!({"path": to.join("bom.csv")})),
            ("sch.design.generate_netlist", json!({"format": "protel"})),
            ("export.altium", json!({"dir": to.join("altium")})),
            ("export.kicad", json!({"dir": to.join("kicad"), "name": "led"})),
        ] {
            let v = run(s, id, p);
            if id == "sch.design.generate_netlist" {
                said.push(v.to_string());
            }
        }
        let mut out = BTreeMap::new();
        files(to, to, &mut out);
        (out, said)
    };
    let before = export(&mut s, &d.0.join("before"));
    let again = export(&mut s, &d.0.join("again"));
    let at = s.project.boards[0].components[0].placement.at;
    for on in ["board", "sheet"] {
        run(&mut s, "review.add", json!({on: 0, "part": "R1", "text": "ZZMARK comment", "author": "ZZMARK", "markup": [
            {"type": "text", "at": [at.x, at.y], "text": "ZZMARK drawn"},
            {"type": "box", "a": [at.x, at.y], "b": [at.x + 3_000_000, at.y + 3_000_000]},
        ]}));
    }
    run(&mut s, "project.save", json!({}));
    let after = export(&mut s, &d.0.join("after"));
    assert!(before.0.len() > 10, "{:?}", before.0.keys());
    assert_eq!(before.0.keys().collect::<Vec<_>>(), after.0.keys().collect::<Vec<_>>());
    for (name, bytes) in &after.0 {
        assert!(!bytes.windows(6).any(|w| w == b"ZZMARK"), "{}", name.display());
        // Some files differ from one export to the next by themselves (Altium's new ids).
        if before.0[name] == again.0[name] {
            assert!(before.0[name] == *bytes, "{} changed with a comment", name.display());
        } else {
            assert_eq!(before.0[name].len().abs_diff(again.0[name].len()), before.0[name].len().abs_diff(bytes.len()), "{}", name.display());
            eprintln!("differs between any two exports: {}", name.display());
        }
    }
    assert_eq!(before.1, after.1);
    assert!(!after.1.join("").contains("ZZMARK"));
}

#[test]
fn comments_from_two_git_branches_merge_without_a_conflict() {
    let d = dir("merge");
    let mut s = saved(&d.0);
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-C"]).arg(&d.0).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let commit = |message: &str| {
        git(&["add", "-A"]);
        git(&["commit", "-qm", message]);
    };
    commit("design");
    let main = git(&["branch", "--show-current"]);
    // Both branches make the file, then both add to its end.
    for (round, text) in [(1, "first"), (2, "second")] {
        let other = format!("other{round}");
        git(&["checkout", "-qb", &other]);
        run(&mut s, "review.add", json!({"board": 0, "part": "R1", "text": format!("{text} there")}));
        commit("there");
        git(&["checkout", "-q", &main]);
        run(&mut s, "review.add", json!({"board": 0, "part": "D1", "text": format!("{text} here")}));
        if round == 2 {
            run(&mut s, "review.reply", json!({"comment": 1, "text": "seen"}));
        }
        commit("here");
        git(&["merge", "-q", "--no-edit", &other]);
    }
    let merged = run(&mut s, "review.list", json!({}));
    let texts: Vec<&str> = merged["comments"].as_array().unwrap().iter().map(|c| c["text"].as_str().unwrap()).collect();
    assert_eq!(texts, ["first there", "first here", "second there", "second here"]);
    // The order of the lines and a line written twice change nothing.
    let file = d.0.join("led.ccreview");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains("<<<<<<<"), "{text}");
    let mut lines: Vec<&str> = text.lines().chain(text.lines()).collect();
    lines.reverse();
    std::fs::write(&file, lines.join("\n")).unwrap();
    assert_eq!(run(&mut s, "review.list", json!({})), merged);
}

#[test]
fn a_sheet_can_be_named_and_a_net_comment_says_where_it_went() {
    let d = dir("names");
    let mut s = saved(&d.0);
    let sheet = s.project.sheets[0].name.clone();
    let added = run(&mut s, "review.add", json!({"sheet": sheet.to_uppercase(), "net": "VIN", "text": "check"}));
    assert_eq!(added["sheet"], 0);
    assert!(added["note"].as_str().unwrap().contains("VIN"), "{added}");
    assert!(run(&mut s, "review.add", json!({"sheet": 0, "part": "R1", "text": "x"})).get("note").is_none());
    let refusal = s.run("review.add", json!({"sheet": "Nowhere", "part": "R1", "text": "x"})).unwrap_err().to_string();
    assert!(refusal.contains(&format!("0 \"{sheet}\"")), "{refusal}");
}
