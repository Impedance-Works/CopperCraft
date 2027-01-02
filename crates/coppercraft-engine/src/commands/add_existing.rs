//! Add Existing to Project: bring the sheets and boards of another Coppercraft file into this
//! project. Ids the project already uses are renumbered, and so are names already taken.

use crate::{Command, Error, params, rename};
use coppercraft_connect::{channels::LINK, child_sheet, variants};
use coppercraft_model::sch::Kind;
use coppercraft_model::variant::map_key;
use coppercraft_model::{Id, Project, panel};
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub fn all() -> Vec<&'static Command> {
    vec![&PROJECT_ADD_EXISTING]
}

/// Every object id of a project: documents, their objects, footprint primitives, unions and models.
pub(crate) fn each_id(p: &mut Project, f: &mut impl FnMut(&mut Id)) {
    for s in &mut p.sheets {
        f(&mut s.id);
        s.items.iter_mut().for_each(|i| f(&mut i.id));
    }
    for b in &mut p.boards {
        let b = &mut **b;
        f(&mut b.id);
        for c in &mut b.components {
            f(&mut c.id);
            c.footprint.items.iter_mut().for_each(|i| f(&mut i.id));
        }
        b.items.iter_mut().chain(b.shelved.iter_mut()).for_each(|i| f(&mut i.id));
        b.arrays.iter_mut().for_each(|a| f(&mut a.id));
        b.tables.iter_mut().for_each(|t| f(&mut t.id));
        b.unions.iter_mut().for_each(|u| f(&mut u.id));
        b.tunings.iter_mut().for_each(|t| f(&mut t.id));
    }
    p.models.iter_mut().for_each(|m| f(&mut m.id));
}

/// Every place a project names an object by its id, but its variants. Bodies with a model that is
/// not there (a lone board file carries none) lose the link to it.
pub(crate) fn each_reference(p: &mut Project, follow: &mut impl FnMut(u64) -> Id) {
    // A device sheet knows by id which of its file's objects each of its own is.
    for s in p.sheets.iter_mut().filter(|s| !s.device_items.is_empty()) {
        s.device_items = std::mem::take(&mut s.device_items).into_iter().map(|(id, d)| (follow(id.0), d)).collect();
    }
    let models: HashSet<Id> = p.models.iter().map(|m| m.id).collect();
    for b in &mut p.boards {
        for c in &mut b.components {
            c.part = map_key(&c.part, &mut *follow);
            if let Some(link) = c.unique_id.strip_prefix(LINK) {
                c.unique_id = format!("{LINK}{}", map_key(link, &mut *follow));
            }
            for body in &mut c.footprint.bodies {
                body.model = body.model.map(|m| follow(m.0)).filter(|m| models.contains(m));
            }
        }
        b.stripped.iter_mut().for_each(|x| x.id = follow(x.id.0));
        for x in &mut b.keepout_kinds {
            x.id = follow(x.id.0);
            if let coppercraft_model::pcb::KeepOutOwner::Component(c) = &mut x.owner {
                *c = follow(c.0);
            }
        }
        b.own_settings.iter_mut().for_each(|x| x.id = follow(x.id.0));
        b.locked.iter_mut().for_each(|x| x.id = follow(x.id.0));
        b.unions.iter_mut().flat_map(|u| &mut u.members).for_each(|m| *m = follow(m.0));
        b.tunings.iter_mut().flat_map(|t| &mut t.lanes).flat_map(|l| &mut l.members).for_each(|m| *m = follow(m.0));
    }
}

/// Merge `inc` into `p`: ids `p` has already given out get fresh ones (references to them follow),
/// and sheets and boards whose name or file is taken are renamed. Returns how many ids changed.
pub fn merge(p: &mut Project, mut inc: Project) -> usize {
    if inc.sheets.is_empty() {
        // The keys are of parts on sheets that did not come along: go by designator instead.
        for c in inc.boards.iter_mut().flat_map(|b| b.components.iter_mut()) {
            c.part.clear();
            if c.unique_id.starts_with(LINK) {
                c.unique_id.clear();
            }
        }
    } else {
        // Parts still known only by name get their keys while each name means one part.
        variants::load(&mut inc);
    }
    // A variant or board of `p` can still name a deleted object, so its id is not free either.
    let mut free = p.next_id.max(1);
    each_id(p, &mut |i| free = free.max(i.0 + 1));
    let mut own = BTreeSet::new();
    each_id(&mut inc, &mut |i| {
        own.insert(i.0);
    });
    // All of them or none, in the same order: channels of a repeated sheet are counted by id.
    let clash = own.first().is_some_and(|low| *low < free);
    p.next_id = if clash { free } else { own.last().map_or(free, |top| top + 1) };
    let mut map: HashMap<u64, Id> = if clash { own.iter().map(|id| (*id, p.new_id())).collect() } else { HashMap::new() };
    each_id(&mut inc, &mut |i| *i = map.get(&i.0).copied().unwrap_or(*i));
    let renumbered = map.len();
    // References follow. One to an object `inc` no longer has gets an id nothing else will have.
    let mut follow = |id: u64| if !clash && own.contains(&id) { Id(id) } else { *map.entry(id).or_insert_with(|| p.new_id()) };
    each_reference(&mut inc, &mut follow);
    // Sheet symbols and panels find their sheet or board by name: look before any is renamed.
    let children: Vec<Option<usize>> = inc.sheets.iter().flat_map(|s| &s.items).filter_map(|i| if let Kind::SheetSymbol(s) = &i.kind { Some(child_sheet(&inc, s)) } else { None }).collect();
    let panels: Vec<Option<usize>> = inc.boards.iter().flat_map(|b| &b.arrays).map(|a| panel::child(&inc, a).ok().map(|c| c.0)).collect();
    let mut taken: HashSet<String> = p.sheets.iter().flat_map(|s| [s.name.to_lowercase(), s.file.to_lowercase()]).collect();
    let ending = super::sheets::file_ending(p);
    for s in &mut inc.sheets {
        if let Some(new) = rename(&s.name, &s.file, ending, &taken) {
            (s.name, s.file) = new;
        }
        taken.extend([s.name.to_lowercase(), s.file.to_lowercase()]);
    }
    let mut taken: HashSet<String> = p.boards.iter().flat_map(|b| [b.name.to_lowercase(), b.file.to_lowercase()]).collect();
    for b in &mut inc.boards {
        if let Some(new) = rename(&b.name, &b.file, "PcbDoc", &taken) {
            (b.name, b.file) = new;
        }
        taken.extend([b.name.to_lowercase(), b.file.to_lowercase()]);
    }
    let files: Vec<String> = inc.sheets.iter().map(|s| s.file.clone()).collect();
    let symbols = inc.sheets.iter_mut().flat_map(|s| s.items.iter_mut()).filter_map(|i| if let Kind::SheetSymbol(s) = &mut i.kind { Some(s) } else { None });
    for (s, child) in symbols.zip(children) {
        if let Some(i) = child {
            s.file.clone_from(&files[i]);
        }
    }
    let files: Vec<String> = inc.boards.iter().map(|b| b.file.clone()).collect();
    for (a, child) in inc.boards.iter_mut().flat_map(|b| b.arrays.iter_mut()).zip(panels) {
        if let Some(i) = child {
            a.child.clone_from(&files[i]);
        }
    }
    for n in inc.net_names {
        if !p.net_names.iter().any(|x| x.sheets == n.sheets) {
            p.net_names.push(n);
        }
    }
    for h in inc.harness_types {
        if !p.harness_types.iter().any(|t| t.name == h.name) {
            p.harness_types.push(h);
        }
    }
    p.sheets.extend(inc.sheets);
    p.boards.extend(inc.boards);
    p.models.extend(inc.models.into_inner());
    p.images.extend(inc.images.into_inner());
    renumbered
}

/// The project's folder and the name in it of `file`, when that is a sheet or board right there
/// which no project lists and no device sheet follows: one that was taken out of the project, or
/// put beside it.
fn own_folder(s: &crate::Session, file: &Path) -> Option<(PathBuf, String)> {
    use coppercraft_model::file::{BOARD_EXT, SHEET_EXT, locate, other_project, own_files, place};
    let header = s.path.as_deref().and_then(|p| locate(p).ok()).filter(|h| h.extension().is_some_and(|e| e.eq_ignore_ascii_case("ccprj")))?;
    let (dir, file) = (header.parent()?.canonicalize().ok()?, place(file));
    let name = (file.parent() == Some(&dir)).then(|| file.file_name()?.to_str().map(String::from)).flatten()?;
    let followed = s.project.sheets.iter().filter_map(|x| coppercraft_model::param(&x.params, super::sheetfiles::DEVICE)).any(|f| place(Path::new(f)) == file);
    let lone = file.extension().is_some_and(|e| [SHEET_EXT, BOARD_EXT].iter().any(|x| e.eq_ignore_ascii_case(x)));
    let listed = own_files(&header).iter().any(|f| place(f) == file) || other_project(&header, &file).is_some();
    (lone && !listed && !followed).then_some((dir, name))
}

/// What `inc` has that `merge` does not bring into `p`, one line each: what it is, by name, and
/// how to have it here too. What `p` already has the same is not listed.
fn left_out(p: &Project, inc: &Project) -> Vec<String> {
    let line = |what: &str, names: Vec<&str>, fix: &str| (!names.is_empty()).then(|| format!("{what} left out: {}; {fix}", names.join(", ")));
    let params = inc.params.iter().filter(|x| !x.value.is_empty() && coppercraft_model::param(&p.params, &x.name) != Some(&x.value));
    // "project" is each project's own library, written beside it when it is saved.
    let libraries = inc.libraries.iter().filter(|l| l.name != "project" && !p.libraries.contains(l));
    let templates = inc.templates.iter().filter(|t| !p.templates.contains(t));
    let solid = |c: &coppercraft_model::pcb::Component| c.footprint.bodies.iter().any(|b| b.model.is_some_and(|m| inc.models.iter().all(|x| x.id != m)));
    let bare = inc.boards.iter().flat_map(|b| &b.components).filter(|c| solid(c));
    [
        line("3D models of parts", bare.map(|c| c.designator.as_str()).collect(), "a board file alone has none, so give those parts their models again"),
        line("variants", inc.variants.iter().map(|v| v.name.as_str()).collect(), "make them here with project.variant.add and mark their parts with project.variant.fit"),
        line("project parameters", params.map(|x| x.name.as_str()).collect(), "this project keeps its own; set them with sch.sheet.template.apply `params`"),
        line("company logo", if inc.logo.is_empty() || inc.logo == p.logo { vec![] } else { vec!["logo.png"] }, "set it here with project.logo"),
        line("libraries", libraries.map(|l| l.name.as_str()).collect(), "the parts already placed came along; list them here with library.add"),
        line("sheet templates", templates.map(|t| t.name.as_str()).collect(), "copy their .ccsheet files into this project's templates folder"),
    ]
    .into_iter()
    .flatten()
    .collect()
}

cmd!(PROJECT_ADD_EXISTING, "project.add_existing_to_project", "Add Existing to Project", "Add the sheets and boards of another CopperCraft file (`path`: a .ccsch, .ccpcb, .ccprj or .cclib) to this project. They are copied in and saved with this project; the file itself is left alone, but a .ccsch or .ccpcb in this project's own folder that no project lists, such as one removed from it before, is saved to again. A .cclib is a parts library: it is listed in the project (as library.add does) and read where it is, not copied. Ids and names this project already uses are renumbered or renamed (Power becomes Power 2). Another project's variants, parameters, company logo, libraries and sheet templates do not come along: `warnings` in the result names what was left out and how to have it here.", edits: true,
    example: json!({"path": "/path/to/other/Power.ccsch"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { path: PathBuf }
        let a: A = params("project.add_existing_to_project", v)?;
        if a.path.extension().is_some_and(|e| e == coppercraft_parts::cclib::EXT) {
            return s.run_within("library.add", json!({"path": a.path}));
        }
        let path = match s.path.as_deref().and_then(|p| coppercraft_model::file::locate(p).ok()).and_then(|f| f.parent().map(|d| d.join(&a.path))) {
            Some(p) if a.path.is_relative() => p,
            _ => a.path,
        };
        let file = coppercraft_model::file::locate(&path).map_err(|e| Error::Refused(e.to_string()))?;
        if let Some(own) = s.path.as_deref().and_then(|p| coppercraft_model::file::locate(p).ok())
            && own.canonicalize().ok() == file.canonicalize().ok()
        {
            return Err(Error::Refused(format!("{} is this project's own file; pick another sheet, board or project", file.display())));
        }
        let mut inc = coppercraft_model::file::open(&file).map_err(|e| Error::Refused(format!("could not open {}: {e}", file.display())))?;
        if inc.sheets.is_empty() && inc.boards.is_empty() {
            return Err(Error::Refused(format!("{} has no sheets or boards to add", file.display())));
        }
        let (s0, b0) = (s.project.sheets.len(), s.project.boards.len());
        let own = own_folder(s, &file);
        if own.is_some() {
            coppercraft_model::file::load_pictures(&mut inc, file.parent().unwrap_or(&file));
        }
        let warnings = left_out(&s.project, &inc);
        let renumbered = merge(&mut s.project, inc);
        if let Some((dir, rel)) = own {
            let id = s.project.sheets.get(s0).map(|d| d.id).or_else(|| s.project.boards.get(b0).map(|d| d.id));
            id.into_iter().for_each(|id| s.project.left.note(&dir, id, &rel));
        }
        let sheets: Vec<usize> = (s0..s.project.sheets.len()).collect();
        let boards: Vec<usize> = (b0..s.project.boards.len()).collect();
        let names: Vec<&str> = s.project.sheets[s0..].iter().map(|d| d.name.as_str()).chain(s.project.boards[b0..].iter().map(|d| d.name.as_str())).collect();
        Ok(json!({"sheets": sheets, "boards": boards, "names": names, "renumbered": renumbered, "warnings": warnings}))
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn add_existing_renumbers_colliding_ids_and_names() {
        let dir = std::env::temp_dir().join(format!("coppercraft-add-existing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // The other project: a sheet named Main with a wire, and a board.
        let mut o = crate::session();
        o.run("project.new", json!({"name": "Other"})).unwrap();
        o.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        o.run("sch.place.wire", json!({"sheet": 0, "points": [[0, 0], ["100mil", 0]]})).unwrap();
        o.run("pcb.board.add", json!({"name": "Main"})).unwrap();
        o.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], ["100mil", 0]], "width": "10mil"})).unwrap();
        let other = dir.join("other").join("Other.ccprj");
        std::fs::create_dir_all(other.parent().unwrap()).unwrap();
        o.run("project.save", json!({"path": other})).unwrap();

        // This project uses the same ids and names.
        let mut s = crate::session();
        s.run("project.new", json!({"name": "Here"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[0, 0], ["200mil", 0]]})).unwrap();
        s.run("pcb.board.add", json!({"name": "Main"})).unwrap();
        let r = s.run("project.add_existing_to_project", json!({"path": other})).unwrap();
        assert_eq!(r["sheets"], json!([1]));
        assert_eq!(r["boards"], json!([1]));
        assert!(r["renumbered"].as_u64().unwrap() > 0);
        let p = &s.project;
        assert_eq!((p.sheets[1].name.as_str(), p.boards[1].name.as_str()), ("Main 2", "Main 2"));
        let mut ids = vec![];
        ids.extend(p.sheets.iter().flat_map(|d| std::iter::once(d.id).chain(d.items.iter().map(|i| i.id))));
        ids.extend(p.boards.iter().flat_map(|b| std::iter::once(b.id).chain(b.items.iter().map(|i| i.id))));
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n, "every id is unique after the merge");
        assert!(ids.iter().all(|i| i.0 < p.next_id));
        assert_eq!(p.sheets[1].items.len(), 1);
        assert_eq!(p.boards[1].items.len(), 1);

        // Its own file and a missing one are refused with the reason.
        let here = dir.join("Here.ccprj");
        s.run("project.save", json!({"path": here})).unwrap();
        let e = s.run("project.add_existing_to_project", json!({"path": here})).unwrap_err().to_string();
        assert!(e.contains("own file"), "{e}");
        assert!(s.run("project.add_existing_to_project", json!({"path": dir.join("nope.ccsch")})).is_err());
        assert_eq!(s.project.sheets.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
