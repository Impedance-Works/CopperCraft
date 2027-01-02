use super::*;

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("coppercraft-vcs-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    // Windows adds \\?\ to a full path, which git and the merge driver's command do not take.
    PathBuf::from(d.canonicalize().unwrap().to_str().unwrap().trim_start_matches(r"\\?\"))
}

fn status(r: &Repo) -> Vec<(String, FileStatus)> {
    r.status().unwrap().into_iter().map(|c| (c.path, c.status)).collect()
}

#[test]
fn discard_stays_in_the_project_folder() {
    let d = scratch("shared");
    let mut r = init(&d).unwrap();
    let files = ["firmware/main.c", "hw/board/a.ccsch", "hw/board/gone.ccpcb", "hw/board2/a.ccsch"];
    for f in files {
        std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
        std::fs::write(d.join(f), "one\n").unwrap();
    }
    r.commit_all("first").unwrap();
    for f in files {
        std::fs::write(d.join(f), "two\n").unwrap();
    }
    std::fs::remove_file(d.join("hw/board/gone.ccpcb")).unwrap();
    let restored: Vec<String> = open(&d.join("hw/board")).unwrap().discard().unwrap().into_iter().map(|c| c.path).collect();
    assert_eq!(restored, ["hw/board/a.ccsch", "hw/board/gone.ccpcb"]);
    let read = |f: &str| std::fs::read(d.join(f)).unwrap();
    assert_eq!((read(files[1]), read(files[2])), (b"one\n".to_vec(), b"one\n".to_vec()));
    assert_eq!((read(files[0]), read(files[3])), (b"two\n".to_vec(), b"two\n".to_vec()));
    // A project at the root still restores everything.
    assert_eq!(r.discard().unwrap().len(), 2);
    assert!(status(&r).is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

/// Run the real `git`, so the tests check what it sees.
fn git_cli(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@t", "-C"]).arg(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim_end().to_string()
}

fn write(d: &Path, file: &str, text: &str) {
    std::fs::create_dir_all(d.join(file).parent().unwrap()).unwrap();
    std::fs::write(d.join(file), text).unwrap();
}

/// A repository with other work in it and the project in `hw/board`.
fn shared(tag: &str) -> (PathBuf, Repo) {
    let d = scratch(tag);
    let mut r = init(&d).unwrap();
    for f in ["firmware/main.c", "firmware/old.c", "hw/board/a.ccsch"] {
        write(&d, f, "one\n");
    }
    r.commit_all("first").unwrap();
    let board = open(&d.join("hw/board")).unwrap();
    (d, board)
}

#[test]
fn commit_leaves_files_outside_the_project_alone() {
    let (d, mut r) = shared("outside");
    write(&d, "firmware/main.c", "staged\n");
    write(&d, "firmware/new.c", "staged\n");
    git_cli(&d, &["add", "firmware"]);
    git_cli(&d, &["rm", "-q", "firmware/old.c"]);
    write(&d, "firmware/main.c", "unstaged\n");
    write(&d, "notes.txt", "untracked\n");
    let outside = git_cli(&d, &["status", "--porcelain"]);
    write(&d, "hw/board/a.ccsch", "two\n");
    write(&d, "hw/board/b.ccpcb", "b\n");
    assert_eq!(status(&r), vec![("hw/board/a.ccsch".into(), FileStatus::Modified), ("hw/board/b.ccpcb".into(), FileStatus::Added)]);
    let c = r.commit_all("board").unwrap();
    assert_eq!(c.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["hw/board/a.ccsch", "hw/board/b.ccpcb"]);
    assert_eq!(r.read_at("HEAD", "firmware/main.c").unwrap(), b"one\n");
    assert_eq!(r.read_at("HEAD", "firmware/old.c").unwrap(), b"one\n");
    assert_eq!(git_cli(&d, &["status", "--porcelain"]), outside, "staged, unstaged and untracked work is as it was");
    assert!(status(&r).is_empty());
    assert!(r.commit_all("again").unwrap_err().to_string().contains("nothing changed"));
    git_cli(&d, &["fsck", "--strict"]);
    // Emptying a folder drops it from the revision.
    std::fs::remove_file(d.join("hw/board/b.ccpcb")).unwrap();
    std::fs::remove_file(d.join("hw/board/a.ccsch")).unwrap();
    r.commit_all("empty").unwrap();
    assert_eq!(git_cli(&d, &["ls-tree", "-r", "-t", "--name-only", "HEAD", "hw"]), "");
    let _ = std::fs::remove_dir_all(&d);
}

#[cfg(unix)]
#[test]
fn commit_keeps_executables() {
    use std::os::unix::fs::PermissionsExt;
    let (d, mut r) = shared("exec");
    let mode = |f: &str, m: u32| std::fs::set_permissions(d.join(f), std::fs::Permissions::from_mode(m)).unwrap();
    write(&d, "firmware/flash.sh", "#!/bin/sh\n");
    write(&d, "hw/board/build.sh", "#!/bin/sh\n");
    mode("firmware/flash.sh", 0o755);
    mode("hw/board/build.sh", 0o755);
    git_cli(&d, &["add", "firmware"]);
    git_cli(&d, &["commit", "-qm", "flash"]);
    r.commit_all("script").unwrap();
    let listed = |f: &str| git_cli(&d, &["ls-tree", "HEAD", f])[..6].to_string();
    assert_eq!((listed("firmware/flash.sh"), listed("hw/board/build.sh")), ("100755".into(), "100755".into()));
    assert_eq!(git_cli(&d, &["status", "--porcelain"]), "");
    // A change of mode alone is a change, and discard puts it back.
    mode("hw/board/build.sh", 0o644);
    assert_eq!(status(&r), vec![("hw/board/build.sh".into(), FileStatus::Modified)]);
    r.discard().unwrap();
    assert!(status(&r).is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

#[cfg(unix)]
#[test]
fn commit_keeps_symlinks() {
    use std::os::unix::fs::symlink;
    let (d, mut r) = shared("links");
    symlink("main.c", d.join("firmware/link.c")).unwrap();
    git_cli(&d, &["add", "firmware"]);
    git_cli(&d, &["commit", "-qm", "link"]);
    symlink("../../firmware", d.join("hw/board/fw")).unwrap();
    assert_eq!(status(&r), vec![("hw/board/fw".into(), FileStatus::Added)], "the link, not what it points at");
    r.commit_all("link").unwrap();
    let listed = |f: &str| git_cli(&d, &["ls-tree", "HEAD", f])[..6].to_string();
    assert_eq!((listed("firmware/link.c"), listed("hw/board/fw")), ("120000".into(), "120000".into()));
    assert_eq!(git_cli(&d, &["status", "--porcelain"]), "");
    // A file that became a link is put back without writing through the link.
    std::fs::remove_file(d.join("hw/board/a.ccsch")).unwrap();
    symlink("../../firmware/main.c", d.join("hw/board/a.ccsch")).unwrap();
    std::fs::remove_file(d.join("hw/board/fw")).unwrap();
    assert_eq!(r.discard().unwrap().len(), 2);
    assert!(!d.join("hw/board/a.ccsch").is_symlink() && d.join("hw/board/fw").is_symlink());
    assert_eq!(std::fs::read_to_string(d.join("firmware/main.c")).unwrap(), "one\n");
    assert!(status(&r).is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn commit_leaves_submodules_and_nested_repositories_alone() {
    let (d, mut r) = shared("modules");
    // A checked-out submodule, one that was never fetched, and a plain clone.
    for sub in ["hw/board/lib", "hw/board/clone"] {
        write(&d.join(sub), "part.txt", "p\n");
        git_cli(&d.join(sub), &["init", "-q"]);
        git_cli(&d.join(sub), &["add", "part.txt"]);
        git_cli(&d.join(sub), &["commit", "-qm", "part"]);
    }
    let pinned = git_cli(&d.join("hw/board/lib"), &["rev-parse", "HEAD"]);
    for sub in ["hw/board/lib", "hw/board/absent"] {
        git_cli(&d, &["update-index", "--add", "--cacheinfo", &format!("160000,{pinned},{sub}")]);
    }
    std::fs::create_dir_all(d.join("hw/board/absent")).unwrap();
    git_cli(&d, &["commit", "-qm", "submodules"]);
    write(&d, "hw/board/lib/part.txt", "changed\n");
    write(&d, "hw/board/absent/stray.txt", "s\n");
    assert!(status(&r).is_empty(), "{:?}", status(&r));
    write(&d, "hw/board/a.ccsch", "two\n");
    let c = r.commit_all("board").unwrap();
    assert_eq!(c.files.len(), 1);
    for sub in ["hw/board/lib", "hw/board/absent"] {
        assert_eq!(git_cli(&d, &["ls-tree", "HEAD", sub]), format!("160000 commit {pinned}\t{sub}"));
        assert!(git_cli(&d, &["ls-files", "-s", sub]).starts_with("160000"));
    }
    assert_eq!(git_cli(&d, &["ls-tree", "HEAD", "hw/board/clone"]), "");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_project_at_the_root_commits_everything() {
    let (d, _) = shared("root");
    let mut r = open(&d).unwrap();
    write(&d, "firmware/main.c", "two\n");
    write(&d, "hw/board/a.ccsch", "two\n");
    git_cli(&d, &["rm", "-q", "firmware/old.c"]);
    assert_eq!(r.commit_all("all").unwrap().files.len(), 3);
    assert_eq!(git_cli(&d, &["status", "--porcelain"]), "");
    let _ = std::fs::remove_dir_all(&d);
}

/// Issue 951: Git for Windows writes text files with CRLF line endings unless told not to. That is
/// no change of the user's, and it is not what a revision records.
#[test]
fn line_endings_git_wrote_are_no_change_and_a_real_edit_still_is() {
    let d = scratch("crlf");
    let mut a = init(&d.join("a")).unwrap();
    write(&d, "a/a.ccsch", "one\ntwo\n");
    write(&d, "a/b.ccsch", "one\n");
    write(&d, "a/kept.bat", "crlf\r\n");
    a.commit_all("first").unwrap();
    git_cli(&d, &["clone", "-q", "-c", "core.autocrlf=true", "a", "b"]);
    let b = d.join("b");
    let read = |f: &str| std::fs::read_to_string(b.join(f)).unwrap();
    assert_eq!(read("a.ccsch"), "one\r\ntwo\r\n", "git changed the line endings");
    let mut r = open(&b).unwrap();
    assert!(status(&r).is_empty(), "{:?}", status(&r));

    // A pull brings files with CRLF in, and the next one is not refused for them.
    for text in ["one\nthree\n", "one\nfour\n"] {
        write(&d, "a/a.ccsch", text);
        a.commit_all("next").unwrap();
        assert_eq!(r.pull(None).unwrap().files.len(), 1);
        assert_eq!(read("a.ccsch"), text.replace('\n', "\r\n"));
        assert!(status(&r).is_empty(), "{:?}", status(&r));
    }

    // An edit is seen with either line ending, a pull leaves it alone, and only it is recorded.
    write(&d, "a/a.ccsch", "one\nfive\n");
    a.commit_all("theirs").unwrap();
    for mine in ["one\r\nmine\r\n", "one\nmine\n"] {
        write(&b, "a.ccsch", mine);
        assert_eq!(status(&r), [("a.ccsch".to_string(), FileStatus::Modified)]);
        assert!(r.pull(None).unwrap_err().to_string().contains("(a.ccsch)"));
        assert_eq!(read("a.ccsch"), mine);
    }
    r.discard().unwrap();
    assert!(status(&r).is_empty());
    write(&b, "b.ccsch", "mine\r\n");
    write(&b, "new.ccsch", "new\r\n");
    let files: Vec<String> = r.commit_all("mine").unwrap().files.into_iter().map(|f| f.path).collect();
    assert_eq!(files, ["b.ccsch", "new.ccsch"]);
    assert_eq!((r.read_at("HEAD", "b.ccsch").unwrap(), r.read_at("HEAD", "new.ccsch").unwrap()), (b"mine\n".to_vec(), b"new\n".to_vec()));
    assert!(status(&r).is_empty() && git_cli(&b, &["status", "--porcelain"]).is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

/// Where git leaves line endings alone, changing them is a change.
#[test]
fn line_endings_count_where_git_does_not_convert_them() {
    let d = scratch("lf");
    init(&d).unwrap();
    git_cli(&d, &["config", "core.autocrlf", "false"]);
    write(&d, "a.ccsch", "one\n");
    let mut r = open(&d).unwrap();
    r.commit_all("first").unwrap();
    write(&d, "a.ccsch", "one\r\n");
    assert_eq!(status(&r), [("a.ccsch".to_string(), FileStatus::Modified)]);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn pull_leaves_a_merge_someone_left_open() {
    let (d, r) = shared("merging");
    r.set_remote(d.to_str().unwrap()).unwrap();
    // Opened again to read the remote just added.
    let r = open(&d.join("hw/board")).unwrap();
    write(&d, ".git/MERGE_HEAD", "0000000000000000000000000000000000000000\n");
    let e = r.pull(None).unwrap_err().to_string();
    assert!(e.contains("already in progress"), "{e}");
    assert!(d.join(".git/MERGE_HEAD").exists());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn init_commit_status_log_read_discard_tag() {
    let d = scratch("ops");
    let mut r = init(&d).unwrap();
    assert_eq!(std::fs::read_to_string(d.join(".gitignore")).unwrap(), GITIGNORE);
    std::fs::write(d.join("a.ccsch"), "one\n").unwrap();
    std::fs::create_dir_all(d.join("models")).unwrap();
    std::fs::write(d.join("models/m.step"), "step").unwrap();
    std::fs::create_dir_all(d.join("Project Outputs")).unwrap();
    std::fs::write(d.join("Project Outputs/x.gbr"), "g").unwrap();
    assert_eq!(
        status(&r),
        vec![(".gitattributes".into(), FileStatus::Added), (".gitignore".into(), FileStatus::Added), ("a.ccsch".into(), FileStatus::Added), ("models/m.step".into(), FileStatus::Added)]
    );
    let first = r.commit_all("first").unwrap();
    assert_eq!(first.files.len(), 4);
    assert!(!first.author.is_empty());
    assert!(status(&r).is_empty());
    assert!(r.commit_all("again").unwrap_err().to_string().contains("nothing changed"));

    std::fs::write(d.join("a.ccsch"), "two\n").unwrap();
    std::fs::write(d.join("b.ccpcb"), "b\n").unwrap();
    std::fs::remove_file(d.join("models/m.step")).unwrap();
    assert_eq!(
        status(&r),
        vec![("a.ccsch".into(), FileStatus::Modified), ("b.ccpcb".into(), FileStatus::Added), ("models/m.step".into(), FileStatus::Deleted)]
    );
    let restored = r.discard().unwrap();
    assert_eq!(restored.len(), 2);
    assert_eq!(std::fs::read_to_string(d.join("a.ccsch")).unwrap(), "one\n");
    assert!(d.join("models/m.step").exists() && d.join("b.ccpcb").exists(), "added files are kept");

    std::fs::write(d.join("a.ccsch"), "two\n").unwrap();
    let second = r.commit_all("second\n\nmore words").unwrap();
    assert_eq!(second.files, vec![
        FileChange { path: "a.ccsch".into(), status: FileStatus::Modified },
        FileChange { path: "b.ccpcb".into(), status: FileStatus::Added }
    ]);
    let log = r.log(10).unwrap();
    assert_eq!(log.iter().map(|c| c.message.as_str()).collect::<Vec<_>>(), ["second\n\nmore words", "first"]);
    assert_eq!(r.log(1).unwrap().len(), 1);
    assert_eq!(r.read_at("HEAD~1", "a.ccsch").unwrap(), b"one\n");
    assert_eq!(r.read_at(&first.short, "a.ccsch").unwrap(), b"one\n");
    assert!(r.read_at("HEAD", "nope").unwrap_err().to_string().contains("not in revision"));

    assert_eq!(r.tag("v1", None).unwrap(), second.id);
    assert_eq!(r.read_at("v1", "a.ccsch").unwrap(), b"two\n");
    assert!(r.tag("v1", None).is_err());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn opening_outside_a_repository_says_how_to_fix() {
    let d = scratch("none");
    let e = open(&d).err().unwrap().to_string();
    assert_eq!(e, format!("{} is not in a git repository yet. Start one with vcs.init (File > History > Start version control)", d.display()));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn millimetres_read_well() {
    assert_eq!(diff::mm(2_000_000.0), "2.0");
    assert_eq!(diff::mm(250_000.0), "0.25");
    assert_eq!(diff::mm(400_000.0), "0.4");
}

mod merging {
    use crate::merge::{merge, merge_prefer};

    const BASE: &str = "{\"format\":\"ccprj 1\",\"name\":\"P\",\"next_id\":10}
{\"component\":{\"id\":1,\"designator\":\"J1\",\"x\":0}}
{\"component\":{\"id\":2,\"designator\":\"C1\",\"x\":0}}
{\"component\":{\"id\":3,\"designator\":\"R1\",\"x\":0}}
";

    fn edit(text: &str, from: &str, to: &str) -> String {
        assert!(text.contains(from));
        text.replacen(from, to, 1)
    }

    #[test]
    fn neighbouring_objects_merge() {
        let ours = edit(BASE, "\"C1\",\"x\":0", "\"C1\",\"x\":5");
        let theirs = edit(BASE, "\"R1\",\"x\":0", "\"R1\",\"x\":7");
        let m = merge(BASE, &ours, &theirs);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert!(m.text.contains("\"C1\",\"x\":5") && m.text.contains("\"R1\",\"x\":7"), "{}", m.text);
    }

    #[test]
    fn same_object_changed_twice_conflicts_and_says_which() {
        let ours = edit(BASE, "\"R1\",\"x\":0", "\"R1\",\"x\":5");
        let theirs = edit(BASE, "\"R1\",\"x\":0", "\"R1\",\"x\":7");
        let m = merge(BASE, &ours, &theirs);
        assert_eq!(m.conflicts, ["component 3 (R1) was changed differently on both sides"]);
        assert!(m.text.contains("<<<<<<< ours\n") && m.text.contains(">>>>>>> theirs\n"));
    }

    #[test]
    fn both_sides_adding_keeps_both_with_fresh_ids_and_the_larger_next_id() {
        let ours = edit(BASE, "\"next_id\":10", "\"next_id\":11") + "{\"component\":{\"id\":10,\"designator\":\"D1\",\"x\":0}}\n";
        let theirs = edit(BASE, "\"next_id\":10", "\"next_id\":12") + "{\"component\":{\"id\":10,\"designator\":\"D2\",\"x\":0}}\n";
        let m = merge(BASE, &ours, &theirs);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert!(m.text.contains("\"next_id\":12"));
        assert!(m.text.contains("{\"id\":10,\"designator\":\"D1\"") && m.text.contains("{\"id\":11,\"designator\":\"D2\""), "{}", m.text);
    }

    /// The header holds the link to the Altium originals: one side's stays with the other's
    /// changes, and two that differ are a conflict, never one of them in silence.
    #[test]
    fn the_link_to_the_altium_files_survives_a_merge() {
        let link = |hash: &str| format!("\"next_id\":11,\"altium\":{{\"path\":\"../a/L.PrjPcb\",\"files\":{{\"L.PrjPcb\":\"{hash}\"}}}}");
        let linked = edit(BASE, "\"next_id\":10", &link("aa"));
        let other = edit(BASE, "\"next_id\":10", "\"next_id\":12") + "{\"component\":{\"id\":10,\"designator\":\"D2\",\"x\":0}}\n";
        for (a, b) in [(&linked, &other), (&other, &linked)] {
            let m = merge(BASE, a, b);
            assert!(m.conflicts.is_empty() && m.text.contains("\"L.PrjPcb\":\"aa\"") && m.text.contains("\"next_id\":12"), "{}", m.text);
        }
        let (ours, theirs) = (edit(&linked, "aa", "bb"), edit(&linked, "aa", "cc"));
        assert_eq!(merge(&linked, &ours, &theirs).conflicts.len(), 1);
    }

    /// Issue 679.2: each side adds a document under the project's next id. Both stay listed,
    /// whichever side settles conflicts, and so do pictures, which have no id at all.
    #[test]
    fn documents_both_sides_added_stay_listed() {
        let base = "{\"format\":\"ccprj 1\",\"name\":\"P\",\"next_id\":10}\n{\"sheet\":{\"id\":1,\"path\":\"Main.ccsch\"}}\n";
        let ours = edit(base, "\"next_id\":10", "\"next_id\":14") + "{\"sheet\":{\"id\":10,\"path\":\"Power.ccsch\"}}\n{\"image\":{\"path\":\"images/a.png\"}}\n";
        let theirs = edit(base, "\"next_id\":10", "\"next_id\":12") + "{\"sheet\":{\"id\":10,\"path\":\"Sensor.ccsch\"}}\n{\"image\":{\"path\":\"images/b.png\"}}\n";
        for prefer in [None, Some("ours"), Some("theirs")] {
            let m = crate::merge::merge_prefer(base, &ours, &theirs, prefer);
            assert!(m.conflicts.is_empty(), "{prefer:?}: {:?}", m.conflicts);
            for want in ["Main.ccsch", "Power.ccsch", "Sensor.ccsch", "images/a.png", "images/b.png", "\"next_id\":14"] {
                assert_eq!(m.text.matches(want).count(), 1, "{prefer:?}: {want} in {}", m.text);
            }
        }
    }

    #[test]
    fn deleting_what_the_other_side_changed_conflicts() {
        let ours = BASE.replace("{\"component\":{\"id\":2,\"designator\":\"C1\",\"x\":0}}\n", "");
        let theirs = edit(BASE, "\"C1\",\"x\":0", "\"C1\",\"x\":1");
        let m = merge(BASE, &ours, &theirs);
        assert_eq!(m.conflicts, ["component 2 (C1) was deleted on our side and changed on theirs"]);
    }

    use coppercraft_model::file::{read_board, write_board};
    use coppercraft_model::geom::pt;
    use coppercraft_model::pcb::{Board, Item, Kind, Layer, Net, NetClass, Stripped, Union};
    use coppercraft_model::Id;
    use std::collections::BTreeMap;

    /// A board with these nets, and a track by id on each of the nets named.
    fn board(nets: &[&str], tracks: &[(u64, &str)]) -> Board {
        let mut b = Board { id: Id(1), name: "B".into(), nets: nets.iter().map(|n| Net { name: n.to_string() }).collect(), ..Default::default() };
        tracks.iter().for_each(|t| track(&mut b, *t));
        b
    }

    fn track(b: &mut Board, (id, net): (u64, &str)) {
        let net = Some(b.net(net).unwrap());
        b.items.push(Item { id: Id(id), origin: None, net, kind: Kind::Track { layer: Layer::Copper(0), a: pt(id as i64, 0), b: pt(id as i64, 1000), width: 100 } }.into());
    }

    fn text(b: &Board) -> String {
        write_board(b).unwrap()
    }

    fn net_of(b: &Board) -> BTreeMap<u64, String> {
        b.items.iter().map(|i| (i.id.0, b.net_name(i.net.unwrap()).unwrap().to_string())).collect()
    }

    /// Layers can have one name, as ground planes do, and their order is what the board is made of.
    #[test]
    fn layers_of_one_name_stay_in_their_order() {
        use coppercraft_model::pcb::{StackKind, StackLayer};
        let layer = |(name, id): (&str, u8)| StackLayer { layer: None, name: name.into(), kind: StackKind::Plane, thickness: 18_000, material: String::new(), dielectric_constant: None, ply: None, altium: Some(id) };
        let of = |stack: &[(&str, u8)], tracks: &[(u64, &str)]| {
            let mut b = board(&["GND"], tracks);
            b.stack.layers = stack.iter().copied().map(layer).collect();
            b
        };
        let was = [("G", 39), ("L1", 2), ("G", 41), ("L2", 3), ("G", 44)];
        let (moved, fewer) = ([("L1", 2), ("G", 39), ("G", 41), ("L2", 3), ("G", 44)], [("L1", 2), ("G", 41), ("L2", 3), ("G", 44)]);
        let base = text(&of(&was, &[(2, "GND")]));
        for new in [&was[..], &moved, &fewer] {
            let (stack, track) = (text(&of(new, &[(2, "GND")])), text(&of(&was, &[(2, "GND"), (3, "GND")])));
            for m in [merge(&base, &stack, &track), merge(&base, &track, &stack)] {
                assert_eq!(m.conflicts, [""; 0]);
                assert!(read_board(&m.text).unwrap() == of(new, &[(2, "GND"), (3, "GND")]), "{}", m.text);
            }
        }
        // Another layer of that name changed on each side.
        let one = |k: usize| {
            let mut b = of(&was, &[(2, "GND")]);
            b.stack.layers[k].thickness = 35_000;
            text(&b)
        };
        let m = merge(&base, &one(0), &one(4));
        let thick: Vec<i64> = read_board(&m.text).unwrap().stack.layers.iter().map(|l| l.thickness).collect();
        assert_eq!((m.conflicts, thick), (vec![], vec![35_000, 18_000, 18_000, 18_000, 35_000]));
    }

    fn net_names(b: &Board) -> Vec<&str> {
        b.nets.iter().map(|n| n.name.as_str()).collect()
    }

    fn clean(base: &Board, ours: &Board, theirs: &Board) -> Board {
        let m = merge(&text(base), &text(ours), &text(theirs));
        assert!(m.conflicts.is_empty(), "{:?}\n{}", m.conflicts, m.text);
        read_board(&m.text).unwrap()
    }

    fn nets(want: &[(u64, &str)]) -> BTreeMap<u64, String> {
        want.iter().map(|(i, n)| (*i, n.to_string())).collect()
    }

    /// The first pad or polygon class raises the format of the file, which is not a change of the
    /// board's own: it meets a new name on the other side, whichever side that is.
    #[test]
    fn a_first_pad_class_merges_with_a_renamed_board() {
        use coppercraft_model::pcb::PadClass;
        let base = board(&[], &[]);
        let mut classed = base.clone();
        classed.pad_classes.push(PadClass { name: "Hot".into(), pads: vec!["U1-3".into()] });
        let renamed = Board { name: "New".into(), ..base.clone() };
        for (ours, theirs) in [(&classed, &renamed), (&renamed, &classed)] {
            let m = clean(&base, ours, theirs);
            assert_eq!((m.name.as_str(), m.pad_classes.len()), ("New", 1));
        }
        // The last class removed on one side: the format goes back with it when the file is written.
        let m = clean(&classed, &base, &Board { name: "New".into(), ..classed.clone() });
        assert!(m.name == "New" && text(&m).starts_with("{\"format\":\"ccpcb 1\""));
    }

    #[test]
    fn a_net_added_on_each_side_keeps_its_own_copper() {
        let base = board(&["GND", "VCC"], &[(10, "GND"), (11, "VCC")]);
        let ours = board(&["GND", "VCC", "SCL"], &[(10, "GND"), (11, "VCC"), (12, "SCL")]);
        let theirs = board(&["GND", "VCC", "SDA", "SCL"], &[(10, "GND"), (11, "VCC"), (13, "SDA"), (14, "SCL")]);
        // Nothing conflicts, so it does not matter which side is preferred.
        for prefer in [None, Some("ours"), Some("theirs")] {
            let m = merge_prefer(&text(&base), &text(&ours), &text(&theirs), prefer);
            assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
            let m = read_board(&m.text).unwrap();
            assert_eq!(net_names(&m), ["GND", "VCC", "SCL", "SDA"]);
            assert_eq!(net_of(&m), nets(&[(10, "GND"), (11, "VCC"), (12, "SCL"), (13, "SDA"), (14, "SCL")]));
        }
    }

    /// A net put in before others moves their numbers, which is no change to the copper on them.
    #[test]
    fn a_net_added_before_others_is_the_only_change() {
        let project = |b: Board| coppercraft_model::Project { boards: vec![b.into()], ..Default::default() };
        let a = project(board(&["GND", "VCC"], &[(10, "GND"), (11, "VCC")]));
        let b = project(board(&["AUX", "GND", "VCC"], &[(10, "GND"), (11, "VCC")]));
        let changes = crate::diff::diff(&a, &b);
        assert!(changes.iter().all(|c| c.object != "track"), "{:?}", changes.iter().map(|c| &c.summary).collect::<Vec<_>>());
        let moved = project(board(&["AUX", "GND", "VCC"], &[(10, "GND"), (11, "AUX")]));
        let ids: Vec<_> = crate::diff::diff(&a, &moved).iter().filter(|c| c.object == "track").map(|c| c.id).collect();
        assert_eq!(ids, [Some(Id(11))]);
    }

    /// A part moved in Altium comes back with its pads a nanometre off, which is no footprint edit;
    /// a pad on another layer or further away is.
    #[test]
    fn a_moved_part_whose_pads_round_another_way_only_moved() {
        use coppercraft_model::pcb::{Component, Footprint};
        let with = |x: i64, pad: i64, layer: Layer| {
            let kind = Kind::Track { layer, a: pt(pad, 0), b: pt(pad, 1000), width: 100 };
            let footprint = Footprint { items: vec![Item { id: Id(3), origin: None, net: None, kind }], ..Default::default() };
            let placement = coppercraft_model::geom::BoardPlacement { at: pt(x, 0), rotation: 0.0, mirror: false };
            let mut b = board(&[], &[]);
            b.components.push(Component { id: Id(2), origin: None, designator: "C1".into(), placement, footprint, params: vec![], unique_id: String::new(), locked: false, part: String::new() }.into());
            coppercraft_model::Project { boards: vec![b.into()], ..Default::default() }
        };
        let was = with(0, 977_499, Layer::Copper(0));
        let said = |now| crate::diff::diff(&was, &now).into_iter().map(|c| c.summary).collect::<Vec<_>>();
        assert_eq!(said(with(1_000_000, 977_498, Layer::Copper(0))), ["C1 moved 1.0 mm"]);
        assert_eq!(said(with(0, 977_499, Layer::Copper(1))), ["C1 footprint edited"]);
        assert_eq!(said(with(0, 977_509, Layer::Copper(0))), ["C1 footprint edited"]);
    }

    /// The same track moved to different nets is still a conflict, and either choice is a real net.
    #[test]
    fn copper_put_on_two_different_nets_conflicts() {
        let base = board(&["GND", "VCC"], &[(2, "GND"), (3, "GND")]);
        let ours = board(&["GND", "VCC", "A"], &[(2, "A"), (3, "GND")]);
        let theirs = board(&["GND", "VCC", "B"], &[(2, "B"), (3, "GND")]);
        let m = merge(&text(&base), &text(&ours), &text(&theirs));
        assert_eq!(m.conflicts, ["item 2 was changed differently on both sides"]);
        for (side, net) in [("ours", "A"), ("theirs", "B")] {
            let m = read_board(&merge_prefer(&text(&base), &text(&ours), &text(&theirs), Some(side)).text).unwrap();
            assert_eq!(net_of(&m), nets(&[(2, net), (3, "GND")]));
        }
    }

    /// Two different new files that share a name are not mixed, nor is one dropped.
    #[test]
    fn a_file_each_side_added_is_not_merged() {
        let (ours, theirs) = (text(&board(&["A"], &[(2, "A")])), text(&board(&["B"], &[(2, "B")])));
        for prefer in [None, Some("ours"), Some("theirs")] {
            let m = merge_prefer("", &ours, &theirs, prefer);
            assert!(m.conflicts.len() == 1 && m.conflicts[0].contains("rename its file"), "{:?}", m.conflicts);
            assert_eq!(m.text, ours);
        }
        assert!(merge("", &ours, &ours).conflicts.is_empty());
    }

    /// Both sides hand out the ids from the base's next one, so a new entry's id may be the other
    /// side's part: it goes by name. Entries for parts the base has keep their id.
    #[test]
    fn a_variant_entry_for_a_new_part_goes_by_name() {
        let base = "{\"format\":\"ccprj 1\",\"name\":\"P\",\"next_id\":10}\n{\"variant\":{\"name\":\"Lite\",\"not_fitted\":[],\"overrides\":[]}}\n";
        let ours = edit(base, "\"next_id\":10", "\"next_id\":14");
        let theirs = edit(&edit(base, "\"next_id\":10", "\"next_id\":12"), "\"not_fitted\":[]", "\"not_fitted\":[{\"part\":\"4\",\"was\":\"R1\"},{\"part\":\"10\",\"was\":\"R20\"}]");
        let m = merge(base, &ours, &theirs);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert!(m.text.contains("\"not_fitted\":[{\"part\":\"4\",\"was\":\"R1\"},\"R20\"]"), "{}", m.text);
    }

    /// A sheet item given a new id keeps the ones it had, through a second merge as well, until the
    /// project is opened: a board can still name the first.
    #[test]
    fn a_sheet_item_with_a_new_id_says_which_ids_it_had() {
        let sheet = |items: &[(u64, &str)]| {
            let line = |(id, text): &(u64, &str)| format!("{{\"item\":{{\"id\":{id},\"kind\":\"{text}\"}}}}\n");
            format!("{{\"format\":\"ccsch 1\",\"id\":1}}\n{}", items.iter().map(line).collect::<String>())
        };
        let base = sheet(&[(2, "x")]);
        let once = merge(&base, &sheet(&[(2, "x"), (3, "ours")]), &sheet(&[(2, "x"), (3, "theirs")])).text;
        assert!(once.contains("{\"item\":{\"id\":4,\"kind\":\"theirs\",\"was\":[3]}}"), "{once}");
        let twice = merge(&base, &sheet(&[(2, "x"), (3, "ours"), (4, "third")]), &once);
        assert!(twice.conflicts.is_empty(), "{:?}", twice.conflicts);
        assert!(twice.text.contains("{\"item\":{\"id\":5,\"kind\":\"theirs\",\"was\":[3,4]}}"), "{}", twice.text);
    }

    /// The format number follows from what a file holds (#936): a side that needs a higher one
    /// does not conflict with a renamed board, and no side takes it from what the other added.
    #[test]
    fn the_higher_format_number_is_kept_without_a_conflict() {
        let head = |format: u32, name: &str| format!("{{\"format\":\"ccpcb {format}\",\"id\":1,\"name\":\"{name}\"}}\n");
        for (base, ours, theirs, name) in [
            (head(1, "A"), head(1, "B"), head(2, "A"), "B"),
            (head(1, "A"), head(2, "A"), head(1, "B"), "B"),
            (head(2, "A"), head(1, "A"), head(2, "A"), "A"),
        ] {
            let m = merge(&base, &ours, &theirs);
            assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
            assert_eq!(m.text, head(2, name));
        }
        // Two names are still a conflict.
        assert_eq!(merge(&head(1, "A"), &head(1, "B"), &head(2, "C")).conflicts.len(), 1);
    }

    /// Deleting a net moves the number of every net after it.
    #[test]
    fn a_deleted_net_does_not_move_the_other_sides_copper() {
        let base = board(&["GND", "OLD", "VCC"], &[(10, "GND"), (11, "OLD"), (12, "VCC")]);
        let ours = board(&["GND", "VCC"], &[(10, "GND"), (12, "VCC")]);
        let theirs = board(&["GND", "OLD", "VCC"], &[(10, "GND"), (11, "OLD"), (12, "VCC"), (13, "VCC")]);
        for m in [clean(&base, &ours, &theirs), clean(&base, &theirs, &ours)] {
            assert_eq!(net_names(&m), ["GND", "VCC"]);
            assert_eq!(net_of(&m), nets(&[(10, "GND"), (12, "VCC"), (13, "VCC")]));
        }
        // Copper the other side added on the deleted net keeps the net.
        let theirs = board(&["GND", "OLD", "VCC"], &[(10, "GND"), (11, "OLD"), (12, "VCC"), (13, "OLD")]);
        let m = clean(&base, &ours, &theirs);
        assert_eq!(net_of(&m), nets(&[(10, "GND"), (12, "VCC"), (13, "OLD")]));
    }

    #[test]
    fn a_renamed_net_takes_the_other_sides_copper_and_constraints() {
        let base = board(&["GND", "VCC"], &[(10, "GND"), (11, "VCC")]);
        let ours = board(&["GND", "+3V3"], &[(10, "GND"), (11, "+3V3")]);
        let mut theirs = board(&["GND", "VCC"], &[(10, "GND"), (11, "VCC"), (12, "VCC")]);
        theirs.classes = vec![NetClass { name: "Power".into(), nets: vec!["VCC".into()] }];
        for m in [clean(&base, &ours, &theirs), clean(&base, &theirs, &ours)] {
            assert_eq!(net_names(&m), ["GND", "+3V3"]);
            assert_eq!(net_of(&m), nets(&[(10, "GND"), (11, "+3V3"), (12, "+3V3")]));
            assert_eq!(m.classes[0].nets, ["+3V3"]);
        }
        // Another name on each side is one conflict, on the net.
        let other = board(&["GND", "VDD"], &[(10, "GND"), (11, "VDD")]);
        let c = merge(&text(&base), &text(&ours), &text(&other));
        assert_eq!(c.conflicts, ["net VCC was renamed +3V3 on our side and VDD on theirs"]);
        assert_eq!(c.text.matches("<<<<<<< ours").count(), 1, "{}", c.text);
        for (side, name) in [("ours", "+3V3"), ("theirs", "VDD")] {
            let p = merge_prefer(&text(&base), &text(&ours), &text(&other), Some(side));
            assert!(p.conflicts.is_empty(), "{:?}", p.conflicts);
            assert_eq!(net_of(&read_board(&p.text).unwrap()), nets(&[(10, "GND"), (11, name)]));
        }
    }

    #[test]
    fn a_board_that_cannot_be_read_is_not_merged_by_net_number() {
        let base = text(&board(&["GND"], &[(10, "GND")]));
        let ours = text(&board(&["GND", "A"], &[(10, "GND")])) + "{\"newer\":{\"id\":5}}\n";
        let theirs = text(&board(&["GND", "B"], &[(10, "GND"), (11, "B")]));
        let m = merge(&base, &ours, &theirs);
        assert!(m.conflicts.len() == 1 && m.conflicts[0].contains("nets were changed"), "{:?}", m.conflicts);
        assert!(m.text.contains(&ours) && m.text.contains(&theirs));
    }

    fn off(id: u64, pad: Option<&str>, layer: u8) -> Stripped {
        Stripped { id: Id(id), pad: pad.map(Into::into), layers: vec![Layer::Copper(layer)] }
    }

    #[test]
    fn every_pad_of_a_part_keeps_its_removed_shapes() {
        let mut base = board(&["GND"], &[]);
        base.stripped = vec![off(5, Some("1"), 1), off(5, Some("2"), 1), off(5, Some("3"), 1)];
        let (mut ours, mut theirs) = (base.clone(), base.clone());
        ours.stripped[0].layers = vec![Layer::Copper(2)];
        theirs.stripped[1].layers = vec![Layer::Copper(3)];
        assert_eq!(clean(&base, &ours, &theirs).stripped, [off(5, Some("1"), 2), off(5, Some("2"), 3), off(5, Some("3"), 1)]);
    }

    /// What refers to an object by id follows it when it gets a new one.
    #[test]
    fn unions_and_removed_pads_follow_an_object_that_gets_a_new_id() {
        let base = board(&["GND"], &[(2, "GND")]);
        let (mut ours, mut theirs) = (base.clone(), base.clone());
        track(&mut ours, (10, "GND"));
        ours.stripped = vec![off(10, None, 1)];
        theirs.nets.push(Net { name: "VCC".into() });
        track(&mut theirs, (10, "VCC"));
        theirs.unions = vec![Union { id: Id(11), members: vec![Id(2), Id(10)] }];
        theirs.stripped = vec![off(10, None, 2)];
        let m = clean(&base, &ours, &theirs);
        assert_eq!(net_of(&m), nets(&[(2, "GND"), (10, "GND"), (12, "VCC")]));
        assert_eq!(m.unions, [Union { id: Id(11), members: vec![Id(2), Id(12)] }]);
        assert_eq!(m.stripped, [off(10, None, 1), off(12, None, 2)]);
    }

    #[test]
    fn a_tuning_pattern_follows_its_tracks_to_their_new_ids() {
        use coppercraft_model::tuning::{Lane, Straight, Tuning, TuningSettings};
        let base = board(&["GND", "VCC"], &[(2, "VCC")]);
        let (mut ours, mut theirs) = (base.clone(), base.clone());
        track(&mut ours, (10, "GND"));
        track(&mut theirs, (10, "VCC"));
        let settings = TuningSettings { amplitude: 1, space: 2, ..Default::default() };
        // Up one track and back down the other.
        let base_line = vec![Straight { a: pt(2, 0), b: pt(10, 0), width: 100 }];
        theirs.tunings = vec![Tuning { id: Id(11), origin: None, settings, lanes: vec![Lane { base: base_line, members: vec![Id(2), Id(10)] }] }];
        let m = clean(&base, &ours, &theirs);
        assert_eq!((m.tunings[0].id, &m.tunings[0].lanes[0].members), (Id(11), &vec![Id(2), Id(12)]));
        assert_eq!(m.tunings[0].settings, theirs.tunings[0].settings);
    }

    /// One id for two kinds of object is a clash too: a union names either by id alone.
    #[test]
    fn objects_of_two_kinds_do_not_share_an_id() {
        let base = board(&["GND"], &[(2, "GND")]);
        let (mut ours, mut theirs) = (base.clone(), base.clone());
        track(&mut ours, (10, "GND"));
        theirs.unions = vec![Union { id: Id(10), members: vec![Id(2)] }];
        let m = clean(&base, &ours, &theirs);
        assert_eq!((m.items[1].id, m.unions[0].id), (Id(10), Id(11)));
    }

    #[test]
    fn a_sheet_added_on_each_side_stays() {
        let base = "{\"format\":\"ccprj 1\",\"name\":\"P\",\"next_id\":10}\n{\"sheet\":{\"id\":1,\"path\":\"Main.ccsch\"}}\n";
        let add = |id: u64, path: &str, next: u64| edit(base, "\"next_id\":10", &format!("\"next_id\":{next}")) + &format!("{{\"sheet\":{{\"id\":{id},\"path\":\"{path}\"}}}}\n");
        let m = merge(base, &add(10, "A.ccsch", 14), &add(10, "B.ccsch", 12));
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert!(m.text.contains("{\"id\":10,\"path\":\"A.ccsch\"}") && m.text.contains("{\"id\":14,\"path\":\"B.ccsch\"}"), "{}", m.text);
        // The same file on both sides is one sheet: which one is a question for a person.
        let m = merge(base, &add(10, "A.ccsch", 14), &add(11, "A.ccsch", 12));
        assert_eq!(m.conflicts, ["sheet 10 was changed differently on both sides"]);
    }
}

fn repo_without_driver(tag: &str) -> (PathBuf, Repo) {
    let d = scratch(tag);
    git_cli(&d, &["init", "-q"]);
    std::fs::create_dir_all(d.join("hw/board")).unwrap();
    let r = open(&d.join("hw/board")).unwrap();
    (d, r)
}

#[test]
fn a_repository_made_before_the_project_gets_the_merge_driver() {
    let (d, r) = repo_without_driver("driver-old-repo");
    r.install_merge_driver().unwrap();
    assert_eq!(std::fs::read_to_string(d.join("hw/board/.gitattributes")).unwrap(), GITATTRIBUTES);
    assert!(git_cli(&d, &["config", "merge.coppercraft.driver"]).contains("merge-driver %O %A %B"));
    assert_eq!(git_cli(&d, &["check-attr", "merge", "hw/board/a.ccpcb"]), "hw/board/a.ccpcb: merge: coppercraft");
    // Twice is once, and one at the root is enough.
    let config = std::fs::read_to_string(d.join(".git/config")).unwrap();
    r.install_merge_driver().unwrap();
    assert_eq!(std::fs::read_to_string(d.join(".git/config")).unwrap(), config);
    std::fs::rename(d.join("hw/board/.gitattributes"), d.join(".gitattributes")).unwrap();
    r.install_merge_driver().unwrap();
    assert!(!d.join("hw/board/.gitattributes").exists());
    let _ = std::fs::remove_dir_all(&d);
}

/// A pull must not change the project's files first.
#[test]
fn a_clone_without_gitattributes_gets_the_merge_driver_outside_the_project() {
    let (d, r) = repo_without_driver("driver-clone");
    r.install_driver_here().unwrap();
    r.install_driver_here().unwrap();
    assert!(status(&r).is_empty());
    assert_eq!(std::fs::read_to_string(d.join(".git/info/attributes")).unwrap().matches("*.ccpcb").count(), 1);
    assert_eq!(git_cli(&d, &["check-attr", "merge", "hw/board/a.ccpcb"]), "hw/board/a.ccpcb: merge: coppercraft");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_merge_driver_that_moved_is_found_again_and_another_is_left_alone() {
    let (d, r) = repo_without_driver("driver-moved");
    let set = |cmd: &str| git_cli(&d, &["config", "merge.coppercraft.driver", cmd]);
    let get = || git_cli(&d, &["config", "merge.coppercraft.driver"]);
    r.install_merge_driver().unwrap();
    git_cli(&d, &["config", "after.key", "kept"]);
    let gone = format!("'{}' merge-driver %O %A %B", d.join("gone/coppercraft-cli").display());
    set(&gone);
    r.install_merge_driver().unwrap();
    assert_eq!(get(), driver_command());
    assert_eq!(git_cli(&d, &["config", "after.key"]), "kept");
    let here = format!("'{}' merge-driver %O %A %B", std::env::current_exe().unwrap().display());
    for own in [here.as_str(), "my-merge %O %A %B"] {
        set(own);
        r.install_merge_driver().unwrap();
        assert_eq!(get(), own);
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// The program named by a merge driver command is read whole, quoted or not, with spaces.
#[test]
fn a_driver_command_line_is_read_with_quotes_and_spaces() {
    assert_eq!(program_in("'/path with spaces/coppercraft-cli' merge-driver %O %A %B"), Some("/path with spaces/coppercraft-cli"));
    assert_eq!(program_in("\"C:/Program Files/CopperCraft/coppercraft-cli.exe\" merge-driver %O %A %B"), Some("C:/Program Files/CopperCraft/coppercraft-cli.exe"));
    assert_eq!(program_in("coppercraft-cli merge-driver %O %A %B"), Some("coppercraft-cli"));
    assert_eq!(config_value("\tdriver = \"'C:/Program Files/x/coppercraft-cli.exe' merge-driver %O %A %B\"").as_deref(), Some("'C:/Program Files/x/coppercraft-cli.exe' merge-driver %O %A %B"));
    assert_eq!(config_value("\tdriver = \\\"C:\\\\Program Files\\\\x\\\\coppercraft-cli.exe\\\" merge-driver %O %A %B").as_deref(), Some("\"C:\\Program Files\\x\\coppercraft-cli.exe\" merge-driver %O %A %B"));
}

#[test]
fn a_missing_merge_driver_is_written_and_one_that_is_there_is_left_byte_for_byte() {
    let (d, r) = repo_without_driver("driver-once");
    let config = d.join(".git/config");
    assert!(r.install_merge_driver().unwrap(), "missing driver is written");
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(text.contains("merge-driver %O %A %B"), "{text}");
    assert_eq!(git_cli(&d, &["config", "merge.coppercraft.driver"]), driver_command());
    let mtime = std::fs::metadata(&config).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    assert!(!r.install_merge_driver().unwrap(), "a driver whose program is there is left alone");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
    assert_eq!(std::fs::metadata(&config).unwrap().modified().unwrap(), mtime, ".git/config was written again");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_driver_section_without_a_driver_gets_one() {
    let (d, r) = repo_without_driver("driver-key-missing");
    let config = d.join(".git/config");
    let base = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, format!("{base}[merge \"coppercraft\"]\n\tname = Mine\n")).unwrap();
    assert!(r.install_merge_driver().unwrap());
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(text.contains("\tname = Mine\n") && text.contains("merge-driver %O %A %B"), "{text}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_merge_driver_command_with_a_path_that_has_spaces_is_left_alone_until_its_program_is_gone() {
    let (d, r) = repo_without_driver("driver-spaces");
    let config = d.join(".git/config");
    let bin = d.join("bin dir/coppercraft-cli");
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    let set = |cmd: &str| git_cli(&d, &["config", "merge.coppercraft.driver", cmd]);
    let get = || git_cli(&d, &["config", "merge.coppercraft.driver"]);
    for quote in ['\'', '"'] {
        std::fs::write(&bin, "#!/bin/sh\n").unwrap();
        let own = format!("{quote}{}{quote} merge-driver %O %A %B", bin.display());
        set(&own);
        let text = std::fs::read_to_string(&config).unwrap();
        let mtime = std::fs::metadata(&config).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(!r.install_merge_driver().unwrap(), "program there ({quote})");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
        assert_eq!(std::fs::metadata(&config).unwrap().modified().unwrap(), mtime, "config written again ({quote})");
        assert_eq!(get(), own, "another program left alone ({quote})");
        std::fs::remove_file(&bin).unwrap();
        assert!(r.install_merge_driver().unwrap(), "program gone ({quote})");
        assert_eq!(get(), driver_command(), "program gone ({quote})");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// A release commits its ignored outputs folder; later revisions keep those files, other
/// outputs stay ignored, and the release tags are listed newest first.
#[test]
fn release_outputs_are_committed_kept_and_tagged() {
    let d = scratch("release");
    let mut r = init(&d).unwrap();
    std::fs::write(d.join("a.ccsch"), "one\n").unwrap();
    r.commit_all("first").unwrap();
    std::fs::create_dir_all(d.join("Project Outputs/v1")).unwrap();
    std::fs::write(d.join("Project Outputs/v1/fab.zip"), "zip").unwrap();
    std::fs::write(d.join("Project Outputs/scratch.gbr"), "g").unwrap();
    assert!(status(&r).is_empty(), "outputs are ignored");
    let c = r.commit_including("Release v1", &["Project Outputs/v1"]).unwrap();
    assert_eq!(c.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["Project Outputs/v1/fab.zip"]);
    r.tag("release/v1", None).unwrap();
    assert!(status(&r).is_empty());
    std::fs::write(d.join("a.ccsch"), "two\n").unwrap();
    let next = r.commit_all("second").unwrap();
    assert_eq!(next.files.len(), 1, "the release files stay in later revisions");
    assert_eq!(r.read_at("HEAD", "Project Outputs/v1/fab.zip").unwrap(), b"zip");
    r.tag("release/v2", None).unwrap();
    r.tag("other", None).unwrap();
    let tags: Vec<String> = r.tags("release/").unwrap().into_iter().map(|(n, _)| n).collect();
    assert_eq!(tags, ["release/v2", "release/v1"]);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_fill_that_only_turned_says_so() {
    use coppercraft_model::geom::pt;
    use coppercraft_model::pcb;
    let kind = pcb::Kind::Fill { layer: pcb::Layer::Copper(0), a: pt(0, 0), b: pt(2_000_000, 1_000_000), angle: 0.0 };
    let board = pcb::Board { items: vec![pcb::Item { id: coppercraft_model::Id(1), origin: None, net: None, kind }.into()].into(), ..Default::default() };
    let a = coppercraft_model::Project { boards: vec![board.into()], ..Default::default() };
    let mut b = a.clone();
    for i in b.boards[0].items.iter_mut() {
        if let pcb::Kind::Fill { angle, .. } = &mut i.kind {
            *angle = 45.0;
        }
    }
    let changes = diff(&a, &b);
    assert!(changes.len() == 1 && changes[0].summary.contains("rotated"), "{:?}", changes.iter().map(|c| &c.summary).collect::<Vec<_>>());
}

/// The Differences panel's Before and After come from `details`.
#[test]
fn a_change_says_what_it_was_and_is_now() {
    use coppercraft_model::{Id, Param, Project, pcb};
    let part = |id, name: &str, footprint: &str, value: &str| {
        let mut c = pcb::Component { id: Id(id), origin: None, designator: name.into(), placement: Default::default(), footprint: Default::default(), params: vec![Param { name: "Value".into(), value: value.into() }], unique_id: String::new(), locked: false, part: String::new() };
        c.footprint.name = footprint.into();
        c
    };
    let of = |parts: Vec<pcb::Component>| Project { boards: vec![pcb::Board { components: parts.into_iter().map(Into::into).collect::<Vec<_>>().into(), ..Default::default() }.into()], ..Default::default() };
    let changes = diff(&of(vec![part(1, "C5", "0402", "1u"), part(2, "R1", "0402", "10k")]), &of(vec![part(1, "C5", "0603", "100n"), part(3, "R9", "0402", "1k")]));
    let rows: Vec<_> = changes.iter().flat_map(|c| c.details.iter().map(|d| (c.name.as_str(), d.what.as_str(), d.from.as_str(), d.to.as_str()))).collect();
    assert_eq!(rows, [("C5", "footprint", "0402", "0603"), ("C5", "Value", "1u", "100n"), ("R1", "", "10k, 0402", ""), ("R9", "", "", "1k, 0402")]);
    assert_eq!(changes[0].summary, "C5 footprint 0402 to 0603, Value 1u to 100n");
}

/// A sheet's header says which of its objects came from a device sheet's file. An object that gets
/// a new id in the merge keeps its entry, and ours with the old id does not take it over.
#[test]
fn what_a_device_sheet_had_follows_an_object_to_its_new_id() {
    let sheet = |held: &str, item: &str| format!("{{\"format\":\"s\",\"id\":1,\"device_items\":{{{held}}}}}\n{{\"item\":{{\"id\":3}}}}\n{item}");
    let base = sheet("\"3\":{\"id\":9}", "");
    let ours = sheet("\"3\":{\"id\":9}", "{\"item\":{\"id\":4,\"text\":\"ours\"}}\n");
    let theirs = sheet("\"3\":{\"id\":9},\"4\":{\"id\":12}", "{\"item\":{\"id\":4,\"text\":\"theirs\"}}\n");
    let m = crate::merge::merge(&base, &ours, &theirs);
    assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    let lines: Vec<serde_json::Value> = m.text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let id = |text: &str| lines.iter().find(|l| l["item"]["text"] == text).unwrap()["item"]["id"].to_string();
    assert_ne!(id("ours"), id("theirs"));
    let held = &lines[0]["device_items"];
    assert_eq!((&held["3"]["id"], &held[id("theirs")]["id"]), (&9.into(), &12.into()), "{held}");
    assert!(held.get(id("ours")).is_none(), "{held}");
}

/// Two people's first change orders, and later ones, are all kept, in order of time.
#[test]
fn change_orders_made_on_two_branches_are_both_kept() {
    let file = |ids: &[u64]| std::iter::once("{\"format\":\"cceco 1\"}\n".to_string()).chain(ids.iter().map(|id| format!("{{\"order\":{{\"id\":{id},\"date\":\"\",\"by\":\"\",\"direction\":\"to_board\",\"board\":1,\"board_name\":\"\",\"changes\":[]}}}}\n"))).collect::<String>();
    for (base, ours, theirs, want) in [("".to_string(), file(&[10, 30]), file(&[20]), file(&[10, 20, 30])), (file(&[10]), file(&[10, 30]), file(&[10, 20]), file(&[10, 20, 30]))] {
        let m = crate::merge::merge(&base, &ours, &theirs);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(coppercraft_model::file::canonical(&m.text).unwrap(), want);
    }
}

mod libraries {
    use super::{GITATTRIBUTES, driver_command, git_cli, repo_without_driver};
    use crate::merge::merge_prefer;
    use coppercraft_parts::cclib::{parse, parse_all, text_with, to_text};
    use coppercraft_parts::{Part, Verification, builtin};

    const PREFER: [Option<&str>; 3] = [None, Some("ours"), Some("theirs")];

    fn part(id: &str) -> Part {
        builtin().into_iter().find(|p| p.id == id).unwrap()
    }

    fn with(parts: &[Part], more: Part) -> String {
        to_text(&[parts, &[more]].concat())
    }

    /// Each pair of parts, added to a library and to none. A part whose id sorts first gives its
    /// name to a symbol it shares, which changes the lines of the parts there are.
    #[test]
    fn a_part_added_on_each_side_is_kept_with_its_symbol_and_footprint() {
        let first = Part { id: "A-FIRST".into(), ..part("RES-0603") };
        let new = [part("RES-0402"), part("RES-0805"), first, Part { id: "RES-0603-B".into(), ..part("RES-0603") }];
        for have in [vec![], vec![part("RES-0603"), part("CAP-0603")]] {
            for a in &new {
                for b in new.iter().filter(|b| b.id != a.id) {
                    for prefer in PREFER {
                        let base = if have.is_empty() { String::new() } else { to_text(&have) };
                        let m = merge_prefer(&base, &with(&have, a.clone()), &with(&have, b.clone()), prefer);
                        assert!(m.conflicts.is_empty(), "{} and {}: {:?}", a.id, b.id, m.conflicts);
                        assert_eq!(m.text, to_text(&[&have[..], &[a.clone(), b.clone()]].concat()), "{} and {}, {prefer:?}", a.id, b.id);
                    }
                }
            }
        }
    }

    #[test]
    fn a_part_changed_on_both_sides_is_a_conflict_that_either_version_settles() {
        let have = [part("CAP-0603"), part("RES-0603")];
        let said = |text: &str| Part { description: text.into(), ..part("RES-0603") };
        let (base, ours, theirs) = (to_text(&have), with(&have, said("ours")), with(&have, said("theirs")));
        let m = merge_prefer(&base, &ours, &theirs, None);
        assert_eq!(m.conflicts, ["part RES-0603 was changed differently on both sides"]);
        assert_eq!(m.ids.len(), 1);
        assert!(parse(&m.text).is_err(), "a file with markers does not open");
        for (side, want) in [("ours", &ours), ("theirs", &theirs)] {
            let mut on = "both";
            let kept: String = m.text.lines().filter(|l| {
                on = if l.starts_with("<<<<<<<") { "ours" } else if l.starts_with("=======") { "theirs" } else if l.starts_with(">>>>>>>") { "both" } else { return on == "both" || on == side };
                false
            }).map(|l| format!("{l}\n")).collect();
            assert_eq!(&to_text(&parse(&kept).unwrap()), want);
            assert_eq!(&merge_prefer(&base, &ours, &theirs, Some(side)).text, want);
        }
        // Deleted on one side and changed on the other.
        let gone = to_text(&have[..1]);
        assert_eq!(merge_prefer(&base, &gone, &theirs, None).conflicts, ["part RES-0603 was deleted on our side and changed on theirs"]);
        assert_eq!(merge_prefer(&base, &gone, &base, None).text, gone, "a part one side deleted stays deleted");
    }

    /// Many parts share a footprint: editing it on one side does not clash with the words of one of
    /// them on the other, unless those say that the part was checked.
    #[test]
    fn a_shared_footprint_and_the_data_of_a_part_merge_but_not_its_check() {
        let have = [part("RES-0603"), Part { id: "RES-0603-B".into(), ..part("RES-0603") }];
        let mut drawn = have.clone();
        drawn.iter_mut().for_each(|p| p.footprint.description.push_str(" edited"));
        let mut words = have.clone();
        words[1].description = "ten ohms".into();
        let mut want = drawn.clone();
        want[1].description = "ten ohms".into();
        for prefer in PREFER {
            for (a, b) in [(&drawn, &words), (&words, &drawn)] {
                let m = merge_prefer(&to_text(&have), &to_text(a), &to_text(b), prefer);
                assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
                assert_eq!(m.text, to_text(&want));
            }
        }
        words[1].verified = Some(Verification { by: "A".into(), ..Default::default() });
        assert_eq!(merge_prefer(&to_text(&have), &to_text(&drawn), &to_text(&words), None).conflicts.len(), 1);
    }

    #[test]
    fn a_library_that_does_not_open_is_a_conflict_whatever_is_preferred() {
        let good = to_text(&[part("RES-0603")]);
        let broken: String = good.lines().filter(|l| !l.starts_with("{\"symbol\"")).map(|l| format!("{l}\n")).collect();
        let more = with(&[part("RES-0603")], part("CAP-0603"));
        for prefer in PREFER {
            for (base, ours, theirs) in [(&good, &broken, &more), (&good, &more, &broken), (&broken, &good, &more)] {
                let m = merge_prefer(base, ours, theirs, prefer);
                assert!(m.conflicts.len() == 1 && m.conflicts[0].contains("cannot be read") && m.conflicts[0].contains("not in the file"), "{:?}", m.conflicts);
            }
        }
    }

    #[test]
    fn footprints_no_part_names_are_merged_too() {
        let r = part("RES-0603");
        let named = |name: &str| coppercraft_model::pcb::Footprint { name: name.into(), ..r.footprint.clone() };
        let (kept, a, b) = (named("KEPT"), named("A"), named("B"));
        let base = text_with(&[], std::slice::from_ref(&kept));
        // One side makes a part of the footprint, the other adds one.
        let ours = text_with(&[Part { footprint: kept.clone(), ..r.clone() }], std::slice::from_ref(&a));
        let m = merge_prefer(&base, &ours, &text_with(&[], &[kept, b.clone()]), None);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        let c = parse_all(&m.text).unwrap();
        assert_eq!((c.parts[0].footprint.name.as_str(), c.footprints), ("KEPT", vec![a, b]));
    }

    /// Repositories set up before libraries were merged get the line once, and one that says
    /// itself how to merge them is left alone.
    #[test]
    fn an_older_repository_merges_its_libraries_from_now_on() {
        let (d, r) = repo_without_driver("driver-library");
        let file = d.join("hw/board/.gitattributes");
        let old = GITATTRIBUTES.replace("*.cclib merge=coppercraft\n", "");
        assert_ne!(old, GITATTRIBUTES);
        let check = || git_cli(&d, &["check-attr", "merge", "hw/board/libs/a.cclib"]);
        std::fs::write(&file, &old).unwrap();
        r.install_driver_here().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), old, "a pull changes no file of the project");
        assert_eq!(check(), "hw/board/libs/a.cclib: merge: coppercraft");
        for _ in 0..2 {
            r.install_merge_driver().unwrap();
            r.install_driver_here().unwrap();
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), GITATTRIBUTES);
        assert_eq!(std::fs::read_to_string(d.join(".git/info/attributes")).unwrap().matches("*.cclib").count(), 1);
        let own = format!("{old}*.cclib filter=lfs merge=lfs\n");
        std::fs::write(&file, &own).unwrap();
        r.install_merge_driver().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), own);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Without coppercraft-cli git merges lines, which can break a library.
    #[test]
    fn a_library_is_a_conflict_when_the_merge_program_is_missing() {
        let (d, r) = repo_without_driver("driver-missing");
        r.install_merge_driver().unwrap();
        let command = driver_command();
        let missing = format!("'/nowhere/coppercraft-cli'{}", &command[command.find(" merge-driver").unwrap()..]);
        git_cli(&d, &["config", "merge.coppercraft.driver", &missing]);
        let lines = |a: &str, b: &str| format!("one\n{a}\ntwo\nthree\nfour\n{b}\nfive\n");
        for (step, a, b) in [("base", "x", "y"), ("a", "A", "y"), ("b", "x", "B")] {
            if step != "base" {
                git_cli(&d, &["checkout", "-q", "-B", step, "base"]);
            }
            for f in ["p.cclib", "p.ccsch"] {
                std::fs::write(d.join("hw/board").join(f), lines(a, b)).unwrap();
            }
            git_cli(&d, &["add", "-A"]);
            git_cli(&d, &["commit", "-qm", step]);
            if step == "base" {
                git_cli(&d, &["branch", "base"]);
            }
        }
        let out = std::process::Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@t", "-C"]).arg(&d).args(["merge", "--no-edit", "a"]).output().unwrap();
        assert!(!out.status.success());
        assert_eq!(git_cli(&d, &["diff", "--name-only", "--diff-filter=U"]), "hw/board/p.cclib", "a sheet is still merged by lines");
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// Both sides add an object, which get one id, and one of them has a line that says more of it: what
/// a keepout keeps out, or that a track has settings of its own in Altium.
#[test]
fn what_a_line_says_of_an_object_stays_with_it() {
    let file = |lines: &str| format!("{{\"format\":\"ccprj 1\",\"name\":\"P\"}}\n{{\"item\":{{\"id\":1,\"text\":\"a\"}}}}\n{lines}");
    for (kind, rest) in [("keepout_kinds", ",\"kinds\":[\"via\"]"), ("own_settings", "")] {
        let more = format!("{{\"item\":{{\"id\":2,\"text\":\"more\"}}}}\n{{\"{kind}\":{{\"id\":2{rest}}}}}\n");
        let all = "{\"item\":{\"id\":2,\"text\":\"all\"}}\n";
        for (ours, theirs) in [(&more[..], all), (all, &more[..])] {
            let m = crate::merge::merge(&file(""), &file(ours), &file(theirs));
            assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
            let lines: Vec<serde_json::Value> = m.text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
            let kept = lines.iter().find(|l| l["item"]["text"] == "more").unwrap()["item"]["id"].clone();
            assert_eq!(lines.iter().filter(|l| !l[kind].is_null()).map(|l| l[kind]["id"].clone()).collect::<Vec<_>>(), [kept]);
        }
    }
}

/// A part's keepout has its footprint's id, which the board's and another part's may have too:
/// each line stays its owner's, and follows a part that gets a new id.
#[test]
fn a_parts_keepout_line_stays_with_the_part() {
    let file = |lines: &str| format!("{{\"format\":\"ccprj 1\",\"name\":\"P\"}}\n{{\"item\":{{\"id\":1,\"text\":\"a\"}}}}\n{lines}");
    let part = |name: &str| format!("{{\"component\":{{\"id\":2,\"text\":\"{name}\"}}}}\n{{\"keepout_kinds\":{{\"id\":1,\"kinds\":[\"via\"],\"owner\":{{\"component\":2}}}}}}\n");
    let board = "{\"keepout_kinds\":{\"id\":1,\"kinds\":[\"track\"],\"owner\":\"board\"}}\n";
    let m = crate::merge::merge(&file(board), &file(&(part("ours") + board)), &file(&(part("theirs") + board)));
    assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    let lines: Vec<serde_json::Value> = m.text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let mut parts: Vec<_> = lines.iter().filter(|l| !l["component"].is_null()).map(|l| l["component"]["id"].as_u64()).collect();
    let mut owners: Vec<_> = lines.iter().filter_map(|l| l["keepout_kinds"]["owner"]["component"].as_u64()).map(Some).collect();
    parts.sort();
    owners.sort();
    assert_eq!((parts.len(), &owners), (2, &parts), "{}", m.text);
    assert_eq!(lines.iter().filter(|l| l["keepout_kinds"]["owner"] == "board").count(), 1);
}

/// What a save or an export that was stopped left behind is not recorded, and a user's file of
/// nearly such a name is.
#[test]
fn a_commit_leaves_what_a_stopped_save_left() {
    let d = scratch("leftovers");
    let mut r = init(&d).unwrap();
    let hash = "0a".repeat(32);
    let ours = [
        ".p.ccprj.old4711", ".Main.ccsch.old4711-2", ".Main.ccsch.tmp4711", ".Board.v2.ccpcb.tmp1", ".p.cceco.old9", ".p.cclib.tmp77", ".p.cclib.tmpaZ09bC",
        ".logo.png.tmp5", &format!("images/.{hash}.png.old5"), &format!("models/.{hash}.step.tmp5"), "out/.Main.SchDoc.tmp", "out/.p.PrjPcb.tmp",
    ];
    let users = [
        "p.ccprj", "Main.ccsch.old4711", ".Main.ccsch", ".Main.ccsch.old", ".Main.ccsch.older", ".Main.ccsch.old4711.bak", ".Main.ccsch.old-2", ".Main.ccsch.old4711-", ".notes.old2", ".notes.txt.tmp3",
        ".photo.png.old5", ".box.step.tmp5", ".ccsch.old5", ".old5", ".tmp", ".tmpconfig", ".notes.tmp", ".Main.ccsch.tmp", "Main.SchDoc.tmp", ".Main.ccsch.old4711/kept.txt",
    ];
    for f in ours.iter().chain(&users) {
        write(&d, f, "one\n");
    }
    let mut want = users.to_vec();
    want.sort();
    let mut seen: Vec<String> = status(&r).into_iter().map(|c| c.0).filter(|f| !f.starts_with(".git")).collect();
    seen.sort();
    assert_eq!(seen, want);
    r.commit_including("first", &["out"]).unwrap();
    let mut held: Vec<String> = git_cli(&d, &["ls-files"]).lines().map(String::from).filter(|f| !f.starts_with(".git")).collect();
    held.sort();
    assert_eq!(held, want);
    assert!(ours.iter().all(|f| d.join(f).is_file()), "they stay on disk");
    // One that was committed before this stays recorded, and is not taken for a deleted file.
    git_cli(&d, &["add", "-f", ours[0]]);
    git_cli(&d, &["commit", "-qm", "by git"]);
    assert_eq!(status(&open(&d).unwrap()), []);
    let _ = std::fs::remove_dir_all(&d);
}
