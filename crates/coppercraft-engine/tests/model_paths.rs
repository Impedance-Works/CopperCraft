//! A saved library names its 3D models from its own folder: one from elsewhere is copied into
//! `models/` beside it. No model is lost, and memory and file stay the same.

use coppercraft_engine::{Session, autosave, commands::part_3d::models_by_footprint};
use coppercraft_parts::cclib;
use serde_json::{Value, json};
use std::path::PathBuf;

/// A folder with the STEP files a part links to in `steps`, outside every project.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Place {
        let root = std::env::temp_dir().join(format!("coppercraft-model-paths-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let at = Place(root);
        for dir in ["steps", "proj", "team"] { std::fs::create_dir_all(at.at(dir)).unwrap() }
        for file in ["box", "lid"] { at.step(&format!("steps/{file}.step"), file) }
        at
    }

    fn at(&self, file: &str) -> PathBuf {
        self.0.join(file)
    }

    fn step(&self, file: &str, what: &str) {
        std::fs::create_dir_all(self.at(file).parent().unwrap()).unwrap();
        std::fs::write(self.at(file), format!("ISO-10303-21; {what}")).unwrap();
    }

    fn session(&self) -> Session {
        let mut s = coppercraft_engine::session();
        s.unsaved_autosave = self.at("unsaved");
        s
    }

    /// Open a project the way the app does: read in a session of its own, set up afterwards.
    fn open(&self, file: &str) -> Session {
        let mut s = coppercraft_engine::session();
        run(&mut s, "project.open", json!({"path": self.at(file)}));
        s.unsaved_autosave = self.at("unsaved");
        s.track_document_saves();
        s
    }

    /// A saved design with BOX-1 placed and open: its models, one of the part and one of a body, are in `steps`.
    fn saved(&self) -> Session {
        let mut s = self.session();
        run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
        self.part(&mut s, "BOX-1", "steps");
        let part = s.editing[0].clone();
        s.add_project_part(part);
        run(&mut s, "part.close", json!({"part": "BOX-1"}));
        run(&mut s, "part.open", json!({"part": "BOX-1"}));
        place(&mut s, "BOX-1");
        run(&mut s, "project.save", json!({"path": self.at("proj/t.ccprj")}));
        s
    }

    /// Open a new part `id` with a footprint `FP-<id>` and the two models in `dir`.
    fn part(&self, s: &mut Session, id: &str, dir: &str) {
        run(s, "part.open", json!({"part": "RES-0603", "as": id}));
        run(s, "part.footprint.copy", json!({"part": id, "name": format!("FP-{id}")}));
        for _ in 0..2 { run(s, "part.body.add", json!({"part": id, "height": "1mm"})); }
        run(s, "part.model.set", json!({"part": id, "path": self.at(dir).join("box.step"), "copy": false}));
        run(s, "part.model.set", json!({"part": id, "path": self.at(dir).join("lid.step"), "copy": false, "body": 2}));
    }

    /// A project that lists team/team.cclib, whose TEAM-1 has its models beside it and is placed.
    fn with_team(&self) -> Session {
        let mut s = self.saved();
        self.part(&mut s, "TEAM-1", "steps");
        run(&mut s, "part.save", json!({"part": "TEAM-1", "path": self.at("team/team.cclib")}));
        self.named("team/team.cclib", &["models/box.step", "models/lid.step"]);
        run(&mut s, "part.close", json!({"part": "TEAM-1"}));
        let mut s = self.open("proj/t.ccprj");
        run(&mut s, "library.add", json!({"path": self.at("team/team.cclib")}));
        place(&mut s, "TEAM-1");
        // The project's own files of those names are other models.
        for file in ["box", "lid"] { self.step(&format!("proj/models/{file}.step"), "mine") }
        s
    }

    /// The models that library `file` names, each once.
    #[track_caller]
    fn named(&self, file: &str, models: &[&str]) {
        let c = cclib::read(&self.at(file)).unwrap();
        let mut found: Vec<&str> = c.parts.iter().flat_map(|p| p.models()).collect();
        found.sort_unstable();
        found.dedup();
        assert_eq!(found, models);
    }

    /// Give a library file the full paths that 0.2.2 wrote, and take its copies away.
    fn as_022(&self, dir: &str) {
        let file = self.at(dir).join("t.cclib");
        let old = std::fs::read_to_string(&file).unwrap().replace("\"models/", &format!("\"{}/", self.at("steps").display()));
        std::fs::write(file, old).unwrap();
        std::fs::remove_dir_all(self.at(dir).join("models")).unwrap();
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn place(s: &mut Session, id: &str) {
    run(s, "sch.place.part", json!({"sheet": 0, "part": id, "at": ["1000mil", "1000mil"]}));
}

/// What the models of part `id`, as open or else in the library, hold after the STEP header.
fn models(s: &Session, id: &str) -> Vec<String> {
    let part = s.editing.iter().find(|p| p.id == id).or_else(|| s.library.get(id)).unwrap_or_else(|| panic!("no {id}")).clone();
    let (models, warnings) = models_by_footprint(s, None, &[part]);
    assert_eq!(warnings, Vec::<String>::new());
    let mut held: Vec<String> = models.into_values().map(|(_, b)| String::from_utf8(b[14..].to_vec()).unwrap()).collect();
    held.sort();
    held
}

const BOTH: [&str; 2] = ["box", "lid"];
const CARRIED: [&str; 2] = ["models/box.step", "models/lid.step"];

#[test]
fn a_save_brings_the_models_and_the_folder_can_move() {
    let at = Place::new("first");
    let mut s = at.saved();
    at.named("proj/t.cclib", &CARRIED);
    let first = std::fs::read(at.at("proj/t.cclib")).unwrap();
    run(&mut s, "project.save", json!({}));
    assert_eq!(std::fs::read(at.at("proj/t.cclib")).unwrap(), first);
    assert_eq!(&cclib::load(&at.at("proj/t.cclib")).unwrap()[0], s.library.get("BOX-1").unwrap());
    // Undo gives the open part back as the file has it.
    run(&mut s, "part.set", json!({"part": "BOX-1", "description": "x"}));
    s.undo();
    assert!(s.unsaved_parts().is_empty());
    // Whatever compares memory with the file finds them the same.
    run(&mut s, "footprint.rename", json!({"footprint": "FP-BOX-1", "to": "FP-A"}));
    run(&mut s, "footprint.open", json!({"footprint": "FP-A"}));
    run(&mut s, "part.body.set", json!({"part": "footprint:FP-A", "body": 1, "height": "2mm"}));
    assert_eq!(run(&mut s, "footprint.save", json!({"footprint": "FP-A"}))["parts_updated"], json!(["BOX-1"]));
    run(&mut s, "part.open", json!({"part": "RES-0603", "as": "OTHER"}));
    run(&mut s, "part.footprint.use", json!({"part": "OTHER", "from": "BOX-1"}));
    assert_eq!(run(&mut s, "part.save", json!({"part": "OTHER"}))["shared_updated"], Value::Null);
    run(&mut s, "project.save", json!({}));
    assert!(s.unsaved_parts().is_empty() && !s.dirty);
    std::fs::rename(at.at("proj"), at.at("moved")).unwrap();
    std::fs::remove_dir_all(at.at("steps")).unwrap();
    for id in ["BOX-1", "OTHER"] { assert_eq!(models(&at.open("moved/t.ccprj"), id), BOTH) }
}

#[test]
fn full_paths_of_022_go_at_the_next_save() {
    let at = Place::new("old");
    drop(at.saved());
    let short = std::fs::read(at.at("proj/t.cclib")).unwrap();
    at.as_022("proj");
    let mut s = at.open("proj/t.ccprj");
    run(&mut s, "part.open", json!({"part": "BOX-1"}));
    assert_eq!(models(&s, "BOX-1"), BOTH);
    assert!(!at.at("proj/models").exists(), "opening copies nothing");
    // The app saves a copy of the session, and the open one takes over what that did.
    let mut here = s.clone();
    run(&mut s, "project.save", json!({}));
    here.take_save(s.clone());
    assert_eq!((&here.editing, here.unsaved_parts().len()), (&s.editing, 0));
    assert_eq!(std::fs::read(at.at("proj/t.cclib")).unwrap(), short);
    assert!(s.unsaved_parts().is_empty());
    assert_eq!(models(&s, "BOX-1"), BOTH);
}

#[test]
fn files_of_one_name_and_files_that_cannot_be_read_are_kept_apart() {
    let at = Place::new("names");
    let mut s = at.saved();
    for file in ["box", "lid"] { at.step(&format!("far/{file}.step"), &format!("far {file}")) }
    at.part(&mut s, "BOX-2", "far");
    std::fs::write(at.at("far/lid.step"), "not a model").unwrap();
    run(&mut s, "part.save", json!({"part": "BOX-2"}));
    let lid = at.at("far/lid.step").to_string_lossy().into_owned();
    let mut all = vec![lid.as_str(), "models/box-2.step", "models/box.step", "models/lid.step"];
    all.sort_unstable();
    at.named("proj/t.cclib", &all);
    at.step("far/lid.step", "far lid");
    assert_eq!(models(&s, "BOX-1"), BOTH);
    assert_eq!(models(&s, "BOX-2"), ["far box", "far lid"]);
}

#[test]
fn save_as_takes_the_models_along() {
    let at = Place::new("save-as");
    let mut s = at.saved();
    // Its models are away while it is saved elsewhere, then back.
    at.as_022("proj");
    let mut s2 = at.open("proj/t.ccprj");
    std::fs::rename(at.at("steps"), at.at("away")).unwrap();
    run(&mut s2, "project.save_as", json!({"path": at.at("one/n.ccprj")}));
    std::fs::rename(at.at("away"), at.at("steps")).unwrap();
    assert_eq!(models(&s2, "BOX-1"), BOTH);
    run(&mut s, "project.save", json!({"overwrite": true}));
    for file in ["box", "lid"] { at.step(&format!("proj/models/{file}.step"), file) }
    // The new folder has another model of that name; the copy leaves the open design as it is.
    at.step("two/models/box.step", "other");
    at.step("three/models/box.step", "other");
    let r = run(&mut s, "project.save_copy", json!({"path": at.at("two/n.ccprj")}));
    assert!(r["copied"].to_string().contains("box-2.step"), "{r}");
    run(&mut s, "project.save_copy", json!({"path": at.at("two/n.ccprj"), "overwrite": true}));
    assert_eq!((models(&s, "BOX-1"), s.unsaved_parts().len()), (BOTH.map(String::from).to_vec(), 0));
    // An edit not saved yet, with a model only the old folder has.
    at.step("proj/models/new.step", "new");
    run(&mut s, "part.model.set", json!({"part": "BOX-1", "path": "models/new.step"}));
    run(&mut s, "project.save_as", json!({"path": at.at("three/n.ccprj")}));
    assert_eq!(models(&s, "BOX-1"), ["lid", "new"]);
    s.undo();
    assert_eq!(models(&s, "BOX-1"), BOTH);
    assert!(s.unsaved_parts().is_empty());
    for dir in ["two", "three"] {
        at.named(&format!("{dir}/n.cclib"), &["models/box-2.step", "models/lid.step"]);
        assert_eq!(models(&at.open(&format!("{dir}/n.ccprj")), "BOX-1"), BOTH);
    }
}

#[test]
fn a_removed_library_leaves_the_models_of_its_parts() {
    let at = Place::new("remove");
    let mut s = at.with_team();
    assert_eq!(models(&s, "TEAM-1"), BOTH);
    let r = run(&mut s, "library.remove", json!({"name": "team"}));
    assert_eq!(r["kept_in_project"], json!(["TEAM-1"]));
    assert_eq!(models(&s, "TEAM-1"), BOTH);
    // The same part from the other folder is no change.
    let r = run(&mut s, "library.update_from", json!({"library": at.at("team/team.cclib")}));
    assert_eq!((&r["changed"], &r["same"]), (&json!([]), &json!(1)));
    run(&mut s, "project.save", json!({}));
    assert_eq!(models(&at.open("proj/t.ccprj"), "TEAM-1"), BOTH);
}

#[test]
fn a_project_has_the_models_of_the_libraries_it_lists() {
    let at = Place::new("record");
    let mut s = at.with_team();
    run(&mut s, "project.save", json!({}));
    let record = std::fs::read(at.at("proj/t.cclib")).unwrap();
    std::fs::rename(at.at("team"), at.at("away")).unwrap();
    run(&mut s, "project.save", json!({}));
    assert_eq!(std::fs::read(at.at("proj/t.cclib")).unwrap(), record, "a library away for a while changes nothing");
    assert_eq!(models(&at.open("proj/t.ccprj"), "TEAM-1"), BOTH);
}

#[test]
fn parts_taken_from_another_library_bring_their_models() {
    let at = Place::new("take");
    let mut s = at.with_team();
    run(&mut s, "part.open", json!({"part": "TEAM-1", "as": "MINE-1"}));
    assert_eq!(models(&s, "MINE-1"), BOTH);
    run(&mut s, "part.save", json!({"part": "MINE-1"}));
    let mut other = at.open("proj/t.ccprj");
    run(&mut other, "library.update_from", json!({"library": at.at("team/team.cclib"), "apply": true, "add": true}));
    std::fs::remove_dir_all(at.at("team")).unwrap();
    assert_eq!((models(&s, "MINE-1"), models(&other, "TEAM-1")), (BOTH.map(String::from).to_vec(), BOTH.map(String::from).to_vec()));
}

#[test]
fn undo_after_a_save_to_another_library_finds_the_models() {
    let at = Place::new("undo");
    let mut s = at.saved();
    at.step("steps/new.step", "new");
    run(&mut s, "part.model.set", json!({"part": "BOX-1", "path": at.at("steps/new.step")}));
    run(&mut s, "part.save", json!({"part": "BOX-1", "path": at.at("team/team.cclib")}));
    assert_eq!(models(&s, "BOX-1"), ["lid", "new"]);
    assert!(s.unsaved_parts().is_empty());
    s.undo();
    assert_eq!(models(&s, "BOX-1"), BOTH);
    run(&mut s, "part.save", json!({"part": "BOX-1"}));
    at.named("team/team.cclib", &CARRIED);
    s.redo();
    assert_eq!(models(&s, "BOX-1"), ["lid", "new"]);
}

#[test]
fn an_autosave_copies_no_models_and_recovery_finds_them() {
    let at = Place::new("recover");
    let mut s = at.saved();
    at.step("far/box.step", "far");
    run(&mut s, "part.model.set", json!({"part": "BOX-1", "path": at.at("far/box.step"), "copy": false}));
    autosave::write(&s).unwrap();
    autosave::let_go(&s);
    let mut s = at.open("proj/t.ccprj");
    run(&mut s, "project.recover", json!({}));
    assert_eq!(models(&s, "BOX-1"), ["far", "lid"]);
    assert!(!at.at("proj/models/box-2.step").exists());
    run(&mut s, "part.save", json!({"part": "BOX-1"}));
    at.named("proj/t.cclib", &["models/box-2.step", "models/lid.step"]);
    assert_eq!(models(&s, "BOX-1"), ["far", "lid"]);
}
