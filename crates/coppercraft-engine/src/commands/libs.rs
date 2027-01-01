//! Pinned libraries: a `.cclib` kept in a git repository, checked out once into a cache shared
//! by every project (`cache`), pinned by commit in the `.ccprj`. The cache is only for
//! searching and placing new parts; a project opens without it because its own `<project>.cclib`
//! already holds every part the design uses.

mod git;
mod models;

use super::library::part_diff;
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::LibraryPin;
use git::{TRANSFER, branch_tip, commit_tree, default_branch, push};
pub(super) use git::{LIMIT, git, git_bytes, git_env, git_output, git_within, hide, identity, into_working_folder, shown, too_long};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub fn all() -> Vec<&'static Command> {
    vec![&LIB_ADD, &LIB_UPDATE, &LIB_REMOVE, &LIB_COMMIT]
}

pub(super) fn refuse(e: String) -> Error {
    Error::Refused(e)
}

pub(super) fn check_name(name: &str) -> Result<()> {
    if !usable_name(name) {
        return Err(refuse(format!("`{name}` is not a usable library name; use letters, digits, `-`, `_` or `.` (for example \"team-parts\")")));
    }
    Ok(())
}

pub(super) fn check_path(path: &str) -> Result<()> {
    if !usable_path(path) {
        return Err(refuse(format!("`path` is the .cclib file inside the repository (\"parts.cclib\", \"libs/team.cclib\"), a folder in it whose .cclib files all load (\"passives\"), or \".\" for every .cclib in it; not `{path}`")));
    }
    Ok(())
}

pub use coppercraft_engine_core::footprints::is_folder;
use coppercraft_engine_core::footprints::{usable_name, usable_path};

/// Refuse a git library whose entry could lead outside its checkout or be read by git as an
/// option: the entry comes with the project, which may be somebody else's.
pub(super) fn check_pin(pin: &LibraryPin) -> Result<()> {
    let (what, value) = if !usable_name(&pin.name) {
        ("name", &pin.name)
    } else if !usable_path(&pin.path) {
        ("path", &pin.path)
    } else if pin.rev.is_empty() || !pin.rev.chars().all(|c| c.is_ascii_hexdigit()) {
        ("commit", &pin.rev)
    } else {
        return Ok(());
    };
    Err(refuse(format!("library `{0}` cannot be used: the project gives `{value}` as its {what}, which no library added here has. Nothing was read or fetched. Take it off the project (library.remove {{\"name\": \"{0}\"}}) and add it again with library.add", pin.name)))
}

pub(super) fn verify_checkout(dir: &Path, name: &str, url: &str) -> Result<()> {
    let origin = git(Some(dir), &["remote", "get-url", "origin"]).map_err(refuse)?;
    if origin != url {
        return Err(refuse(format!("library cache {name} belongs to a different repository; use a separate library name or restore its configured checkout")));
    }
    Ok(())
}

/// The checkout of `name`: cloned from `url` if missing, else fetched. Refuses a cache entry that came from another url.
fn ensure_checkout(cache: &Path, name: &str, url: &str) -> Result<PathBuf> {
    checkout_within(cache, name, url, LIMIT, TRANSFER)
}

/// Its server has `answer` to say that it is there, and `transfer` to send the library.
fn checkout_within(cache: &Path, name: &str, url: &str, answer: Duration, transfer: Duration) -> Result<PathBuf> {
    let dir = cache.join(name);
    if dir.join(".git").exists() {
        verify_checkout(&dir, name, url)?;
        let ask = |args: &[&str], limit| git_within(Some(&dir), args, &[url], limit);
        ask(&["ls-remote", "origin", "HEAD"], answer).and_then(|_| ask(&["fetch", "-q", "--tags", "origin"], transfer)).map_err(|e| refuse(format!("cannot fetch {}: {}; check the url and your access", shown(url), hide(&e, url))))?;
    } else {
        std::fs::create_dir_all(cache).map_err(|e| refuse(format!("cannot make {}: {e}", cache.display())))?;
        let ask = |args: &[&str], limit| git_within(None, args, &[url], limit);
        ask(&["ls-remote", "--", url, "HEAD"], answer).and_then(|_| ask(&["clone", "-q", "--", url, &dir.to_string_lossy()], transfer).inspect_err(|e| {
            // A git that was stopped leaves half a copy, which would pass for a whole one.
            if too_long(e) { let _ = std::fs::remove_dir_all(&dir); }
        })).map_err(|e| refuse(format!("cannot clone {}: {e}; check the url (a git address or a local path) and your access", shown(url))))?;
    }
    Ok(dir)
}

/// A revision name (or the remote's default tip) as a full commit id.
fn resolve(dir: &Path, rev: Option<&str>) -> Result<String> {
    match rev.filter(|r| !r.is_empty()) {
        Some(r) => {
            let spec = format!("{r}^{{commit}}");
            git(Some(dir), &["rev-parse", "--verify", &format!("origin/{r}^{{commit}}")]).or_else(|_| git(Some(dir), &["rev-parse", "--verify", &spec])).map_err(|_| refuse(format!("the repository has no revision `{r}`; give a commit id, tag or branch name (git -C {} log shows them)", dir.display())))
        }
        None => git(Some(dir), &["rev-parse", "--verify", "refs/remotes/origin/HEAD^{commit}"]).or_else(|_| git(Some(dir), &["rev-parse", "--verify", "HEAD^{commit}"])).map_err(|_| refuse("the repository has no commits yet; commit and push the library first".into())),
    }
}

/// The library file as of a commit; for a folder, every .cclib under it in path order.
fn file_at(dir: &Path, rev: &str, path: &str) -> Result<Vec<coppercraft_parts::Part>> {
    let all = || git(Some(dir), &["ls-tree", "-r", "--name-only", rev]).unwrap_or_default().lines().filter(|l| l.ends_with(".cclib")).map(String::from).collect::<Vec<_>>();
    let short = &rev[..rev.len().min(10)];
    let files = if is_folder(path) {
        let prefix = path.trim_end_matches('/');
        let files: Vec<String> = all().into_iter().filter(|f| prefix == "." || f.starts_with(&format!("{prefix}/"))).collect();
        if files.is_empty() {
            let found = all().join(", ");
            return Err(refuse(format!("the repository has no .cclib file under `{path}` at {short}{}", if found.is_empty() { "; it holds none at all".to_string() } else { format!("; the .cclib files it has: {found}") })));
        }
        files
    } else {
        vec![path.to_string()]
    };
    let mut parts = vec![];
    for f in files {
        let text = git(Some(dir), &["show", &format!("{rev}:{f}")]).map_err(|_| {
            let found = all().join(", ");
            refuse(format!("the repository has no `{f}` at {short}{}", if found.is_empty() { "; it holds no .cclib file at all".to_string() } else { format!("; the .cclib files it has: {found}") }))
        })?;
        parts.extend(coppercraft_parts::cclib::parse(&text).map_err(|e| refuse(format!("`{f}` is not a readable .cclib: {e}")))?);
    }
    Ok(parts)
}

fn checkout(dir: &Path, rev: &str) -> Result<()> {
    let added = models::make_way(dir, rev)?;
    git(Some(dir), &["checkout", "-q", "--detach", rev]).map(|_| ()).inspect_err(|_| {
        let _ = models::for_paths(dir, &["reset", "-q"], &added, None);
    }).map_err(|e| refuse(format!("cannot move {} to {}: {e}; commit or discard the edits in that folder first", dir.display(), &rev[..10])))
}

pub(super) fn pin_of(s: &Session, name: &str) -> Result<LibraryPin> {
    s.project.libraries.iter().find(|l| l.name.eq_ignore_ascii_case(name) && !l.url.is_empty()).cloned().ok_or_else(|| {
        let names: Vec<&str> = s.project.libraries.iter().filter(|l| !l.url.is_empty()).map(|l| l.name.as_str()).collect();
        refuse(if names.is_empty() { format!("the project lists no pinned library `{name}` (library.add {{name, url, path}} adds one)") } else { format!("the project lists no pinned library `{name}`; it has: {}", names.join(", ")) })
    })
}

/// The git library `name` of the project and its checkout, up to date with its repository, whose
/// address the user agreed to: before, or with `approve`.
fn fetched(s: &Session, name: &str, approve: &str) -> Result<(LibraryPin, PathBuf)> {
    let pin = pin_of(s, name)?;
    check_pin(&pin)?;
    super::contribute::agreed(s, &pin, Some(approve), "run this again")?;
    let dir = ensure_checkout(&s.cache, &pin.name, &pin.url)?;
    if git(Some(&dir), &["rev-parse", "--verify", "--quiet", &format!("{}^{{commit}}", pin.rev)]).is_err() {
        let short = &pin.rev[..pin.rev.len().min(10)];
        return Err(refuse(format!("library `{}` is pinned to commit {short}, which is not in {} (its history was rewritten or the cache is new); take it off the project with library.remove {{\"name\": \"{}\"}} and add it again with library.add to pin a commit that is there", pin.name, shown(&pin.url), pin.name)));
    }
    Ok((pin, dir))
}

/// Validate a library file path before reading, writing or staging it. Missing files can be
/// created or committed as deletions, but a directory or symlink cannot stand in for a library.
fn check_local_file(dir: &Path, path: &Path) -> Result<()> {
    let root = dir.canonicalize().map_err(|e| refuse(format!("cannot resolve {}: {e}", dir.display())))?;
    let result = |e| refuse(format!("cannot use library file {}: {e}", path.display()));
    if let Some(parent) = path.parent() {
        for ancestor in parent.ancestors() {
            match ancestor.symlink_metadata() {
                Ok(_) => {
                    let resolved = ancestor.canonicalize().map_err(result)?;
                    if !resolved.is_dir() || !resolved.starts_with(&root) {
                        return Err(refuse(format!("library file {} must stay inside its checkout", path.display())));
                    }
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(result(e)),
            }
        }
    }
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(result(e)),
        Ok(_) => Err(refuse(format!("library path {} must be a regular .cclib file", path.display()))),
    }
}

fn resolve_destination(path: &Path) -> std::io::Result<PathBuf> {
    for ancestor in path.ancestors() {
        match ancestor.canonicalize() {
            Ok(resolved) => return Ok(resolved.join(path.strip_prefix(ancestor).expect("ancestor of path"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no existing directory"))
}

/// Resolve ownership of an explicit save destination by checkout path, even for a new part ID.
pub(super) fn pinned_write_destination(s: &Session, path: &Path) -> Result<Option<String>> {
    let absolute = std::path::absolute(path).map_err(|e| refuse(format!("cannot locate library file: {e}")))?;
    let resolved = resolve_destination(&absolute).map_err(|e| refuse(format!("cannot locate library file {}: {e}", path.display())))?;
    for pin in s.project.libraries.iter().filter(|pin| !pin.url.is_empty()) {
        check_name(&pin.name)?;
        let dir = std::path::absolute(s.cache.join(&pin.name)).map_err(|e| refuse(format!("cannot locate library checkout: {e}")))?;
        let Ok(root) = dir.canonicalize() else { continue };
        if !absolute.starts_with(&dir) && !resolved.starts_with(&root) {
            continue;
        }
        check_path(&pin.path)?;
        verify_checkout(&dir, &pin.name, &pin.url)?;
        check_local_file(&dir, &absolute)?;
        let scope = root.join(&pin.path);
        let inside = if is_folder(&pin.path) { resolved.starts_with(&scope) } else { resolved == scope };
        if !inside {
            return Err(refuse(format!("library file {} is outside the path pinned by {}", path.display(), pin.name)));
        }
        return Ok(Some(pin.name.clone()));
    }
    Ok(None)
}

/// The .cclib file in pinned library `name`'s checkout that a new part goes into: the pinned file,
/// or for a pinned folder `file` (a .cclib under it, made if missing), or its only .cclib.
pub(crate) fn target_file(s: &Session, name: &str, file: Option<&str>) -> Result<(String, PathBuf)> {
    let pin = pin_of(s, name)?;
    check_pin(&pin)?;
    let dir = s.cache.join(&pin.name);
    if !dir.join(".git").exists() {
        return Err(refuse(format!("library `{}` has no checkout in {}; library.update {{\"name\": \"{}\"}} fetches it again", pin.name, s.cache.display(), pin.name)));
    }
    verify_checkout(&dir, &pin.name, &pin.url)?;
    let path = if !is_folder(&pin.path) {
        dir.join(&pin.path)
    } else {
        let folder = dir.join(&pin.path);
        let have: Vec<String> = git(Some(&dir), &["ls-files", "--", &pin.path]).unwrap_or_default().lines().filter(|l| l.ends_with(".cclib")).map(|l| l.strip_prefix(&format!("{}/", pin.path.trim_end_matches('/'))).unwrap_or(l).to_string()).collect();
        match file {
            Some(f) => {
                check_path(f)?;
                if is_folder(f) {
                    return Err(refuse(format!("file must be a .cclib file in the library (such as caps.cclib), not {f}")));
                }
                folder.join(f)
            }
            None if have.len() == 1 => folder.join(&have[0]),
            None => return Err(refuse(format!("library {} pins a folder; give the .cclib filename{}", pin.name, if have.is_empty() { " (for example parts.cclib)".to_string() } else { format!(" ({})", have.join(", ")) }))),
        }
    };
    let owner = pinned_write_destination(s, &path)?;
    if owner.as_deref() != Some(pin.name.as_str()) {
        return Err(refuse(format!("library file {} is outside the path pinned by {}", path.display(), pin.name)));
    }
    Ok((pin.name, path))
}

/// The files of a pinned library as they are on disk in its checkout, each with what it holds.
fn files_now(dir: &Path, path: &str) -> Result<Vec<(PathBuf, coppercraft_parts::cclib::Contents)>> {
    let at = dir.join(path);
    let files = if is_folder(path) { git(Some(dir), &["ls-files", "--others", "--cached", "--exclude-standard", "--", path]).unwrap_or_default().lines().filter(|l| l.ends_with(".cclib")).map(|l| dir.join(l)).collect() } else { vec![at] };
    let mut out = vec![];
    for f in files {
        check_local_file(dir, &f)?;
        match coppercraft_parts::cclib::read(&f) {
            Ok(c) => out.push((f, c)),
            Err(coppercraft_parts::Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(refuse(format!("`{}` is not a readable .cclib: {e}; fix or restore it, then commit again", f.strip_prefix(dir).unwrap_or(&f).display()))),
        }
    }
    Ok(out)
}

cmd!(LIB_ADD, "library.add", "Add Library", "Add a parts library to the project, so its parts show in the Projects and Components panels and stay after save and reopen. A library file on this computer needs only `path` (a .cclib file; `name` is optional, taken from the file name): its parts are read where the file is, and `part.save` of one of them writes back into it. For a library shared in git give `url` (a git address or a local path) and `path` (the .cclib file inside it, a folder whose .cclib files all load such as \"passives\", or \".\" for every .cclib in the repository). It is cloned, or fetched, with system git into the cache shared by every project, checked out at `rev` (a commit, tag or branch; default the repository's latest) and pinned by commit in the project file. Its parts then show in library.search and sch.place.part. Refused when a part has the id of a different part already in the project; `use_library: true` adds it anyway and lists the clash in `warnings`: the project library wins over a linked one for the same id, so its copy is used (a part placed from this library records that and keeps following it). Refused with the fix when git cannot reach the url, the revision does not exist, or the file is not in the repository. Parts you place are copied into the project's own library on save, so the project opens without the cache.", edits: true, effect: Files,
    example: json!({"name": "team-parts", "url": "https://git.example.com/team/parts.git", "path": "parts.cclib"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] name: String, #[serde(default)] url: String, path: String, #[serde(default)] rev: Option<String>, #[serde(default)] use_library: bool }
        let a: A = params("library.add", v)?;
        if a.url.is_empty() {
            return add_local(s, &a.name, &a.path, a.use_library);
        }
        check_name(&a.name)?;
        check_path(&a.path)?;
        if a.url.trim().is_empty() || a.url.starts_with('-') {
            return Err(refuse("`url` is the repository to clone, such as https://git.example.com/team/parts.git or a local path".into()));
        }
        if s.project.libraries.iter().any(|l| l.name.eq_ignore_ascii_case(&a.name)) {
            return Err(refuse(format!("the project already lists a library `{}`; library.update moves its pin, library.remove drops it", a.name)));
        }
        let dir = ensure_checkout(&s.cache, &a.name, &a.url)?;
        let rev = resolve(&dir, a.rev.as_deref())?;
        let parts = file_at(&dir, &rev, &a.path)?;
        if !a.use_library {
            check_clashes(s, &parts, &a.name)?;
        }
        checkout(&dir, &rev)?;
        let pin = LibraryPin { name: a.name.clone(), url: a.url, rev: rev.clone(), path: a.path };
        super::contribute::added(s, &pin);
        s.project.libraries.push(pin);
        s.load_project_parts();
        Ok(json!({"name": a.name, "rev": rev, "parts": parts.len(), "checkout": dir, "warnings": s.tell_clashes(false), "next": "library.search finds its parts; sch.place.part places them"}))
    });

/// The library file a local entry (no url) names, against the project's folder.
pub fn local_file(s: &Session, path: &str) -> PathBuf {
    let dir = s.path.as_deref().map(|p| coppercraft_model::file::locate(p).unwrap_or_else(|_| p.to_path_buf())).and_then(|f| f.parent().map(Path::to_path_buf));
    dir.map_or_else(|| PathBuf::from(path), |d| d.join(path))
}

/// Whether `file` is a library the project lists by a local path (not the project's own).
pub(super) fn is_added_file(s: &Session, file: &Path) -> bool {
    let same = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    s.project_lib_path().is_none_or(|own| same(&own) != same(file))
        && s.project.libraries.iter().any(|l| l.url.is_empty() && same(&local_file(s, &l.path)) == same(file))
}

/// Parts are found by id alone, so a library whose part has the id of a different part already in
/// the project is named instead of silently hiding the linked copy: the project's own copy wins.
fn check_clashes(s: &Session, parts: &[coppercraft_parts::Part], what: &str) -> Result<()> {
    // A built-in counts only when a library of the project holds it too.
    let loaded = |id: &str| s.library.parts.iter().enumerate().rev().find(|(i, q)| q.id.eq_ignore_ascii_case(id) && (*i >= s.library.base || s.pinned.contains_key(&q.id)));
    let clashes: Vec<String> = parts.iter().filter_map(|p| {
        if let Some((_, q)) = loaded(&p.id) {
            return (q != p).then(|| format!("`{}` (in {})", q.id, s.part_source(&q.id)));
        }
        s.editing.iter().find(|q| q.id.eq_ignore_ascii_case(&p.id)).filter(|q| *q != p).map(|q| format!("`{}` (open, not saved)", q.id))
    }).collect();
    if clashes.is_empty() {
        return Ok(());
    }
    Err(refuse(format!("{what}: nothing was added or changed, because the project already has a different part with the same id: {}. Give one of each pair another id (part.open with \"as\", or rename it in that library), or send \"use_library\": true to add it anyway: the project library wins, so its copy is used and the clash is listed in warnings (a part placed from this library keeps following it)", clashes.join(", "))))
}

/// List a .cclib file on this computer as one of the project's libraries.
fn add_local(s: &mut Session, name: &str, path: &str, use_library: bool) -> Result<serde_json::Value> {
    let given = Path::new(path);
    if given.extension().is_none_or(|e| e != coppercraft_parts::cclib::EXT) {
        return Err(refuse(format!("`path` is a library file ending in .cclib, not `{path}`; for a KiCad or Altium library use library.import.kicad or library.import.altium, for a library in git give `url` too")));
    }
    let file = local_file(s, path);
    if !file.is_file() {
        return Err(refuse(format!("no library file at {}; give the path of a .cclib on this computer", file.display())));
    }
    let file = std::path::absolute(&file).map_err(|e| refuse(format!("cannot locate {}: {e}", file.display())))?;
    let parts = coppercraft_parts::cclib::load(&file).map_err(|e| refuse(format!("{} is not a readable .cclib: {e}", file.display())))?;
    let same = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    if s.project_lib_path().is_some_and(|own| same(&own) == same(&file)) {
        return Err(refuse(format!("{} is this project's own library; its parts are already listed", file.display())));
    }
    if let Some(l) = s.project.libraries.iter().find(|l| l.url.is_empty() && same(&local_file(s, &l.path)) == same(&file)) {
        return Err(refuse(format!("the project already lists {} as library `{}`", file.display(), l.name)));
    }
    let taken = |n: &str| n.eq_ignore_ascii_case("project") || s.project.libraries.iter().any(|l| l.name.eq_ignore_ascii_case(n));
    let name = if name.is_empty() {
        let stem: String = file.file_stem().map(|x| x.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' }).collect()).unwrap_or_default();
        let stem = stem.trim_start_matches('.');
        let stem = if stem.is_empty() { "library" } else { stem };
        std::iter::once(stem.to_string()).chain((2..).map(|n| format!("{stem}-{n}"))).find(|n| !taken(n)).expect("a free name")
    } else {
        check_name(name)?;
        if taken(name) {
            return Err(refuse(format!("the project already lists a library `{name}` (or the name is reserved); give another `name`")));
        }
        name.to_string()
    };
    if !use_library {
        check_clashes(s, &parts, &file.display().to_string())?;
    }
    // Kept relative when the file is inside the project folder, so the folder can move.
    let dir = s.path.as_deref().map(|p| coppercraft_model::file::locate(p).unwrap_or_else(|_| p.to_path_buf())).and_then(|f| f.parent().map(Path::to_path_buf));
    // Forward slashes, so the project opens on any system.
    let inside = dir.and_then(|d| same(&file).strip_prefix(same(&d)).ok().map(|r| r.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")));
    let stored = inside.unwrap_or_else(|| file.to_string_lossy().to_string());
    s.project.libraries.push(LibraryPin { name: name.clone(), url: String::new(), rev: String::new(), path: stored });
    s.load_project_parts();
    Ok(json!({"name": name, "path": file, "parts": parts.len(), "ids": parts.iter().take(100).map(|p| &p.id).collect::<Vec<_>>(), "warnings": s.tell_clashes(false), "next": "library.search finds its parts; sch.place.part places them; save the project to keep the library listed"}))
}

cmd!(LIB_UPDATE, "library.update", "Update Library", "Move a pinned library to a newer commit (`rev`: a commit, tag or branch; default the repository's latest). Without `apply` it fetches and shows what would change: `changed` parts (what differs: symbol, footprint, fields, verification), `new`, `removed`, and which of them `used_by_design` places. With `apply: true` it checks that commit out and moves the pin. Components already placed keep the copy they have, except those placed from this library, which follow it. It refuses a commit that brings a part id the project already uses for a different part; `use_library: true` adds it anyway and lists the clash in `warnings`: the project library wins over a linked one for the same id, so its copy is used. The address comes from the project, so one that was not added or agreed to on this computer is refused before anything is contacted: show it to the user, and when they say yes give exactly that address as `approve_address`. It is then remembered on this computer.", edits: true, effect: Files,
    example: json!({"name": "team-parts"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { name: String, #[serde(default)] rev: Option<String>, #[serde(default)] apply: bool, #[serde(default)] use_library: bool, #[serde(default)] approve_address: String }
        let a: A = params("library.update", v)?;
        let (pin, dir) = fetched(s, &a.name, &a.approve_address)?;
        let target = resolve(&dir, a.rev.as_deref())?;
        if target == pin.rev {
            return Ok(json!({"name": pin.name, "rev": pin.rev, "up_to_date": true}));
        }
        let (old, new) = (file_at(&dir, &pin.rev, &pin.path)?, file_at(&dir, &target, &pin.path)?);
        let (mut changed, mut added, mut removed) = (vec![], vec![], vec![]);
        for n in &new {
            match old.iter().find(|o| o.id == n.id) {
                Some(o) if o == n => {}
                Some(o) => changed.push(json!({"id": n.id, "differs": part_diff(o, n)})),
                None => added.push(n.id.clone()),
            }
        }
        removed.extend(old.iter().filter(|o| !new.iter().any(|n| n.id == o.id)).map(|o| o.id.clone()));
        let used: Vec<String> = s.project.sch_components().flat_map(|(_, c)| [Some(c.lib_ref.as_str()), super::choosefp::chosen_id(c)]).flatten().map(String::from).collect();
        let mut used_by_design: Vec<String> = changed.iter().filter_map(|c| c["id"].as_str()).map(String::from).chain(removed.iter().cloned()).filter(|id| used.contains(id)).collect();
        used_by_design.sort();
        used_by_design.dedup();
        if a.apply {
            if !a.use_library {
                let arriving: Vec<_> = new.iter().filter(|n| added.contains(&n.id)).cloned().collect();
                check_clashes(s, &arriving, &pin.name)?;
            }
            checkout(&dir, &target)?;
            if let Some(l) = s.project.libraries.iter_mut().find(|l| l.name == pin.name) {
                l.rev = target.clone();
            }
            if !s.pinned.values().any(|(from, _)| from == &pin.name) {
                s.load_project_parts();
            }
            s.record_library_source(&pin.name);
            s.load_project_parts();
        }
        Ok(json!({"name": pin.name, "from": pin.rev, "to": target, "changed": changed, "new": added, "removed": removed, "used_by_design": used_by_design, "applied": a.apply, "warnings": s.tell_clashes(false),
            "next": if a.apply { "parts placed from now on use the new commit" } else { "run again with \"apply\": true to move the pin" }}))
    });

cmd!(LIB_REMOVE, "library.remove", "Remove Library", "Take a library (git or a local .cclib file) off the project. A local file is left as it is; a git checkout stays in the shared cache for other projects. Parts of it the design uses stay in the project's own library, so the project still opens and builds.", edits: true, effect: Files,
    example: json!({"name": "team-parts"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { name: String }
        let a: A = params("library.remove", v)?;
        let pin = match s.project.libraries.iter().find(|l| l.name.eq_ignore_ascii_case(&a.name) && l.url.is_empty() && l.name != "project") {
            Some(l) => l.clone(),
            None => pin_of(s, &a.name)?,
        };
        // The parts of it the design uses move into the project's own library first.
        let mut used: Vec<coppercraft_parts::Part> = s.pinned.iter().filter(|(id, (lib, _))| *lib == pin.name && s.uses_part(id)).filter_map(|(id, _)| s.library.get(id).cloned()).map(|p| s.for_own_library(p)).collect();
        if let Some(own) = s.project_lib_path().filter(|_| !used.is_empty()) {
            // Never over a part the file already has under that id.
            let have = if own.is_file() { coppercraft_parts::cclib::load(&own).map_err(|e| refuse(format!("cannot read {}: {e}", own.display())))? } else { vec![] };
            let mut new: Vec<_> = used.iter().filter(|p| !have.iter().any(|h| h.id.eq_ignore_ascii_case(&p.id))).cloned().collect();
            super::carry::merge(s, &own, &mut new).map_err(|e| refuse(format!("cannot keep the parts in use in {}: {e}", own.display())))?;
            super::carry::Carry::new(s, &own).take(used.iter_mut().flat_map(coppercraft_parts::Part::models_mut), false);
        }
        // And the footprints chosen from it that no part names.
        let chosen: Vec<_> = s.footprints.iter().filter(|f| f.library == pin.name && s.uses_part(&f.part.id)).map(|f| s.for_own_library(f.part.clone()).footprint).collect();
        if let Some(own) = s.project_lib_path().filter(|_| !chosen.is_empty()) {
            super::footprint::add_to(s, &own, chosen)?;
        }
        s.project.libraries.retain(|l| l.name != pin.name);
        s.forget_library_source(&pin.name);
        s.load_project_parts();
        // Not listed: an id where the project's own, different part stayed in place.
        let kept: Vec<String> = used.iter().filter(|p| s.library.get(&p.id).is_none_or(|q| q == *p)).map(|p| p.id.clone()).collect();
        for part in used {
            if s.library.get(&part.id).is_none() {
                s.add_project_part(part);
            }
        }
        Ok(json!({"removed": pin.name, "kept_in_project": kept}))
    });

fn changed_library_paths(dir: &Path, pin: &LibraryPin) -> Result<BTreeSet<String>> {
    let tracked = git_output(Some(dir), &["--literal-pathspecs", "diff", "--name-only", "--no-renames", "-z", "HEAD", "--", &pin.path], None).map_err(refuse)?;
    let untracked = git_output(Some(dir), &["--literal-pathspecs", "ls-files", "--others", "--exclude-standard", "-z", "--", &pin.path], None).map_err(refuse)?;
    Ok(tracked.split('\0').chain(untracked.split('\0')).filter(|path| !is_folder(path)).map(str::to_string).collect())
}

cmd!(LIB_COMMIT, "library.commit", "Commit Library", "Share the parts you made or edited in a pinned library (library.create_part with `library`, or part.save of one of its parts): commits its .cclib files and the 3D models they name in the checkout with `message` (default lists the parts), pushes the commit to the repository's branch (`branch`, default its default branch) and moves the project's pin to it, so every project that updates the library gets the parts. `models` lists the model files in the commit; `models_missing` those that are not there, are no STEP file or lie outside the checkout, so others will not have them. Refused, changing nothing, when there is nothing to commit, when the repository has newer commits than the pin (library.update with apply first; your edits stay), or when git cannot push. An address that was not added or agreed to on this computer is refused before anything is contacted, as in library.update: when the user says yes to it, give exactly that address as `approve_address`.", edits: true, effect: Files,
    example: json!({"name": "team-parts", "message": "Add USB2514B-I/M2"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { name: String, #[serde(default)] message: Option<String>, #[serde(default)] branch: Option<String>, #[serde(default)] approve_address: String }
        let a: A = params("library.commit", v)?;
        let (pin, dir) = fetched(s, &a.name, &a.approve_address)?;
        let mut now = files_now(&dir, &pin.path)?;
        let models = models::Named::of(&dir, &mut now);
        let changed_models = models.changed(&dir)?;
        let mut files = changed_library_paths(&dir, &pin)?;
        files.extend(changed_models.iter().cloned());
        if files.is_empty() {
            return Err(refuse(format!("library {} has no changes to commit; make a part into it or edit and save one first", pin.name)));
        }
        for file in &files {
            check_local_file(&dir, &dir.join(file))?;
        }
        let (old, new) = (file_at(&dir, &pin.rev, &pin.path)?, now.into_iter().flat_map(|(_, c)| c.parts).collect::<Vec<_>>());
        let mut changed: Vec<String> = new.iter().filter(|n| old.iter().find(|o| o.id == n.id).is_none_or(|o| o != *n)).map(|n| n.id.clone()).collect();
        let removed: Vec<String> = old.iter().filter(|o| !new.iter().any(|n| n.id == o.id)).map(|o| o.id.clone()).collect();
        let branch = match a.branch.filter(|b| !b.is_empty()) {
            Some(b) => b,
            None => default_branch(&dir).map_err(|_| refuse(format!("cannot tell the default branch of {}; give its branch name", shown(&pin.url))))?,
        };
        let head = git(Some(&dir), &["rev-parse", "HEAD"]).map_err(refuse)?;
        if let Some(tip) = branch_tip(&dir, &branch)
            && tip != head
        {
            return Err(refuse(format!("{} has newer commits on {branch} than the checkout ({} is at {}); run library.update with apply first, then commit again", shown(&pin.url), pin.name, &head[..head.len().min(10)])));
        }
        let temp = tempfile::tempdir().map_err(|e| refuse(format!("cannot create a temporary Git index: {e}")))?;
        let index = temp.path().join("index");
        git_output(Some(&dir), &["read-tree", &head], Some(&index)).map_err(refuse)?;
        // A model goes along also where the repository ignores such files.
        models::for_paths(&dir, &["add", "-A", "-f"], &files, Some(&index)).map_err(|e| refuse(format!("cannot stage library files: {e}")))?;
        let staged = git_output(Some(&dir), &["diff", "--cached", "--name-only", "--no-renames", "-z", &head], Some(&index)).map_err(refuse)?;
        let staged: BTreeSet<_> = staged.split_terminator('\0').collect();
        if staged.is_empty() || staged.iter().any(|path| !files.contains(*path)) {
            return Err(refuse("staged library paths changed while preparing the commit; review the checkout and retry".into()));
        }
        changed.sort();
        let message = a.message.filter(|m| !m.trim().is_empty()).unwrap_or_else(|| {
            let mut m = String::new();
            if !changed.is_empty() { m += &format!("Add or update {}", changed.join(", ")); }
            if !removed.is_empty() { m += &format!("{}Remove {}", if m.is_empty() { "" } else { "; " }, removed.join(", ")); }
            if m.is_empty() { "Update library".into() } else { m }
        });
        let tree = git_output(Some(&dir), &["write-tree"], Some(&index)).map_err(refuse)?;
        let rev = commit_tree(&dir, tree.trim(), &head, &message).map_err(|e| refuse(format!("cannot write library commit: {e}")))?;
        git(Some(&dir), &["update-ref", "-m", &message, "HEAD", &rev, &head])
            .map_err(|e| refuse(format!("checkout changed while preparing library commit; retry after checking its current revision: {e}")))?;
        if let Err(e) = push(&dir, &pin.url, &rev, &branch) {
            let reason = format!("cannot push to {} ({}); check your access, or for a local folder commit or discard its own edits and check out {branch} there. Your edits stay in {}", shown(&pin.url), hide(&e, &pin.url), dir.display());
            let restored = git(Some(&dir), &["update-ref", "HEAD", &head, &rev]);
            return Err(refuse(match restored {
                Ok(_) => reason,
                Err(err) => format!("{reason}. Git could not restore the previous checkout commit: {err}"),
            }));
        }
        // Match the real index to the new commit for these files only. The push is already
        // complete, so a local index error is reported without withholding the new project pin.
        let index_warning = models::for_paths(&dir, &["reset", "-q", &rev], &files, None).err().map(|error| format!("the library is published, but Git could not refresh its local index: {error}"));
        let _ = git_within(Some(&dir), &["fetch", "-q", "origin"], &[&pin.url], TRANSFER);
        if let Some(l) = s.project.libraries.iter_mut().find(|l| l.name == pin.name) {
            l.rev = rev.clone();
        }
        s.record_library_source(&pin.name);
        s.load_project_parts();
        Ok(json!({"name": pin.name, "from": pin.rev, "rev": rev, "branch": branch, "message": message, "changed": changed, "removed": removed, "models": changed_models, "models_missing": models.missing, "index_warning": index_warning,
            "next": models.next()}))
    });

#[cfg(test)]
mod tests {
    use coppercraft_model::LibraryPin;
    use serde_json::json;
    use std::collections::BTreeSet;
    use std::path::Path;

    fn sh(dir: &Path, args: &[&str]) {
        let st = std::process::Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@t", "-C"]).arg(dir).args(args).status().unwrap();
        assert!(st.success(), "git {args:?}");
    }

    /// A bare repository holding teams.cclib with two parts, and a working clone to push changes from.
    fn remote(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!("coppercraft-libs-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let (bare, work) = (root.join("team.git"), root.join("work"));
        std::fs::create_dir_all(&bare).unwrap();
        sh(&bare, &["init", "-q", "--bare", "-b", "main"]);
        std::process::Command::new("git").arg("clone").arg("-q").arg(&bare).arg(&work).output().unwrap();
        let mut parts = vec![];
        for (id, mpn) in [("TEAM-R1", "R-ONE"), ("TEAM-R2", "R-TWO")] {
            let mut p = coppercraft_parts::builtin().into_iter().find(|p| p.id == "RES-0603").unwrap();
            (p.id, p.mpn) = (id.into(), mpn.into());
            parts.push(p);
        }
        coppercraft_parts::cclib::save(&work.join("parts.cclib"), &parts).unwrap();
        sh(&work, &["add", "."]);
        sh(&work, &["commit", "-q", "-m", "first"]);
        sh(&work, &["push", "-q", "origin", "HEAD:main"]);
        (root, work)
    }

    #[test]
    fn a_library_with_the_id_of_a_different_project_part_never_replaces_it() {
        let root = std::env::temp_dir().join(format!("coppercraft-clash-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("proj")).unwrap();
        let part = |mpn: &str| {
            let mut p = coppercraft_parts::builtin().into_iter().find(|p| p.id == "RES-0603").unwrap();
            (p.id, p.mpn) = ("Component_1".into(), mpn.into());
            p
        };
        let team = root.join("team.cclib");
        coppercraft_parts::cclib::save(&team, &[part("THEIRS")]).unwrap();
        let file = root.join("proj/p.ccprj");
        let own = root.join("proj/p.cclib");
        coppercraft_parts::cclib::save(&own, &[part("MINE")]).unwrap();

        let mut s = crate::session();
        s.run("project.save", json!({"path": file})).unwrap();
        s.load_project_parts();
        assert_eq!(s.library.get("Component_1").unwrap().mpn, "MINE");
        let e = s.run("library.add", json!({"path": team})).unwrap_err().to_string();
        assert!(e.contains("Component_1") && e.contains("Project"), "{e}");
        assert_eq!(s.library.get("Component_1").unwrap().mpn, "MINE");
        assert!(s.project.libraries.iter().all(|l| !l.path.ends_with("team.cclib")));
        assert!(s.run("part.new", json!({"id": "component_1", "prefix": "U"})).is_err());

        // Asked for, the library is added; the project's own copy wins and the clash is reported.
        let r = s.run("library.add", json!({"path": team, "use_library": true})).unwrap();
        assert_eq!(s.library.get("Component_1").unwrap().mpn, "MINE");
        assert!(r["warnings"].to_string().contains("Component_1") && r["warnings"].to_string().contains("team"), "{r}");
        s.run("project.save", json!({"path": file})).unwrap();
        let mpn = |f: &std::path::Path| coppercraft_parts::cclib::load(f).unwrap().iter().map(|p| p.mpn.clone()).collect::<Vec<_>>();
        assert_eq!((mpn(&own), mpn(&team)), (vec!["MINE".to_string()], vec!["THEIRS".to_string()]));
    }

    #[test]
    fn removing_a_library_keeps_the_parts_the_design_uses() {
        let root = std::env::temp_dir().join(format!("coppercraft-remove-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut part = coppercraft_parts::builtin().into_iter().find(|p| p.id == "RES-0603").unwrap();
        (part.id, part.mpn) = ("TEAM-R1".into(), "R-ONE".into());

        // Saved before the library is removed, and never saved until after it.
        for (name, saved_first) in [("saved", true), ("unsaved", false)] {
            // A folder holds one project, so each has its own, with its own copy of the library.
            std::fs::create_dir_all(root.join(name).join("libs")).unwrap();
            let lib = root.join(name).join("libs/team.cclib");
            coppercraft_parts::cclib::save(&lib, std::slice::from_ref(&part)).unwrap();
            let file = root.join(name).join(format!("{name}.ccprj"));
            let mut s = crate::session();
            if saved_first {
                s.run("project.save", json!({"path": file})).unwrap();
            }
            s.run("library.add", json!({"path": lib})).unwrap();
            if saved_first {
                assert_eq!(s.project.libraries[0].path, "libs/team.cclib");
            }
            s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
            s.run("sch.place.part", json!({"sheet": 0, "part": "TEAM-R1", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
            let r = s.run("library.remove", json!({"name": "team"})).unwrap();
            assert_eq!(r["kept_in_project"], json!(["TEAM-R1"]));
            s.run("project.save", json!({"path": file})).unwrap();

            let mut again = crate::session();
            again.run("project.open", json!({"path": file})).unwrap();
            assert_eq!(again.part_source("TEAM-R1"), "Project");
            again.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
            again.run("pcb.update_from_schematic", json!({})).unwrap();
            assert_eq!(again.project.boards[0].components.len(), 1);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_update_that_brings_a_project_parts_id_is_refused() {
        let (root, work) = remote("update-clash");
        let mut s = crate::session();
        s.cache = root.join("cache");
        let url = root.join("team.git").to_string_lossy().to_string();
        s.run("library.add", json!({"name": "team", "url": url, "path": "parts.cclib"})).unwrap();
        let rev = s.project.libraries[0].rev.clone();
        let mut mine = coppercraft_parts::builtin().into_iter().find(|p| p.id == "RES-0603").unwrap();
        (mine.id, mine.mpn) = ("TEAM-R9".into(), "MINE".into());
        s.add_project_part(mine.clone());

        let file = work.join("parts.cclib");
        let mut parts = coppercraft_parts::cclib::load(&file).unwrap();
        mine.mpn = "THEIRS".into();
        parts.push(mine);
        coppercraft_parts::cclib::save(&file, &parts).unwrap();
        sh(&work, &["commit", "-q", "-am", "second"]);
        sh(&work, &["push", "-q", "origin", "HEAD:main"]);
        let e = s.run("library.update", json!({"name": "team", "apply": true})).unwrap_err().to_string();
        assert!(e.contains("TEAM-R9"), "{e}");
        assert_eq!((s.project.libraries[0].rev.clone(), s.library.get("TEAM-R9").unwrap().mpn.as_str()), (rev, "MINE"));
        std::fs::remove_dir_all(root).ok();
    }

    /// One that says nothing, and one that is too slow to send it all.
    #[test]
    fn a_library_that_takes_too_long_is_given_up_on_and_leaves_no_half_copy() {
        use std::time::{Duration, Instant};
        let (root, _) = remote("slow");
        let cache = root.join("cache");
        let (second, long) = (Duration::from_secs(1), Duration::from_secs(60));
        let server = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let start = Instant::now();
        let e = super::checkout_within(&cache, "silent", &format!("http://{}/a.git", server.local_addr().unwrap()), second, long).unwrap_err().to_string();
        assert!(e.contains("did not finish answering") && start.elapsed() < Duration::from_secs(20), "{e}");
        let url = root.join("team.git").to_string_lossy().to_string();
        let e = super::checkout_within(&cache, "slow", &url, long, Duration::ZERO).unwrap_err().to_string();
        assert!(e.contains("did not finish answering") && !cache.join("slow").exists(), "{e}");
        assert!(super::checkout_within(&cache, "slow", &url, long, long).unwrap().join("parts.cclib").is_file());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn another_project_keeps_its_own_part_of_the_same_id() {
        let root = std::env::temp_dir().join(format!("coppercraft-replace-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let part = |mpn: &str| {
            let mut p = coppercraft_parts::builtin().into_iter().find(|p| p.id == "RES-0603").unwrap();
            (p.id, p.mpn) = ("Component_1".into(), mpn.into());
            p
        };
        let mut s = crate::session();
        s.add_project_part(part("FIRST"));
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "Component_1", "at": ["1000mil", "1000mil"]})).unwrap();
        // The second project (unsaved, as an import is) places a part with the same id.
        let second = s.project.clone();
        s.replace(second, None);
        assert!(s.library.get("Component_1").is_none(), "nothing of the first project's carries over");
        let file = root.join("b.ccprj");
        coppercraft_parts::cclib::save(&root.join("b.cclib"), &[part("SECOND")]).unwrap();
        let other = s.project.clone();
        s.replace(other, Some(file));
        assert_eq!(s.library.get("Component_1").unwrap().mpn, "SECOND");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_local_library_is_added_kept_through_save_and_reopen_and_removed() {
        let root = std::env::temp_dir().join(format!("coppercraft-local-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("proj")).unwrap();
        let mut part = coppercraft_parts::builtin().into_iter().find(|p| p.id == "RES-0603").unwrap();
        (part.id, part.mpn) = ("TEAM-R1".into(), "R-ONE".into());
        let lib = root.join("team.cclib");
        coppercraft_parts::cclib::save(&lib, &[part]).unwrap();

        let mut s = crate::session();
        // Before the first save: listed and usable at once.
        let r = s.run("project.add_existing_to_project", json!({"path": lib})).unwrap();
        assert_eq!((r["name"].as_str(), r["parts"].as_u64()), (Some("team"), Some(1)));
        assert_eq!(s.part_source("TEAM-R1"), "team");
        let e = s.run("library.add", json!({"path": lib})).unwrap_err().to_string();
        assert!(e.contains("already lists"), "{e}");
        let e = s.run("library.add", json!({"path": root.join("nope.cclib")})).unwrap_err().to_string();
        assert!(e.contains("no library file"), "{e}");
        s.undo();
        assert!(s.library.get("TEAM-R1").is_none());
        s.redo();
        assert!(s.library.get("TEAM-R1").is_some());

        let file = root.join("proj/p.ccprj");
        s.run("project.save", json!({"path": file})).unwrap();
        let mut again = crate::session();
        again.run("project.open", json!({"path": file})).unwrap();
        assert_eq!(again.part_source("TEAM-R1"), "team");
        // Editing one of its parts saves back into the library's file.
        again.run("part.open", json!({"part": "TEAM-R1"})).unwrap();
        again.run("part.set", json!({"part": "TEAM-R1", "description": "changed"})).unwrap();
        again.run("part.save", json!({"part": "TEAM-R1"})).unwrap();
        assert_eq!(coppercraft_parts::cclib::load(&lib).unwrap()[0].description, "changed");
        assert_eq!(again.part_source("TEAM-R1"), "team");
        again.run("library.remove", json!({"name": "team"})).unwrap();
        assert!(again.library.get("TEAM-R1").is_none() && lib.is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_git_library_is_added_updated_edited_and_removed() {
        let (root, work) = remote("full");
        let url = root.join("team.git").to_string_lossy().to_string();
        let proj = root.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let mut s = crate::session();
        s.cache = root.join("cache");
        s.run("project.save", json!({"path": proj.join("p.ccprj")})).unwrap();

        // Refusals say what to do.
        let e = s.run("library.add", json!({"name": "team", "url": root.join("nope.git"), "path": "parts.cclib"})).unwrap_err().to_string();
        assert!(e.contains("cannot clone") && e.contains("check the url"), "{e}");
        let e = s.run("library.add", json!({"name": "team", "url": url, "path": "nofolder"})).unwrap_err().to_string();
        assert!(e.contains("no .cclib file under") && e.contains("parts.cclib"), "{e}");
        let e = s.run("library.add", json!({"name": "team", "url": url, "path": "missing.cclib"})).unwrap_err().to_string();
        assert!(e.contains("parts.cclib"), "names the .cclib files that exist: {e}");
        let e = s.run("library.add", json!({"name": "team", "url": url, "path": "parts.cclib", "rev": "nothere"})).unwrap_err().to_string();
        assert!(e.contains("no revision"), "{e}");
        assert!(s.project.libraries.is_empty(), "a refused add changes nothing");

        // Add: pinned by full commit, its parts searchable and tagged.
        let r = s.run("library.add", json!({"name": "team", "url": url, "path": "parts.cclib"})).unwrap();
        assert_eq!(r["parts"], 2, "{r}");
        let rev1 = r["rev"].as_str().unwrap().to_string();
        assert_eq!(rev1.len(), 40);
        assert_eq!(s.project.libraries[0].rev, rev1);
        assert_eq!(s.run("library.search", json!({"query": "TEAM-R"})).unwrap().as_array().unwrap().len(), 2);
        assert_eq!(s.pinned["TEAM-R1"].0, "team");
        assert!(s.run("library.add", json!({"name": "team", "url": url, "path": "parts.cclib"})).unwrap_err().to_string().contains("already lists"));

        // library.update_from takes the library by name and reads its checkout.
        let r = s.run("library.update_from", json!({"library": "team"})).unwrap();
        assert_eq!(r["new"], json!(["TEAM-R1", "TEAM-R2"]), "{r}");

        // Use a part and save: the project's own library holds it, so it opens with no cache.
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "TEAM-R1", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("project.save", json!({})).unwrap();
        let hdr = std::fs::read_to_string(proj.join("p.ccprj")).unwrap();
        assert!(hdr.contains(&rev1) && hdr.contains("parts.cclib"), "the pin is in the project file: {hdr}");
        let mut t = crate::session();
        t.cache = root.join("no-cache-here");
        t.run("project.open", json!({"path": proj.join("p.ccprj")})).unwrap();
        assert!(t.library.get("TEAM-R1").is_some() && t.library.get("TEAM-R2").is_none(), "only the used part, with no cache");

        // Upstream changes R1, drops R2 and adds R3.
        let mut parts = coppercraft_parts::cclib::load(&work.join("parts.cclib")).unwrap();
        parts.retain(|p| p.id != "TEAM-R2");
        parts[0].mpn = "R-ONE-B".into();
        let mut r3 = parts[0].clone();
        r3.id = "TEAM-R3".into();
        parts.push(r3);
        coppercraft_parts::cclib::save(&work.join("parts.cclib"), &parts).unwrap();
        sh(&work, &["commit", "-q", "-am", "second"]);
        sh(&work, &["push", "-q", "origin", "HEAD:main"]);
        let r = s.run("library.update", json!({"name": "team"})).unwrap();
        assert_eq!(r["changed"][0]["id"], "TEAM-R1", "{r}");
        assert_eq!(r["changed"][0]["differs"], json!(["fields"]));
        assert_eq!((&r["new"], &r["removed"], &r["used_by_design"]), (&json!(["TEAM-R3"]), &json!(["TEAM-R2"]), &json!(["TEAM-R1"])));
        assert_eq!(s.project.libraries[0].rev, rev1, "showing the diff does not move the pin");
        // A part used only for the footprint chosen from it is used too.
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "1000mil"], "designator": "R2"})).unwrap();
        s.run("sch.tools.footprint_manager.set", json!({"designators": ["R2"], "footprint": "TEAM-R2"})).unwrap();
        let r = s.run("library.update", json!({"name": "team"})).unwrap();
        assert_eq!(r["used_by_design"], json!(["TEAM-R1", "TEAM-R2"]), "{r}");
        s.run("edit.undo", json!({})).unwrap();
        s.run("edit.undo", json!({})).unwrap();
        assert!(s.library.get("TEAM-R3").is_none());
        let r = s.run("library.update", json!({"name": "team", "apply": true})).unwrap();
        let rev2 = r["to"].as_str().unwrap().to_string();
        assert_ne!(rev2, rev1);
        assert_eq!(s.project.libraries[0].rev, rev2);
        assert!(s.library.get("TEAM-R3").is_some() && s.library.get("TEAM-R1").unwrap().mpn == "R-ONE-B");
        assert_eq!(s.run("library.update", json!({"name": "team"})).unwrap()["up_to_date"], true);

        // Editing in place: open a pinned part, change it, save: the checkout's .cclib changes, git shows it.
        let r = s.run("part.open", json!({"part": "TEAM-R3"})).unwrap();
        assert_eq!(r["part"], "TEAM-R3", "edited in place, not copied to -EDIT: {r}");
        s.run("part.set", json!({"part": "TEAM-R3", "description": "edited in the checkout"})).unwrap();
        let saved = s.run("part.save", json!({"part": "TEAM-R3"})).unwrap();
        assert_eq!(saved["library"], "team", "{saved}");
        let checkout = root.join("cache/team");
        assert!(coppercraft_parts::cclib::load(&checkout.join("parts.cclib")).unwrap().iter().any(|p| p.id == "TEAM-R3" && p.description == "edited in the checkout"));
        let dirty = std::process::Command::new("git").arg("-C").arg(&checkout).args(["status", "--porcelain"]).output().unwrap();
        assert!(String::from_utf8_lossy(&dirty.stdout).contains("parts.cclib"), "a git commit there is the review");
        assert_eq!(s.library.get("TEAM-R3").unwrap().description, "edited in the checkout");
        assert!(!s.project_parts.contains(&"TEAM-R3".to_string()), "still a library part, not a project part");

        // Remove: unpinned, the used part stays in the project's library.
        s.run("library.remove", json!({"name": "team"})).unwrap();
        assert!(s.project.libraries.iter().all(|l| l.url.is_empty()));
        assert!(s.library.get("TEAM-R3").is_none());
        let e = s.run("library.remove", json!({"name": "team"})).unwrap_err().to_string();
        assert!(e.contains("no pinned library"), "{e}");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_part_of_an_older_project_follows_its_library_to_a_new_commit() {
        let (root, work) = remote("older");
        let url = root.join("team.git").to_string_lossy().to_string();
        let proj = root.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let mut s = crate::session();
        s.cache = root.join("cache");
        s.run("project.save", json!({"path": proj.join("p.ccprj")})).unwrap();
        s.run("library.add", json!({"name": "team", "url": url, "path": "parts.cclib"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "TEAM-R1", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        // An older project has no record of the library its parts came from.
        for i in s.project.sheets.iter_mut().flat_map(|sheet| sheet.items.iter_mut()) {
            if let coppercraft_model::sch::Kind::Component(c) = &mut i.kind {
                c.attrs.library = Default::default();
            }
        }
        s.run("project.save", json!({})).unwrap();

        let mut parts = coppercraft_parts::cclib::load(&work.join("parts.cclib")).unwrap();
        parts[0].mpn = "R-ONE-B".into();
        coppercraft_parts::cclib::save(&work.join("parts.cclib"), &parts).unwrap();
        sh(&work, &["commit", "-q", "-am", "second"]);
        sh(&work, &["push", "-q", "origin", "HEAD:main"]);

        let mut t = crate::session();
        t.cache = s.cache.clone();
        t.run("project.open", json!({"path": proj.join("p.ccprj")})).unwrap();
        t.run("library.update", json!({"name": "team", "apply": true})).unwrap();
        assert_eq!(t.library.get("TEAM-R1").unwrap().mpn, "R-ONE-B", "the update reaches the placed part");
        assert!(t.library_clashes.is_empty(), "{:?}", t.library_clashes);
        t.run("project.save", json!({})).unwrap();
        let mut u = crate::session();
        u.cache = s.cache.clone();
        u.run("project.open", json!({"path": proj.join("p.ccprj")})).unwrap();
        assert_eq!(u.library.get("TEAM-R1").unwrap().mpn, "R-ONE-B");
        assert!(u.library_clashes.is_empty(), "{:?}", u.library_clashes);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_chosen_footprint_of_an_older_project_follows_its_library_to_a_new_commit() {
        let (root, work) = remote("older-footprint");
        let url = root.join("team.git").to_string_lossy().to_string();
        let proj = root.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let mut s = crate::session();
        s.cache = root.join("cache");
        s.run("project.save", json!({"path": proj.join("p.ccprj")})).unwrap();
        s.run("library.add", json!({"name": "team", "url": url, "path": "parts.cclib"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("sch.tools.footprint_manager.set", json!({"designators": ["R1"], "footprint": "TEAM-R2"})).unwrap();
        for i in s.project.sheets.iter_mut().flat_map(|sheet| sheet.items.iter_mut()) {
            if let coppercraft_model::sch::Kind::Component(c) = &mut i.kind {
                c.attrs.library = Default::default();
            }
        }
        s.run("project.save", json!({})).unwrap();

        let mut parts = coppercraft_parts::cclib::load(&work.join("parts.cclib")).unwrap();
        parts.iter_mut().find(|p| p.id == "TEAM-R2").unwrap().mpn = "R-TWO-B".into();
        coppercraft_parts::cclib::save(&work.join("parts.cclib"), &parts).unwrap();
        sh(&work, &["commit", "-q", "-am", "second"]);
        sh(&work, &["push", "-q", "origin", "HEAD:main"]);

        let mut t = crate::session();
        t.cache = s.cache.clone();
        t.run("project.open", json!({"path": proj.join("p.ccprj")})).unwrap();
        t.run("library.update", json!({"name": "team", "apply": true})).unwrap();
        assert_eq!(t.library.get("TEAM-R2").unwrap().mpn, "R-TWO-B", "the update reaches the chosen footprint");
        assert!(t.library_clashes.is_empty(), "{:?}", t.library_clashes);
        t.run("project.save", json!({})).unwrap();
        let mut u = crate::session();
        u.cache = s.cache.clone();
        u.run("project.open", json!({"path": proj.join("p.ccprj")})).unwrap();
        assert_eq!(u.library.get("TEAM-R2").unwrap().mpn, "R-TWO-B");
        assert!(u.library_clashes.is_empty(), "{:?}", u.library_clashes);
        std::fs::remove_dir_all(root).ok();
    }

    fn soic8(mpn: &str) -> serde_json::Value {
        json!({"mpn": mpn, "manufacturer": "Test", "description": "SOIC-8 test part", "prefix": "U", "pins_csv": "1,A\n2,B\n3,C\n4,GND,power_in\n5,E\n6,F\n7,G\n8,VCC,power_in",
            "footprint": {"ipc": "soic", "dims": {"pins": 8}}})
    }

    fn git_out(dir: &Path, args: &[&str]) -> String {
        String::from_utf8_lossy(&std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap().stdout).trim().to_string()
    }

    #[test]
    fn a_part_made_into_a_pinned_library_is_committed_pushed_and_pinned() {
        let (root, work) = remote("commit");
        let url = root.join("team.git").to_string_lossy().to_string();
        let proj = root.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let mut s = crate::session();
        s.cache = root.join("cache");
        s.run("project.save", json!({"path": proj.join("p.ccprj")})).unwrap();
        s.run("library.add", json!({"name": "team", "url": url, "path": "parts.cclib"})).unwrap();
        let rev1 = s.project.libraries[0].rev.clone();
        let e = s.run("library.commit", json!({"name": "team"})).unwrap_err().to_string();
        assert!(e.contains("no changes to commit"), "{e}");

        // Make the part straight into the team library.
        let mut a = soic8("TEST-SOIC8");
        a["library"] = json!("team");
        let r = s.run("library.create_part", a.clone()).unwrap();
        assert_eq!(r["library"], "team", "{r}");
        assert_eq!(s.pinned["TEST-SOIC8"].0, "team");
        assert!(!s.project_parts.contains(&"TEST-SOIC8".to_string()));
        assert!(s.run("library.create_part", a).unwrap_err().to_string().contains("already has a part"));

        // Commit: pushed to the bare repository's main and the pin follows.
        let r = s.run("library.commit", json!({"name": "team"})).unwrap();
        let rev2 = r["rev"].as_str().unwrap().to_string();
        assert_ne!(rev2, rev1);
        assert_eq!(r["changed"], json!(["TEST-SOIC8"]), "{r}");
        assert_eq!(git_out(&root.join("team.git"), &["rev-parse", "main"]), rev2);
        assert!(git_out(&root.join("team.git"), &["show", "main:parts.cclib"]).contains("TEST-SOIC8"));
        assert_eq!(s.project.libraries[0].rev, rev2);
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let placed = s.run("sch.place.part", json!({"sheet": 0, "part": "TEST-SOIC8", "at": ["1000mil", "1000mil"], "designator": "U1"})).unwrap();
        assert_eq!(placed["pins"].as_array().unwrap().len(), 8, "{placed}");

        // Someone else pushes first: refused with the fix, and the edit stays for after the update.
        sh(&work, &["pull", "-q", "origin", "main"]);
        std::fs::write(work.join("README"), "team parts").unwrap();
        sh(&work, &["add", "."]);
        sh(&work, &["commit", "-q", "-m", "readme"]);
        sh(&work, &["push", "-q", "origin", "HEAD:main"]);
        let mut b = soic8("TEST-SOIC8B");
        b["library"] = json!("team");
        s.run("library.create_part", b).unwrap();
        let e = s.run("library.commit", json!({"name": "team"})).unwrap_err().to_string();
        assert!(e.contains("newer commits") && e.contains("library.update"), "{e}");
        assert_eq!(s.project.libraries[0].rev, rev2, "a refused commit changes nothing");
        s.run("library.update", json!({"name": "team", "apply": true})).unwrap();
        let r = s.run("library.commit", json!({"name": "team", "message": "Add the B part"})).unwrap();
        assert_eq!(git_out(&root.join("team.git"), &["log", "-1", "--format=%s", "main"]), "Add the B part");
        assert_eq!(s.project.libraries[0].rev, r["rev"].as_str().unwrap());
        assert!(s.library.get("TEST-SOIC8B").is_some());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn committing_a_root_library_preserves_unrelated_staging() {
        let (root, work) = remote("scoped");
        let url = root.join("team.git").to_string_lossy().to_string();
        std::fs::write(work.join("README"), "original").unwrap();
        sh(&work, &["add", "README"]);
        sh(&work, &["commit", "-q", "-m", "add readme"]);
        sh(&work, &["push", "-q", "origin", "HEAD:main"]);

        let mut s = crate::session();
        s.cache = root.join("cache");
        s.run("library.add", json!({"name": "team", "url": url, "path": "."})).unwrap();
        let checkout = s.cache.join("team");
        std::fs::write(checkout.join("README"), "unrelated working change").unwrap();
        std::fs::write(checkout.join("notes"), "unrelated staged change").unwrap();
        sh(&checkout, &["add", "notes"]);
        let before = git_out(&checkout, &["status", "--porcelain"]);
        assert!(s.run("library.commit", json!({"name": "team"})).unwrap_err().to_string().contains("no changes to commit"));
        assert_eq!(git_out(&checkout, &["status", "--porcelain"]), before);

        let mut parts = coppercraft_parts::cclib::load(&checkout.join("parts.cclib")).unwrap();
        parts[0].description = "A revised part".into();
        coppercraft_parts::cclib::save(&checkout.join("parts.cclib"), &parts).unwrap();
        let published = s.run("library.commit", json!({"name": "team"})).unwrap();
        assert_eq!(published["changed"].as_array().unwrap().len(), 1);
        assert_eq!(git_out(&checkout, &["diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD"]), "parts.cclib");
        assert_eq!(git_out(&checkout, &["status", "--porcelain"]), before);
        assert_eq!(git_out(&checkout, &["show", ":notes"]), "unrelated staged change");
        let library_file = checkout.join("parts.cclib");
        std::fs::remove_file(&library_file).unwrap();
        std::fs::create_dir(&library_file).unwrap();
        std::fs::write(library_file.join("not-a-library.txt"), "must stay local").unwrap();
        let tip = git_out(&checkout, &["rev-parse", "HEAD"]);
        let err = s.run("library.commit", json!({"name": "team"})).unwrap_err().to_string();
        assert!(err.contains("regular .cclib file"), "{err}");
        assert_eq!(git_out(&checkout, &["rev-parse", "HEAD"]), tip);
        assert_eq!(git_out(&checkout, &["show", ":notes"]), "unrelated staged change");

        sh(&checkout, &["remote", "set-url", "origin", work.to_str().unwrap()]);
        let mut part = soic8("MISMATCHED-ORIGIN");
        part["library"] = json!("team");
        part["file"] = json!("wrong.cclib");
        let err = s.run("library.create_part", part).unwrap_err().to_string();
        assert!(err.contains("different repository"), "{err}");
        assert!(!checkout.join("wrong.cclib").exists());
        s.run("part.new", json!({"id": "EXPLICIT-PART", "prefix": "U"})).unwrap();
        s.run("part.pin.add", json!({"part": "EXPLICIT-PART", "at": [0, 0]})).unwrap();
        let explicit = checkout.join("explicit.cclib");
        let err = s.run("part.save", json!({"part": "EXPLICIT-PART", "path": explicit})).unwrap_err().to_string();
        assert!(err.contains("different repository"), "{err}");
        assert!(!explicit.exists());
        std::fs::remove_dir_all(root).ok();
    }

    /// A project from someone else names its libraries, and these names become folders and git arguments.
    #[test]
    fn a_library_a_project_names_oddly_is_neither_read_nor_fetched() {
        let (root, _) = remote("odd-pin");
        let mut s = crate::session();
        s.cache = root.join("cache/deep");
        s.run("library.add", json!({"name": "team", "url": root.join("team.git"), "path": "parts.cclib"})).unwrap();
        let good = s.project.libraries[0].clone();
        std::fs::create_dir(root.join("private")).unwrap();
        std::fs::copy(s.cache.join("team/parts.cclib"), root.join("private/parts.cclib")).unwrap();
        let private = root.join("private").to_string_lossy().to_string();
        let odd = [
            LibraryPin { name: "../../private".into(), ..good.clone() },
            LibraryPin { name: private.clone(), ..good.clone() },
            LibraryPin { path: "../../../private/parts.cclib".into(), ..good.clone() },
            LibraryPin { path: private, ..good.clone() },
            LibraryPin { rev: format!("--output={}/written", root.display()), ..good.clone() },
            LibraryPin { rev: "a\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}".into(), ..good.clone() },
        ];
        let files = || std::fs::read_dir(&root).unwrap().map(|f| f.unwrap().file_name()).collect::<BTreeSet<_>>();
        let before = files();
        for pin in odd {
            s.project.libraries = vec![pin.clone()];
            s.load_project_parts();
            assert!(pin.rev != good.rev || s.library.get("TEAM-R1").is_none(), "read from outside the cache: {pin:?}");
            for command in ["library.update", "library.commit"] {
                let e = s.run(command, json!({"name": pin.name})).unwrap_err().to_string();
                assert!(e.contains("cannot be used") && e.contains("library.remove") && e.contains("library.add"), "{command} {pin:?}: {e}");
            }
            assert!(pin.rev != good.rev || s.run("library.update_from", json!({"library": pin.name})).is_err(), "{pin:?}");
            assert_eq!(files(), before, "{pin:?}");
            // The way out that the refusal names.
            s.run("library.remove", json!({"name": pin.name})).unwrap();
        }
        std::fs::remove_dir_all(root).ok();
    }

    #[cfg(unix)]
    #[test]
    fn creating_a_part_cannot_follow_a_link_outside_the_pinned_folder() {
        let (root, work) = remote("folder-link");
        std::fs::create_dir(work.join("scope")).unwrap();
        std::fs::rename(work.join("parts.cclib"), work.join("scope/parts.cclib")).unwrap();
        sh(&work, &["add", "-A"]);
        sh(&work, &["commit", "-q", "-m", "move library into scope"]);
        sh(&work, &["push", "-q", "origin", "HEAD:main"]);

        let mut s = crate::session();
        s.cache = root.join("cache");
        s.run("library.add", json!({"name": "team", "url": root.join("team.git"), "path": "scope"})).unwrap();
        let checkout = s.cache.join("team");
        std::fs::create_dir(checkout.join("sibling")).unwrap();
        std::os::unix::fs::symlink("../sibling", checkout.join("scope/link")).unwrap();
        let mut part = soic8("OUTSIDE-PIN");
        part["library"] = json!("team");
        part["file"] = json!("link/new.cclib");
        let error = s.run("library.create_part", part).unwrap_err().to_string();
        assert!(error.contains("outside the path pinned by team"), "{error}");
        assert!(!checkout.join("sibling/new.cclib").exists());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_pin_with_no_commit_is_refused_before_anything_is_fetched() {
        let (root, _) = remote("empty-pin");
        let mut s = crate::session();
        s.cache = root.join("cache");
        s.run("library.add", json!({"name": "team", "url": root.join("team.git"), "path": "parts.cclib"})).unwrap();
        s.project.libraries[0].rev.clear();
        std::fs::remove_dir_all(&s.cache).unwrap();
        let e = s.run("library.update", json!({"name": "team"})).unwrap_err().to_string();
        assert!(e.contains("cannot be used") && e.contains("commit") && e.contains("library.remove"), "{e}");
        assert!(!s.cache.exists(), "refused before the cache is touched");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_pin_whose_commit_is_gone_is_refused_instead_of_showing_every_part_as_new() {
        let (root, work) = remote("gone-pin");
        let url = root.join("team.git").to_string_lossy().to_string();
        let mut s = crate::session();
        s.cache = root.join("cache");
        s.run("library.add", json!({"name": "team", "url": url, "path": "parts.cclib"})).unwrap();
        let rev1 = s.project.libraries[0].rev.clone();
        sh(&work, &["commit", "-q", "--amend", "-am", "rewritten"]);
        sh(&work, &["push", "-q", "--force", "origin", "HEAD:main"]);
        // A clone of a folder on this computer copies old commits too, until they are cleaned up.
        sh(&root.join("team.git"), &["gc", "-q", "--prune=now"]);
        std::fs::remove_dir_all(&s.cache).unwrap();
        for command in ["library.update", "library.commit"] {
            let e = s.run(command, json!({"name": "team"})).unwrap_err().to_string();
            assert!(e.contains(&rev1[..10]) && e.contains("library.remove") && e.contains("library.add"), "{command}: {e}");
        }
        assert_eq!(s.project.libraries[0].rev, rev1, "a refused command leaves the pin");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn an_unreadable_library_file_is_refused_instead_of_committing_every_part_as_removed() {
        let (root, _) = remote("corrupt");
        let url = root.join("team.git").to_string_lossy().to_string();
        let mut s = crate::session();
        s.cache = root.join("cache");
        s.run("library.add", json!({"name": "team", "url": url, "path": "parts.cclib"})).unwrap();
        let rev = s.project.libraries[0].rev.clone();
        let tip = git_out(&root.join("team.git"), &["rev-parse", "main"]);
        std::fs::write(s.cache.join("team/parts.cclib"), "{\"format\":\"cclib 1\"}\n<<<<<<< HEAD\n").unwrap();
        let e = s.run("library.commit", json!({"name": "team"})).unwrap_err().to_string();
        assert!(e.contains("parts.cclib") && e.contains("not a readable .cclib") && e.contains("commit again"), "{e}");
        assert_eq!(s.project.libraries[0].rev, rev, "a refused commit leaves the pin");
        assert_eq!(git_out(&root.join("team.git"), &["rev-parse", "main"]), tip, "nothing was pushed");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_local_working_folder_takes_the_commit_by_fast_forward() {
        let (root, work) = remote("local");
        let url = work.to_string_lossy().to_string();
        let proj = root.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let mut s = crate::session();
        s.cache = root.join("cache");
        s.run("project.save", json!({"path": proj.join("p.ccprj")})).unwrap();
        s.run("library.add", json!({"name": "mine", "url": url, "path": "parts.cclib"})).unwrap();
        let mut a = soic8("TEST-LOCAL8");
        a["library"] = json!("mine");
        s.run("library.create_part", a).unwrap();
        let r = s.run("library.commit", json!({"name": "mine"})).unwrap();
        assert_eq!(git_out(&work, &["rev-parse", "HEAD"]), r["rev"].as_str().unwrap(), "{r}");
        assert!(std::fs::read_to_string(work.join("parts.cclib")).unwrap().contains("TEST-LOCAL8"), "the folder's files move too");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_folder_pins_every_library_under_it() {
        let (root, work) = remote("folder");
        let mut p = coppercraft_parts::builtin().into_iter().find(|p| p.id == "CAP-0603").unwrap();
        p.id = "TEAM-C1".into();
        std::fs::create_dir_all(work.join("passives")).unwrap();
        coppercraft_parts::cclib::save(&work.join("passives/caps.cclib"), &[p]).unwrap();
        sh(&work, &["add", "."]);
        sh(&work, &["commit", "-q", "-m", "caps"]);
        sh(&work, &["push", "-q", "origin", "HEAD:main"]);
        let url = root.join("team.git").to_string_lossy().to_string();
        let proj = root.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let mut s = crate::session();
        s.cache = root.join("cache");
        s.run("project.save", json!({"path": proj.join("p.ccprj")})).unwrap();
        let r = s.run("library.add", json!({"name": "all", "url": url, "path": "."})).unwrap();
        assert_eq!(r["parts"], 3, "{r}");
        assert!(s.library.get("TEAM-C1").is_some() && s.library.get("TEAM-R1").is_some());
        assert!(s.pinned["TEAM-C1"].1.ends_with("passives/caps.cclib"), "edits go back to the file the part came from");
        let r = s.run("library.add", json!({"name": "passives", "url": url, "path": "passives"})).unwrap();
        assert_eq!(r["parts"], 1, "{r}");
        s.run("library.remove", json!({"name": "all"})).unwrap();
        assert!(s.library.get("TEAM-C1").is_some() && s.library.get("TEAM-R1").is_none(), "only the folder's parts stay");
        std::fs::remove_dir_all(root).ok();
    }

    /// #475: a library whose parts are the built-in ones is still that library: its parts are
    /// listed, edited in its file, and a different part with one of their ids is a clash.
    #[test]
    fn a_library_of_built_in_parts_keeps_its_parts_and_its_ids() {
        let root = std::env::temp_dir().join(format!("coppercraft-std-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut s = crate::session();
        s.run("library.generate.standard", json!({"out": root.join("std"), "only": ["connectors/headers"]})).unwrap();
        s.run("project.save", json!({"path": root.join("proj/p.ccprj")})).unwrap();
        let lib = root.join("proj/std-copy.cclib");
        std::fs::copy(root.join("std/connectors/headers.cclib"), &lib).unwrap();
        let parts = coppercraft_parts::cclib::load(&lib).unwrap();
        let same = parts.iter().find(|p| coppercraft_parts::starter().contains(p)).expect("a part the program holds too").clone();
        let r = s.run("library.add", json!({"name": "std-copy", "path": lib})).unwrap();
        assert_eq!(r["parts"], parts.len());
        assert!(parts.iter().all(|p| s.part_source(&p.id) == "std-copy" && s.pinned.contains_key(&p.id)));
        assert_eq!(s.library.parts.iter().filter(|p| p.id == same.id).count(), 1, "found once in a search");

        let mut other = same.clone();
        other.description = "A different part".into();
        let clash = root.join("proj/clash.cclib");
        coppercraft_parts::cclib::save(&clash, &[other]).unwrap();
        let e = s.run("library.add", json!({"path": clash})).unwrap_err().to_string();
        assert!(e.contains(&same.id) && e.contains("std-copy"), "{e}");
        assert!(s.project.libraries.iter().all(|l| l.name != "clash"));

        // Edited in place, as any part of an added library, and renamed there.
        assert_eq!(s.run("part.open", json!({"part": same.id})).unwrap()["part"], json!(same.id));
        s.run("part.set", json!({"part": same.id, "description": "Ours"})).unwrap();
        s.run("part.save", json!({"part": same.id})).unwrap();
        assert_eq!(s.library.get(&same.id).unwrap().description, "Ours");
        let next = parts.iter().find(|p| p.id != same.id && coppercraft_parts::starter().contains(p)).unwrap();
        s.run("part.rename", json!({"part": next.id, "to": "OUR-HEADER"})).unwrap();
        let ids: Vec<String> = coppercraft_parts::cclib::load(&lib).unwrap().into_iter().map(|p| p.id).collect();
        assert!(ids.contains(&"OUR-HEADER".to_string()) && !ids.contains(&next.id));
        assert_eq!(s.part_source("OUR-HEADER"), "std-copy");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn an_update_with_use_library_keeps_the_projects_part_and_warns() {
        let (root, work) = remote("update-use");
        let url = root.join("team.git").to_string_lossy().to_string();
        let proj = root.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let mut s = crate::session();
        s.cache = root.join("cache");
        s.run("project.save", json!({"path": proj.join("p.ccprj")})).unwrap();
        s.run("library.add", json!({"name": "team", "url": url, "path": "parts.cclib"})).unwrap();
        let rev1 = s.project.libraries[0].rev.clone();
        let mut mine = soic8("LOCAL-9");
        mine["id"] = json!("TEAM-R9");
        s.run("library.create_part", mine).unwrap();
        s.run("project.save", json!({})).unwrap();

        let mut parts = coppercraft_parts::cclib::load(&work.join("parts.cclib")).unwrap();
        let mut theirs = coppercraft_parts::builtin().into_iter().find(|p| p.id == "RES-0603").unwrap();
        (theirs.id, theirs.mpn, theirs.description) = ("TEAM-R9".into(), "THEIRS".into(), "theirs".into());
        parts.push(theirs);
        coppercraft_parts::cclib::save(&work.join("parts.cclib"), &parts).unwrap();
        sh(&work, &["commit", "-q", "-am", "second"]);
        sh(&work, &["push", "-q", "origin", "HEAD:main"]);

        // Seeing the change applies nothing and reports the arriving id.
        let r = s.run("library.update", json!({"name": "team"})).unwrap();
        assert!(r["new"].as_array().unwrap().iter().any(|v| v == "TEAM-R9"), "{r}");
        assert_eq!(s.project.libraries[0].rev, rev1);
        assert_eq!(s.library.get("TEAM-R9").unwrap().mpn, "LOCAL-9");
        assert!(s.library_clashes.is_empty(), "{:?}", s.library_clashes);
        let e = s.run("library.update", json!({"name": "team", "apply": true})).unwrap_err().to_string();
        assert!(e.contains("TEAM-R9"), "{e}");
        assert_eq!(s.project.libraries[0].rev, rev1);

        let r = s.run("library.update", json!({"name": "team", "apply": true, "use_library": true})).unwrap();
        assert_eq!(r["applied"], true, "{r}");
        assert!(r["warnings"].to_string().contains("TEAM-R9") && r["warnings"].to_string().contains("team"), "{r}");
        let rev2 = r["to"].as_str().unwrap().to_string();
        assert_ne!(rev2, rev1);
        assert_eq!(s.project.libraries[0].rev, rev2);
        assert_eq!(s.library.get("TEAM-R9").unwrap().mpn, "LOCAL-9");
        assert_eq!(s.part_source("TEAM-R9"), "Project");
        s.run("project.save", json!({})).unwrap();

        let mut t = crate::session();
        t.cache = s.cache.clone();
        let r = t.run("project.open", json!({"path": proj.join("p.ccprj")})).unwrap();
        assert!(r["warnings"].to_string().contains("clash with library `team`") && r["warnings"].to_string().contains("TEAM-R9"), "{r}");
        assert_eq!(t.library.get("TEAM-R9").unwrap().mpn, "LOCAL-9");
        assert_eq!(t.part_source("TEAM-R9"), "Project");
        let r = t.run("project.save", json!({})).unwrap();
        assert_eq!(r["warnings"], json!([]), "said once, not on every save");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn an_older_projects_linked_uses_follow_the_library_and_a_failed_update_changes_nothing() {
        let (root, work) = remote("older-uses");
        let url = root.join("team.git").to_string_lossy().to_string();
        let proj = root.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let mut s = crate::session();
        s.cache = root.join("cache");
        s.run("project.save", json!({"path": proj.join("p.ccprj")})).unwrap();
        s.run("library.add", json!({"name": "team", "url": url, "path": "parts.cclib"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "TEAM-R1", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("sch.component.set_param", json!({"designator": "R1", "name": "libreference", "value": "team-r1"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "1000mil"], "designator": "R2"})).unwrap();
        s.run("sch.tools.footprint_manager.set", json!({"designators": ["R2"], "footprint": "TEAM-R2"})).unwrap();
        // An older project has no record of the library its parts came from.
        for i in s.project.sheets.iter_mut().flat_map(|sheet| sheet.items.iter_mut()) {
            if let coppercraft_model::sch::Kind::Component(c) = &mut i.kind {
                c.attrs.library = Default::default();
            }
        }
        s.run("project.save", json!({})).unwrap();

        let mut parts = coppercraft_parts::cclib::load(&work.join("parts.cclib")).unwrap();
        for p in &mut parts {
            p.mpn = format!("{}-B", p.mpn);
            if p.id == "TEAM-R2" { p.footprint.description.push_str(" revised") }
        }
        coppercraft_parts::cclib::save(&work.join("parts.cclib"), &parts).unwrap();
        sh(&work, &["commit", "-q", "-am", "second"]);
        sh(&work, &["push", "-q", "origin", "HEAD:main"]);

        let source = |s: &crate::Session, des: &str| s.project.sch_components().find(|(_, c)| c.designator == des).unwrap().1.attrs.library.to_string();
        let mut t = crate::session();
        t.cache = s.cache.clone();
        t.run("project.open", json!({"path": proj.join("p.ccprj")})).unwrap();
        // Local work in the checkout stops the move: the project stays as it was.
        let checkout = root.join("cache/team/parts.cclib");
        let before = std::fs::read_to_string(&checkout).unwrap();
        std::fs::write(&checkout, "local edit").unwrap();
        let e = t.run("library.update", json!({"name": "team", "apply": true})).unwrap_err().to_string();
        assert!(e.contains("commit or discard"), "{e}");
        assert!(!t.dirty, "a failed update leaves the project as it was");
        assert!(source(&t, "R1").is_empty() && source(&t, "R2").is_empty());
        assert_eq!(t.library.get("TEAM-R1").unwrap().mpn, "R-ONE");
        std::fs::write(&checkout, before).unwrap();

        let r = t.run("library.update", json!({"name": "team", "apply": true})).unwrap();
        assert_eq!(r["warnings"], json!([]), "{r}");
        assert_eq!(t.library.get("TEAM-R1").unwrap().mpn, "R-ONE-B", "the update reaches a part in other letters");
        assert_eq!(t.library.get("TEAM-R2").unwrap().mpn, "R-TWO-B", "and a footprint chosen from it");
        assert!(t.library.get("TEAM-R2").unwrap().footprint.description.ends_with(" revised"));
        assert!(t.library_clashes.is_empty(), "{:?}", t.library_clashes);
        assert_eq!((source(&t, "R1").as_str(), source(&t, "R2").as_str()), ("team", "team"));
        t.run("project.save", json!({})).unwrap();
        let mut u = crate::session();
        u.cache = s.cache.clone();
        u.run("project.open", json!({"path": proj.join("p.ccprj")})).unwrap();
        assert_eq!(u.library.get("TEAM-R1").unwrap().mpn, "R-ONE-B");
        assert_eq!(u.library.get("TEAM-R2").unwrap().mpn, "R-TWO-B");
        assert!(u.library_clashes.is_empty(), "{:?}", u.library_clashes);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn an_older_projects_parts_follow_a_library_update_opened_without_a_cache() {
        let (root, work) = remote("older-no-cache");
        let url = root.join("team.git").to_string_lossy().to_string();
        let proj = root.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let mut s = crate::session();
        s.cache = root.join("cache");
        s.run("project.save", json!({"path": proj.join("p.ccprj")})).unwrap();
        s.run("library.add", json!({"name": "team", "url": url, "path": "parts.cclib"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "TEAM-R1", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        for i in s.project.sheets.iter_mut().flat_map(|sheet| sheet.items.iter_mut()) {
            if let coppercraft_model::sch::Kind::Component(c) = &mut i.kind {
                c.attrs.library = Default::default();
            }
        }
        s.run("project.save", json!({})).unwrap();

        let mut parts = coppercraft_parts::cclib::load(&work.join("parts.cclib")).unwrap();
        parts[0].mpn = "R-ONE-B".into();
        coppercraft_parts::cclib::save(&work.join("parts.cclib"), &parts).unwrap();
        sh(&work, &["commit", "-q", "-am", "second"]);
        sh(&work, &["push", "-q", "origin", "HEAD:main"]);

        let mut t = crate::session();
        t.cache = root.join("no-cache-here");
        t.run("project.open", json!({"path": proj.join("p.ccprj")})).unwrap();
        assert!(t.pinned.is_empty(), "the project opened without the library cache");
        t.run("library.update", json!({"name": "team", "apply": true})).unwrap();
        assert_eq!(t.library.get("TEAM-R1").unwrap().mpn, "R-ONE-B", "the update reaches an older project's part without a cache");
        assert_eq!(t.part_source("TEAM-R1"), "team");
        assert!(t.library_clashes.is_empty(), "{:?}", t.library_clashes);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn an_older_projects_part_follows_a_commit_to_its_library() {
        let (root, _) = remote("older-commit");
        let url = root.join("team.git").to_string_lossy().to_string();
        let proj = root.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let mut s = crate::session();
        s.cache = root.join("cache");
        s.run("project.save", json!({"path": proj.join("p.ccprj")})).unwrap();
        s.run("library.add", json!({"name": "team", "url": url, "path": "parts.cclib"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "TEAM-R1", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        // An older project has no record of the library its parts came from.
        for i in s.project.sheets.iter_mut().flat_map(|sheet| sheet.items.iter_mut()) {
            if let coppercraft_model::sch::Kind::Component(c) = &mut i.kind {
                c.attrs.library = Default::default();
            }
        }
        s.run("project.save", json!({})).unwrap();

        let mut t = crate::session();
        t.cache = s.cache.clone();
        t.run("project.open", json!({"path": proj.join("p.ccprj")})).unwrap();
        t.run("part.open", json!({"part": "TEAM-R1"})).unwrap();
        t.run("part.set", json!({"part": "TEAM-R1", "description": "edited in the library"})).unwrap();
        t.run("part.save", json!({"part": "TEAM-R1"})).unwrap();
        t.run("library.commit", json!({"name": "team", "message": "Edit TEAM-R1"})).unwrap();
        assert_eq!(t.library.get("TEAM-R1").unwrap().description, "edited in the library", "the commit reaches the older project's part");
        assert!(t.library_clashes.is_empty(), "{:?}", t.library_clashes);
        let source = t.project.sch_components().find(|(_, c)| c.designator == "R1").unwrap().1.attrs.library.to_string();
        assert_eq!(source, "team");
        t.run("project.save", json!({})).unwrap();
        let mut u = crate::session();
        u.cache = s.cache.clone();
        u.run("project.open", json!({"path": proj.join("p.ccprj")})).unwrap();
        assert_eq!(u.library.get("TEAM-R1").unwrap().description, "edited in the library");
        assert!(u.library_clashes.is_empty(), "{:?}", u.library_clashes);
        std::fs::remove_dir_all(root).ok();
    }
}
