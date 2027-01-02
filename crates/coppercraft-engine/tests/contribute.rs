//! Contribute Part: what reaches the shared library, byte for byte, and what never leaves.
//! Every repository here is a folder made for the test.

use coppercraft_engine::Session;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::sch::{self, Symbol};
use coppercraft_model::{Id, Origin, Param, pcb};
use coppercraft_parts::{Part, Verification, cclib};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

mod private;

const BOX: &str = include_str!("../../coppercraft-models/tests/box.step");
/// In every place of the test part that must not be sent.
const SECRET: &str = "Kestrel";

fn sh(dir: &Path, args: &[&str]) -> String {
    // Settings a test gives CopperCraft's git are not for this one.
    // Nor does it tidy up in the background, where its lock file comes and goes while a test looks.
    let out = Command::new("git").env("GIT_CONFIG_GLOBAL", "").args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "maintenance.auto=false", "-C"]).arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim_end().to_string()
}

fn builtin(id: &str) -> Part {
    let mut p = coppercraft_parts::builtin().into_iter().find(|p| p.id == "RES-0603").unwrap();
    (p.id, p.mpn) = (id.into(), format!("{id}-MPN"));
    p
}

/// A shared repository with two parts, a clone someone else pushes from, and a saved project
/// named after the secret that lists the library.
struct World {
    root: PathBuf,
    bare: PathBuf,
    work: PathBuf,
    s: Session,
}

impl World {
    fn new(tag: &str) -> World {
        let root = std::env::temp_dir().join(format!("coppercraft-contribute-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (bare, work) = (root.join("team.git"), root.join("work"));
        std::fs::create_dir_all(&bare).unwrap();
        sh(&bare, &["init", "-q", "--bare", "-b", "main"]);
        sh(&bare, &["config", "receive.autogc", "false"]);
        sh(&root, &["clone", "-q", "team.git", "work"]);
        cclib::save(&work.join("parts.cclib"), &[builtin("TEAM-R1"), builtin("TEAM-R2")]).unwrap();
        let mut w = World { s: project(&root, SECRET), root, bare, work };
        w.others(&["parts.cclib"]);
        w.s.run("library.add", json!({"name": "team", "url": w.bare, "path": "parts.cclib"})).unwrap();
        // Who the commits of these tests are from, whatever this computer's git says.
        let checkout = w.checkout();
        sh(&checkout, &["config", "user.name", "Test Sender"]);
        sh(&checkout, &["config", "user.email", "sender@example.com"]);
        sh(&checkout, &["config", "commit.gpgSign", "false"]);
        w
    }

    fn checkout(&self) -> PathBuf {
        self.s.cache.join("team")
    }

    /// Someone else commits `files` of the working clone and pushes.
    fn others(&self, files: &[&str]) {
        sh(&self.work, &[&["add", "--"], files].concat());
        sh(&self.work, &["commit", "-q", "-m", "others"]);
        sh(&self.work, &["push", "-q", "origin", "HEAD:main"]);
    }

    fn tip(&self) -> String {
        sh(&self.bare, &["rev-parse", "main"])
    }

    /// What must be as it was after a send that failed: every ref and file of both sides.
    fn state(&self) -> (String, String, String, String, String) {
        let c = self.checkout();
        let pins = serde_json::to_string(&self.s.project.libraries).unwrap();
        (sh(&self.bare, &["for-each-ref"]), sh(&c, &["rev-parse", "HEAD"]), sh(&c, &["status", "--porcelain"]), std::fs::read_to_string(c.join("parts.cclib")).unwrap(), pins)
    }

    fn send(&mut self, parts: &[&str]) -> Result<Value, String> {
        self.send_with(json!({"parts": parts, "library": "team"}))
    }

    /// Check, and send what that showed.
    fn send_with(&mut self, mut ask: Value) -> Result<Value, String> {
        ask["digest"] = self.s.run("library.contribute.check", ask.clone()).map_err(|e| e.to_string())?["digest"].clone();
        self.s.run("library.contribute", ask).map_err(|e| e.to_string())
    }

    fn check(&mut self, parts: &[&str]) -> Value {
        self.s.run("library.contribute.check", json!({"parts": parts, "library": "team"})).unwrap()
    }

    /// The refusal of a send, which must have changed nothing.
    fn refused(&mut self, parts: &[&str]) -> String {
        let before = self.state();
        let e = self.send(parts).unwrap_err();
        assert!(e.contains("nothing was sent"), "{e}");
        assert_eq!(self.state(), before, "{e}");
        e
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn project(root: &Path, name: &str) -> Session {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = coppercraft_engine::session();
    s.cache = root.join(format!("cache-{name}"));
    s.run("project.save", json!({"path": dir.join(format!("{name}.ccprj"))})).unwrap();
    s
}

/// A two-pin part drawn by hand, with something private in every place that has room for it.
fn private_part(models: &Path) -> Part {
    let step = BOX.replace("'Box'", &format!("'{SECRET}'")).replace("('t')", &format!("('{SECRET} Ltd')")).replace("DATA;\n", &format!("DATA;\n/* {SECRET} */\n#9001=PRODUCT('{SECRET}','{SECRET}','',());\n"));
    let model = models.join(format!("{SECRET}-box.step"));
    std::fs::write(&model, step).unwrap();
    let origin = Some(Origin { file: SECRET.into(), stream: SECRET.into(), index: 7 });
    let param = |name: &str, value: &str| Param { name: name.into(), value: value.into() };
    let pin = |number: &str, name: &str, x: f64| sch::Pin {
        number: number.into(), name: name.into(), at: pt(mm(x), 0), length: mm(2.0), angle: 0.0, electrical: sch::PinType::Passive, hidden: false, hide_number: false, hide_name: false, part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None,
    };
    let pad = |id: u64, name: &str, x: f64| pcb::Item {
        id: Id(id), origin: origin.clone(), net: Some(pcb::NetId(3)),
        kind: pcb::Kind::Pad(pcb::Pad { name: name.into(), at: pt(mm(x), 0), angle: 0.0, layer: pcb::Layer::Copper(1), shape: pcb::PadShape::Rect, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(pcb::NetId(3)) }),
    };
    let body = pcb::Body { layer: pcb::Layer::Mechanical(13), height: mm(2.0), params: vec![param("Project", SECRET)], origin: origin.clone(), ..pcb::Body::for_model(vec![pt(0, 0), pt(mm(1.0), 0), pt(mm(1.0), mm(1.0))], None) };
    Part {
        id: "ZZ-SENSOR".into(), mpn: "ZZ100".into(), manufacturer: "Example Semi".into(), description: "Two pin sensor".into(), prefix: "U".into(),
        params: vec![param("Value", "ZZ100"), param("Price", "$1.20"), param("LCSC", "C123"), param("Notes", SECRET), param("Comment", SECRET), param("Customer", SECRET), param("Tolerance", "1%")],
        symbol: Symbol { pins: vec![pin("1", "IN", 0.0), pin("2", "OUT", 10.0)], shapes: vec![], styles: vec![], modes: None },
        footprint: pcb::Footprint { name: "ZZ-2".into(), description: "Two pads".into(), items: vec![pad(41, "1", -1.0), pad(57, "2", 1.0)], bodies: vec![body] },
        datasheet: "https://example.com/zz100.pdf".into(), datasheet_rev: "B".into(),
        verified: Some(Verification { by: "Sam".into(), date: "2026-12-01".into(), against: "https://example.com/zz100.pdf rev B".into(), notes: SECRET.into() }),
        checked_against: SECRET.into(), model3d: model.to_string_lossy().into_owned(), source: format!("imported from {SECRET}"), units: vec![], footprint_source: Some(json!({"kind": SECRET})),
        key: Default::default(),
    }
}

#[test]
fn only_the_listed_fields_reach_the_library_byte_for_byte() {
    let mut w = World::new("bytes");
    let part = private_part(&w.root);
    w.s.add_project_part(part);
    let before = sh(&w.bare, &["cat-file", "blob", "main:parts.cclib"]);
    let state = w.state();

    let check = w.s.run("library.contribute.check", json!({"parts": ["ZZ-SENSOR"], "library": "team", "lines": true})).unwrap();
    assert_eq!((&check["ready"], &check["problems"]), (&json!(true), &json!([])), "{check}");
    assert_eq!(w.state(), state, "a check changes nothing");
    let r = w.send(&["ZZ-SENSOR"]).unwrap();
    assert_eq!(r["sent"], json!(["ZZ-SENSOR"]));

    // The three lines, whole. A field that appears here needs a decision that it may be sent.
    let symbol = r#"{"symbol":{"id":"ZZ-SENSOR","symbol":{"pins":[{"number":"1","name":"IN","at":{"x":0,"y":0},"length":2000000,"angle":0.0,"electrical":"passive","hidden":false,"part":0},{"number":"2","name":"OUT","at":{"x":10000000,"y":0},"length":2000000,"angle":0.0,"electrical":"passive","hidden":false,"part":0}],"shapes":[]}}}"#;
    let footprint = r#"{"footprint":{"id":"ZZ-2","footprint":{"name":"ZZ-2","description":"Two pads","items":[{"id":1,"kind":{"type":"pad","name":"1","at":{"x":-1000000,"y":0},"angle":0.0,"layer":{"copper":1},"shape":"rect","size":{"x":1000000,"y":1000000},"bottom":null,"hole":null,"net":null}},{"id":2,"kind":{"type":"pad","name":"2","at":{"x":1000000,"y":0},"angle":0.0,"layer":{"copper":1},"shape":"rect","size":{"x":1000000,"y":1000000},"bottom":null,"hole":null,"net":null}}],"bodies":[{"model":null,"layer":{"mechanical":13},"outline":[{"x":0,"y":0},{"x":1000000,"y":0},{"x":1000000,"y":1000000}],"standoff":0,"height":2000000,"params":[]}]}}}"#;
    let line = r#"{"part":{"datasheet":"https://example.com/zz100.pdf","description":"Two pin sensor","footprint":"ZZ-2","id":"ZZ-SENSOR","manufacturer":"Example Semi","model3d":"models/ZZ-2.step","mpn":"ZZ100","params":[{"name":"Value","value":"ZZ100"},{"name":"Tolerance","value":"1%"}],"prefix":"U","symbol":"ZZ-SENSOR"}}"#;
    let after = sh(&w.bare, &["cat-file", "blob", "main:parts.cclib"]);
    let new: Vec<&str> = after.lines().filter(|l| !before.lines().any(|b| b == *l)).collect();
    assert_eq!(new, [symbol, footprint, line]);
    assert_eq!(check["lines"], json!(new), "the check shows exactly what is sent");
    assert_eq!(after.lines().filter(|l| !new.contains(l)).collect::<Vec<_>>(), before.lines().collect::<Vec<_>>());

    // The model: the geometry of the file, under the footprint's name.
    let step = sh(&w.bare, &["cat-file", "blob", "main:models/ZZ-2.step"]);
    let data = |t: &str| t.split("DATA;\n").nth(1).unwrap().split("ENDSEC;").next().unwrap().replace("#9001=PRODUCT('','','',());\n", "");
    let blank = |t: &str| t.split('\'').step_by(2).collect::<Vec<_>>().join("''");
    assert_eq!(blank(&data(&step)), blank(&data(BOX)));
    let words: std::collections::BTreeSet<&str> = step.split('\'').skip(1).step_by(2).collect();
    assert!(words.iter().all(|w| ["", "2;1", "3D", "none", "mechanical", "automotive design", "automotive_design", "design", "distance_accuracy_value", "international standard", "part", "part definition"].contains(&w.trim()) || w.starts_with("AUTOMOTIVE_DESIGN")), "{words:?}");

    // The commit: those two files, and a message with the part's name only.
    assert_eq!(sh(&w.bare, &["diff-tree", "--no-commit-id", "--name-only", "-r", "main"]), "models/ZZ-2.step\nparts.cclib");
    let commit = sh(&w.bare, &["cat-file", "commit", "main"]);
    assert_eq!(commit.split_once("\n\n").unwrap().1, "Add ZZ-SENSOR");
    let author = commit.lines().find(|l| l.starts_with("author ")).unwrap();
    assert!(author.starts_with("author Test Sender <sender@example.com> "), "{author}");
    assert_eq!(check["commit"], json!({"signed": false, "message": "Add ZZ-SENSOR", "author": "Test Sender <sender@example.com>", "branch": "main"}));

    // Nothing private in any object the repository received.
    let home = std::env::var("HOME").unwrap_or_else(|_| "/nowhere".into());
    for object in sh(&w.bare, &["rev-list", "--objects", "--all"]).lines() {
        let content = Command::new("git").arg("-C").arg(&w.bare).args(["cat-file", "-p", object.split(' ').next().unwrap()]).output().unwrap().stdout;
        let content = String::from_utf8_lossy(&content).to_lowercase();
        for secret in [SECRET, "$1.20", "C123", home.as_str(), w.root.to_str().unwrap()] {
            assert!(!content.contains(&secret.to_lowercase()), "{secret} in {object}");
        }
    }
    let left = r#"["ZZ-SENSOR: the parameter Price","ZZ-SENSOR: the parameter LCSC","ZZ-SENSOR: the parameter Notes","ZZ-SENSOR: the parameter Comment","ZZ-SENSOR: the parameter Customer","ZZ-SENSOR: the reference it was compared with","ZZ-SENSOR: where it was imported from","ZZ-SENSOR: the numbers its footprint was drawn from","ZZ-SENSOR: its datasheet check, which names who made it: the part is sent as not verified","ZZ-SENSOR: the parameters of its 3D bodies"]"#;
    assert_eq!(check["left_out"], serde_json::from_str::<Value>(left).unwrap());
    // The project's own part still has its price and notes, and the checkout did not move.
    assert_eq!(coppercraft_model::param(&w.s.library.get("ZZ-SENSOR").unwrap().params, "Price"), Some("$1.20"));
    assert_eq!((w.state().1, w.state().2, w.state().4), (state.1, state.2, state.4));
}

/// Pins, pads with their places, and the 3D model.
type Placed = (Vec<String>, Vec<(String, i64, i64)>, Option<String>);

/// The pins, pads and 3D model of U1 on a fresh board with `part` placed.
fn on_board(s: &mut Session, part: &str) -> Placed {
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 0, "part": part, "at": ["1000mil", "1000mil"], "designator": "U1"})).unwrap();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    let r = s.run("pcb.update_from_schematic", json!({})).unwrap();
    assert_eq!(r["warnings"], json!([]));
    let c = &s.project.boards[0].components[0];
    let pads = c.footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some((p.name.clone(), p.at.x, p.at.y)) } else { None }).collect();
    let model = c.footprint.bodies.iter().find_map(|b| b.model).and_then(|id| s.project.models.iter().find(|m| m.id == id));
    let mesh = model.map(|m| coppercraft_models::mesh_of_step(&m.step).unwrap()).map(|m| format!("{:?}", m.positions));
    let pins = s.library.get(part).unwrap().pins().map(|p| format!("{} {} {:?}", p.number, p.name, p.at)).collect();
    (pins, pads, mesh)
}

#[test]
fn a_second_project_places_the_part_with_the_same_pins_pads_and_model() {
    let mut w = World::new("second");
    let part = private_part(&w.root);
    w.s.add_project_part(part);
    w.send(&["ZZ-SENSOR"]).unwrap();
    let mut other = project(&w.root, "other");
    other.run("library.add", json!({"name": "shared", "url": w.bare, "path": "parts.cclib"})).unwrap();
    let theirs = on_board(&mut other, "ZZ-SENSOR");
    assert!(theirs.2.is_some());
    assert_eq!(theirs, on_board(&mut w.s, "ZZ-SENSOR"));
    // The sender's own project takes the shared copy when asked to.
    w.s.run("library.update", json!({"name": "team", "apply": true, "use_library": true})).unwrap();
}

#[test]
fn a_part_that_is_not_ready_is_refused_with_the_fix() {
    let mut w = World::new("ready");
    let base = Part { model3d: String::new(), ..private_part(&w.root) };
    let with = |id: &str, f: &dyn Fn(&mut Part)| {
        let mut p = Part { id: id.into(), mpn: format!("{id}-9"), ..base.clone() };
        f(&mut p);
        p
    };
    let cases: Vec<(Part, &str, &str)> = vec![
        (with("NO-FP", &|p| p.footprint = Default::default()), "no_footprint", "part.footprint.use"),
        (with("SHORT", &|p| drop(p.footprint.items.pop())), "pins_without_pad", "no pad for pin 2"),
        (with("PATH", &|p| p.description = "see /Users/sam/zz.pdf".into()), "private", "description names a file"),
        (with("PRICED", &|p| p.description = "sensor, $1.20 each".into()), "private", "holds a price"),
        (with("PINPATH", &|p| p.symbol.pins[0].name = "C:\\sam\\pin".into()), "private", "name of a pin"),
        (with("NAMED", &|p| p.footprint.description = "for the kestrel board".into()), "project_name", "project_name_ok"),
        (with("KESTREL-7", &|_| {}), "project_name", "part name"),
        (with("LOST", &|p| p.model3d = "models/gone.step".into()), "model", "part.model.set"),
    ];
    for (p, kind, text) in cases {
        let id = p.id.clone();
        w.s.add_project_part(p);
        let c = w.check(&[&id]);
        assert_eq!((&c["ready"], &c["problems"][0]["kind"]), (&json!(false), &json!(kind)), "{id}: {c}");
        let e = w.refused(&[&id]);
        assert!(e.contains(text) && e.contains(&id), "{e}");
    }
    let e = w.refused(&["NO-FP", "SHORT"]);
    assert!(e.contains("no footprint") && e.contains("no pad for pin 2"), "all of them are named: {e}");
    // The project's name may be an ordinary word, which only the user knows.
    w.send_with(json!({"parts": ["NAMED"], "library": "team", "project_name_ok": true})).unwrap();

    // An edit that is not saved would send something else than what is on screen.
    w.s.add_project_part(with("EDITED", &|_| {}));
    w.s.run("part.open", json!({"part": "EDITED"})).unwrap();
    w.s.run("part.set", json!({"part": "EDITED", "description": "Changed"})).unwrap();
    assert!(w.refused(&["EDITED"]).contains("part.save"));
    assert!(w.send(&["NOWHERE"]).unwrap_err().contains("library.search"));
}

#[test]
fn an_unchecked_part_without_a_link_is_sent_as_not_verified() {
    let mut w = World::new("unverified");
    let p = private_part(&w.root);
    w.s.add_project_part(Part { verified: None, datasheet: w.root.join("zz.pdf").to_string_lossy().into_owned(), ..p.clone() });
    // A mark that points at a file here is not sent: the others could not check it.
    let v = Verification { against: "/Users/sam/zz.pdf".into(), ..p.verified.clone().unwrap() };
    w.s.add_project_part(Part { id: "ZZ-LOCAL".into(), mpn: "ZZ101".into(), verified: Some(v), ..p });
    let c = w.check(&["ZZ-SENSOR", "ZZ-LOCAL"]);
    assert!(c["warnings"].to_string().contains("no datasheet link") && c["left_out"].to_string().contains("sent as not verified"), "{c}");
    w.send(&["ZZ-SENSOR", "ZZ-LOCAL"]).unwrap();
    let sent = cclib::parse(&sh(&w.bare, &["cat-file", "blob", "main:parts.cclib"])).unwrap();
    let ids: Vec<_> = sent.iter().map(|p| p.id.as_str()).collect();
    assert!(ids.contains(&"ZZ-SENSOR") && ids.contains(&"ZZ-LOCAL"), "{ids:?}");
    assert!(sent.iter().filter(|p| p.id.starts_with("ZZ-")).all(|p| p.verified.is_none() && p.datasheet_rev.is_empty()));
    assert!(sent.iter().find(|p| p.id == "ZZ-SENSOR").unwrap().datasheet.is_empty());
    assert!(sent.iter().find(|p| p.id == "ZZ-LOCAL").unwrap().verified.is_none());
}

#[test]
fn parts_that_share_a_footprint_and_a_model_send_them_once() {
    let mut w = World::new("shared");
    let p = private_part(&w.root);
    for n in 1..=3 {
        w.s.add_project_part(Part { id: format!("ZZ-{n}"), mpn: format!("ZZ{n}"), ..p.clone() });
    }
    w.send(&["ZZ-1", "ZZ-2"]).unwrap();
    // A later one takes the footprint and model that are there.
    let r = w.send(&["ZZ-3"]).unwrap();
    assert_eq!(r["files"], json!(["parts.cclib"]));
    let text = sh(&w.bare, &["cat-file", "blob", "main:parts.cclib"]);
    assert_eq!(text.lines().filter(|l| l.starts_with("{\"footprint\":{\"id\":\"ZZ-2")).count(), 1);
    assert_eq!(text.lines().filter(|l| l.starts_with("{\"symbol\":{\"id\":\"ZZ-")).count(), 1);
    assert_eq!(sh(&w.bare, &["ls-tree", "-r", "--name-only", "main"]), "models/ZZ-2.step\nparts.cclib");
}

#[test]
fn a_part_or_footprint_of_someone_else_is_never_replaced() {
    let mut w = World::new("clash");
    let p = private_part(&w.root);
    w.s.add_project_part(p.clone());
    w.send(&["ZZ-SENSOR"]).unwrap();
    // The same part again: nothing to send, and beside a new one it is skipped.
    assert!(w.refused(&["ZZ-SENSOR"]).contains("already has ZZ-SENSOR"));
    let mut round = p.clone();
    (round.id, round.mpn, round.footprint.name) = ("ZZ-ROUND".into(), "ZZ200".into(), "ZZ-2R".into());
    w.s.add_project_part(round.clone());
    let r = w.send(&["ZZ-SENSOR", "ZZ-ROUND"]).unwrap();
    assert_eq!((&r["sent"], &r["already_there"]), (&json!(["ZZ-ROUND"]), &json!(["ZZ-SENSOR"])));

    // One of the same name in other letters, with another pin name.
    let mut other = Part { id: "zz-sensor".into(), ..p.clone() };
    other.symbol.pins[0].name = "GND".into();
    w.s.add_project_part(other);
    let e = w.refused(&["zz-sensor"]);
    assert!(e.contains("ZZ-SENSOR that differs (symbol)") && e.contains("part.rename"), "{e}");

    // Another part, whose footprint has a name that is taken.
    let mut wide = Part { id: "ZZ-WIDE".into(), mpn: "ZZ300".into(), ..p.clone() };
    if let pcb::Kind::Pad(d) = &mut wide.footprint.items[0].kind { d.size.x = mm(1.5) }
    w.s.add_project_part(wide.clone());
    let e = w.refused(&["ZZ-WIDE"]);
    assert!(e.contains("footprint ZZ-2 that is drawn differently") && e.contains("footprint.rename"), "{e}");
    (wide.id, wide.footprint.name, round.id, round.footprint.name) = ("ZZ-A".into(), "ZZ-NEW".into(), "ZZ-B".into(), "ZZ-NEW".into());
    w.s.add_project_part(wide);
    w.s.add_project_part(round);
    assert!(w.refused(&["ZZ-A", "ZZ-B"]).contains("ZZ-A each have a footprint named ZZ-NEW"));

    // The same maker's number under another name is said, and may be meant.
    w.s.add_project_part(Part { id: "ZZ-SECOND".into(), ..p });
    let c = w.check(&["ZZ-SECOND"]);
    assert_eq!((&c["ready"], &c["parts"][0]["same_number"]), (&json!(true), &json!("ZZ-SENSOR")), "{c}");
}

#[test]
fn a_model_that_the_library_misses_is_not_filled_by_another_part() {
    let mut w = World::new("gap");
    w.s.add_project_part(private_part(&w.root));
    // In a file of its own in that folder; the pin is on parts.cclib.
    let gap = Part { model3d: "models/zz-2.step".into(), ..builtin("TEAM-GAP") };
    cclib::save(&w.work.join("gap.cclib"), &[gap]).unwrap();
    w.others(&["gap.cclib"]);
    w.send(&["ZZ-SENSOR"]).unwrap();
    assert_eq!(sh(&w.bare, &["ls-tree", "-r", "--name-only", "main"]), "gap.cclib\nmodels/ZZ-2-2.step\nparts.cclib");
    assert!(sh(&w.bare, &["cat-file", "blob", "main:parts.cclib"]).contains("\"models/ZZ-2-2.step\""));
}

#[test]
fn others_may_have_added_parts_since_the_last_fetch() {
    let mut w = World::new("moved");
    let p = private_part(&w.root);
    w.s.add_project_part(p);
    let parts = [builtin("TEAM-R1"), builtin("TEAM-R2"), builtin("TEAM-R3")];
    cclib::save(&w.work.join("parts.cclib"), &parts).unwrap();
    w.others(&["parts.cclib"]);
    let theirs = w.tip();
    w.send(&["ZZ-SENSOR"]).unwrap();
    assert_eq!(sh(&w.bare, &["rev-parse", "main^"]), theirs, "on top of theirs, never forced");
    let ids: Vec<String> = cclib::parse(&sh(&w.bare, &["cat-file", "blob", "main:parts.cclib"])).unwrap().into_iter().map(|p| p.id).collect();
    assert_eq!(ids, ["TEAM-R1", "TEAM-R2", "TEAM-R3", "ZZ-SENSOR"]);
}

#[cfg(unix)]
fn hook(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Someone else's commit arrives while ours is being pushed.
#[cfg(unix)]
#[test]
fn a_commit_that_arrives_first_is_kept_and_the_send_asks_to_check_again() {
    let mut w = World::new("race");
    let p = private_part(&w.root);
    w.s.add_project_part(p);
    std::fs::write(w.work.join("README"), "ours").unwrap();
    sh(&w.work, &["add", "README"]);
    sh(&w.work, &["commit", "-q", "-m", "readme"]);
    let mark = w.root.join("raced");
    hook(&w.bare.join("hooks/pre-receive"), &format!("[ -e '{m}' ] && exit 0\ntouch '{m}'\nunset GIT_DIR GIT_QUARANTINE_PATH GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES\ngit -C '{}' push -q origin HEAD:main", w.work.display(), m = mark.display()));
    let e = w.send(&["ZZ-SENSOR"]).unwrap_err();
    assert!(e.contains("nothing was sent") && e.contains("check again"), "{e}");
    assert_eq!(w.tip(), sh(&w.work, &["rev-parse", "HEAD"]));
    w.send(&["ZZ-SENSOR"]).unwrap();
    assert_eq!(sh(&w.bare, &["log", "--format=%s", "main"]), "Add ZZ-SENSOR\nreadme\nothers");
}

#[cfg(unix)]
#[test]
fn no_access_or_no_network_changes_nothing_here_or_there() {
    let mut w = World::new("access");
    let p = private_part(&w.root);
    w.s.add_project_part(p);
    hook(&w.bare.join("hooks/pre-receive"), "echo 'main only takes reviewed changes' >&2\nexit 1");
    let e = w.refused(&["ZZ-SENSOR"]);
    assert!(e.contains("cannot push to main on team") && e.contains("may write") && e.contains("branch"), "{e}");
    std::fs::remove_file(w.bare.join("hooks/pre-receive")).unwrap();

    let away = w.root.join("away.git");
    let before = w.state();
    std::fs::rename(&w.bare, &away).unwrap();
    let e = w.send(&["ZZ-SENSOR"]).unwrap_err();
    assert!(e.contains("nothing was sent") && e.contains("cannot be reached"), "{e}");
    let c = w.check(&["ZZ-SENSOR"]);
    assert_eq!((&c["ready"], &c["problems"][0]["kind"], &c["digest"]), (&json!(false), &json!("unreachable"), &Value::Null), "{c}");
    std::fs::rename(&away, &w.bare).unwrap();
    assert_eq!(w.state(), before);

    // Unsaved work in the shared checkout is not sent and not lost.
    std::fs::write(w.checkout().join("parts.cclib"), before.3.clone() + "\n").unwrap();
    let r = w.send_with(json!({"parts": ["ZZ-SENSOR"], "library": "team", "branch": "add-sensor"})).unwrap();
    assert_eq!(r["branch"], "add-sensor");
    assert_eq!(std::fs::read_to_string(w.checkout().join("parts.cclib")).unwrap(), before.3 + "\n");
    assert_eq!((sh(&w.bare, &["rev-parse", "add-sensor"]), sh(&w.bare, &["rev-parse", "add-sensor^"])), (r["rev"].as_str().unwrap().into(), w.tip()));
}

#[test]
fn a_folder_library_takes_the_part_in_the_file_of_its_kind() {
    let mut w = World::new("folder");
    let p = private_part(&w.root);
    std::fs::create_dir_all(w.work.join("ics")).unwrap();
    cclib::save(&w.work.join("ics/analog.cclib"), &[Part { id: "ZZ-OLD".into(), model3d: String::new(), footprint: Default::default(), ..p.clone() }]).unwrap();
    w.others(&["ics/analog.cclib"]);
    w.s.run("library.add", json!({"name": "all", "url": w.bare, "path": "."})).unwrap();
    w.s.add_project_part(p);
    let r = w.s.run("library.contribute.check", json!({"parts": ["ZZ-SENSOR"], "library": "all"})).unwrap();
    assert_eq!((&r["file"], &r["files"][1]["path"]), (&json!("ics/analog.cclib"), &json!("ics/models/ZZ-2.step")), "{r}");
    let r = w.s.run("library.contribute.check", json!({"parts": ["ZZ-SENSOR"], "library": "all", "file": "new/more.cclib"})).unwrap();
    assert_eq!(r["file"], "new/more.cclib");
    assert!(w.s.run("library.contribute.check", json!({"parts": ["ZZ-SENSOR"], "library": "all", "file": "../x.cclib"})).is_err());
}
