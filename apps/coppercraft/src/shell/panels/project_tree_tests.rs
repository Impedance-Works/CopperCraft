use super::*;
use crate::shell::{dialog, home, new_project};
use egui::{Event, Pos2, Rect, pos2};

/// A shell with a bundled example open.
fn example(name: &str) -> Shell {
    let mut s = Shell::new(&egui::Context::default(), None);
    let example = home::EXAMPLES.iter().find(|e| e.path.contains(name)).unwrap();
    s.session = new_project::session_from(&new_project::script(example.source)).unwrap();
    s.session.track_document_saves();
    s.rebuild_docs();
    s.home.active = false;
    s
}

/// The rows as text: two spaces per level, then the name, `*` if not saved, and the marks.
fn rows(s: &mut Shell) -> Vec<String> {
    let libs = s.pn_libs();
    s.pt_tree(&libs);
    let lines = s.pt_lines(&libs);
    let row = |l: &Line| {
        let name = match l.at {
            At::Node(i) => format!("{}{}", s.pn.tree.nodes[i].label, if s.pn.tree.nodes[i].dirty { " *" } else { "" }),
            At::Group(_, g, n) => format!("{} {n}", g.title()),
            At::Part(lib, i) => libs[lib].parts[i].id.clone(),
            At::Inside(lib, i, kind) => if kind == DocKind::Schematic { "Symbol".into() } else { libs[lib].parts[i].footprint.clone() },
            At::Footprint(lib, i) => libs[lib].footprints[i].name.clone(),
            At::More(n) => format!("{n} more"),
            At::Heading(t) => t.to_string(),
            At::Found(i) => s.pn.found.as_ref().unwrap().1[i].name.clone(),
            At::Nothing => "Nothing found".into(),
        };
        let mark = l.check.mark().map(|m| format!(" {m:?}")).unwrap_or_default();
        format!("{}{name}{mark}{}", "  ".repeat(l.depth), l.git.map(|g| format!(" {g:?}")).unwrap_or_default())
    };
    lines.iter().map(row).collect()
}

fn row(s: &mut Shell, name: &str) -> String {
    rows(s).into_iter().find(|r| r.trim_start().trim_end_matches(" *").split(" *").next().is_some_and(|r| r == name || r.starts_with(&format!("{name} ")))).unwrap_or_else(|| panic!("no row {name}")).trim().to_string()
}

/// One frame of the panel.
fn draw(ctx: &egui::Context, s: &mut Shell, events: Vec<Event>) -> egui::FullOutput {
    let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(300.0, 700.0)));
    ctx.run_ui(egui::RawInput { screen_rect, events, focused: true, ..Default::default() }, |ui| s.pn_projects(ui))
}

/// One frame of the panel, and where each text is.
fn frame(ctx: &egui::Context, s: &mut Shell, events: Vec<Event>) -> Vec<(String, Rect)> {
    let mut out = draw(ctx, s, events);
    out.textures_delta.clear();
    out.shapes.iter().filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2()))) } else { None }).collect()
}

/// Whether the row at `at` is drawn selected.
fn is_selected(ctx: &egui::Context, s: &mut Shell, at: Pos2) -> bool {
    let mut out = draw(ctx, s, vec![]);
    out.textures_delta.clear();
    let soft = Tokens::get().accent_soft;
    out.shapes.iter().any(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.fill == soft && r.rect.contains(at)))
}

fn click(ctx: &egui::Context, s: &mut Shell, at: Pos2, button: egui::PointerButton) -> Vec<(String, Rect)> {
    frame(ctx, s, vec![Event::PointerMoved(at)]);
    for pressed in [true, false] {
        frame(ctx, s, vec![Event::PointerButton { pos: at, pressed, button, modifiers: egui::Modifiers::NONE }]);
    }
    frame(ctx, s, vec![])
}

fn at(texts: &[(String, Rect)], name: &str) -> Pos2 {
    texts.iter().rfind(|t| t.0 == name).unwrap_or_else(|| panic!("{name} is not in {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>())).1.center()
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("coppercraft-tree-{name}-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_status_counts_the_files_to_save() {
    assert_eq!(save_status(0, true), "All files saved");
    assert_eq!(save_status(0, false), "Not saved yet");
    assert_eq!(save_status(1, true), "1 file not saved");
    assert_eq!(save_status(2, false), "2 files not saved");
}

#[test]
fn one_tree_holds_the_documents_libraries_variants_and_outputs() {
    let mut s = example("rp2040-hierarchy");
    let rows = rows(&mut s);
    let depth = |r: &String| (r.len() - r.trim_start().len()) / 2;
    let sheets = s.session.project.sheets.len();
    assert_eq!(depth(&rows[0]), 0);
    assert_eq!(rows[1], "  Documents");
    assert_eq!(depth(&rows[2]), 2);
    assert!(sheets > 2 && rows[3..2 + sheets].iter().all(|r| depth(r) == 3), "sheets sit under the sheet that uses them: {rows:?}");
    assert_eq!(depth(&rows[2 + sheets]), 2, "the board is beside the top sheet: {rows:?}");
    let folders: Vec<&str> = rows.iter().filter(|r| depth(r) == 1).map(|r| r.trim()).collect();
    assert_eq!(folders, ["Documents", "Libraries", "Variants", "Outputs"]);
    assert!(rows.iter().all(|r| !r.contains(".cc")), "no file endings: {rows:?}");
    let doc = s.pn.tree.nodes.iter().find(|n| matches!(n.what, What::Doc(DocKind::Pcb, 0))).unwrap();
    assert!(doc.file.ends_with(".ccpcb"), "the full name is in the hover text");
}

#[test]
fn imported_names_lose_their_file_ending_and_a_star_means_not_saved() {
    let dir = temp("star");
    let mut s = example("led-board");
    s.engine("sch.sheet.set", json!({"sheet": 0, "name": "Main.SchDoc"})).unwrap();
    s.engine_now("project.save_as", json!({"path": dir.join("led.ccprj")})).unwrap();
    assert_eq!(row(&mut s, "Main"), "Main");
    assert_eq!(rows(&mut s)[0], "led");
    s.engine("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["9000mil", "9000mil"]})).unwrap();
    let now = rows(&mut s);
    assert!(now.contains(&"    Main *".to_string()), "{now:?}");
    s.engine_now("project.save", json!({})).unwrap();
    assert!(rows(&mut s).contains(&"    Main".to_string()));
    std::fs::remove_dir_all(&dir).ok();
}

/// #838: what the Explorer panel showed is in the tree, and its menu entry opens it.
#[test]
fn the_other_files_of_the_projects_folder_are_in_the_tree() {
    let dir = temp("files");
    let mut s = example("led-board");
    assert!(!rows(&mut s).iter().any(|r| r.contains("Other Files")), "a project not saved has no folder");
    s.engine_now("project.save_as", json!({"path": dir.join("led.ccprj")})).unwrap();
    std::fs::create_dir_all(dir.join("docs/empty")).unwrap();
    for f in ["docs/Datasheet.pdf", "notes.txt", ".hidden"] {
        std::fs::write(dir.join(f), "x").unwrap();
    }
    let ctx = egui::Context::default();
    s.pn.marks.git_changed();
    while { frame(&ctx, &mut s, vec![]); s.pn.marks.reading_git() } {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(rows(&mut s).last().unwrap(), "  Other Files", "shut until asked for");
    s.dispatch("view.panel.explorer");
    let all = rows(&mut s);
    let from = all.iter().position(|r| r == "  Other Files").unwrap();
    assert_eq!(all[from + 1..], ["    docs", "    led.cceco", "    notes.txt"], "the design's own files have their rows above");
    s.pn.find = "datasheet".into();
    assert_eq!(rows(&mut s)[1..], ["  Other Files", "    docs", "      Datasheet.pdf"]);
    // A click opens a fab file, and shows one this app has no tab for in its folder.
    let texts = frame(&ctx, &mut s, vec![]);
    dialog::take_log();
    click(&ctx, &mut s, at(&texts, "Datasheet.pdf"), egui::PointerButton::Primary);
    assert_eq!(dialog::take_log(), [format!("would show {}", dir.join("docs").join("Datasheet.pdf").display())]);
    std::fs::remove_dir_all(&dir).ok();
}

struct Assets {
    s: Shell,
    dir: PathBuf,
    model_labels: Vec<String>,
    model_files: Vec<String>,
    picture_label: String,
    picture_file: String,
    unused_model: String,
    unused_picture: String,
}

/// A saved project with models, a picture and unused files in those folders.
fn saved_with_assets(name: &str) -> Assets {
    let dir = temp(name);
    let ctx = egui::Context::default();
    let mut s = example("led-board");
    let next = |s: &mut Shell| s.session.project.new_id();
    let mut models = vec![
        coppercraft_model::Model::new(next(&mut s), "parts/Box.STEP".into(), b"ISO-10303-21; one".to_vec()),
        coppercraft_model::Model::new(next(&mut s), "other/Box.stp".into(), b"ISO-10303-21; two".to_vec()),
        coppercraft_model::Model::new(next(&mut s), "Connector 2.54mm.step".into(), b"ISO-10303-21; three".to_vec()),
        coppercraft_model::Model::new(next(&mut s), "".into(), b"ISO-10303-21; four".to_vec()),
    ];
    let short = models[3].sha256().chars().take(8).collect::<String>();
    let model_files: Vec<String> = models.iter().map(|m| dir.join(coppercraft_model::file::model_path(m)).display().to_string()).collect();
    let mut model_labels = vec!["Box".to_string(), "Box 2".into(), "Connector 2.54mm".into(), short];
    model_labels.sort_by_key(|name| name.to_lowercase());
    for m in models {
        s.session.project.models.push(m);
    }
    let used_hash = s.session.project.add_image(b"used picture".to_vec());
    let unused_hash = s.session.project.add_image(b"unused picture".to_vec());
    let id = next(&mut s);
    let image = coppercraft_model::sch::Image { a: coppercraft_model::geom::Point::ZERO, b: coppercraft_model::geom::Point::ZERO, hash: used_hash.clone(), keep_aspect: false, border: false };
    s.session.project.sheets[0].items.push(coppercraft_model::sch::Item { id, origin: None, style: Default::default(), kind: coppercraft_model::sch::Kind::Image(image) }.into());
    s.engine_now("project.save_as", json!({"path": dir.join("led.ccprj")})).unwrap();
    let unused_model = format!("{}.step", "0123456789abcdef".repeat(4));
    std::fs::write(dir.join("models").join(&unused_model), "not used").unwrap();
    let unused_picture = format!("{unused_hash}.png");
    std::fs::write(dir.join(coppercraft_model::file::image_path(&unused_hash)), b"not used picture").unwrap();
    let picture_label = used_hash.chars().take(8).collect::<String>();
    let picture_file = dir.join(coppercraft_model::file::image_path(&used_hash)).display().to_string();
    s.pn.marks.git_changed();
    while { frame(&ctx, &mut s, vec![]); s.pn.marks.reading_git() } {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    Assets { s, dir, model_labels, model_files, picture_label, picture_file, unused_model, unused_picture }
}

#[test]
fn project_models_and_pictures_have_named_folded_folders() {
    let mut a = saved_with_assets("model-names");
    let before = rows(&mut a.s);
    assert!(before.iter().any(|r| r == "  3D Models") && before.iter().any(|r| r == "  Pictures"), "{before:?}");
    assert!(!before.iter().any(|r| r.contains("Box") || r.contains("Connector")), "folders start folded: {before:?}");
    let nodes = &a.s.pn.tree.nodes;
    let models = nodes.iter().position(|n| n.label == "3D Models").unwrap();
    let pictures = nodes.iter().position(|n| n.label == "Pictures").unwrap();
    assert_eq!(nodes[models].note, "4");
    assert_eq!(nodes[pictures].note, "1");
    assert!(!nodes[models].is_open(&a.s.pn.tree.folds) && !nodes[pictures].is_open(&a.s.pn.tree.folds), "folded at the start");
    a.s.pn.tree.reveal(["models".to_string(), "pictures".to_string()], vec![]);
    rows(&mut a.s);
    let nodes = &a.s.pn.tree.nodes;
    let models = nodes.iter().position(|n| n.label == "3D Models").unwrap();
    let pictures = nodes.iter().position(|n| n.label == "Pictures").unwrap();
    let labels: Vec<String> = nodes[models + 1..nodes[models].end].iter().map(|n| n.label.clone()).collect();
    assert_eq!(labels, a.model_labels);
    let got: std::collections::HashSet<String> = nodes[models + 1..nodes[models].end].iter().map(|n| n.file.clone()).collect();
    let want: std::collections::HashSet<String> = a.model_files.iter().cloned().collect();
    assert_eq!(got, want, "hover shows the real path");
    let picture_labels: Vec<String> = nodes[pictures + 1..nodes[pictures].end].iter().map(|n| n.label.clone()).collect();
    assert_eq!(picture_labels, [a.picture_label.clone()]);
    assert_eq!(nodes[pictures + 1].file, a.picture_file);
    std::fs::remove_dir_all(&a.dir).ok();
}

#[test]
fn used_models_and_pictures_leave_other_files_and_unused_ones_stay() {
    let ctx = egui::Context::default();
    let mut a = saved_with_assets("model-split");
    rows(&mut a.s);
    let nodes = &a.s.pn.tree.nodes;
    let named = |name: &str| nodes.iter().position(|n| n.label == name).unwrap_or_else(|| panic!("no row {name}"));
    let (models, pictures, files) = (named("3D Models"), named("Pictures"), named("Other Files"));
    assert!(models < pictures && pictures < files, "the project's own assets come before Other Files");
    let others: Vec<String> = nodes[files + 1..nodes[files].end].iter().map(|n| n.label.clone()).collect();
    assert!(others.contains(&a.unused_model), "{others:?}");
    assert!(others.contains(&a.unused_picture), "{others:?}");
    for path in &a.model_files {
        let name = std::path::Path::new(path).file_name().unwrap().to_string_lossy().to_string();
        assert!(!others.contains(&name), "a used model stays out of Other Files: {others:?}");
    }
    let picture = std::path::Path::new(&a.picture_file).file_name().unwrap().to_string_lossy().to_string();
    assert!(!others.contains(&picture), "a used picture stays out of Other Files: {others:?}");
    // The rows keep their hover path and right-click action.
    a.s.pn.tree.reveal(["models".to_string(), "pictures".to_string()], vec![]);
    let texts = frame(&ctx, &mut a.s, vec![]);
    let model_file = a.model_files[0].clone();
    dialog::take_log();
    click(&ctx, &mut a.s, at(&texts, "Box"), egui::PointerButton::Primary);
    assert_eq!(dialog::take_log(), [format!("would show {model_file}")]);
    let texts = frame(&ctx, &mut a.s, vec![]);
    let menu = click(&ctx, &mut a.s, at(&texts, "Box"), egui::PointerButton::Secondary);
    assert!(menu.iter().any(|t| t.0 == "Show in Folder"), "{menu:?}");
    std::fs::remove_dir_all(&a.dir).ok();
}

#[test]
fn marks_show_the_last_check_until_the_design_changes() {
    let mut s = example("led-board");
    let (sheet, board) = (s.session.project.sheets[0].id.0, s.session.project.boards[0].id.0);
    let marks = |s: &Shell| {
        let c = s.pn.marks.checks(&s.session);
        (c.doc(sheet).mark(), c.doc(board).mark())
    };
    assert_eq!(marks(&s), (None, None), "nothing is checked yet");
    s.check_project();
    let checked = marks(&s);
    assert!(checked.0.is_some() && checked.1.is_some());
    assert!(s.check_reports.is_empty(), "the panel's tick opens no report");
    // A change to the sheet leaves the board's result, and undo brings the sheet's back.
    s.engine("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["9000mil", "9000mil"]})).unwrap();
    assert_eq!(marks(&s), (None, checked.1));
    s.engine("edit.undo", json!({})).unwrap();
    assert_eq!(marks(&s), checked);
    s.engine("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["1mm", "1mm"], ["2mm", "1mm"]], "width": "0.25mm"})).unwrap();
    assert_eq!(marks(&s), (checked.0, None));
    // ERC counts match what it says.
    let erc = s.session.run("sch.erc", json!({})).unwrap();
    s.run_erc();
    let on_sheet = |kind: &str| erc["violations"].as_array().unwrap().iter().filter(|v| (v["severity"] == "warning") == (kind == "warning") && v["items"].as_array().is_some_and(|i| i.iter().any(|i| i["sheet"] == 0))).count();
    let c = s.pn.marks.checks(&s.session).doc(sheet);
    assert_eq!((c.errors, c.warnings), (on_sheet("error"), on_sheet("warning")));
    // Another project starts with no marks.
    s.new_project();
    assert_eq!(rows(&mut s).iter().filter(|r| r.contains("Clean") || r.contains("Errors") || r.contains("Warnings")).count(), 0);
}

#[test]
fn an_agents_check_marks_the_panel_too() {
    let mut s = example("led-board");
    let board = s.session.project.boards[0].id.0;
    s.control_request("command.run", &json!({"id": "pcb.drc", "params": {"board": 0}}), false).unwrap();
    assert!(s.pn.marks.checks(&s.session).doc(board).mark().is_some());
}

/// A sheet whose Altium file was changed outside says so, and so does the folded row it is in; a
/// click on the word asks what changed.
#[test]
fn a_file_changed_in_altium_is_marked() {
    let ctx = egui::Context::default();
    let mut s = example("rp2040-hierarchy");
    let file = "Changed Outside.SchDoc".to_string();
    s.session.project.sheets[0].file = file.clone();
    frame(&ctx, &mut s, vec![]);
    let marks = |texts: &[(String, Rect)]| texts.iter().filter(|t| t.0 == "Changed").count();
    assert_eq!(marks(&frame(&ctx, &mut s, vec![])), 0);
    s.pn.marks.set_outside(vec![file]);
    let texts = frame(&ctx, &mut s, vec![]);
    assert_eq!(marks(&texts), 1, "{texts:?}");
    s.pn.tree.folds.insert("src".into(), false);
    s.pn.tree.folded += 1;
    let texts = frame(&ctx, &mut s, vec![]);
    assert_eq!(marks(&texts), 1, "{texts:?}");
    s.pn.marks.set_outside(vec![]);
    assert_eq!(marks(&frame(&ctx, &mut s, vec![])), 0);
}

#[test]
fn a_folded_row_adds_up_what_is_inside_it() {
    use super::super::project_marks::{Check, Git};
    let mut s = example("rp2040-hierarchy");
    rows(&mut s);
    let nodes = Rc::get_mut(&mut s.pn.tree.nodes).unwrap();
    let docs: Vec<usize> = (0..nodes.len()).filter(|&i| matches!(nodes[i].what, What::Doc(..))).collect();
    let (top, inside) = (docs[0], docs[1]);
    for &i in &docs {
        nodes[i].check = Check::of(0, 0);
    }
    let shut = |nodes: &[Node], key: &str| {
        let folds = Folds::from([(key.to_string(), false)]);
        let lines = flatten(nodes, &[], &folds, "", &[]);
        let l = lines.iter().find(|l| matches!(l.at, At::Node(i) if nodes[i].key == key)).unwrap();
        (l.check.mark(), l.git, lines.len())
    };
    // No libraries here, so take those rows out.
    nodes.retain(|n| !matches!(n.what, What::Lib(_)));
    for i in 0..nodes.len() {
        nodes[i].end = nodes[i].end.min(nodes.len());
    }
    use crate::shell::marks::Mark;
    let all = flatten(nodes, &[], &Folds::new(), "", &[]).len();
    assert_eq!(shut(nodes, "src").0, Some(Mark::Clean));
    // One sheet not checked: a tick would promise too much.
    nodes[inside].check = Check::UNCHECKED;
    assert_eq!(shut(nodes, "src").0, None);
    nodes[inside].check = Check::of(0, 3);
    nodes[inside].git = Some(Git::New);
    assert_eq!((shut(nodes, "src").0, shut(nodes, "src").1), (Some(Mark::Warnings(3)), Some(Git::New)));
    nodes[docs[2]].check = Check::of(2, 1);
    nodes[docs[2]].git = Some(Git::Changed);
    assert_eq!((shut(nodes, "src").0, shut(nodes, "src").1), (Some(Mark::Errors(2)), Some(Git::Changed)));
    let key = nodes[top].key.clone();
    let folded = shut(nodes, &key);
    assert_eq!((folded.0, folded.1), (Some(Mark::Errors(2)), Some(Git::Changed)));
    assert!(folded.2 < all);
    // Open, a row has only its own.
    let lines = flatten(nodes, &[], &Folds::new(), "", &[]);
    assert_eq!(lines.iter().find(|l| l.at == At::Node(top)).unwrap().check.mark(), Some(Mark::Clean));
}

#[test]
fn git_marks_new_and_changed_files_and_nothing_outside_a_repository() {
    use coppercraft_vcs as vcs;
    let dir = temp("git");
    let ctx = egui::Context::default();
    let mut s = example("led-board");
    let settle = |s: &mut Shell| {
        s.pn.marks.git_changed();
        frame(&ctx, s, vec![]);
        for _ in 0..500 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            frame(&ctx, s, vec![]);
            if !s.pn.marks.reading_git() {
                break;
            }
        }
        rows(s)
    };
    let marked = |rows: &[String]| rows.iter().filter(|r| r.ends_with(" New") || r.ends_with(" Changed")).map(|r| r.trim().to_string()).collect::<Vec<_>>();
    s.engine_now("project.save_as", json!({"path": dir.join("led.ccprj")})).unwrap();
    let plain = settle(&mut s);
    // A temporary folder can itself be in a repository, where new files are marked.
    assert!(vcs::open(&dir).is_ok() || marked(&plain).is_empty(), "{plain:?}");
    let mut repo = vcs::init(&dir).unwrap();
    let new = settle(&mut s);
    assert!(new[0].ends_with(" New") && marked(&new).len() >= 3, "{new:?}");
    repo.commit_all("first").unwrap();
    let clean = settle(&mut s);
    assert!(marked(&clean).is_empty(), "{clean:?}");
    s.engine("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["9000mil", "9000mil"]})).unwrap();
    s.engine_now("project.save", json!({})).unwrap();
    let changed = settle(&mut s);
    let sheet = s.session.project.sheets[0].name.clone();
    assert!(marked(&changed).contains(&format!("{sheet} Changed")), "{changed:?}");
    assert!(!marked(&changed).iter().any(|r| r.ends_with("New")), "{changed:?}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn search_keeps_the_way_to_a_match_and_lists_parts_and_nets() {
    let mut s = example("rp2040-hierarchy");
    let board = s.session.project.boards[0].name.clone();
    s.pn.tree.folds.insert("src".into(), false);
    s.pn.find = board.to_lowercase();
    let found = rows(&mut s);
    assert_eq!(found[1], "  Documents", "a folded row opens for a match: {found:?}");
    assert!(found.iter().any(|r| r.trim().trim_end_matches(" *") == board));
    s.pn.find = "gnd".into();
    let found = rows(&mut s);
    assert!(found.contains(&"Nets".to_string()) && found.iter().any(|r| r.trim() == "GND"), "{found:?}");
    s.pn.find = "zz no such thing".into();
    assert_eq!(rows(&mut s), ["Nothing found"]);
    s.pn.find.clear();
    assert!(!rows(&mut s).contains(&"Nets".to_string()));
}

#[test]
fn clicks_open_fold_and_ask_as_the_rows_say() {
    let ctx = egui::Context::default();
    let mut s = example("led-board");
    let texts = frame(&ctx, &mut s, vec![]);
    let board = s.session.project.boards[0].name.clone();
    // A document opens.
    click(&ctx, &mut s, at(&texts, &board), egui::PointerButton::Primary);
    assert!(s.docs.get(s.active).is_some_and(|d| d.kind == DocKind::Pcb));
    // A folder folds and opens again.
    let sheet = s.session.project.sheets[0].name.clone();
    let folded = click(&ctx, &mut s, at(&texts, "Documents"), egui::PointerButton::Primary);
    assert!(!folded.iter().any(|t| t.0 == sheet));
    let open = click(&ctx, &mut s, at(&folded, "Documents"), egui::PointerButton::Primary);
    // Close, from its menu, then a click opens it again.
    let menu = click(&ctx, &mut s, at(&open, &sheet), egui::PointerButton::Secondary);
    click(&ctx, &mut s, at(&menu, "Close"), egui::PointerButton::Primary);
    assert!(!s.docs.iter().any(|d| d.kind == DocKind::Schematic));
    let texts = frame(&ctx, &mut s, vec![]);
    click(&ctx, &mut s, at(&texts, &sheet), egui::PointerButton::Primary);
    assert!(s.docs.iter().any(|d| d.kind == DocKind::Schematic));
    // Rename: type and press Enter.
    let menu = click(&ctx, &mut s, at(&texts, &sheet), egui::PointerButton::Secondary);
    click(&ctx, &mut s, at(&menu, "Rename"), egui::PointerButton::Primary);
    frame(&ctx, &mut s, vec![Event::Text("X".into())]);
    for pressed in [true, false] {
        frame(&ctx, &mut s, vec![Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE }]);
    }
    let name = &s.session.project.sheets[0].name;
    assert!(name.contains('X') && *name != sheet, "renamed to {name}");
    // Every row's menu has its entries.
    for (row, want) in [("Libraries", "New Component"), ("Variants", "Variant Management..."), ("Outputs", "New Export Set")] {
        let texts = click(&ctx, &mut s, pos2(299.0, 699.0), egui::PointerButton::Primary);
        let menu = click(&ctx, &mut s, at(&texts, row), egui::PointerButton::Secondary);
        assert!(menu.iter().any(|t| t.0 == want), "{row}: {menu:?}");
    }
}

/// Every board has a Layer Stack row inside it, and searching finds them.
#[test]
fn every_board_has_a_layer_stack_row() {
    let mut s = example("led-board");
    s.engine("pcb.board.add", json!({"name": "Second Board"})).unwrap();
    let boards: Vec<String> = s.session.project.boards.iter().map(|b| b.name.clone()).collect();
    let all = rows(&mut s);
    // The project can have the name of its board: look at the board's depth.
    let pos = |name: &str| all.iter().position(|r| r.trim_end_matches(" *") == format!("    {name}")).unwrap_or_else(|| panic!("no row {name}: {all:?}"));
    for board in &boards {
        assert_eq!(all[pos(board) + 1], "      Layer Stack", "under {board}: {all:?}");
    }
    assert_eq!(all.iter().filter(|r| r.trim() == "Layer Stack").count(), 2, "{all:?}");
    s.pn.find = "stack".into();
    let found = rows(&mut s);
    assert_eq!(found.iter().filter(|r| r.trim() == "Layer Stack").count(), 2, "{found:?}");
}

/// A board's Layer Stack row opens its page, is selected while the page is in front, and unselects when it closes.
#[test]
fn a_layer_stack_row_opens_selects_and_closes_its_boards_page() {
    let ctx = egui::Context::default();
    let mut s = example("led-board");
    s.engine("pcb.board.add", json!({"name": "Second Board"})).unwrap();
    let boards = (s.session.project.boards[0].name.clone(), s.session.project.boards[1].name.clone());
    let texts = frame(&ctx, &mut s, vec![]);
    let stacks: Vec<Pos2> = texts.iter().filter(|t| t.0 == "Layer Stack").map(|t| t.1.center()).collect();
    assert_eq!(stacks.len(), 2);
    let tabs = |s: &Shell| s.docs.iter().filter(|d| d.page.stack().is_some()).count();
    click(&ctx, &mut s, stacks[0], egui::PointerButton::Primary);
    let first = s.active;
    assert!(s.st_is(first) && s.st_board_of(s.docs[first].page) == Some(0), "the first board's page is in front");
    assert_eq!(s.docs[first].name, format!("Layer Stack Manager ({})", boards.0));
    assert_eq!(tabs(&s), 1);
    click(&ctx, &mut s, stacks[0], egui::PointerButton::Primary);
    assert_eq!((s.active, tabs(&s)), (first, 1), "a second click shows the same tab");
    let texts = frame(&ctx, &mut s, vec![]);
    assert!(is_selected(&ctx, &mut s, stacks[0]), "the stack row is selected");
    assert!(!is_selected(&ctx, &mut s, texts.iter().rfind(|t| t.0 == boards.0).unwrap().1.center()), "the board row is not selected");
    click(&ctx, &mut s, stacks[1], egui::PointerButton::Primary);
    let second = s.active;
    assert!(s.st_is(second) && second != first && s.st_board_of(s.docs[second].page) == Some(1), "the second board's page is in front");
    assert_eq!(tabs(&s), 2);
    assert!(!is_selected(&ctx, &mut s, stacks[0]), "the first stack row is no longer selected");
    assert!(is_selected(&ctx, &mut s, stacks[1]), "the second is selected");
    s.st_close(second);
    assert_eq!(tabs(&s), 1);
    assert!(!is_selected(&ctx, &mut s, stacks[1]), "closing the page unselects its row");
}

#[test]
fn a_picked_part_is_unmarked_by_a_document_click_or_another_tab() {
    let ctx = egui::Context::default();
    let mut s = example("led-board");
    s.engine("part.new", json!({"id": "MY-PART", "prefix": "U"})).unwrap();
    let sheet = s.session.project.sheets[0].name.clone();
    let board = s.session.project.boards[0].name.clone();
    let texts = frame(&ctx, &mut s, vec![]);
    click(&ctx, &mut s, at(&texts, "MY-PART"), egui::PointerButton::Primary);
    assert_eq!(s.pn.tree.selected().len(), 1, "the part is picked");
    let texts = frame(&ctx, &mut s, vec![]);
    assert!(is_selected(&ctx, &mut s, at(&texts, "MY-PART")), "the picked part is marked");
    assert!(!is_selected(&ctx, &mut s, at(&texts, &sheet)), "the document row is not marked beside it");
    click(&ctx, &mut s, at(&texts, &sheet), egui::PointerButton::Primary);
    assert!(s.pn.tree.selected().is_empty(), "a document click clears the picked part");
    let texts = frame(&ctx, &mut s, vec![]);
    assert!(is_selected(&ctx, &mut s, at(&texts, &sheet)), "the document row is marked");
    assert!(!is_selected(&ctx, &mut s, at(&texts, "MY-PART")), "the part row is not marked");
    click(&ctx, &mut s, at(&texts, "MY-PART"), egui::PointerButton::Primary);
    assert_eq!(s.pn.tree.selected().len(), 1, "the part is picked again");
    let board_tab = s.docs.iter().position(|d| d.kind == DocKind::Pcb && d.page == Page::Design(0)).expect("the board tab");
    s.show_doc(board_tab);
    let texts = frame(&ctx, &mut s, vec![]);
    assert!(s.pn.tree.selected().is_empty(), "another tab in front clears the picked part");
    assert!(is_selected(&ctx, &mut s, at(&texts, &board)), "only the tab's row is marked");
    assert!(!is_selected(&ctx, &mut s, at(&texts, "MY-PART")), "the part row is not marked");
}

/// A board's arrow folds its Layer Stack row; its name still opens the board.
#[test]
fn a_boards_arrow_folds_its_layer_stack_row() {
    let ctx = egui::Context::default();
    let mut s = example("led-board");
    s.engine("pcb.board.add", json!({"name": "Second Board"})).unwrap();
    let board = s.session.project.boards[0].name.clone();
    let texts = frame(&ctx, &mut s, vec![]);
    // The project, above it, has the same name.
    let row = texts.iter().rfind(|t| t.0 == board).unwrap().1;
    let texts = click(&ctx, &mut s, pos2(row.left() - 28.0, row.center().y), egui::PointerButton::Primary);
    assert_eq!(texts.iter().filter(|t| t.0 == "Layer Stack").count(), 1, "the first board's row is folded: {texts:?}");
    let texts = frame(&ctx, &mut s, vec![]);
    click(&ctx, &mut s, texts.iter().rfind(|t| t.0 == board).unwrap().1.center(), egui::PointerButton::Primary);
    assert!(s.docs.get(s.active).is_some_and(|d| d.kind == DocKind::Pcb && d.page == Page::Design(0)));
}

#[test]
fn remove_variants_and_output_jobs_work_from_the_tree() {
    let dir = temp("actions");
    let mut s = example("rp2040-hierarchy");
    s.engine_now("project.save_as", json!({"path": dir.join("p.ccprj")})).unwrap();
    s.engine("project.variant.add", json!({"name": "EU"})).unwrap();
    s.engine("project.variant.set_active", json!({"variant": "EU"})).unwrap();
    std::fs::write(dir.join("fab.ccoutjob"), "{}").unwrap();
    s.pn.tree.folds.extend([("variants".to_string(), true), ("out".to_string(), true)]);
    let all = rows(&mut s);
    assert!(all.contains(&"    EU".to_string()) && all.contains(&"    fab".to_string()), "{all:?}");
    let find = |s: &Shell, label: &str| s.pn.tree.nodes.iter().position(|n| n.label == label).unwrap();
    assert_eq!(s.pn.tree.nodes[find(&s, "Variants")].note, "EU");
    s.pt_do(Do::Variant(None));
    rows(&mut s);
    assert_eq!(s.pn.tree.nodes[find(&s, "Variants")].note, "[No Variations]");
    let sheets = s.session.project.sheets.len();
    s.pt_do(Do::Remove(DocKind::Schematic, sheets - 1));
    assert_eq!(s.session.project.sheets.len(), sheets - 1);
    // Fold all, then unfold all.
    s.pt_do(Do::FoldAll);
    assert_eq!(rows(&mut s).len(), 5);
    s.pt_do(Do::FoldAll);
    assert!(rows(&mut s).len() >= all.len() - 1);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn libraries_open_to_their_parts_and_new_parts_are_not_saved() {
    let mut s = example("led-board");
    s.engine("part.new", json!({"id": "MY-PART", "prefix": "U"})).unwrap();
    let all = rows(&mut s);
    assert!(all.contains(&"        MY-PART".to_string()), "{all:?}");
    assert!(all.contains(&"    Project library *".to_string()), "{all:?}");
    let libs = s.pn_libs();
    let part = libs[0].parts.iter().find(|p| p.id == "MY-PART").unwrap();
    assert!(part.dirty && part.symbol_only);
    assert!(Rc::ptr_eq(&libs, &s.pn_libs()), "listed once per change");
    s.pt_do(Do::Lib(LibDo::Open("MY-PART".into(), DocKind::Pcb)));
    assert!(s.docs.get(s.active).is_some_and(|d| d.kind == DocKind::Pcb && d.page.part().is_some()));
}

#[test]
fn a_frame_with_no_change_makes_nothing_again() {
    let ctx = egui::Context::default();
    let mut s = example("led-board");
    frame(&ctx, &mut s, vec![]);
    let was = (s.pn.tree.nodes.clone(), { let libs = s.pn_libs(); s.pt_lines(&libs) });
    frame(&ctx, &mut s, vec![]);
    assert!(Rc::ptr_eq(&was.0, &s.pn.tree.nodes) && Rc::ptr_eq(&was.1, &s.pn.tree.lines.as_ref().unwrap().1));
}

/// Delete File is offered for a document that has a file, and asks first. Remove leaves the file.
#[test]
fn delete_file_is_offered_only_for_a_file_and_asks() {
    let ctx = egui::Context::default();
    let mut s = example("led-board");
    let sheet = s.session.project.sheets[0].name.clone();
    let offered = |menu: &[(String, Rect)]| menu.iter().any(|t| t.0 == "Delete File...");
    let texts = frame(&ctx, &mut s, vec![]);
    let menu = click(&ctx, &mut s, at(&texts, &sheet), egui::PointerButton::Secondary);
    assert!(menu.iter().any(|t| t.0 == "Remove from Project") && !offered(&menu), "never saved");
    let dir = temp("delete-file");
    let ctx = egui::Context::default();
    s.session.run("project.save", json!({"path": dir.join("P.ccprj")})).unwrap();
    let texts = frame(&ctx, &mut s, vec![]);
    let menu = click(&ctx, &mut s, at(&texts, &sheet), egui::PointerButton::Secondary);
    assert!(offered(&menu));
    click(&ctx, &mut s, at(&menu, "Delete File..."), egui::PointerButton::Primary);
    assert_eq!((s.asking(), s.session.project.sheets.len()), (Some("Delete File"), 1));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn convert_offer_without_a_source_reports_the_fix_and_writes_nothing() {
    for (name, origin) in [
        ("kicad", coppercraft_model::Origin { file: "Demo.kicad_sch".into(), stream: String::new(), index: 0 }),
        ("altium", coppercraft_model::Origin { file: "Demo.SchDoc".into(), stream: String::new(), index: 0 }),
    ] {
        let root = temp(&format!("convert-unresolved-{name}"));
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        let mut session = coppercraft_engine::session();
        session.project.name = "Demo".into();
        session.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        session.run("pcb.board.add", json!({"name": "Board"})).unwrap();
        session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        session.project.sheets[0].items[0].origin = Some(origin);
        s.replace_project_session(session);
        s.home.active = false;
        s.rebuild_docs();
        s.session.altium_originals = Some(root.clone());
        let before = (s.session.dirty, s.session.path.clone());
        let badge = if name == "kicad" { "KiCad" } else { "Altium" };
        let texts = frame(&ctx, &mut s, vec![]);
        assert!(texts.iter().any(|t| t.0 == badge), "the format badge is shown: {texts:?}");
        let menu = click(&ctx, &mut s, at(&texts, badge), egui::PointerButton::Primary);
        assert!(menu.iter().any(|t| t.0 == "Convert to CopperCraft"), "the badge offers Convert: {menu:?}");
        click(&ctx, &mut s, at(&menu, "Convert to CopperCraft"), egui::PointerButton::Primary);
        assert!(s.convert.window.is_none(), "there is no source folder to show");
        let said: Vec<&str> = s.messages.items.iter().map(|m| m.text.as_str()).collect();
        assert!(said.iter().any(|m| m.contains("could not find the imported project's files") && m.contains("Open the imported project from its folder again")), "the fix is in Messages: {said:?}");
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0, "nothing is written");
        assert_eq!((s.session.dirty, s.session.path.clone()), before, "the project is left as it was");
        std::fs::remove_dir_all(&root).ok();
    }
}
