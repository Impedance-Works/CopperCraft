use super::fault;
use crate::file::tests::{sample, scratch, tree};
use crate::file::{Error, Library, Seen, missing_pictures, open, restore_old, save, save_mirror, save_own_with, save_replacing, save_replacing_with};
use crate::{Id, Model, Project, sch};
use coppercraft_geom::pt;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// A folder that goes with the test.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

type Files = BTreeMap<String, Vec<u8>>;

/// All in `dir`: the files with what they hold, and the folders.
fn all(dir: &Path) -> Files {
    let mut out = tree(dir);
    let folders = std::fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().is_dir());
    out.extend(folders.map(|e| (format!("{}/", e.file_name().to_string_lossy()), vec![])));
    out
}

fn with_picture(p: &mut Project, png: &[u8]) {
    let hash = p.add_image(png.to_vec());
    let image = sch::Image { a: pt(0, 0), b: pt(1000, 1000), hash, keep_aspect: true, border: false };
    let id = p.new_id();
    p.sheets[0].items.push(sch::Item { id, origin: None, style: Default::default(), kind: sch::Kind::Image(image) }.into());
}

/// The project on disk: no models or pictures yet, so a save makes their folders.
fn before() -> Project {
    let mut p = sample();
    p.models.clear();
    p
}

/// What is saved over it: something new in every kind of file, and one file that stays.
fn after() -> Project {
    let mut p = before();
    p.sheets[0].items.pop();
    p.boards[0].name = "Changed".into();
    p.logo = b"\x89PNG another".to_vec().into();
    p.models.push(Model::new(Id(12), "new.step".into(), b"ISO-10303-21; new".to_vec()));
    with_picture(&mut p, b"\x89PNG picture");
    let id = p.new_id();
    p.sheets.push(sch::Sheet { id, name: "New".into(), ..Default::default() }.into());
    p
}

type Save = fn(&Project, &Path, Library) -> Result<(), Error>;

fn own(p: &Project, to: &Path, library: Library) -> Result<(), Error> {
    save_own_with(p, to, &|_| panic!("nothing is to be deleted"), library).map(drop)
}

fn replacing(p: &Project, to: &Path, library: Library) -> Result<(), Error> {
    save_replacing_with(p, to, library).map(drop)
}

/// The place of the project in a new folder, saved as `was`, with a library.
fn saved(tag: &str, was: &Project, name: &str) -> (Dir, PathBuf) {
    let dir = Dir(scratch(tag));
    let to = dir.0.join(name);
    save(was, &to).unwrap();
    std::fs::write(dir.0.join("Demo.cclib"), "old\n").unwrap();
    (dir, to)
}

/// Each step of saving `now` over `was` with `how` fails in turn. With `no_links` the disk cannot
/// give a file two names.
fn fails_at_each_step(was: &Project, now: &Project, name: &str, how: Save, no_links: bool) {
    let save = |to: &Path| how(now, to, Some((&to.with_file_name("Demo.cclib"), "new\n")));
    let (dir, to) = saved("whole-all", was, name);
    let steps = Rc::new(RefCell::new(vec![]));
    let seen = steps.clone();
    fault::with(move |step, path| {
        seen.borrow_mut().push((step.to_string(), path.file_name().unwrap().to_owned()));
        no_links && step == "link"
    }, || save(&to)).unwrap();
    let (want, steps) = (all(&dir.0), steps.take());
    assert!(!want.keys().any(|k| k.starts_with('.')), "{:?}", want.keys());
    assert_eq!(steps.last().unwrap(), &("rename".to_string(), to.file_name().unwrap().to_owned()), "the project file comes last");
    let first = steps.iter().position(|s| s.0 != "write").unwrap();
    assert!(steps[first..].iter().all(|s| s.0 != "write"), "nothing is replaced before all is written: {steps:?}");
    for (n, (step, file)) in steps.iter().enumerate().filter(|(_, s)| s.0 != "link") {
        let (dir, to) = saved("whole-one", was, name);
        let (old, mut at) = (all(&dir.0), 0);
        let e = fault::with(move |step, _| {
            at += 1;
            at == n + 1 || no_links && step == "link"
        }, || save(&to)).unwrap_err().to_string();
        // Where names ignore case, Power.ccsch is moved aside for power.ccsch, which is the one named.
        assert!(e.to_lowercase().contains(&format!("cannot write {}: ", file.to_string_lossy().to_lowercase())), "{step} of {file:?}: {e}");
        assert!(e.contains("Nothing was saved; ") && e.ends_with(" and save again"), "{step}: {e}");
        assert!(all(&dir.0) == old, "{step} of {file:?} failed and left something else: {:?} was {:?}", all(&dir.0).keys(), old.keys());
        save(&to).unwrap();
        assert!(all(&dir.0) == want, "the save after a failed {step} of {file:?}: {:?}", all(&dir.0).keys());
    }
}

#[test]
fn a_save_that_fails_at_any_step_changes_nothing_and_the_next_one_works() {
    for no_links in [false, true] {
        fails_at_each_step(&before(), &after(), "Demo.ccprj", own, no_links);
    }
}

/// Over another project: its change orders go, and a sheet whose name differs only in capital
/// letters gets the new spelling.
#[test]
fn replacing_another_project_that_fails_at_any_step_changes_nothing() {
    let (mut was, mut now) = (before(), after());
    was.change_orders = vec![crate::change_order::ChangeOrder { id: 7, date: "2026-12-19T14:03:00+09:00".into(), by: "Sam".into(), direction: crate::change_order::Direction::ToBoard, board: Id(3), board_name: "Main".into(), after: String::new(), undone: false, changes: vec![], left_out: vec![], warnings: vec![] }].into();
    now.sheets[0].name = "power".into();
    for no_links in [false, true] {
        fails_at_each_step(&was, &now, "Demo.ccprj", replacing, no_links);
    }
    let (dir, to) = saved("whole-case", &was, "Demo.ccprj");
    assert!(all(&dir.0).contains_key("Demo.cceco"));
    save_replacing(&now, &to).unwrap();
    let files = all(&dir.0);
    assert!(files.contains_key("power.ccsch") && !files.contains_key("Power.ccsch") && !files.contains_key("Demo.cceco"), "{:?}", files.keys());
}

#[test]
fn a_lone_document_that_fails_at_any_step_changes_nothing() {
    let (mut was, mut now) = (Project::new("s"), Project::new("s"));
    was.sheets.push(before().sheets[0].clone());
    now.sheets.push(after().sheets[1].clone());
    fails_at_each_step(&was, &now, "Main.ccsch", own, false);
}

/// Another program can lock a file between the two: what is on disk is told, and not taken for
/// that program's work.
#[test]
fn files_that_cannot_be_put_back_are_named_and_kept() {
    let now = after();
    let (clean, to) = saved("whole-clean", &before(), "Demo.ccprj");
    save(&now, &to).unwrap();
    let want = all(&clean.0);
    for no_links in [false, true] {
        let (dir, to) = saved("whole-stuck", &before(), "Demo.ccprj");
        let (old, mut seen) = (all(&dir.0), Seen::now(&to));
        let header = to.clone();
        let e = fault::with(move |step, path| step == "back" || step == "rename" && path == header || no_links && step == "link", || save(&now, &to)).unwrap_err();
        let said = e.to_string();
        let Error::Partly { files, .. } = e else { panic!("{said}") };
        let kept: Vec<(String, Vec<u8>)> = all(&dir.0).into_iter().filter(|(k, _)| k.contains(".old")).collect();
        assert!(!said.contains("Nothing was saved") && said.contains("cannot write Demo.ccprj"), "{said}");
        for (name, bytes) in &old {
            let there = std::fs::read(dir.0.join(name)).ok();
            if there.as_ref() == Some(bytes) || name.ends_with('/') {
                continue;
            }
            let hidden = format!(".{name}.old{}", std::process::id());
            assert!(files.contains(&dir.0.join(name)) && said.contains(name) && said.contains(&hidden), "{name}: {said}");
            assert!(kept.contains(&(hidden, bytes.clone())), "{name} is not lost: {:?}", kept.iter().map(|k| &k.0).collect::<Vec<_>>());
        }
        assert!(files.len() > 3 && files.iter().any(|f| f.ends_with("New.ccsch")), "{files:?}");
        // The next save asks nothing of what this one left, and still of another's change.
        assert!(seen.differs());
        seen.wrote(&files);
        assert!(!seen.differs());
        let sheet = dir.0.join("Power.ccsch");
        let mine = std::fs::read(&sheet).unwrap();
        std::fs::write(&sheet, "somebody else's").unwrap();
        assert_eq!(seen.changed(), std::slice::from_ref(&sheet));
        std::fs::write(&sheet, mine).unwrap();
        save(&now, &to).unwrap();
        let after = all(&dir.0);
        assert!(want.iter().all(|(k, v)| k == "New.ccsch" || k == "Demo.ccprj" || after.get(k) == Some(v)), "{:?}", after.keys());
        assert_eq!(open(&to).unwrap().sheets, open(&clean.0.join("Demo.ccprj")).unwrap().sheets);
        assert!(kept.iter().all(|(k, v)| after.get(k) == Some(v)), "the old files stay until somebody looks at them");
    }
}

#[test]
fn a_save_touches_no_file_that_stays_the_same() {
    let p = after();
    let (dir, to) = saved("whole-same", &p, "Demo.ccprj");
    let long_ago = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let files = tree(&dir.0);
    for f in files.keys() {
        std::fs::File::options().write(true).open(dir.0.join(f)).unwrap().set_modified(long_ago).unwrap();
    }
    let mut q = p.clone();
    q.boards[0].name = "Other".into();
    for (project, changed) in [(&p, vec![]), (&q, vec!["Changed.ccpcb"])] {
        save(project, &to).unwrap();
        let touched: Vec<&String> = files.keys().filter(|f| dir.0.join(f).metadata().unwrap().modified().unwrap() != long_ago).collect();
        assert_eq!(touched, changed);
    }
}

#[test]
fn a_save_removes_old_temporary_files_of_its_own_files() {
    let p = before();
    let (dir, to) = saved("whole-temps", &p, "Demo.ccprj");
    let pid = std::process::id() + 1;
    let old = format!(".Power.ccsch.tmp{pid}");
    let fresh = format!(".Power.ccsch.tmp{}", pid + 1);
    let own = format!(".Power.ccsch.tmp{}", std::process::id());
    let another = format!(".Other.ccsch.tmp{pid}");
    let copy = format!(".Power.ccsch.old{pid}");
    let notes = ".notes.tmp5".to_string();
    for name in [&old, &fresh, &own, &another, &copy, &notes] {
        std::fs::write(dir.0.join(name), "leftover").unwrap();
    }
    let set = |name: &str, at: std::time::SystemTime| {
        std::fs::File::options().write(true).open(dir.0.join(name)).unwrap().set_modified(at).unwrap();
    };
    let long_ago = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    for name in [&old, &own, &another, &copy, &notes] {
        set(name.as_str(), long_ago);
    }
    set(&fresh, std::time::SystemTime::now());
    save(&p, &to).unwrap();
    assert!(!dir.0.join(&old).exists(), "an old temporary file of a saved document goes");
    assert!(dir.0.join(&fresh).exists(), "a fresh temporary file stays");
    assert!(dir.0.join(&own).exists(), "this process's temporary file stays");
    assert!(dir.0.join(&another).exists(), "a temporary file of another document stays");
    assert!(dir.0.join(&copy).exists(), "an old copy stays");
    assert!(dir.0.join(&notes).exists(), "a user's own file stays");
}

#[cfg(unix)]
#[test]
fn a_file_keeps_its_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, to) = saved("whole-mode", &before(), "Demo.ccprj");
    let sheet = dir.0.join("Power.ccsch");
    std::fs::set_permissions(&sheet, std::fs::Permissions::from_mode(0o660)).unwrap();
    let was = std::fs::read(&sheet).unwrap();
    save(&after(), &to).unwrap();
    assert_ne!(std::fs::read(&sheet).unwrap(), was);
    assert_eq!(sheet.metadata().unwrap().permissions().mode() & 0o777, 0o660);
}

#[test]
fn a_folder_with_the_name_of_a_file_is_refused_and_stays() {
    let (dir, to) = saved("whole-folder", &before(), "Demo.ccprj");
    std::fs::remove_file(dir.0.join("logo.png")).unwrap();
    std::fs::create_dir(dir.0.join("logo.png")).unwrap();
    std::fs::write(dir.0.join("logo.png/mine.txt"), "mine").unwrap();
    let old = all(&dir.0);
    let e = save(&after(), &to).unwrap_err().to_string();
    assert_eq!(e, "cannot write logo.png: a folder has that name. Nothing was saved; rename that folder and save again");
    assert!(all(&dir.0) == old);
}

#[cfg(unix)]
#[test]
fn a_symlink_to_a_folder_can_be_replaced_and_removed() {
    let dir = Dir(scratch("symlink-dir"));
    let target = dir.0.join("target");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("keep.txt"), "keep").unwrap();
    let link = dir.0.join("logo.png");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    super::write_all(&[super::Change::write(link.clone(), b"new")]).unwrap();
    assert_eq!(std::fs::read(&link).unwrap(), b"new");
    assert_eq!(std::fs::read(target.join("keep.txt")).unwrap(), b"keep");
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    super::write_all(&[super::Change { path: link.clone(), bytes: None, was: None }]).unwrap();
    assert!(link.symlink_metadata().is_err(), "the link is gone");
    assert_eq!(std::fs::read(target.join("keep.txt")).unwrap(), b"keep");
}

/// A project opens without its logo and pictures; saves, also to an autosave, keep naming them,
/// and they are back once their files are.
#[test]
fn a_missing_logo_or_picture_leaves_the_project_open_and_named() {
    let p = after();
    let (dir, to) = saved("missing-picture", &p, "Demo.ccprj");
    let picture = tree(&dir.0).into_keys().find(|k| k.starts_with("images/")).unwrap();
    for lost in [vec!["logo.png"], vec![picture.as_str()], vec!["logo.png", picture.as_str()]] {
        let files: Vec<(PathBuf, Vec<u8>)> = lost.iter().map(|f| (dir.0.join(f), std::fs::read(dir.0.join(f)).unwrap())).collect();
        files.iter().for_each(|f| std::fs::remove_file(&f.0).unwrap());
        let bare = open(&to).unwrap();
        let missing = missing_pictures(&bare);
        assert_eq!(missing.keys().collect::<Vec<_>>().len(), lost.len());
        assert!(lost.iter().all(|f| missing[*f] == if *f == "logo.png" { vec![] } else { vec!["Power".to_string()] }), "{missing:?}");
        // Through an autosave and back, with a change made.
        let mut bare = open(&save_mirror(&bare, &dir.0.join("auto/a.ccprj")).unwrap()).unwrap();
        bare.boards[0].name = "Changed again".into();
        save(&bare, &to).unwrap();
        assert!(files.iter().all(|f| !f.0.exists()), "an empty file would hide that it is missing");
        assert_eq!(missing_pictures(&open(&to).unwrap()), missing);
        // Back while the project is open: a save leaves them alone.
        files.iter().for_each(|f| std::fs::write(&f.0, &f.1).unwrap());
        save(&bare, &to).unwrap();
        let back = open(&to).unwrap();
        assert_eq!((&back.logo, &back.images), (&p.logo, &p.images));
        assert!(missing_pictures(&back).is_empty());
        std::fs::remove_dir_all(dir.0.join("auto")).unwrap();
    }
    // Under a name that no save gives it is still needed.
    let text = std::fs::read_to_string(&to).unwrap();
    std::fs::write(&to, text.replace("logo.png", "art/logo.png")).unwrap();
    assert!(open(&to).unwrap_err().to_string().contains("logo.png"));
}

/// A project opened without its logo does not take the logo of the project it is saved over.
#[test]
fn a_missing_logo_is_not_taken_from_a_project_saved_over() {
    let p = after();
    let (a, to_a) = saved("whole-logo-a", &p, "A.ccprj");
    std::fs::remove_file(a.0.join("logo.png")).unwrap();
    let bare = open(&to_a).unwrap();
    assert!(missing_pictures(&bare).contains_key("logo.png"));
    let (b, to_b) = saved("whole-logo-b", &before(), "B.ccprj");
    assert!(b.0.join("logo.png").is_file());
    save_replacing(&bare, &to_b).unwrap();
    assert!(!b.0.join("logo.png").exists(), "the other project's logo must not be taken as ours");
    let back = open(&to_b).unwrap();
    assert!(back.logo.is_empty());
    assert!(missing_pictures(&back).contains_key("logo.png"));
}

/// A save killed while it replaces the `.ccprj` leaves only a hidden old copy: opening says where
/// it is, never puts it back by itself, and restoring puts it back.
#[test]
fn a_missing_project_names_the_hidden_copy_and_restores_it_only_when_asked() {
    let p = before();
    let (dir, to) = saved("whole-killed", &p, "Demo.ccprj");
    let hidden = super::old_name(&to);
    for name in [".Demo.ccprj.old", ".Demo.ccprj.older", ".Demo.ccprj.old1.bak", ".Demo.ccprj.old-2", ".Demo.ccprj.tmp1", "Demo.ccprj.old1"] {
        std::fs::write(dir.0.join(name), "lookalike").unwrap();
    }
    std::fs::rename(&to, &hidden).unwrap();
    let copy = hidden.file_name().unwrap().to_string_lossy().into_owned();
    for path in [&to, &dir.0] {
        let said = open(path).unwrap_err().to_string();
        assert!(said.contains(&copy) && said.contains("restore"), "{said}");
        assert!(!to.exists() && hidden.exists(), "opening restores nothing by itself");
    }
    assert_eq!(restore_old(&to).unwrap(), Some(to.clone()));
    assert!(to.is_file() && !hidden.exists());
    assert_eq!(open(&to).unwrap(), p);
    std::fs::rename(&to, &hidden).unwrap();
    assert_eq!(restore_old(&dir.0).unwrap(), Some(to.clone()));
    assert_eq!(open(&dir.0).unwrap(), p);
}

/// The newest copy is offered and restored, only copies of the named file count, and a file that
/// is there is never replaced.
#[test]
fn the_newest_copy_is_offered_and_restoring_never_replaces_a_file_that_is_there() {
    let p = before();
    let (dir, to) = saved("whole-newest", &p, "Demo.ccprj");
    let bytes = std::fs::read(&to).unwrap();
    let old = dir.0.join(".Demo.ccprj.old100");
    let newer = dir.0.join(".Demo.ccprj.old200-2");
    let other = dir.0.join(".Other.ccprj.old999");
    let look = dir.0.join(".Demo.ccprj.old999.bak");
    std::fs::write(&old, "old bytes").unwrap();
    std::fs::write(&newer, &bytes).unwrap();
    std::fs::write(&other, "other bytes").unwrap();
    std::fs::write(&look, "lookalike").unwrap();
    let set = |path: &Path, secs: u64| std::fs::File::options().write(true).open(path).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs)).unwrap();
    set(&old, 1_000_000);
    set(&newer, 1_000_002);
    set(&other, 1_000_003);
    set(&look, 1_000_004);
    std::fs::remove_file(&to).unwrap();
    let said = open(&to).unwrap_err().to_string();
    assert!(said.contains("Demo.ccprj.old200-2"), "{said}");
    assert!(!said.contains("Demo.ccprj.old100") && !said.contains("Other.ccprj") && !said.contains(".bak"), "{said}");
    assert_eq!(restore_old(&to).unwrap(), Some(to.clone()));
    assert_eq!(std::fs::read(&to).unwrap(), bytes);
    assert!(!newer.exists() && old.exists() && other.exists() && look.exists());
    let again = dir.0.join(".Demo.ccprj.old300");
    std::fs::write(&again, "newer still").unwrap();
    set(&again, 1_000_005);
    assert_eq!(restore_old(&to).unwrap(), None);
    assert_eq!(std::fs::read(&to).unwrap(), bytes);
    assert!(again.exists());
    assert_eq!(open(&to).unwrap(), p);
}

/// A replaced file, a new one in a new folder and one taken away, as a save into another
/// program's files writes them.
#[test]
fn a_failure_at_any_step_of_a_list_of_files_leaves_every_one_as_it_was() {
    let fresh = |tag: &str| {
        let dir = Dir(scratch(tag));
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("a.txt"), "old a").unwrap();
        std::fs::write(dir.0.join("gone.txt"), "old gone").unwrap();
        let files = vec![(dir.0.join("a.txt"), Some(b"new a".to_vec())), (dir.0.join("sub/b.txt"), Some(b"new b".to_vec())), (dir.0.join("gone.txt"), None)];
        (dir, files)
    };
    for no_links in [false, true] {
        let (dir, files) = fresh("list-all");
        let steps = Rc::new(RefCell::new(0));
        let seen = steps.clone();
        fault::with(move |step, _| {
            *seen.borrow_mut() += usize::from(step != "link");
            no_links && step == "link"
        }, || crate::file::write_all(&files)).unwrap();
        assert!(!dir.0.join("gone.txt").exists() && dir.0.join("sub/b.txt").is_file());
        let steps = steps.take();
        assert!(steps >= 5, "{steps}");
        for n in 1..=steps {
            let (dir, files) = fresh("list-one");
            let (old, mut at) = (all(&dir.0), 0);
            fault::with(move |step, _| {
                at += usize::from(step != "link");
                step != "link" && at == n || no_links && step == "link"
            }, || crate::file::write_all(&files)).unwrap_err();
            assert_eq!(all(&dir.0), old, "step {n}");
        }
    }
}

#[test]
fn old_temporary_kicad_and_settings_files_are_known() {
    for ext in ["kicad_pro", "kicad_pcb", "kicad_sch", "kicad_dru", "kicad_sym", "kicad_mod", "kicad_wks", "ccset"] {
        for tail in ["old42", "tmp7"] {
            let name = format!(".Board.{ext}.{tail}");
            assert!(crate::file::is_leftover(&name), "{name}");
        }
    }
    assert!(!crate::file::is_leftover(".Board.txt.tmp7"));
    assert!(!crate::file::is_leftover(".Board.kicad_pcb.other7"));
}
