//! A saved library names its 3D models from its own folder: one from elsewhere is copied into
//! `models/` beside it. No model is lost, and memory and file stay the same.

use coppercraft_engine::{Session, autosave, commands::part_3d::models_by_footprint};
use coppercraft_parts::cclib;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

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
        let old = std::fs::read_to_string(&file).unwrap().replace("\"models/", &format!("\"{}/", self.at("steps").display().to_string().replace('\\', "\\\\")));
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
    let lid = at.at("far").join("lid.step").to_string_lossy().into_owned();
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

/// What each model of part `id` in library `file` holds after the STEP header, by its path; none for one that is away.
fn on_file(file: &Path, id: &str) -> Vec<Option<String>> {
    let c = cclib::read(file).unwrap();
    let part = c.parts.iter().find(|p| p.id == id).unwrap();
    part.models().map(|m| std::fs::read_to_string(file.with_file_name(m)).ok().map(|t| t[14..].to_string())).collect()
}

fn some(held: [&str; 2]) -> Vec<Option<String>> {
    held.map(|h| Some(h.to_string())).to_vec()
}

#[test]
fn save_as_keeps_the_models_of_every_library_apart() {
    let at = Place::new("apart");
    drop(at.saved());
    at.as_022("proj");
    // A library beside the project's own, with other models under the same names, and one in a folder that has them above it.
    let mut c = cclib::read(&at.at("proj/t.cclib")).unwrap();
    c.parts.retain(|p| p.id == "BOX-1");
    let part = &mut c.parts[0];
    for (file, id, dir) in [("extra", "EXTRA-1", "models"), ("sub/deep", "DEEP-1", "../models"), ("sub/up", "UP-1", "../up")] {
        part.id = id.into();
        for (m, name) in part.models_mut().zip(["box", "lid"]) { *m = format!("{dir}/{name}.step") }
        std::fs::create_dir_all(at.at("proj/sub")).unwrap();
        part.footprint.name = format!("FP-{id}");
        cclib::write(&at.at(&format!("proj/{file}.cclib")), std::slice::from_ref(part), &[]).unwrap();
    }
    for (file, dir) in [("box", "models"), ("lid", "models"), ("box", "up"), ("lid", "up")] { at.step(&format!("proj/{dir}/{file}.step"), &format!("extra {file}")) }
    for file in ["box", "lid"] { at.step(&format!("two/up/{file}.step"), "other") }
    let mut s = at.open("proj/t.ccprj");
    for file in ["extra", "sub/deep", "sub/up"] { run(&mut s, "library.add", json!({"path": at.at(&format!("proj/{file}.cclib"))})); }
    run(&mut s, "part.open", json!({"part": "EXTRA-1"}));
    at.step("two/models/BOX.step", "other");
    run(&mut s, "project.save_copy", json!({"path": at.at("two/n.ccprj")}));
    // One of its models is away, and the project's own has that name at the new place.
    let r = run(&mut s, "project.save_as", json!({"path": at.at("one/n.ccprj")}));
    assert!(r["copied"].to_string().contains("extra.cclib"), "{r}");
    std::fs::remove_file(at.at("proj/models/lid.step")).unwrap();
    let mut old = at.open("proj/t.ccprj");
    run(&mut old, "project.save_copy", json!({"path": at.at("three/n.ccprj")}));
    std::fs::remove_dir_all(at.at("proj")).unwrap();
    for dir in ["one", "two"] {
        assert_eq!(on_file(&at.at(dir).join("n.cclib"), "BOX-1"), some(BOTH), "{dir}");
        assert_eq!(on_file(&at.at(dir).join("extra.cclib"), "EXTRA-1"), some(["extra box", "extra lid"]), "{dir}");
        assert_eq!(on_file(&at.at(dir).join("sub/deep.cclib"), "DEEP-1"), some(["extra box", "extra lid"]), "{dir}");
    }
    assert_eq!(on_file(&at.at("two/sub/up.cclib"), "UP-1"), some(["extra box", "extra lid"]));
    assert_eq!(models(&s, "EXTRA-1"), ["extra box", "extra lid"]);
    assert_eq!(models(&s, "BOX-1"), BOTH);
    assert!(s.unsaved_parts().is_empty());
    assert_eq!(on_file(&at.at("three/extra.cclib"), "EXTRA-1"), [Some("extra box".to_string()), None]);
}

#[test]
fn a_model_that_is_away_never_becomes_another_file() {
    let at = Place::new("hijack");
    let mut s = at.saved();
    std::fs::remove_file(at.at("proj/models/box.step")).unwrap();
    at.step("far/box.step", "far box");
    at.step("far/lid.step", "lid");
    at.part(&mut s, "BOX-2", "far");
    run(&mut s, "part.save", json!({"part": "BOX-2"}));
    assert_eq!(on_file(&at.at("proj/t.cclib"), "BOX-1"), [None, Some("lid".to_string())]);
    assert_eq!(on_file(&at.at("proj/t.cclib"), "BOX-2"), some(["far box", "lid"]));
}

#[test]
fn names_that_differ_only_in_case_are_kept_apart() {
    let at = Place::new("case");
    let mut s = at.saved();
    for (file, what) in [("Box", "far box"), ("LID", "lid")] { at.step(&format!("far/{file}.step"), what) }
    run(&mut s, "part.model.set", json!({"part": "BOX-1", "path": at.at("far/Box.step"), "copy": false}));
    run(&mut s, "part.model.set", json!({"part": "BOX-1", "path": at.at("far/LID.step"), "copy": false, "body": 2}));
    let e = s.run("part.model.set", json!({"part": "BOX-1", "path": at.at("far/Box.step")})).unwrap_err().to_string();
    assert!(e.contains("different model"), "{e}");
    run(&mut s, "part.save", json!({"part": "BOX-1"}));
    at.named("proj/t.cclib", &["models/Box-2.step", "models/lid.step"]);
    assert_eq!(models(&s, "BOX-1"), ["far box", "lid"]);
}

/// Runs itself again with KiCad's variables on a folder of the user's own, as a test cannot set them here.
#[test]
fn models_in_a_personal_folder_that_a_kicad_variable_names_are_copied() {
    let steps = std::env::var_os("KISYS3DMOD").filter(|_| std::env::var_os("MODEL_PATHS_CHILD").is_some());
    let Some(steps) = steps else {
        let at = Place::new("personal");
        let test = "model_paths::models_in_a_personal_folder_that_a_kicad_variable_names_are_copied";
        let mut c = std::process::Command::new(std::env::current_exe().unwrap());
        c.args([test, "--exact"]).env("MODEL_PATHS_CHILD", "1");
        for v in ["KISYS3DMOD", "KICAD10_3DMODEL_DIR", "KICAD6_3DMODEL_DIR"] { c.env(v, at.at("steps")); }
        let out = c.output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
        return;
    };
    let at = Place::new("personal-child");
    let mut s = at.saved();
    at.part(&mut s, "BOX-2", steps.to_str().unwrap());
    run(&mut s, "part.save", json!({"part": "BOX-2"}));
    at.named("proj/t.cclib", &CARRIED);
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@t", "-C"]).arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

#[test]
fn a_committed_library_has_the_models_it_names() {
    let at = Place::new("commit");
    drop(at.with_team());
    let (bare, work) = (at.at("team.git"), at.at("team"));
    std::fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "-q", "--bare", "-b", "main"]);
    // An older version pushed the library without them, and the repository ignores them.
    std::fs::write(work.join(".gitignore"), "*.step\n").unwrap();
    git(&work, &["init", "-q", "-b", "main"]);
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "first"]);
    git(&work, &["push", "-q", bare.to_str().unwrap(), "main"]);
    let mut s = at.open("proj/t.ccprj");
    s.cache = at.at("cache");
    let there = || git(&bare, &["ls-tree", "-r", "--name-only", "main"]);
    run(&mut s, "library.add", json!({"name": "shared", "url": bare, "path": "team.cclib", "use_library": true}));
    run(&mut s, "part.open", json!({"part": "TEAM-1"}));
    run(&mut s, "part.model.set", json!({"part": "TEAM-1", "path": at.at("steps/box.step")}));
    at.step("cache/shared/models/notes.step", "not named");
    let r = run(&mut s, "library.commit", json!({"name": "shared"}));
    assert_eq!((&r["models"], &r["models_missing"]), (&json!(["models/box.step"]), &json!(["models/lid.step"])), "{r}");
    assert_eq!(there(), ".gitignore\nmodels/box.step\nteam.cclib");
    // Only a model changed.
    at.step("cache/shared/models/lid.step", "lid");
    let r = run(&mut s, "library.commit", json!({"name": "shared"}));
    assert_eq!((&r["models"], &r["models_missing"]), (&json!(["models/lid.step"]), &json!([])), "{r}");
    assert_eq!(there(), ".gitignore\nmodels/box.step\nmodels/lid.step\nteam.cclib");
    assert_eq!(git(&at.at("cache/shared"), &["status", "--porcelain", "--untracked-files=all"]), "");
    let e = s.run("library.commit", json!({"name": "shared"})).unwrap_err().to_string();
    assert!(e.contains("no changes to commit"), "{e}");
}

/// TEAM-1 of team/team.cclib names a box that is not there, and U with its own is saved in library `file` beside it.
#[track_caller]
fn beside_a_missing_model(name: &str, file: &str, copy: bool, box_is: impl Fn(&str) -> bool) {
    let at = Place::new(name);
    let mut s = at.with_team();
    std::fs::remove_file(at.at("team/models/box.step")).unwrap();
    at.part(&mut s, "U", "steps");
    run(&mut s, "part.save", json!({"part": "U", "path": at.at(file)}));
    run(&mut s, "part.close", json!({"part": "U"}));
    let mut s = at.session();
    run(&mut s, "library.add", json!({"path": at.at("team/team.cclib")}));
    if file != "team/team.cclib" { run(&mut s, "library.add", json!({"path": at.at(file)})); }
    run(&mut s, "part.open", json!({"part": "U"}));
    at.step("new/box.step", "U's");
    run(&mut s, "part.model.set", json!({"part": "U", "path": at.at("new/box.step"), "copy": copy}));
    run(&mut s, "part.save", json!({"part": "U"}));
    assert_eq!(models(&s, "U"), ["U's", "lid"]);
    assert_eq!(on_file(&at.at(file), "U"), some(["U's", "lid"]));
    let c = cclib::read(&at.at(file)).unwrap();
    let name = &c.parts.iter().find(|p| p.id == "U").unwrap().model3d;
    assert!(box_is(name), "{name}");
    assert_eq!(on_file(&at.at("team/team.cclib"), "TEAM-1"), [None, Some("lid".to_string())]);
    let team = cclib::read(&at.at("team/team.cclib")).unwrap();
    assert_eq!(team.parts.iter().find(|p| p.id == "TEAM-1").unwrap().model3d, "models/box.step");
}

#[test]
fn the_name_of_a_missing_model_goes_to_no_other_part() {
    for copy in [true, false] {
        beside_a_missing_model(&format!("taken-{copy}"), "team/team.cclib", copy, |n| n.starts_with("models/box-"));
        beside_a_missing_model(&format!("beside-{copy}"), "team/other.cclib", copy, |n| n.starts_with("models/box-"));
    }
}

#[test]
fn beside_a_library_that_cannot_be_read_a_new_model_has_a_hash_in_its_name() {
    for copy in [true, false] {
        let at = Place::new(&format!("unread-{copy}"));
        let mut s = at.session();
        std::fs::write(at.at("team/broken.cclib"), "<<<<<<< not a library").unwrap();
        run(&mut s, "part.open", json!({"part": "RES-0603", "as": "U"}));
        run(&mut s, "part.save", json!({"part": "U", "path": at.at("team/team.cclib")}));
        run(&mut s, "part.model.set", json!({"part": "U", "path": at.at("steps/box.step"), "copy": copy}));
        run(&mut s, "part.save", json!({"part": "U"}));
        let name = cclib::read(&at.at("team/team.cclib")).unwrap().parts[0].model3d.clone();
        assert!(name.starts_with("models/box-") && name.len() == "models/box-12345678.step".len(), "{name}");
        run(&mut s, "part.save", json!({"part": "U"}));
        assert_eq!(cclib::read(&at.at("team/team.cclib")).unwrap().parts[0].model3d, name);
        assert_eq!(std::fs::read_dir(at.at("team/models")).unwrap().count(), 1);
    }
}

#[test]
fn a_library_given_by_a_bare_file_name_keeps_its_gaps() {
    // The second half runs as a process of its own, in the folder of the library.
    let half = "COPPERCRAFT_TEST_BARE_NAME";
    if std::env::var_os(half).is_some() {
        let mut s = coppercraft_engine::session();
        let r = run(&mut s, "library.import.altium", json!({"files": ["alt/U.SchLib", "alt/U.PcbLib"], "out": "L.cclib"}));
        assert_eq!(r["models"], 2, "{r}");
        run(&mut s, "part.open", json!({"part": "RES-0603", "as": "V"}));
        run(&mut s, "part.save", json!({"part": "V", "path": "L.cclib"}));
        run(&mut s, "part.model.set", json!({"part": "V", "path": "../steps/FP-U.step"}));
        run(&mut s, "part.save", json!({"part": "V"}));
        return;
    }
    let at = Place::new("bare");
    let mut s = at.session();
    at.part(&mut s, "U", "steps");
    run(&mut s, "part.save", json!({"part": "U", "path": at.at("proj/u.cclib")}));
    run(&mut s, "library.export.altium", json!({"library": at.at("proj/u.cclib"), "dir": at.at("team/alt"), "name": "U"}));
    at.step("steps/FP-U.step", "V's");
    let gap = coppercraft_parts::Part { id: "T".into(), model3d: "models/FP-U.step".into(), ..s.library.get("RES-0603").unwrap().clone() };
    cclib::save(&at.at("team/L.cclib"), &[gap]).unwrap();
    let test = "a_library_given_by_a_bare_file_name_keeps_its_gaps";
    let name = std::thread::current().name().unwrap_or(test).to_string();
    let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", &name]).env(half, "1").current_dir(at.at("team")).output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(on_file(&at.at("team/L.cclib"), "T"), [None]);
    assert_eq!(on_file(&at.at("team/L.cclib"), "V"), [Some("V's".to_string())]);
    assert!(!at.at("team/models/FP-U.step").exists());
}

#[test]
fn save_as_fills_no_gap_in_a_library_that_is_there() {
    let at = Place::new("gap");
    let mut s = at.saved();
    std::fs::create_dir_all(at.at("new")).unwrap();
    std::fs::copy(at.at("proj/t.cclib"), at.at("new/kept.cclib")).unwrap();
    run(&mut s, "project.save_as", json!({"path": at.at("new/n.ccprj")}));
    assert_eq!(on_file(&at.at("new/kept.cclib"), "BOX-1"), [None, None]);
    assert_eq!(on_file(&at.at("new/n.cclib"), "BOX-1"), some(BOTH));
}

#[test]
fn save_as_beside_a_library_that_cannot_be_read_leaves_the_plain_names_free() {
    let at = Place::new("gap-unread");
    let mut s = at.saved();
    std::fs::create_dir_all(at.at("new")).unwrap();
    std::fs::write(at.at("new/broken.cclib"), "<<<<<<< not a library").unwrap();
    run(&mut s, "project.save_as", json!({"path": at.at("new/n.ccprj")}));
    assert_eq!(on_file(&at.at("new/n.cclib"), "BOX-1"), some(BOTH));
    let mut there: Vec<String> = std::fs::read_dir(at.at("new/models")).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
    there.sort();
    assert!(there.len() == 2 && there[0].starts_with("box-") && there[1].starts_with("lid-"), "{there:?}");
}

#[test]
fn an_update_takes_a_model_renamed_only_in_case() {
    let at = Place::new("recase");
    drop(at.with_team());
    let (bare, work) = (at.at("team.git"), at.at("team"));
    std::fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "-q", "--bare", "-b", "main"]);
    git(&work, &["init", "-q", "-b", "main"]);
    let push = |what: &str| {
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "-m", what]);
        git(&work, &["push", "-q", bare.to_str().unwrap(), "main"]);
    };
    push("first");
    let mut s = at.open("proj/t.ccprj");
    s.cache = at.at("cache");
    run(&mut s, "library.add", json!({"name": "shared", "url": bare, "path": "team.cclib", "use_library": true}));
    git(&work, &["mv", "models/box.step", "models/Box.step"]);
    at.step("team/models/Box.step", "new box");
    let lib = at.at("team/team.cclib");
    std::fs::write(&lib, std::fs::read_to_string(&lib).unwrap().replace("models/box.step", "models/Box.step")).unwrap();
    push("second");
    run(&mut s, "library.update", json!({"name": "shared", "apply": true, "use_library": true}));
    assert_eq!(on_file(&at.at("cache/shared/team.cclib"), "TEAM-1"), some(["new box", "lid"]));
    assert_eq!(git(&at.at("cache/shared"), &["status", "--porcelain"]), "");
}

#[test]
fn an_update_never_replaces_a_model_git_does_not_have() {
    let at = Place::new("update");
    drop(at.with_team());
    let (bare, work) = (at.at("team.git"), at.at("team"));
    std::fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "-q", "--bare", "-b", "main"]);
    git(&work, &["init", "-q", "-b", "main"]);
    git(&work, &["add", "team.cclib"]);
    git(&work, &["commit", "-q", "-m", "first"]);
    git(&work, &["push", "-q", bare.to_str().unwrap(), "main"]);
    let mut s = at.open("proj/t.ccprj");
    s.cache = at.at("cache");
    run(&mut s, "library.add", json!({"name": "shared", "url": bare, "path": "team.cclib", "use_library": true}));
    git(&work, &["add", "models"]);
    git(&work, &["commit", "-q", "-m", "models"]);
    git(&work, &["push", "-q", bare.to_str().unwrap(), "main"]);
    // One is the same, the other is not, and git would replace it without a word as it is ignored.
    at.step("cache/shared/models/box.step", "box");
    at.step("cache/shared/models/lid.step", "mine");
    std::fs::write(at.at("cache/shared/.git/info/exclude"), "*.step\n").unwrap();
    let update = json!({"name": "shared", "apply": true, "use_library": true});
    let e = s.run("library.update", update.clone()).unwrap_err().to_string();
    assert!(e.contains("models/lid.step") && !e.contains("models/box.step") && e.contains("rename it") && e.contains("delete it"), "{e}");
    assert_eq!(std::fs::read_to_string(at.at("cache/shared/models/lid.step")).unwrap(), "ISO-10303-21; mine");
    assert_eq!(git(&at.at("cache/shared"), &["status", "--porcelain"]), "");
    std::fs::remove_file(at.at("cache/shared/models/lid.step")).unwrap();
    let r = run(&mut s, "library.update", update);
    assert_eq!(r["applied"], true, "{r}");
    assert_eq!(on_file(&at.at("cache/shared/team.cclib"), "TEAM-1"), some(BOTH));
    assert_eq!(git(&at.at("cache/shared"), &["status", "--porcelain"]), "");
}

#[test]
fn a_save_reads_only_the_models_that_changed() {
    let at = Place::new("reads");
    let mut s = at.with_team();
    run(&mut s, "project.save", json!({}));
    let record = std::fs::read(at.at("proj/t.cclib")).unwrap();
    // Change a file and give it this time, `ago` seconds back.
    let start = std::time::SystemTime::now();
    let set = |file: &str, what: &str, ago: u64| {
        at.step(file, what);
        std::fs::File::options().write(true).open(at.at(file)).unwrap().set_modified(start - std::time::Duration::from_secs(ago)).unwrap();
    };
    let c = cclib::read(&at.at("proj/t.cclib")).unwrap();
    let copy = c.parts.iter().find(|p| p.id == "TEAM-1").unwrap().model3d.clone();
    for file in ["team/models/box.step".to_string(), format!("proj/{copy}")] { set(&file, "box", 60) }
    run(&mut s, "project.save", json!({}));
    // The same size and time: not read again, which this can only show by a change that nobody sees.
    set("team/models/box.step", "BOX", 60);
    run(&mut s, "project.save", json!({}));
    assert_eq!(std::fs::read(at.at("proj/t.cclib")).unwrap(), record);
    // Another time, or another size: read.
    set("team/models/box.step", "BOX", 50);
    run(&mut s, "project.save", json!({}));
    assert_eq!(on_file(&at.at("proj/t.cclib"), "TEAM-1"), some(["BOX", "lid"]));
    set("team/models/box.step", "bigger", 50);
    run(&mut s, "project.save", json!({}));
    assert_eq!(on_file(&at.at("proj/t.cclib"), "TEAM-1"), some(["bigger", "lid"]));
}
