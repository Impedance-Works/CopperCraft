//! The libraries of the Projects panel: the project's own (with what is open and not saved yet),
//! then every library added to the project. Each lists its parts and, on their own, its
//! footprints: a part links to a footprint, and several parts may link to one.

use super::project_nodes::{Group, stem};
use crate::shell::footprint_tools::{Ask, What, parts_text};
use crate::shell::fp_choose::Target;
use crate::shell::{DocKind, Shell};
use coppercraft_engine::commands::{footprint, part_fp};
use coppercraft_parts::Part;
use egui::Ui;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub(super) struct Lib {
    pub title: String,
    /// Where it is, in words.
    pub file: String,
    /// Its file, if it is one on this computer.
    pub path: Option<PathBuf>,
    /// The name `library.remove` takes; None for the project's own library.
    pub remove: Option<String>,
    pub parts: Vec<PartRow>,
    pub footprints: Vec<FpRow>,
}

impl Lib {
    /// Names its own row in the folds.
    pub fn key(&self) -> String {
        format!("lib:{}", self.remove.as_deref().unwrap_or_default())
    }

    /// Names a row (a part id, a footprint name, or "" for the group) in the folds and the selection.
    pub fn row_key(&self, group: Group, row: &str) -> String {
        format!("{}|{}|{row}", self.key(), group.title())
    }

    /// Holds something that is not saved.
    pub fn dirty(&self) -> bool {
        self.parts.iter().any(|p| p.dirty) || self.footprints.iter().any(|f| f.dirty)
    }
}

pub(super) struct PartRow {
    pub id: String,
    pub footprint: String,
    /// It names no footprint and has no pads.
    pub symbol_only: bool,
    /// Has changes (or is new) and is not saved.
    pub dirty: bool,
    /// Not in any library yet, so it cannot be placed.
    unsaved: bool,
}

pub(super) struct FpRow {
    pub name: String,
    /// The parts that link to it.
    pub parts: Vec<String>,
    /// Open with changes that are not saved.
    pub dirty: bool,
    /// Open and never saved, so no library has it.
    unsaved: bool,
    /// The params that name it for the `footprint.*` commands.
    pub which: Value,
    file: Option<PathBuf>,
}

/// What the lists were made from: they are made again when any of it changes.
pub(super) type Made = ((u64, u64), u64, [usize; 5], Option<PathBuf>);

/// What a click or right-click in the section asked for.
pub(super) enum LibDo {
    Open(String, DocKind),
    Place(String),
    ChooseFootprint(String),
    /// Send these parts to a shared library.
    Contribute(Vec<String>),
    Remove(String),
    Command(&'static str),
    /// Start one in this library (None: the project's own).
    NewFootprint(Option<String>),
    OpenFootprint(Value),
    Ask(Ask),
    /// Select these parts in the library with this title.
    ShowParts(String, Vec<String>),
    FindOnBoard(String),
}

/// The right-click entries shared by Libraries and each library (None: the project's own).
pub(super) fn library_menu(ui: &mut Ui, library: Option<&str>, todo: &mut Option<LibDo>) {
    for (label, what) in [
        ("New Component", LibDo::Command("app.new.library.schematic_library")),
        ("New Footprint", LibDo::NewFootprint(library.map(String::from))),
        ("Add Existing Library...", LibDo::Command("app.library.add_existing")),
    ] {
        if ui.button(label).clicked() {
            *todo = Some(what);
            ui.close();
        }
    }
}

/// A library's right-click menu.
pub(super) fn lib_menu(ui: &mut Ui, lib: &Lib, todo: &mut Option<LibDo>) {
    library_menu(ui, lib.remove.as_deref(), todo);
    if let Some(name) = &lib.remove
        && ui.button("Remove from Project").on_hover_text("The library file is left as it is").clicked()
    {
        *todo = Some(LibDo::Remove(name.clone()));
        ui.close();
    }
}

/// A part's right-click menu.
pub(super) fn part_menu(ui: &mut Ui, part: &PartRow, picked: Vec<String>, todo: &mut Option<LibDo>) {
    for (label, kind) in [("Edit Symbol", DocKind::Schematic), ("Edit Footprint", DocKind::Pcb)] {
        if ui.button(label).clicked() {
            *todo = Some(LibDo::Open(part.id.clone(), kind));
            ui.close();
        }
    }
    if ui.button("Choose Footprint...").clicked() {
        *todo = Some(LibDo::ChooseFootprint(part.id.clone()));
        ui.close();
    }
    if ui.add_enabled(!part.unsaved, egui::Button::new("Place")).on_disabled_hover_text("Save the part first").clicked() {
        *todo = Some(LibDo::Place(part.id.clone()));
        ui.close();
    }
    ui.separator();
    let label = if picked.len() > 1 { format!("Contribute {} Parts...", picked.len()) } else { "Contribute Part...".into() };
    if ui.button(label).on_hover_text("Send to a shared library, with nothing of this project in it. Ctrl or Shift selects more parts.").clicked() {
        *todo = Some(LibDo::Contribute(picked));
        ui.close();
    }
}

/// How many parts link to a footprint, in words.
pub(super) fn used(f: &FpRow) -> String {
    match f.parts.len() {
        0 => String::new(),
        1 => "1 part".into(),
        n => format!("{n} parts"),
    }
}

/// The question `what` about a footprint of `lib`.
pub(super) fn ask(what: What, lib: &Lib, f: &FpRow) -> LibDo {
    LibDo::Ask(Ask::new(what, &f.name, f.which.clone(), f.unsaved, &lib.title, &f.parts))
}

/// A footprint's right-click menu.
pub(super) fn footprint_menu(ui: &mut Ui, lib: &Lib, f: &FpRow, todo: &mut Option<LibDo>) {
    let mut entry = |ui: &mut Ui, on: bool, label: &str, hint: &str, off: &str, what: &dyn Fn() -> LibDo| {
        if ui.add_enabled(on, egui::Button::new(label).shortcut_text(hint)).on_disabled_hover_text(off).clicked() {
            *todo = Some(what());
            ui.close();
        }
    };
    ui.set_min_width(230.0);
    entry(ui, true, "Open", "Double-click", "", &|| LibDo::OpenFootprint(f.which.clone()));
    entry(ui, true, "Rename...", "F2", "", &|| ask(What::Rename, lib, f));
    entry(ui, !f.unsaved, "Make a Copy...", "", "Save it first", &|| ask(What::Copy, lib, f));
    ui.separator();
    entry(ui, !f.parts.is_empty(), "Show Parts That Use It", &f.parts.len().to_string(), "No part links to it", &|| LibDo::ShowParts(lib.title.clone(), f.parts.clone()));
    entry(ui, !f.unsaved, "Find on the Board", "", "Save it first", &|| LibDo::FindOnBoard(f.name.clone()));
    ui.separator();
    let by = if f.parts.is_empty() { String::new() } else { format!("used by {}", used(f)) };
    entry(ui, f.parts.is_empty(), "Delete", &by, &format!("{} to it: choose another footprint there first", parts_text(&f.parts, "links", "link")), &|| ask(What::Delete, lib, f));
}

impl Shell {
    /// The project's own library, then the ones added to it, made once per change.
    pub(super) fn pn_libs(&mut self) -> Rc<Vec<Lib>> {
        self.update_document_changes();
        let s = &self.session;
        let made = (s.document_change_revision(), s.project_generation(), [s.library.parts.len(), s.footprints.len(), s.editing.len(), s.project.libraries.len(), s.pinned.len()], s.path.clone());
        if let Some((_, libs)) = self.pn.libs.as_ref().filter(|(m, _)| *m == made) {
            return libs.clone();
        }
        let libs = Rc::new(self.pn_list_libs());
        self.pn.libs = Some((made, libs.clone()));
        libs
    }

    fn pn_list_libs(&self) -> Vec<Lib> {
        let s = &self.session;
        let own = s.project_lib_path();
        let changed = |i: usize| self.document_changes.parts.get(i).copied().unwrap_or_default();
        let open: HashMap<&str, usize> = s.editing.iter().enumerate().map(|(i, p)| (p.id.as_str(), i)).collect();
        let row = |p: &Part, unsaved: bool| {
            let at = open.get(p.id.as_str());
            let p = at.map_or(p, |&i| &s.editing[i]);
            PartRow { id: p.id.clone(), footprint: p.footprint.name.clone(), symbol_only: p.symbol_only(), dirty: unsaved || at.is_some_and(|&i| changed(i) != (false, false)), unsaved }
        };
        // By library name, "" for the project's own. The last part with an id is the one it means.
        let mine: HashSet<&str> = s.project_parts.iter().map(String::as_str).collect();
        let mut parts: HashMap<&str, BTreeMap<&str, PartRow>> = HashMap::new();
        for p in &s.library.parts[s.library.base.min(s.library.parts.len())..] {
            let library = if mine.contains(p.id.as_str()) { "" } else if let Some((l, _)) = s.pinned.get(&p.id) { l } else { continue };
            parts.entry(library).or_default().insert(&p.id, row(p, false));
        }
        // A library's record of a built-in part is not loaded a second time.
        for (id, (library, _)) in s.pinned.iter().filter(|(id, _)| !mine.contains(id.as_str())) {
            if let Some(p) = s.library.get(id) {
                parts.entry(library).or_default().entry(&p.id).or_insert_with(|| row(p, false));
            }
        }
        for p in s.editing.iter().filter(|p| !footprint::is_footprint(&p.id) && s.library.get(&p.id).is_none()) {
            parts.entry("").or_default().insert(&p.id, row(p, true));
        }
        let mut footprints: HashMap<&str, Vec<FpRow>> = HashMap::new();
        for e in footprint::listed(s, own.as_deref(), false, |_| true) {
            let rows = footprints.entry(if e.library == "Project" { "" } else { e.library }).or_default();
            let mut which = json!({"footprint": e.footprint.name, "library": e.library});
            // Two of one name in a library are told apart by a part.
            if let (Some(before), Some(part)) = (rows.last_mut().filter(|r| r.name.eq_ignore_ascii_case(&e.footprint.name)), e.parts.first()) {
                which["part"] = json!(part);
                if let Some(p) = before.parts.first() { before.which["part"] = json!(p) }
            }
            rows.push(FpRow { name: e.footprint.name.clone(), parts: e.parts.iter().map(|p| p.to_string()).collect(), dirty: false, unsaved: false, which, file: e.file.map(Into::into) });
        }
        for (i, p) in s.editing.iter().enumerate() {
            let file = part_fp::save_path(s, &p.id);
            let name = &p.footprint.name;
            let saved = footprints.values_mut().flatten().find(|r| r.file == file && r.name.eq_ignore_ascii_case(name));
            match (saved, footprint::is_footprint(&p.id)) {
                (Some(r), true) => r.dirty = changed(i).1,
                // An open part that was just linked to it counts before it is saved.
                (Some(r), false) => if !r.parts.contains(&p.id) { r.parts.push(p.id.clone()) },
                (None, true) => {
                    let library = s.pinned.values().find(|(_, f)| Some(f) == file.as_ref()).map_or("", |(l, _)| l);
                    let rows = footprints.entry(library).or_default();
                    let at = rows.partition_point(|r| r.name.to_lowercase() < name.to_lowercase());
                    rows.insert(at, FpRow { name: name.clone(), parts: vec![], dirty: true, unsaved: true, which: json!({"footprint": name}), file });
                }
                (None, false) => {}
            }
        }
        let mut lib = |key: &str, title: String, file: String, path: Option<PathBuf>| Lib {
            title, file, path,
            remove: (!key.is_empty()).then(|| key.to_string()),
            parts: parts.remove(key).unwrap_or_default().into_values().collect(),
            footprints: footprints.remove(key).unwrap_or_default(),
        };
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let own_file = own.as_deref().map(name);
        let mut libs = vec![match own.clone() {
            Some(f) => lib("", stem(&f), name(&f), Some(f)),
            None => lib("", "Project library".into(), "Project library (not saved yet)".into(), None),
        }];
        let dir = s.path.as_deref().map(|p| if p.is_dir() { p } else { p.parent().unwrap_or(p) });
        for l in s.project.libraries.iter().filter(|l| !(l.url.is_empty() && (l.name == "project" || Some(&l.path) == own_file.as_ref()))) {
            let path = Path::new(&l.path);
            libs.push(if l.url.is_empty() {
                lib(&l.name, stem(path), l.path.clone(), dir.map(|d| d.join(path)))
            } else {
                lib(&l.name, l.name.clone(), format!("{} in {} (git {})", l.path, l.url, &l.rev[..l.rev.len().min(8)]), None)
            });
        }
        libs
    }

    pub(super) fn pn_lib_do(&mut self, what: LibDo) {
        match what {
            LibDo::Open(id, DocKind::Pcb) => self.lib_edit_footprint(&id),
            LibDo::Open(id, kind) => self.lib_open_part(&id, kind),
            LibDo::Place(id) => self.pn_place(id),
            LibDo::ChooseFootprint(id) => self.choose_footprint(Target::Part(id)),
            LibDo::Contribute(parts) => self.contribute_open(parts),
            LibDo::Remove(name) => {
                self.engine("library.remove", json!({"name": name}));
            }
            LibDo::Command(id) => self.dispatch(id),
            LibDo::NewFootprint(library) => self.fp_new(library.as_deref()),
            LibDo::OpenFootprint(which) => self.fp_open(which, None),
            LibDo::Ask(ask) => self.pn.fp_ask = Some(ask),
            LibDo::ShowParts(library, parts) => self.pn_show_parts(&library, &parts),
            LibDo::FindOnBoard(name) => self.fp_find_on_board(&name),
        }
    }

    /// Select `parts` in the library titled `library`, unfolded and scrolled to.
    pub(in crate::shell) fn pn_show_parts(&mut self, library: &str, parts: &[String]) {
        self.show_panel("view.panel.projects");
        let libs = self.pn_libs();
        let Some(lib) = libs.iter().find(|l| l.title == library) else { return };
        let keys = lib.parts.iter().filter(|p| parts.contains(&p.id)).map(|p| lib.row_key(Group::Parts, &p.id)).collect();
        self.pn.tree.reveal(["libs".into(), lib.key(), lib.row_key(Group::Parts, "")], keys);
        self.pn.find.clear();
    }

    /// Ask for a .cclib file and list it in the project.
    pub(in crate::shell) fn lib_add_dialog(&mut self) {
        if let Some(path) = crate::shell::dialog::FileDialog::new().set_title("Library to add to the project").add_filter("CopperCraft library", &["cclib"]).pick_file() {
            self.lib_add(&path);
        }
    }

    pub(in crate::shell) fn lib_add(&mut self, path: &std::path::Path) {
        if self.engine("library.add", json!({"path": path})).is_some() {
            self.show_panel("view.panel.projects");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_of_built_in_parts_lists_them() {
        let dir = std::env::temp_dir().join(format!("cc-std-copy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Shell::new(&egui::Context::default(), None);
        let part = s.session.library.get("RES-0603").unwrap().clone();
        coppercraft_parts::cclib::merge_into(&dir.join("std-copy.cclib"), [part]).unwrap();
        s.session.run("library.add", serde_json::json!({"path": dir.join("std-copy.cclib")})).unwrap();
        let libs = s.pn_libs();
        let lib = libs.iter().find(|l| l.title == "std-copy").expect("the library is in the tree");
        assert_eq!(lib.parts.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["RES-0603"]);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_library_lists_parts_and_footprints_apart_with_who_links_to_what() {
        let dir = std::env::temp_dir().join(format!("coppercraft-pnlibs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Shell::new(&egui::Context::default(), None);
        let mut run = |id: &str, v: Value| s.session.run(id, v).unwrap();
        run("project.save", json!({"path": dir.join("Sensor.ccprj")}));
        for (id, footprint) in [("A", "R_0603_1608Metric"), ("B", "R_0603_1608Metric"), ("C", "")] {
            run("part.new", json!({"id": id}));
            run("part.pin.add", json!({"part": id, "at": [0, 0], "side": "left", "number": "1"}));
            if !footprint.is_empty() {
                run("part.footprint.use", json!({"part": id, "from": "RES-0603"}));
            }
            run("part.save", json!({"part": id}));
            run("part.close", json!({"part": id}));
        }
        run("footprint.new", json!({"name": "TP-1MM"}));
        let libs = s.pn_libs();
        assert_eq!((libs.len(), libs[0].title.as_str()), (1, "Sensor"));
        let linked = s.session.library.get("A").unwrap().footprint.name.clone();
        assert_eq!(libs[0].parts.iter().map(|p| (p.id.as_str(), p.footprint.as_str(), p.dirty)).collect::<Vec<_>>(), [("A", linked.as_str(), false), ("B", &linked, false), ("C", "", false)]);
        let rows = |l: &Lib| l.footprints.iter().map(|f| (f.name.clone(), f.parts.len(), f.dirty)).collect::<Vec<_>>();
        assert_eq!(rows(&libs[0]), [(linked.clone(), 2, false), ("TP-1MM".into(), 0, true)]);
        assert!(Rc::ptr_eq(&libs, &s.pn_libs()), "made once until something changes");
        // Saved, the star goes; edited, the shared one gets it and its parts do not.
        s.session.run("part.pad.add", json!({"part": "footprint:TP-1MM", "at": [0, 0], "size": ["1mm", "1mm"]})).unwrap();
        s.session.run("footprint.save", json!({"footprint": "TP-1MM"})).unwrap();
        let which = s.pn_libs()[0].footprints[0].which.clone();
        s.session.run("footprint.open", which).unwrap();
        s.session.run("part.pad.add", json!({"part": format!("footprint:{linked}"), "at": ["5mm", 0], "size": ["1mm", "1mm"]})).unwrap();
        let libs = s.pn_libs();
        assert_eq!(rows(&libs[0]), [(linked, 2, true), ("TP-1MM".into(), 0, false)]);
        assert!(libs[0].parts.iter().all(|p| !p.dirty));
        // Show Parts That Use It selects them.
        s.pn_show_parts("Sensor", &["A".into(), "B".into()]);
        assert_eq!(s.pn.tree.selected(), [libs[0].row_key(Group::Parts, "A"), libs[0].row_key(Group::Parts, "B")]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Clicks on the rows of the Projects panel, with the keys held.
    #[test]
    fn ctrl_and_shift_select_several_parts_and_a_right_click_keeps_them() {
        use egui::{Event, Modifiers, PointerButton, Pos2, Rect, Shape};
        let dir = std::env::temp_dir().join(format!("coppercraft-pnpick-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        let part = s.session.library.get("RES-0603").unwrap().clone();
        coppercraft_parts::cclib::merge_into(&dir.join("t.cclib"), ["AAA", "BBB", "CCC", "DDD"].map(|id| coppercraft_parts::Part { id: id.into(), ..part.clone() })).unwrap();
        s.session.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
        // Adding a library reads them all again.
        coppercraft_parts::cclib::merge_into(&dir.join("other.cclib"), [part]).unwrap();
        s.session.run("library.add", json!({"path": dir.join("other.cclib")})).unwrap();
        let frame = |s: &mut Shell, modifiers, mut events: Vec<Event>| {
            events.insert(0, Event::ModifiersChanged(modifiers));
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 900.0))), events, focused: true, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| s.pn_projects(ui));
            out.textures_delta.clear();
            out.shapes.iter().filter_map(|x| if let Shape::Text(t) = &x.shape { Some((t.galley.job.text.clone(), t.pos)) } else { None }).collect::<Vec<_>>()
        };
        let click = |s: &mut Shell, id: &str, button, modifiers| {
            for _ in 0..2 { frame(s, modifiers, vec![]); }
            let shown = frame(s, modifiers, vec![]);
            let at = shown.iter().find(|(t, _)| t == id).unwrap_or_else(|| panic!("no {id} in {shown:?}")).1 + egui::vec2(4.0, 4.0);
            frame(s, modifiers, vec![Event::PointerMoved(at)]);
            for pressed in [true, false] { frame(s, modifiers, vec![Event::PointerButton { pos: at, button, pressed, modifiers }]); }
            let texts: Vec<String> = frame(s, modifiers, vec![]).into_iter().map(|t| t.0).collect();
            let picked: Vec<String> = s.pn.tree.selected().iter().map(|k| k.rsplit('|').next().unwrap().to_string()).collect();
            (picked.join(" "), texts)
        };
        let (left, right, none) = (PointerButton::Primary, PointerButton::Secondary, Modifiers::NONE);
        assert_eq!(click(&mut s, "AAA", left, none).0, "AAA");
        assert_eq!(click(&mut s, "CCC", left, Modifiers::COMMAND).0, "AAA CCC");
        assert_eq!(click(&mut s, "AAA", left, Modifiers::COMMAND).0, "CCC");
        click(&mut s, "BBB", left, none);
        assert_eq!(click(&mut s, "DDD", left, Modifiers::SHIFT).0, "BBB CCC DDD");
        let (picked, texts) = click(&mut s, "CCC", right, none);
        assert_eq!(picked, "BBB CCC DDD");
        assert!(texts.iter().any(|t| t == "Contribute 3 Parts..."), "{texts:?}");
        let _ = std::fs::remove_dir_all(dir);
    }
}
