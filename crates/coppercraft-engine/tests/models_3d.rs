//! The 3D models of a KiCad footprint: every one is kept, and lands where KiCad puts it, on the
//! board, in the STEP file, in the clearance check, and out to KiCad and Altium and back.

use coppercraft_3d::{Board3d, Vec3, What, board::COPPER};
use coppercraft_engine::Session;
use coppercraft_models::StepModels;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// A 10 x 4 x 2 mm box with a corner on its origin.
const BOX: &[u8] = include_bytes!("../../coppercraft-models/tests/box.step");

/// (bottom side, KiCad angle, offset mm, rotate, scale, where the box's origin and the far ends
/// of its x, y and z edges go: mm from the footprint's position and the board face it is on).
struct Case(bool, f64, [f64; 3], [f64; 3], [f64; 3], [[f64; 3]; 4]);

/// The corners are from the STL kicad-cli 10.0.7 writes for a hand-made board with that model.
const KICAD: &[Case] = &[
    Case(false, 0.0, [1.0, 2.0, 0.5], [0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [[1.0000, 2.0000, 0.5000], [11.0000, 2.0000, 0.5000], [1.0000, 6.0000, 0.5000], [1.0000, 2.0000, 2.5000]]),
    Case(false, 0.0, [0.0, 0.0, 0.0], [90.0, 0.0, 0.0], [1.0, 1.0, 1.0], [[0.0000, 0.0000, 0.0000], [10.0000, 0.0000, 0.0000], [0.0000, 0.0000, -4.0000], [0.0000, 2.0000, 0.0000]]),
    Case(false, 0.0, [0.0, 0.0, 0.0], [0.0, 30.0, 0.0], [1.0, 1.0, 1.0], [[0.0000, 0.0000, 0.0000], [8.6603, 0.0000, 5.0000], [0.0000, 4.0000, 0.0000], [-1.0000, 0.0000, 1.7321]]),
    Case(false, 0.0, [0.0, 0.0, 0.0], [0.0, 0.0, 30.0], [1.0, 1.0, 1.0], [[0.0000, 0.0000, 0.0000], [8.6603, -5.0000, 0.0000], [2.0000, 3.4641, 0.0000], [0.0000, 0.0000, 2.0000]]),
    Case(false, 0.0, [1.5, -2.5, 0.3], [20.0, 35.0, 50.0], [1.0, 1.0, 1.0], [[1.5000, -2.5000, 0.3000], [6.7654, -8.7751, 6.0358], [4.8838, -0.6850, -0.8207], [1.3311, -1.2345, 1.8395]]),
    Case(false, 0.0, [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [1.0, 2.0, 0.5], [[0.0000, 0.0000, 0.0000], [10.0000, 0.0000, 0.0000], [0.0000, 8.0000, 0.0000], [0.0000, 0.0000, 1.0000]]),
    Case(false, 0.0, [1.0, 2.0, 3.0], [20.0, 35.0, 50.0], [0.5, 2.0, 1.5], [[1.0000, 2.0000, 3.0000], [3.6327, -1.1375, 5.8679], [7.7676, 5.6300, 0.7587], [0.7466, 3.8982, 5.3093]]),
    Case(false, 30.0, [1.5, -2.5, 0.3], [20.0, 35.0, 50.0], [1.0, 1.0, 1.0], [[2.5490, -1.4151, 0.3000], [10.2465, -4.2167, 6.0358], [4.5720, 1.8486, -0.8207], [1.7700, -0.4036, 1.8395]]),
    Case(false, 30.0, [1.0, 2.0, 3.0], [20.0, 35.0, 50.0], [0.5, 2.0, 1.5], [[-0.1340, 2.2321, 3.0000], [3.7148, 0.8312, 5.8679], [3.9119, 8.7595, 0.7587], [-1.3025, 3.7493, 5.3093]]),
    Case(true, 0.0, [1.5, -2.5, 0.3], [20.0, 35.0, 50.0], [1.0, 1.0, 1.0], [[1.5000, 2.5000, -0.3000], [6.7654, 8.7751, -6.0358], [4.8838, 0.6850, 0.8207], [1.3311, 1.2345, -1.8395]]),
    Case(true, 0.0, [1.0, 2.0, 3.0], [20.0, 35.0, 50.0], [0.5, 2.0, 1.5], [[1.0000, -2.0000, -3.0000], [3.6327, 1.1375, -5.8679], [7.7676, -5.6300, -0.7587], [0.7466, -3.8982, -5.3093]]),
    Case(true, 30.0, [1.5, -2.5, 0.3], [20.0, 35.0, 50.0], [1.0, 1.0, 1.0], [[0.0490, 2.9151, -0.3000], [1.4715, 10.9821, -6.0358], [3.8870, 3.0351, 0.8207], [0.5355, 1.7347, -1.8395]]),
    Case(true, 30.0, [1.0, 2.0, 3.0], [20.0, 35.0, 50.0], [0.5, 2.0, 1.5], [[1.8660, -1.2321, -3.0000], [2.5772, 2.8015, -5.8679], [9.5419, -0.9919, -0.7587], [2.5957, -3.0026, -5.3093]]),
];

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("coppercraft-models3d-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("box.step"), BOX).unwrap();
    dir
}

/// A file's path as KiCad writes it in quotes, where a backslash starts an escape.
fn quoted(file: &Path) -> String {
    file.to_string_lossy().replace('\\', "\\\\")
}

fn model(path: &str, c: &Case) -> String {
    let xyz = |v: [f64; 3]| format!("(xyz {} {} {})", v[0], v[1], v[2]);
    format!("(model \"{path}\" (offset {}) (scale {}) (rotate {}))", xyz(c.2), xyz(c.4), xyz(c.3))
}

/// A project in `dir` with a hand-made two-pad footprint and its `models` (KiCad text) on the
/// board as U1.
fn placed(dir: &Path, models: &str, bottom: bool, angle: f64) -> (Session, Value) {
    std::fs::write(dir.join("TWO.kicad_mod"), format!("(footprint \"TWO\" (pad \"1\" smd rect (at -0.8 0) (size 0.9 0.9) (layers \"F.Cu\")) (pad \"2\" smd rect (at 0.8 0) (size 0.9 0.9) (layers \"F.Cu\")) {models})")).unwrap();
    place(dir, &dir.join("TWO.kicad_mod"), bottom, angle)
}

fn place(dir: &Path, footprint: &Path, bottom: bool, angle: f64) -> (Session, Value) {
    for f in std::fs::read_dir(dir).unwrap().flatten().map(|f| f.path()).filter(|f| f.is_file() && f.file_stem().is_some_and(|s| s == "t" || s == "B" || s == "Main")) {
        std::fs::remove_file(f).unwrap();
    }
    std::fs::write(dir.join("Fix.kicad_sym"), "(kicad_symbol_lib (symbol \"R\" (property \"Reference\" \"U\") (property \"Value\" \"R\") (symbol \"R_1_1\" (pin passive line (at 0 3.81 270) (length 1.27) (name \"~\") (number \"1\")) (pin passive line (at 0 -3.81 90) (length 1.27) (name \"~\") (number \"2\")))))").unwrap();
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "60mm"]})).unwrap();
    s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
    let r = s.run("part.create", json!({"symbol": format!("{}:R", dir.join("Fix.kicad_sym").display()), "footprint": footprint, "id": "TWO"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 0, "part": "TWO", "at": ["1000mil", "1000mil"], "designator": "U1"})).unwrap();
    s.run("pcb.update_from_schematic", json!({})).unwrap();
    s.run("pcb.component.place", json!({"board": 0, "designator": "U1", "at": ["30mm", "30mm"]})).unwrap();
    s.run("pcb.component.set", json!({"designator": "U1", "layer": if bottom { "bottom" } else { "top" }})).unwrap();
    s.run("pcb.component.set", json!({"designator": "U1", "rotation": angle})).unwrap();
    (s, r)
}

/// Two copies of the same part, U1 and U2, on the board.
fn two_parts(dir: &Path, footprint: &Path) -> Session {
    std::fs::write(dir.join("Fix.kicad_sym"), "(kicad_symbol_lib (symbol \"R\" (property \"Reference\" \"U\") (property \"Value\" \"R\") (symbol \"R_1_1\" (pin passive line (at 0 3.81 270) (length 1.27) (name \"~\") (number \"1\")) (pin passive line (at 0 -3.81 90) (length 1.27) (name \"~\") (number \"2\")))))").unwrap();
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "60mm"]})).unwrap();
    s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
    s.run("part.create", json!({"symbol": format!("{}:R", dir.join("Fix.kicad_sym").display()), "footprint": footprint, "id": "TWO"})).unwrap();
    for (i, d) in ["U1", "U2"].iter().enumerate() {
        s.run("sch.place.part", json!({"sheet": 0, "part": "TWO", "at": [format!("{}mm", 10 * (i + 1)), "10mm"], "designator": d})).unwrap();
    }
    s.run("pcb.update_from_schematic", json!({})).unwrap();
    for (i, d) in ["U1", "U2"].iter().enumerate() {
        s.run("pcb.component.place", json!({"board": 0, "designator": d, "at": [format!("{}mm", 10 * (i + 1)), "30mm"]})).unwrap();
    }
    s
}

/// U1's body corners, mm from its position and the board face it is on.
fn corners(s: &Session, bottom: bool) -> Vec<Vec3> {
    let b: Board3d = coppercraft_3d::build(&s.project.boards[0], &StepModels::new(&s.project));
    let face = if bottom { -COPPER } else { b.thickness + COPPER };
    b.pieces.iter().filter(|p| p.what == What::Body(0)).flat_map(|p| p.world().positions.clone()).map(|v| Vec3::new(v.x - 30.0, v.y - 30.0, v.z - face)).collect()
}

/// The furthest any of `c`'s corners is from the nearest vertex of the part.
fn miss(at: &[Vec3], c: &Case) -> f64 {
    let far = |w: &[f64; 3]| at.iter().map(|v| ((v.x - w[0]).powi(2) + (v.y - w[1]).powi(2) + (v.z - w[2]).powi(2)).sqrt()).fold(f64::MAX, f64::min);
    c.5.iter().map(far).fold(0.0, f64::max)
}

#[test]
fn every_model_lands_where_kicad_puts_it() {
    let dir = folder("place");
    for (i, c) in KICAD.iter().enumerate() {
        let (s, r) = placed(&dir, &model(&quoted(&dir.join("box.step")), c), c.0, c.1);
        assert!(r["warnings"].as_array().is_none_or(Vec::is_empty), "{r}");
        let off = miss(&corners(&s, c.0), c);
        assert!(off < 0.01, "case {i}: {off} mm from KiCad's");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_second_model_is_kept() {
    let dir = folder("two");
    let path = quoted(&dir.join("box.step"));
    for pair in [[4, 6], [7, 8], [9, 10], [11, 12]] {
        let [a, b] = pair.map(|i| &KICAD[i]);
        let (s, _) = placed(&dir, &(model(&path, a) + &model(&path, b)), a.0, a.1);
        let at = corners(&s, a.0);
        assert!(miss(&at, a) < 0.01 && miss(&at, b) < 0.01, "{pair:?}: {} and {} mm from KiCad's", miss(&at, a), miss(&at, b));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The two models of a KiCad case pair, as one footprint's text.
fn pair(dir: &Path, a: &Case, b: &Case) -> String {
    let path = quoted(&dir.join("box.step"));
    model(&path, a) + &model(&path, b)
}

fn warned(r: &Value, what: &[&str]) -> bool {
    r["warnings"].as_array().is_some_and(|w| w.iter().filter_map(Value::as_str).any(|w| what.iter().all(|x| w.contains(x))))
}

#[test]
fn old_models_are_placed_in_inches_and_a_model_left_out_is_named() {
    let dir = folder("old");
    let path = quoted(&dir.join("box.step"));
    let c = Case(false, 0.0, [2.54, 5.08, 1.27], [0.0; 3], [1.0; 3], [[2.54, 5.08, 1.27], [12.54, 5.08, 1.27], [2.54, 9.08, 1.27], [2.54, 5.08, 3.27]]);
    let old = format!("(model \"{path}\" (at (xyz 0.1 0.2 0.05)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0)))");
    let hidden = model("hidden.step", &c).replace(" (offset", " (hide yes) (offset");
    let flat = model("flat.step", &Case(false, 0.0, [0.0; 3], [0.0; 3], [1.0, 1.0, 0.0], c.5));
    let (s, r) = placed(&dir, &(old + &hidden + &flat + &model("kicad-embed://in.step", &c)), false, 0.0);
    assert!(miss(&corners(&s, false), &c) < 0.01);
    for (file, why) in [("hidden.step", "hidden"), ("flat.step", "scale"), ("in.step", "embedded")] {
        assert!(warned(&r, &[file, "TWO", why]), "{file}: {r}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `${KIPRJMOD}` and bare paths are from the KiCad project's folder, and a VRML model has its STEP
/// file beside it.
#[test]
fn models_in_a_kicad_project_are_found() {
    let dir = folder("kiprjmod");
    std::fs::write(dir.join("k.kicad_pro"), "{}").unwrap();
    std::fs::create_dir_all(dir.join("lib.pretty")).unwrap();
    let text = ["${KIPRJMOD}/box.step", "box.wrl"].iter().zip([&KICAD[4], &KICAD[6]]).map(|(p, c)| model(p, c)).collect::<String>();
    placed(&dir, &text, false, 0.0);
    std::fs::rename(dir.join("TWO.kicad_mod"), dir.join("lib.pretty/TWO.kicad_mod")).unwrap();
    let (s, _) = place(&dir, &dir.join("lib.pretty/TWO.kicad_mod"), false, 0.0);
    let at = corners(&s, false);
    assert!(miss(&at, &KICAD[4]) < 0.01 && miss(&at, &KICAD[6]) < 0.01);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_model_that_cannot_be_read_is_named() {
    let dir = folder("gone");
    let (s, _) = placed(&dir, &(model(&quoted(&dir.join("box.step")), &KICAD[0]) + &model("${COPPERCRAFT_NO_SUCH_FOLDER}/gone.step", &KICAD[1])), false, 0.0);
    assert!(miss(&corners(&s, false), &KICAD[0]) < 0.01);
    let mut s = s;
    let r = s.run("export.step", json!({"path": dir.join("b.step")})).unwrap();
    assert!(warned(&r, &["U1", "TWO", "1 of its 3D models"]), "{r}");
    let r = s.run("export.altium", json!({"dir": dir.join("altium")})).unwrap();
    assert!(warned(&r, &["TWO", "not in the project file"]), "{r}");
    let r = s.run("library.export.altium", json!({"dir": dir.join("altlib")})).unwrap();
    assert!(warned(&r, &["TWO", "gone.step", "left out"]), "{r}");
    // One the library folder does not have is said when the part goes on the board.
    let (mut s, _) = placed(&dir, &pair(&dir, &KICAD[0], &KICAD[1]), false, 0.0);
    std::fs::copy(dir.join("box.step"), dir.join("box2.step")).unwrap();
    s.run("part.open", json!({"part": "TWO"})).unwrap();
    s.run("part.model.set", json!({"part": "TWO", "path": "box2.step", "body": 2})).unwrap();
    s.run("part.save", json!({"part": "TWO"})).unwrap();
    std::fs::remove_file(dir.join("box2.step")).unwrap();
    let r = s.run("pcb.component.set", json!({"designator": "U1", "footprint": "TWO"})).unwrap();
    assert!(r.to_string().contains("box2.step") && r.to_string().contains("footprint TWO"), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn two_models_are_saved_the_same_every_time() {
    let dir = folder("save");
    let (a, b) = (&KICAD[7], &KICAD[8]);
    let (mut s, _) = placed(&dir, &pair(&dir, a, b), false, 30.0);
    let read = || {
        let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|f| f.path()).filter(|p| p.is_file()).collect();
        files.sort();
        files.iter().map(|f| (f.clone(), std::fs::read(f).unwrap())).collect::<Vec<_>>()
    };
    s.run("project.save", json!({})).unwrap();
    let first = read();
    let mut back = coppercraft_engine::session();
    back.run("project.open", json!({"path": dir.join("t.ccprj")})).unwrap();
    let at = corners(&back, false);
    assert!(miss(&at, a) < 0.01 && miss(&at, b) < 0.01);
    back.run("project.save", json!({})).unwrap();
    assert!(first == read(), "saving again changed a file");
    // A model at its own size says nothing about scale, as files from before had it.
    let text = |s: &Session| serde_json::to_string(&s.project.boards[0].components[0].footprint.bodies).unwrap();
    assert_eq!(text(&back).matches("\"scale\"").count(), 1, "{}", text(&back));
    assert!(!text(&back).contains("\"file\""));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn two_models_are_in_the_step_file_and_the_clearance_check() {
    let dir = folder("step");
    let (a, b) = (&KICAD[11], &KICAD[12]);
    let (mut s, _) = placed(&dir, &pair(&dir, a, b), true, 30.0);
    s.run("export.step", json!({"path": dir.join("b.step")})).unwrap();
    let step = coppercraft_models::mesh_of_step(&std::fs::read(dir.join("b.step")).unwrap()).unwrap();
    // The board's underside is at z = 0 in the file.
    let at: Vec<Vec3> = step.positions.iter().map(|v| Vec3::new(v.x - 30.0, v.y - 30.0, v.z + COPPER)).collect();
    assert!(miss(&at, a) < 0.01 && miss(&at, b) < 0.01, "{} and {} mm", miss(&at, a), miss(&at, b));
    let slabs = coppercraft_3d::clearance::slabs(&s.project.boards[0], &StepModels::new(&s.project));
    let mm = |p: &coppercraft_model::geom::Point| [p.x as f64 / 1e6 - 30.0, p.y as f64 / 1e6 - 30.0];
    // One slab a model: it holds every corner clear of the board, and goes no further than the model.
    for c in [a, b] {
        let [o, ends @ ..] = &c.5;
        let all: Vec<[f64; 3]> = (0..8).map(|n| std::array::from_fn(|k| o[k] + (0..3).filter(|e| n >> e & 1 == 1).map(|e| ends[e][k] - o[k]).sum::<f64>())).collect();
        let within = |hull: &[[f64; 2]], w: &[f64; 3]| {
            let side = |i: usize| {
                let (p, q) = (hull[i], hull[(i + 1) % hull.len()]);
                let d = [q[0] - p[0], q[1] - p[1]];
                (d[0] * (w[1] - p[1]) - d[1] * (w[0] - p[0])) / d[0].hypot(d[1])
            };
            (0..hull.len()).all(|i| side(i) > -0.01) || (0..hull.len()).all(|i| side(i) < 0.01)
        };
        let end = |k: usize, v: &dyn Fn(f64, f64) -> f64, from: f64| all.iter().map(|w| w[k]).fold(from, v);
        assert!(
            slabs.iter().any(|s| {
                let hull: Vec<_> = s.hull.iter().map(mm).collect();
                all.iter().filter(|w| w[2] < 0.0).all(|w| within(&hull, w))
                    && hull.iter().all(|p| (0..2).all(|k| p[k] > end(k, &f64::min, f64::MAX) - 0.01 && p[k] < end(k, &f64::max, f64::MIN) + 0.01))
            }),
            "no slab is the size of {all:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn models_go_out_to_kicad_and_come_back() {
    let dir = folder("kicad");
    for (a, b) in [(&KICAD[4], &KICAD[6]), (&KICAD[11], &KICAD[12])] {
        let (mut s, _) = placed(&dir, &pair(&dir, a, b), a.0, a.1);
        let r = s.run("export.kicad", json!({"dir": dir.join("out"), "name": "k"})).unwrap();
        assert!(!r["warnings"].to_string().contains("3D model"), "{r}");
        let board = std::fs::read_to_string(dir.join("out/k.kicad_pcb")).unwrap();
        assert_eq!(board.matches("${KIPRJMOD}/k.3dshapes/box.step").count(), 2);
        let (s, _) = place(&dir, &dir.join("out/k.pretty/TWO.kicad_mod"), a.0, a.1);
        let at = corners(&s, a.0);
        assert!(miss(&at, a) < 0.01 && miss(&at, b) < 0.01, "{} and {} mm", miss(&at, a), miss(&at, b));
        std::fs::remove_dir_all(dir.join("out")).unwrap();
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn models_go_out_to_altium_and_come_back() {
    let dir = folder("altium");
    for (a, b) in [(&KICAD[4], &KICAD[0]), (&KICAD[9], &KICAD[9])] {
        let (mut s, _) = placed(&dir, &pair(&dir, a, b), a.0, a.1);
        let r = s.run("export.altium", json!({"dir": dir.join("out")})).unwrap();
        assert!(!warned(&r, &["3D"]), "{r}");
        let prj = r["files"].as_array().unwrap().iter().filter_map(Value::as_str).find(|f| f.ends_with(".PrjPcb")).unwrap().to_string();
        let mut back = coppercraft_engine::session();
        back.run("project.import_altium", json!({"path": dir.join("out").join(prj)})).unwrap();
        let at = corners(&back, a.0);
        assert!(miss(&at, a) < 0.01 && miss(&at, b) < 0.01, "board: {} and {} mm", miss(&at, a), miss(&at, b));

        let r = s.run("library.export.altium", json!({"dir": dir.join("lib"), "name": "L"})).unwrap();
        assert!(r["models"] == 1 && !warned(&r, &["3D"]), "{r}");
        s.run("library.import.altium", json!({"files": [dir.join("lib/L.SchLib"), dir.join("lib/L.PcbLib")], "out": dir.join("back.cclib")})).unwrap();
        let parts = coppercraft_parts::cclib::load(&dir.join("back.cclib")).unwrap();
        assert_eq!(parts[0].models().count(), 2, "{:?}", parts[0].models().collect::<Vec<_>>());
        for (body, c) in parts[0].footprint.bodies.iter().zip([a, b]) {
            let (m, want) = (body.placement.unwrap(), [c.2[0], c.2[1], c.2[2]]);
            let got = [m.offset.x, m.offset.y, m.dz].map(|v| v as f64 / 1e6);
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.001) && m.rotation.iter().zip(c.3).all(|(g, w)| (g + w).rem_euclid(360.0) < 1e-3 || (g + w).rem_euclid(360.0) > 359.999), "{m:?}");
        }
        for d in ["out", "lib"] {
            std::fs::remove_dir_all(dir.join(d)).unwrap();
        }
        std::fs::remove_file(dir.join("back.cclib")).unwrap();
    }
    // Altium has no scale for a model, and the export says whose it left out.
    let (mut s, _) = placed(&dir, &pair(&dir, &KICAD[0], &KICAD[5]), false, 0.0);
    let r = s.run("export.altium", json!({"dir": dir.join("out")})).unwrap();
    assert!(warned(&r, &["TWO", "scaled"]), "{r}");
    let r = s.run("library.export.altium", json!({"dir": dir.join("lib")})).unwrap();
    assert!(warned(&r, &["TWO", "scaled"]), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_further_model_is_attached_sized_and_moved_with_the_origin() {
    let dir = folder("edit");
    let (mut s, _) = placed(&dir, &model(&quoted(&dir.join("box.step")), &KICAD[0]), false, 0.0);
    s.run("part.open", json!({"part": "TWO"})).unwrap();
    let e = s.run("part.model.set", json!({"part": "TWO", "path": "box.step", "body": 1})).unwrap_err().to_string();
    assert!(e.contains("part.body.add"), "{e}");
    s.run("part.body.add", json!({"part": "TWO", "height": "1mm"})).unwrap();
    s.run("part.model.set", json!({"part": "TWO", "path": "box.step", "body": 2})).unwrap();
    let e = s.run("part.body.set", json!({"part": "TWO", "body": 2, "scale": [1, 0, 1]})).unwrap_err().to_string();
    assert!(e.contains("real size"), "{e}");
    // Case 6, in our own terms, which turn the other way from KiCad's.
    s.run("part.body.set", json!({"part": "TWO", "body": 2, "offset": ["1mm", "2mm"], "dz": "3mm", "rotation": [-20, -35, -50], "scale": [0.5, 2, 1.5]})).unwrap();
    s.run("part.footprint.origin", json!({"part": "TWO", "to": "pin1"})).unwrap();
    s.run("part.save", json!({"part": "TWO"})).unwrap();
    s.run("pcb.component.set", json!({"designator": "U1", "footprint": "TWO"})).unwrap();
    let at: Vec<Vec3> = corners(&s, false).into_iter().map(|v| Vec3::new(v.x - 0.8, v.y, v.z)).collect();
    assert!(miss(&at, &KICAD[0]) < 0.01 && miss(&at, &KICAD[6]) < 0.01, "{} and {} mm", miss(&at, &KICAD[0]), miss(&at, &KICAD[6]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The STEP file holds the model's own solid, once, placed for each use of it.
#[test]
fn the_step_file_keeps_the_models_own_geometry() {
    let dir = folder("own");
    for pair_of in [[1, 4], [3, 2], [7, 7], [9, 9], [11, 11]] {
        let [a, b] = pair_of.map(|i| &KICAD[i]);
        let (mut s, _) = placed(&dir, &pair(&dir, a, b), a.0, a.1);
        let r = s.run("export.step", json!({"path": dir.join("own.step")})).unwrap();
        assert_eq!(r["models"], json!({"original": 1, "triangles": 0}), "{r}");
        let text = std::fs::read_to_string(dir.join("own.step")).unwrap();
        // The board's solid and the box, which both models name.
        assert_eq!(text.matches("MANIFOLD_SOLID_BREP(").count(), 2, "{pair_of:?}");
        assert_eq!(text.matches("MAPPED_ITEM('U1'").count(), 2, "{pair_of:?}");
        let step = coppercraft_models::mesh_of_step(text.as_bytes()).unwrap();
        let at: Vec<Vec3> = step.positions.iter().map(|v| {
            let face = if a.0 { -COPPER } else { coppercraft_3d::build(&s.project.boards[0], &StepModels::new(&s.project)).thickness + COPPER };
            Vec3::new(v.x - 30.0, v.y - 30.0, v.z - face)
        }).collect();
        assert!(miss(&at, a) < 0.01 && miss(&at, b) < 0.01, "{pair_of:?}: {} and {} mm", miss(&at, a), miss(&at, b));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A model that can't be copied as it is goes in as triangles, and the result says so.
#[test]
fn a_stretched_model_is_written_as_triangles_and_said() {
    let dir = folder("stretch");
    let (a, b) = (&KICAD[4], &KICAD[6]);
    let (mut s, _) = placed(&dir, &pair(&dir, a, b), false, 0.0);
    let r = s.run("export.step", json!({"path": dir.join("b.step")})).unwrap();
    assert_eq!(r["models"], json!({"original": 0, "triangles": 1}), "{r}");
    assert!(warned(&r, &["U1", "triangles", "stretches"]), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A mirrored model stays as triangles, and the warning says it mirrors.
#[test]
fn a_mirrored_model_is_written_as_triangles_and_said() {
    let dir = folder("mirror");
    let a = Case(false, 0.0, [1.0, 2.0, 0.5], [0.0; 3], [-1.0, 1.0, 1.0], [[0.0; 3]; 4]);
    let (mut s, _) = placed(&dir, &model(&quoted(&dir.join("box.step")), &a), false, 0.0);
    let r = s.run("export.step", json!({"path": dir.join("m.step")})).unwrap();
    assert_eq!(r["models"], json!({"original": 0, "triangles": 1}), "{r}");
    assert!(warned(&r, &["U1", "triangles", "mirror"]), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two parts sharing a model file read it once, not once for each part.
#[test]
fn parts_that_share_a_model_read_its_file_once() {
    struct Removing<'a> {
        inner: StepModels<'a>,
        calls: std::cell::Cell<usize>,
        remove_at: usize,
        file: PathBuf,
    }
    impl coppercraft_3d::Models for Removing<'_> {
        fn mesh(&self, r: &coppercraft_3d::ModelRef) -> Option<std::sync::Arc<coppercraft_3d::Mesh>> {
            let n = self.calls.get() + 1;
            self.calls.set(n);
            let m = self.inner.mesh(r);
            if n == self.remove_at {
                let _ = std::fs::remove_file(&self.file);
            }
            m
        }
    }
    let dir = folder("shared");
    let text = model(&quoted(&dir.join("box.step")), &KICAD[0]);
    std::fs::write(dir.join("TWO.kicad_mod"), format!("(footprint \"TWO\" (pad \"1\" smd rect (at -0.8 0) (size 0.9 0.9) (layers \"F.Cu\")) (pad \"2\" smd rect (at 0.8 0) (size 0.9 0.9) (layers \"F.Cu\")) {text})")).unwrap();
    let s = two_parts(&dir, &dir.join("TWO.kicad_mod"));
    let mut p = s.project;
    let mut board = p.boards[0].clone().into_inner();
    for c in &mut board.components {
        let mut comp = c.clone().into_inner();
        for b in &mut comp.footprint.bodies {
            if b.model.is_some() {
                b.model = None;
                b.file = dir.join("box.step").to_string_lossy().into_owned();
            }
        }
        *c = comp.into();
    }
    p.boards[0] = board.into();
    let models = Removing { inner: StepModels::new(&p), calls: 0.into(), remove_at: 4, file: dir.join("box.step") };
    let mut out = vec![];
    let mut warnings = vec![];
    let written = coppercraft_outjob::step::write_to(&p, 0, None, "x", &mut warnings, &models, &mut out).unwrap();
    assert_eq!((written.original, written.triangles), (2, 0), "{warnings:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
