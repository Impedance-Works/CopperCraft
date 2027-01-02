//! Revisions: the project folder is a git repository (no `git` program needed, except for push
//! and pull to a remote). Commit saves first, so a revision is always what is on disk; diff
//! compares objects, not lines.

use crate::{no_params, Command, Error, Result, Session, params};
use coppercraft_model::Project;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub fn all() -> Vec<&'static Command> {
    vec![&VCS_INIT, &VCS_STATUS, &VCS_COMMIT, &VCS_LOG, &VCS_DIFF, &VCS_OPEN, &VCS_DISCARD, &VCS_TAG, &VCS_REMOTE_SET, &VCS_PUSH, &VCS_PULL, &VCS_RELEASE, &VCS_RELEASES]
}

fn refused(e: impl std::fmt::Display) -> Error {
    Error::Refused(e.to_string())
}

/// The project's main file (.ccprj or lone document), from where it was opened or saved.
fn project_file(s: &Session) -> Result<PathBuf> {
    let p = s.path.as_ref().ok_or_else(|| Error::Refused("the project has not been saved yet; run project.save with a path first".into()))?;
    coppercraft_model::file::locate(p).map_err(refused)
}

fn repo(s: &Session) -> Result<coppercraft_vcs::Repo> {
    coppercraft_vcs::open(&project_file(s)?).map_err(refused)
}

/// Save the parts and footprints open with edits; one that cannot be saved is named, and nothing is `done`.
fn save_parts(s: &mut Session, done: &str, again: &str) -> Result<Vec<String>> {
    super::part::save_open(s).map_err(|e| Error::Refused(format!("nothing was {done}, as an open part or footprint could not be saved: {e}. Mend it, or drop its edits with part.close {{\"part\": its name}}, then {again} again")))
}

/// Whether the design differs from its files. `dirty` alone does not say: edits to open parts set it too.
fn design_unsaved(s: &Session, file: &Path) -> bool {
    s.dirty && !coppercraft_model::file::open(file).is_ok_and(|mut p| {
        coppercraft_connect::variants::load(&mut p);
        p.altium = p.altium.take().map(|l| l.found(s.altium_originals.as_deref(), Some(file)));
        // A file elsewhere is only named in the header.
        let dir = file.parent().unwrap_or(Path::new(""));
        let mut here = s.project.clone();
        for p in [&mut p, &mut here] {
            p.kicad = p.kicad.take().map(|l| l.shared_from(dir));
        }
        p == here
    })
}

/// The open parts and footprints with edits that save into the repository at `root`, where a pull merges files.
fn edited_in(s: &Session, root: &Path) -> Vec<String> {
    // The file may not be there yet; its folder is.
    let real = |p: &Path| p.canonicalize().or_else(|_| p.parent().unwrap_or(p).canonicalize()).unwrap_or_else(|_| p.to_path_buf());
    let root = real(root);
    s.unsaved_parts().iter().filter(|p| super::part_fp::save_path(s, &p.id).is_none_or(|f| real(&f).starts_with(&root))).map(|p| p.id.clone()).collect()
}

/// Said in the result of a save that wrote git's merge driver command.
pub(super) const DRIVER_NOTE: &str = "Set up the git merge driver for CopperCraft files";

/// A later save, perhaps in a clone or by a project older than the merge driver: set the driver up
/// in the repository's own git folder, so no file changes. Best effort: the save itself went
/// through, and vcs.commit and vcs.pull do this again and report what is wrong. Returns whether
/// the driver command was written.
pub(super) fn keep_driver(file: &Path) -> bool {
    coppercraft_vcs::open(file).and_then(|r| r.install_driver_here()).unwrap_or(false)
}

/// A project's first review comment: have git keep the lines of both sides of its file.
pub(super) fn merge_comments(file: &Path) {
    let _ = coppercraft_vcs::open(file).and_then(|r| r.install_merge_driver());
}

/// After the first save of a new project: make a repository in its folder unless it is
/// already inside one, which is set up to merge its files. Returns the folder when one was made,
/// and whether the merge driver command was written in a repository that was there before.
pub(super) fn ensure_repo(file: &Path) -> Result<(Option<PathBuf>, bool)> {
    let dir = file.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if let Ok(r) = coppercraft_vcs::open(dir) {
        let wrote = r.install_merge_driver().map_err(|e| Error::Refused(format!("saved, but could not set up merging in the git repository {}: {e}", r.root().display())))?;
        return Ok((None, wrote));
    }
    coppercraft_vcs::init(dir).map_err(|e| Error::Refused(format!("saved, but could not make a git repository in {}: {e}", dir.display())))?;
    Ok((Some(dir.to_path_buf()), false))
}

cmd!(VCS_INIT, "vcs.init", "Start Version Control", "Make the project's folder (or `path`) a git repository so every saved revision can be kept, compared and restored. Adds a .gitignore that skips Project Outputs/. Doing it twice is harmless.", edits: false, effect: Files,
    example: json!({}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { path: Option<PathBuf> }
        let a: A = params("vcs.init", v)?;
        let dir = match a.path {
            Some(p) => p,
            None => project_file(s)?.parent().map(Path::to_path_buf).unwrap_or_default(),
        };
        let r = coppercraft_vcs::init(&dir).map_err(refused)?;
        Ok(json!({"root": r.root()}))
    });

cmd!(VCS_STATUS, "vcs.status", "Changes", "List the files in the project's folder that differ from the last revision (added, modified, deleted): what vcs.commit would record. Other files in the same git repository are left out. `unsaved` is true when there are edits not yet saved to disk, open parts and footprints included.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("vcs.status", v)?;
        let r = repo(s)?;
        Ok(json!({"root": r.root(), "branch": r.branch(), "files": r.status().map_err(refused)?, "unsaved": s.dirty || !s.unsaved_parts().is_empty()}))
    });

cmd!(VCS_COMMIT, "vcs.commit", "Save Revision", "Save the parts and footprints open in the editor with edits (`parts_saved`; one that cannot be saved stops the commit and is named) and the project, then record every file in its folder as a new revision with `message` saying what changed. The rest of a larger git repository, submodules and other repositories inside the folder are left as they are. The author is git's user.name and user.email, or \"CopperCraft user\".", edits: false, effect: Files,
    example: json!({"message": "Move R1 next to the LED"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { message: String }
        let a: A = params("vcs.commit", v)?;
        if a.message.trim().is_empty() {
            return Err(Error::Refused("vcs.commit needs a `message` saying what changed".into()));
        }
        project_file(s)?;
        // The parts first, as the project then lists a library they make.
        let parts = save_parts(s, "committed", "commit")?;
        s.run("project.save", json!({}))?;
        let mut r = repo(s)?;
        r.install_merge_driver().map_err(refused)?;
        let c = r.commit_all(&a.message).map_err(refused)?;
        s.refresh_stamp();
        let mut out = serde_json::to_value(c).unwrap_or_default();
        out["parts_saved"] = json!(parts);
        Ok(out)
    });

cmd!(VCS_LOG, "vcs.log", "History", "The newest `limit` revisions (default 20), newest first, each with its id, message, author, date and the files it changed.", edits: false, effect: Reads,
    example: json!({"limit": 10}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { limit: Option<usize> }
        let a: A = params("vcs.log", v)?;
        Ok(json!({"commits": repo(s)?.log(a.limit.unwrap_or(20)).map_err(refused)?}))
    });

cmd!(VCS_DIFF, "vcs.diff", "Compare Revisions", "What changed between two revisions, object by object: components, tracks, vias, wires, labels, pours and nets added, removed or changed, each with its `name`, a one-line summary such as \"R1 moved 2.0 mm\", the `details` that differ (`what`, `from`, `to`) and a `sel` to highlight it. `from` defaults to the last revision (HEAD), `to` to the design as it is now, saved or not. Revisions are ids from vcs.log, tags, or HEAD~1.", edits: false, effect: Reads,
    example: json!({"from": "HEAD"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { from: Option<String>, to: Option<String> }
        let a: A = params("vcs.diff", v)?;
        let (r, file) = (repo(s)?, project_file(s)?);
        let from_rev = a.from.unwrap_or_else(|| "HEAD".into());
        let from = r.project_at(&from_rev, &file).map_err(|e| {
            if r.log(1).map(|l| l.is_empty()).unwrap_or(false) { Error::Refused("there are no revisions yet; run vcs.commit first".into()) } else { refused(e) }
        })?;
        let to = match &a.to {
            Some(rev) => r.project_at(rev, &file).map_err(refused)?,
            None => s.project.clone(),
        };
        let changes: Vec<Value> = coppercraft_vcs::diff(&from, &to).into_iter().map(|c| {
            let sel = sel(if c.change == coppercraft_vcs::ChangeKind::Removed { &from } else { &to }, &c);
            let mut v = serde_json::to_value(&c).unwrap_or_default();
            if let (Some(sel), Some(o)) = (sel, v.as_object_mut()) {
                o.insert("sel".into(), sel);
            }
            v
        }).collect();
        Ok(json!({"from": from_rev, "to": a.to.unwrap_or_else(|| "working".into()), "changes": changes}))
    });

/// The selection reference for a changed object, in the project it exists in.
fn sel(p: &Project, c: &coppercraft_vcs::Change) -> Option<Value> {
    let (id, doc) = (c.id?, c.doc?);
    match c.on {
        "sheet" => p.sheets.iter().position(|x| x.id == doc).map(|i| json!({"in": "sheet", "sheet": i, "id": id})),
        "board" => p.boards.iter().position(|x| x.id == doc).map(|i| json!({"in": "board", "board": i, "id": id})),
        _ => None,
    }
}

cmd!(VCS_OPEN, "vcs.open", "Open a Copy", "Open the project as it was at revision `rev` (an id from vcs.log, a tag, or HEAD~1) as a new project that has not been saved, to look at or to take on from there with project.save_as. The project's own files stay as they are. The open project is closed without saving, and so are parts open in the editor (`parts_closed`); an agent attached to the open window is refused while there is unsaved work, unless it adds `\"discard_unsaved\": true`.", edits: false, effect: Replaces,
    example: json!({"rev": "HEAD"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { rev: String }
        let a: A = params("vcs.open", v)?;
        let mut p = repo(s)?.project_at(&a.rev, &project_file(s)?).map_err(refused)?;
        // It is this project's, so its Altium files are too.
        let file = project_file(s)?;
        p.altium = p.altium.take().map(|l| l.found(s.altium_originals.as_deref(), Some(&file)));
        // Where the KiCad files are now; what they held goes with the revision.
        if let (Some(then), Some(now)) = (&mut p.kicad, &s.project.kicad) {
            (then.path, then.elsewhere) = (now.path.clone(), now.elsewhere);
        }
        p.name = format!("{} at {}", p.name, a.rev.rsplit('/').next().unwrap_or(&a.rev));
        let (closed, name) = (super::close_parts(s), p.name.clone());
        s.replace(p, None);
        s.dirty = true;
        Ok(json!({"name": name, "parts_closed": closed}))
    });

cmd!(VCS_DISCARD, "vcs.discard", "Discard Changes", "Throw away every change since the last revision: modified and deleted files are put back as they were and the project is reopened. New files are left alone. Only files in the project's folder; other files in the same git repository are left alone. This cannot be undone. An agent attached to the open window is refused while there is unsaved work, unless it adds `\"discard_unsaved\": true`.", edits: false, effect: Files,
    example: json!({}),
    run: |s, v| {
        no_params("vcs.discard", v)?;
        let (r, file) = (repo(s)?, project_file(s)?);
        let restored = r.discard().map_err(refused)?;
        let mut p = coppercraft_model::file::open(&file).map_err(refused)?;
        // A change order file added since stays, but what its orders made is gone.
        if !p.change_orders.is_empty() && let Ok(was) = r.project_at("HEAD", &file) {
            p.change_orders.iter_mut().filter(|o| !was.change_orders.iter().any(|w| w.id == o.id)).for_each(|o| o.undone = true);
        }
        s.replace(p, Some(file.clone()));
        // The dropped edits are not to be offered back.
        crate::autosave::saved(s, Some(&file));
        Ok(json!({"restored": restored}))
    });

cmd!(VCS_TAG, "vcs.tag", "Tag Revision", "Give the last revision (or `rev`) a name such as \"v1.0\" or \"sent-to-fab\", so it can be found and compared later.", edits: false, effect: Files,
    example: json!({"name": "v1.0"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { name: String, rev: Option<String> }
        let a: A = params("vcs.tag", v)?;
        let id = repo(s)?.tag(&a.name, a.rev.as_deref()).map_err(refused)?;
        Ok(json!({"name": a.name, "id": id}))
    });

cmd!(VCS_REMOTE_SET, "vcs.remote.set", "Set Remote", "Say where the shared copy of the project lives, so vcs.push and vcs.pull can exchange revisions with it: an SSH address (git@server:team/board.git), an https address, or a folder. An empty `url` removes it; no `url` just shows the current one. Logins come from your SSH agent or git's credential helper; CopperCraft never asks for a password.", edits: false, effect: Files,
    example: json!({"url": "git@git.example.com:team/led-board.git"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { url: Option<String> }
        let a: A = params("vcs.remote.set", v)?;
        let r = repo(s)?;
        let url = match a.url {
            Some(u) => r.set_remote(&u).map_err(refused)?,
            None => r.remote_url(),
        };
        Ok(json!({"remote": coppercraft_vcs::REMOTE, "url": url}))
    });

cmd!(VCS_PUSH, "vcs.push", "Push", "Send this branch's revisions to the remote (vcs.remote.set) so others can pull them. Only committed revisions go; `uncommitted` counts the changed files that stay here until vcs.commit. Refused, with the fix, when the remote has revisions you have not pulled yet.", edits: false, effect: Files,
    example: json!({}),
    run: |s, v| {
        no_params("vcs.push", v)?;
        let p = repo(s)?.push().map_err(refused)?;
        Ok(serde_json::to_value(p).unwrap_or_default())
    });

cmd!(VCS_PULL, "vcs.pull", "Pull", "Fetch the remote's new revisions and merge them into yours. Schematics and boards merge object by object, so edits to different parts, tracks or wires never conflict. When the same object was changed on both sides nothing changes and `conflicts` lists each one per file; pull again with `prefer`: \"ours\" or \"theirs\" to settle them all that way. Needs every change committed first, and refuses, naming them, while parts or footprints open from the project's repository have edits (vcs.commit saves them, part.close drops them). The project is reopened after a merge.", edits: false, effect: Files,
    example: json!({}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { prefer: Option<String> }
        let a: A = params("vcs.pull", v)?;
        let (r, file) = (repo(s)?, project_file(s)?);
        let parts = edited_in(s, r.root());
        if !parts.is_empty() {
            return Err(Error::Refused(format!("open with edits that a pull could replace: {}; save them with vcs.commit, or drop them with part.close {{\"part\": \"{}\"}}, then pull", parts.join(", "), parts[0])));
        }
        if design_unsaved(s, &file) {
            return Err(Error::Refused("there are unsaved edits; commit them first (vcs.commit), or discard them, then pull".into()));
        }
        let p = r.pull(a.prefer.as_deref()).map_err(refused)?;
        if !p.files.is_empty() {
            let project = coppercraft_model::file::open(&file).map_err(|e| refused(format!("pulled, but the merged project does not open: {e}")))?;
            s.replace(project, Some(file));
        }
        Ok(serde_json::to_value(p).unwrap_or_default())
    });

/// A release made with vcs.release.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Release {
    pub name: String,
    pub tag: String,
    /// The revision that holds its outputs.
    pub id: String,
    pub short: String,
    pub date: String,
    pub author: String,
    pub notes: String,
    /// Its folder of outputs is there.
    pub exists: bool,
    pub dir: PathBuf,
}

/// The releases of the project at `file`, newest first.
pub fn releases(r: &coppercraft_vcs::Repo, file: &Path) -> Result<Vec<Release>> {
    r.tags("release/").map_err(refused)?.into_iter().map(|(tag, c)| {
        let name = tag.trim_start_matches("release/").to_string();
        let dir = release_dir(file, &name)?;
        let notes = c.message.split_once("\n\n").map(|(_, n)| n.trim().to_string()).unwrap_or_default();
        Ok(Release { exists: dir.is_dir(), dir, name, tag, id: c.id, short: c.short, date: c.date, author: c.author, notes })
    }).collect()
}

/// Where a release's outputs go: `Project Outputs/<name>` in the project's folder, as an
/// absolute path (outjob.run would join a relative one onto the project folder again).
fn release_dir(file: &Path, name: &str) -> Result<PathBuf> {
    std::path::absolute(super::design::project_dir(file).join("Project Outputs").join(name)).map_err(refused)
}

/// The export set a release runs: `job` if given, else the project folder's only .ccoutjob or
/// .OutJob, else none (outjob.run's default fab set).
fn release_job(s: &Session, job: Option<PathBuf>) -> Result<Option<PathBuf>> {
    if job.is_some() {
        return Ok(job);
    }
    let dir = super::design::project_dir(&project_file(s)?);
    let mut jobs: Vec<PathBuf> = std::fs::read_dir(&dir).map_err(refused)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ccoutjob") || x.eq_ignore_ascii_case("outjob"))).collect();
    jobs.sort();
    match jobs.len() {
        0 | 1 => Ok(jobs.pop().map(|p| PathBuf::from(p.file_name().unwrap_or_default()))),
        _ => Err(Error::Refused(format!("the project has {} export sets ({}); say which with `job`", jobs.len(), jobs.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy()).collect::<Vec<_>>().join(", ")))),
    }
}

cmd!(VCS_RELEASE, "vcs.release", "Release", "Make a numbered release for the fab: checks that the design is saved and committed, saves the parts and footprints open with edits (`parts_saved`; one that cannot be saved stops the release and is named), checks that design.check says ready, runs the project's export set (its only .ccoutjob, `job`, or the default fab set) into Project Outputs/<name>/, saves those outputs and parts as a revision and tags it release/<name>. `notes` go in the revision message. A refused release commits and tags nothing. `export_anyway: true` goes to the export set (outjob.run), which otherwise stops on a wrong bill of materials or on copper the Altium import could not hold.", edits: false, effect: Files,
    example: json!({"name": "v1.0", "notes": "First boards for JLCPCB"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { name: String, notes: Option<String>, #[serde(default)] board: usize, job: Option<PathBuf>, #[serde(default)] export_anyway: bool }
        let a: A = params("vcs.release", v)?;
        let name = a.name.trim();
        if name.is_empty() || !name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) || name.contains("..") || !name.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c)) {
            return Err(Error::Refused(format!("release name `{name}` should start with a letter or digit and use only letters, digits, `.`, `-` and `_` (for example v1.0)")));
        }
        let mut r = repo(s)?;
        if design_unsaved(s, &project_file(s)?) {
            return Err(Error::Refused("there are unsaved edits; save and commit them first (vcs.commit), so the release is exactly what is in the revision".into()));
        }
        let changed = r.status().map_err(refused)?;
        if !changed.is_empty() {
            let list: Vec<&str> = changed.iter().take(5).map(|c| c.path.as_str()).collect();
            return Err(Error::Refused(format!("{} file(s) changed since the last revision ({}{}); commit them first with vcs.commit", changed.len(), list.join(", "), if changed.len() > 5 { ", ..." } else { "" })));
        }
        let tag = format!("release/{name}");
        if r.tags(&tag).map_err(refused)?.iter().any(|(t, _)| *t == tag) {
            return Err(Error::Refused(format!("there is already a release {name}; pick another name (vcs.releases lists them)")));
        }
        let dir = release_dir(&project_file(s)?, name)?;
        if dir.exists() {
            return Err(Error::Refused(format!("{} already exists; delete that folder or pick another release name", dir.display())));
        }
        let job = release_job(s, a.job)?;
        // Before the check, which reads the libraries. The release's own revision holds these edits.
        let parts = save_parts(s, "released", "release")?;
        if s.dirty || !parts.is_empty() {
            s.run("project.save", json!({}))?;
        }
        super::needs::ready(s)?;
        let check = super::check::design_check(s, a.board, None, 50)?;
        if !check.ready {
            let failing: Vec<String> = check.checks.iter().filter(|c| c.blocking && !c.ok).map(|c| format!("{} ({})", c.name, c.fix)).collect();
            return Err(Error::Refused(format!("design.check is not ready, so nothing was released: {}", failing.join("; "))));
        }
        let mut params = json!({"board": a.board, "dir": dir, "export_anyway": a.export_anyway});
        if let Some(j) = &job { params["job"] = json!(j) }
        let ran = s.run("outjob.run", params).inspect_err(|_| { let _ = std::fs::remove_dir_all(&dir); })?;
        let rel = r.relative(&dir).map_err(refused)?;
        let message = match a.notes.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            Some(n) => format!("Release {name}\n\n{n}"),
            None => format!("Release {name}"),
        };
        let c = r.commit_including(&message, &[&rel]).map_err(|e| { let _ = std::fs::remove_dir_all(&dir); refused(e) })?;
        r.tag(&tag, Some(&c.id)).map_err(refused)?;
        Ok(json!({"name": name, "tag": tag, "id": c.id, "short": c.short, "dir": dir, "job": job, "files": c.files.len(), "parts_saved": parts, "warnings": ran["warnings"]}))
    });

cmd!(VCS_RELEASES, "vcs.releases", "Releases", "Every release made with vcs.release, newest first: its name, tag, revision, date, notes and the folder its outputs are in (`exists` is false when that folder was deleted; its files are still in the tagged revision).", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("vcs.releases", v)?;
        Ok(json!({"releases": releases(&repo(s)?, &project_file(s)?)?}))
    });
