//! What changed in the Altium files behind an imported design, and taking it in.

use crate::altium_exports::{Export, Holder, damaged, exports_of, holder, of_another};
use crate::altium_names::keep_top;
use crate::altium_merge::{Ask, Both, Sides, line_up, rows, together};
use crate::{no_params, Command, Error, Session, params};
use coppercraft_altium_import::{Imported, import, still_listed};
use coppercraft_connect::top::top_sheet;
use coppercraft_model::{AltiumLink, Origin, Project};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub fn all() -> Vec<&'static Command> {
    vec![&PROJECT_ALTIUM_CHANGES, &PROJECT_FIND_ALTIUM, &PROJECT_RELOAD_ALTIUM]
}

/// What to do when Altium's files do not say whether an object there is one made or changed here.
const FROM_EXPORT: &str = "Was the last export.altium put in place of Altium's files before they were edited there? Then project.reload_altium {\"keep\": true, \"from_export\": true} takes what differs from that export as done in Altium: objects made here as moved or removed there, and an edit sent with it as known there; if not, {\"keep\": true, \"from_export\": false} keeps the objects made here beside Altium's. Or delete the ones here that Altium's files have elsewhere";

/// The most rows of one list; the rest are counted.
const ROWS: usize = 50;

fn listed(mut v: Vec<String>) -> Vec<String> {
    if v.len() > ROWS {
        let more = v.len() - ROWS;
        v.truncate(ROWS);
        v.push(format!("and {more} more"));
    }
    v
}

/// The design here beside its Altium files as they are now.
pub struct Look {
    /// None when what changed here cannot be told: `why` says so.
    sides: Option<(Sides, Both)>,
    now: Imported,
    pub theirs: Vec<String>,
    /// None as for `sides`.
    pub here: Option<Vec<String>>,
    why: Option<String>,
    /// What would be otherwise if Altium's files come from the last export, which they do not say.
    otherwise: Vec<String>,
    /// Why a document made here is kept beside one of Altium's that may be the same.
    beside: Option<String>,
}

/// What is known of a design here, as it was imported, and as its files are now.
fn both_sides(p: &Project, base: Project, now: &Imported, exports: &[Export], from_export: Option<bool>, mine: bool) -> Result<(Sides, Both, Vec<String>, Vec<String>), String> {
    let mut s = line_up(p, base, now.project.clone(), exports, from_export, mine)?;
    let stays = |o: &Option<Origin>| o.as_ref().is_some_and(|o| now.stays(o));
    s.left.extend(s.quiet.sheets.iter().flat_map(|x| &x.items).filter(|i| stays(&i.origin)).map(|i| i.id));
    s.left.extend(s.quiet.boards.iter().flat_map(|x| &x.items).filter(|i| stays(&i.origin)).map(|i| i.id));
    let [(there, theirs), (mine, here)] = s.rows();
    let mut both = together(&s, &mine, &there)?;
    keep_top(&mut both.project, &s.base, &s.ours, &s.theirs);
    Ok((s, both, theirs, here))
}

/// What a load does otherwise to `ours` when Altium's files come from the last export (`other`) than
/// when they do not (`kept`), both in the words of the first.
fn if_from_export(ours: &Project, kept: &Project, other: Result<(Sides, Both, Vec<String>, Vec<String>), String>) -> Vec<String> {
    match other {
        Ok((_, b, ..)) if b.clashes.is_empty() => {
            // By their words, as what is new in Altium has other numbers in the two.
            let words = |p: &Project| rows(ours, p).0.into_iter().map(|c| c.summary).collect::<Vec<_>>();
            let less = |a: Vec<String>, b: &[String]| {
                let mut b = b.to_vec();
                a.into_iter().filter(|x| b.iter().position(|y| y == x).map(|k| b.swap_remove(k)).is_none()).collect::<Vec<_>>()
            };
            let (now, then) = (words(kept), words(&b.project));
            let more = less(now.clone(), &then).into_iter().map(|x| format!("not {x}"));
            less(then, &now).into_iter().chain(more).collect()
        }
        Ok((_, b, ..)) => b.clashes,
        Err(e) => vec![e],
    }
}

impl Look {
    fn at(p: &Project, who: &Holder, link: &AltiumLink, store: Option<&Path>, from_export: Option<bool>) -> crate::Result<Look> {
        let refused = |e: coppercraft_altium_import::Error| Error::Refused(format!("could not read the Altium files at {}: {e}. If Altium is still saving, try again in a moment", link.path.display()));
        let now = import(&link.path).map_err(refused)?;
        let base = match store.and_then(|s| link.kept(s)) {
            Some(file) => import(&file).inspect(|_| if let Some(s) = store { link.used(s) }).map_err(|e| format!("the copy of the files as they were imported could not be read ({e})")).and_then(|i| i.read_otherwise(p).map_or(Ok(()), Err).map(|()| (i.as_read_now(p), i.project))),
            None => Err("CopperCraft has no copy of the files as they were imported".to_string()),
        };
        let all = store.map(|s| exports_of(p, who, link, s)).unwrap_or_default();
        let another = store.zip(now.project.altium.as_ref()).is_some_and(|(s, l)| of_another(&all, &l.files, who, link, s));
        let from_export = from_export.or(another.then_some(false));
        let looked = |mine: bool| base.clone().and_then(|(ours, base)| {
            let p = &*ours;
            let again = (from_export.is_none() && !all.is_empty()).then(|| base.clone());
            let found = both_sides(p, base, &now, &all, from_export, mine)?;
            let open = |_: &Project| found.1.clashes.is_empty() && !found.0.unsure.is_empty();
            let otherwise = again.filter(open).map(|base| if_from_export(p, &found.1.project, both_sides(p, base, &now, &all, Some(true), mine)));
            Ok((found, otherwise.unwrap_or_default()))
        });
        // What may be a document made here is taken as another beside it only when it must be.
        let mut beside = None;
        let sides = looked(false).or_else(|why| looked(true).inspect(|_| beside = Some(why.clone())).or(Err(why)));
        Ok(match sides {
            Ok(((s, both, theirs, here), otherwise)) => Look { sides: Some((s, both)), now, theirs, here: Some(here), why: None, otherwise, beside },
            Err(why) => Look { sides: None, now, theirs: vec![], here: None, why: Some(why), otherwise: vec![], beside },
        })
    }

    fn clashes(&self) -> &[String] {
        self.sides.as_ref().map_or(&[], |(_, b)| &b.clashes)
    }

    /// For what it must be told whether Altium's files come from the last export: whether objects
    /// were moved there, or what is another than in the export was changed. One answer is for both.
    fn asks(&self) -> impl Iterator<Item = &Ask> {
        self.sides.iter().flat_map(|(s, b)| s.asks.iter().chain(s.unsure.iter().filter(|_| s.asks.is_empty() && !b.clashes.is_empty())))
    }

    /// What to say of [`Self::otherwise`], after a load that kept it as it is here or before one.
    fn says_otherwise(&self, loaded: bool) -> Option<String> {
        let what = listed(self.otherwise.clone()).join("; ");
        let (stays, first) = if loaded { ("was kept as it is here", "undo this load and run") } else { ("stays as it is here", "run") };
        (!what.is_empty()).then(|| format!("Altium's files do not say whether they come from the last export. If they do, this was done there and is not loaded: {what}. It {stays}. If the files of that export were put in place of Altium's, {first} project.reload_altium {{\"keep\": true, \"from_export\": true}}"))
    }

    /// What to say of [`Self::beside`], after a load that kept both or before one.
    fn says_beside(&self, loaded: bool) -> Option<String> {
        let both = if loaded { "Both are in the design now" } else { "{\"keep\": true} keeps both" };
        self.beside.as_ref().map(|why| format!("{why}. {both}: if they are one sheet, delete the one you do not want"))
    }

    fn can_keep(&self) -> bool {
        self.sides.is_some() && self.clashes().is_empty()
    }
}

/// How to say where the Altium files are.
fn find(link: &AltiumLink) -> String {
    let source = json!({"source": format!("/path/to/{}", link.path.file_name().unwrap_or_default().to_string_lossy())});
    format!("project.find_altium {source} says where they are, also when they were changed since. Ask the user for the place: other files of the same name are not to be taken for them")
}

/// What is not as it was imported in the Altium files behind `link`, or why they cannot be read.
fn differs(link: &AltiumLink) -> Result<Vec<String>, String> {
    if let Some(lost) = &link.lost {
        return Err(lost.why.clone());
    }
    if !link.path.exists() {
        return Err(format!("the Altium original {} is not there any more", link.path.display()));
    }
    let now = link.differs(&link.path);
    // A document the project no longer lists was removed in Altium; one it still lists is lost.
    let mut lost = still_listed(&link.path, now.missing.iter().map(|f| link.place(f).to_string()).collect());
    lost.extend(link.still_listed(&now.missing));
    if !lost.is_empty() {
        let (are, it) = if lost.len() == 1 { ("is", "it") } else { ("are", "them") };
        return Err(format!("{} {are} not in {} any more, and {} still lists {it}: put {it} back, or remove {it} from the project in Altium and save the project there", lost.join(", "), link.path.parent().unwrap_or(&link.path).display(), link.path.file_name().unwrap_or_default().display()));
    }
    Ok(now.changed.into_iter().chain(now.missing).collect())
}

fn unlinked() -> Error {
    Error::Refused("this design has no link to Altium files: open them with project.import_altium".into())
}

/// The link to the Altium files, and those that are not as they were imported. Refused when there
/// is nothing to take in: no link, no change, or a file that is gone.
fn changed(p: &Project) -> crate::Result<(AltiumLink, Vec<String>)> {
    let link = p.altium.clone().ok_or_else(unlinked)?;
    let files = differs(&link).map_err(|why| Error::Refused(format!("{why}. {}", find(&link))))?;
    if files.is_empty() {
        return Err(Error::Refused(format!("nothing to load: the Altium files at {} are as they were imported", link.path.display())));
    }
    Ok((link, files))
}

/// The Altium files as they are now, in the ids of `p` where that can be worked out: what a
/// comparison with `p` starts from. `who` is the [`holder`] of `p`.
pub fn altium_now(p: &Project, who: &Holder, store: Option<&Path>) -> crate::Result<Project> {
    let look = Look::at(p, who, &changed(p)?.0, store, None)?;
    Ok(look.sides.map_or(look.now.project, |(s, _)| s.theirs))
}

/// Copy the Altium files behind `link` to `store` while they are still what was imported. When the
/// copy cannot be written, what to say about it.
pub fn keep_copy(link: &AltiumLink, store: &Path) -> Option<String> {
    let e = link.keep(store).err()?;
    Some(format!("no copy of the Altium files could be kept in {} ({e}). Without it the changes made here cannot be kept when those files change in Altium: make room on that disk or check the folder, then open the project again (or run project.altium_changes) before they change", store.display()))
}

/// [`keep_copy`] for the design of `s`, where the session keeps such copies.
pub fn keep_originals(s: &Session) -> Option<String> {
    keep_copy(s.project.altium.as_ref()?, s.altium_originals.as_deref()?)
}

/// [`damaged`] for the design of `s`, where the session keeps such copies.
fn damaged_exports(s: &Session) -> Option<String> {
    damaged(s.project.altium.as_ref()?, s.altium_originals.as_deref()?)
}

/// [`keep_originals`] of files just read, with the others their project lists.
pub fn keep_imported(s: &Session) -> Option<String> {
    let said = keep_originals(s);
    coppercraft_altium_import::kept::others::take(s.project.altium.as_ref()?, s.altium_originals.as_deref()?);
    said
}

/// Whether an export may write over the Altium files a design was imported from. The app's words
/// about saving go by this too.
pub const OVER_ORIGINALS: bool = false;

cmd!(PROJECT_ALTIUM_CHANGES, "project.altium_changes", "Changes In Altium", "What changed in the Altium files this design was imported from, since the import. `state` is \"none\" (the design has no Altium files), \"same\", \"changed\" (`files` names them) or \"missing\" (`why` says which, and project.find_altium says where they are). When changed: `theirs` lists what changed in Altium, `here` what changed in this design since the import (null when that cannot be told, and `why` says so), and `both` what was changed in both and cannot be put together. `asks` lists each object made here that may be one Altium's files have elsewhere, with what it is and its place here and there, and each `document` there that may come from an export: project.reload_altium needs `from_export` for those. `warnings` names what was sent with the last export and is not in Altium's files as it was sent. `can_keep` says whether project.reload_altium can take Altium's changes and keep the ones here. For this a copy of the imported files is kept on this computer: those of the last 10 imports, up to 500 MB together, and of any used in the last hour. Changes nothing.", edits: false, effect: Reads,
    example: json!({}),
    run: |s, v| {
        no_params("project.altium_changes", v)?;
        changes(s)
    });

/// What project.altium_changes says.
fn changes(s: &Session) -> crate::Result<Value> {
    let Some(link) = &s.project.altium else {
        return Ok(json!({"state": "none", "asks": [], "next": "project.import_altium opens an Altium project"}));
    };
    let files = match differs(link) {
        Err(why) => return Ok(json!({"state": "missing", "path": link.path, "why": why, "asks": [], "next": find(link)})),
        Ok(f) if f.is_empty() => return Ok(json!({"state": "same", "path": link.path, "asks": [], "warnings": Vec::from_iter(keep_originals(s))})),
        Ok(f) => f,
    };
    let unkept = crate::altium_kept::ready(s);
    let mut look = Look::at(&s.project, &holder(s), link, s.altium_originals.as_deref(), None)?;
    let next = match &look.here {
        Some(h) if h.is_empty() => "project.reload_altium {} loads Altium's version; nothing was changed here",
        _ if look.can_keep() => "project.reload_altium {\"keep\": true} loads Altium's version and keeps the changes here; {\"keep\": false} drops them",
        _ if look.asks().next().is_some() => FROM_EXPORT,
        _ => "project.reload_altium {\"keep\": false} loads Altium's version and drops the changes here; or leave it, and nothing changes",
    };
    // Also when it was only made after the version of the project that is open.
    if let (Some((_, both)), Some(here)) = (&look.sides, &mut look.here) {
        here.iter_mut().filter(|h| both.removed.contains(h)).for_each(|h| h.push_str(" (the next export removes it in Altium too)"));
    }
    let warnings: Vec<String> = look.says_otherwise(false).into_iter().chain(look.says_beside(false)).chain(damaged_exports(s)).chain(unkept).collect();
    let asks: Vec<Value> = look.asks().map(|a| if a.document { json!({"document": a.object}) } else { json!({"object": a.object, "here": a.here, "there": a.there}) }).collect();
    Ok(json!({"state": "changed", "path": link.path, "files": files, "can_keep": look.can_keep(), "both": listed(look.clashes().to_vec()), "theirs": listed(look.theirs), "here": look.here.map(listed), "asks": asks, "why": look.why, "warnings": warnings, "next": next}))
}

/// Keep where the originals were said to be. What to say when it does not last without a save.
fn keep_place(s: &Session, was: &AltiumLink) -> Option<String> {
    let kept = match (&s.project.altium, &s.altium_originals, &s.path) {
        (Some(link), Some(store), Some(file)) => link.keep_place(store, file, was),
        _ => Ok(false),
    };
    match kept {
        Ok(true) => None,
        Ok(false) => Some("save the project (project.save) to keep where its Altium files are".into()),
        Err(e) => Some(format!("where the Altium files are could not be kept on this computer ({e}): say it again once the project is opened again")),
    }
}

cmd!(PROJECT_FIND_ALTIUM, "project.find_altium", "Find Altium Originals", "Say where on this computer the Altium files are that this design was imported from, when it does not know (project.altium_changes says `missing`), as after the project was renamed, copied or opened on another computer. `source` is the .PrjPcb (or the one .SchDoc or .PcbDoc) that was imported, or the folder it is in. The files may have been changed in Altium since. Refused, and nothing is kept, when that file has another name or none of the documents is with it. Which files are the right ones is for the user to say, as others can have the same names. The place is kept for this project, on this computer only. Returns what project.altium_changes says of the files there. The Altium files are only read.", edits: false, effect: Files,
    example: json!({"source": "/path/to/design.PrjPcb"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { source: PathBuf }
        let a: A = params("project.find_altium", v)?;
        let was = s.project.altium.clone().ok_or_else(unlinked)?;
        let link = was.given(&a.source).map_err(Error::Refused)?;
        s.project.altium = Some(link);
        let mut found = match changes(s) {
            Ok(v) if v["state"] != "missing" => v,
            other => {
                s.project.altium = Some(was);
                return Err(other.map_or_else(|e| e, |v| Error::Refused(v["why"].as_str().unwrap_or_default().into())));
            }
        };
        let unkept = keep_place(s, &was);
        s.dirty |= unkept.is_some();
        let warnings: Vec<Value> = found["warnings"].as_array().cloned().unwrap_or_default().into_iter().chain(unkept.map(Value::from)).collect();
        found["warnings"] = json!(warnings);
        Ok(found)
    });

cmd!(PROJECT_RELOAD_ALTIUM, "project.reload_altium", "Load Changes From Altium", "Load the Altium files this design was imported from again, after they were changed in Altium. `keep`: true keeps the changes made here since the import and adds Altium's to them; it is refused, naming each one, when something was changed in both. When a sheet made here may be one Altium has in another place, `keep`: true keeps the sheet made here beside Altium's and `keep`: false loads Altium's version and drops it. `keep`: false otherwise drops the changes made here. It can be left out when nothing was changed here. `from_export` is only needed when this command asks for it: whether Altium's files come from the last export.altium, so that a via made here and found elsewhere there was moved and is not a second one, and a value changed here, sent, and changed again there is Altium's. project.altium_changes lists all of it first. One undo takes the load back. The Altium files are only read. Run design.check afterwards: two sets of changes that do not touch the same object can still break a rule together.", edits: true, effect: Edits,
    example: json!({"keep": true}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] keep: Option<bool>, #[serde(default)] from_export: Option<bool> }
        let a: A = params("project.reload_altium", v)?;
        let (link, files) = changed(&s.project)?;
        let unkept = crate::altium_kept::ready(s);
        let look = Look::at(&s.project, &holder(s), &link, s.altium_originals.as_deref(), a.from_export)?;
        let untouched = look.here.as_ref().is_some_and(Vec::is_empty);
        match a.keep {
            None if !untouched => {
                let what = look.here.as_ref().map_or_else(|| format!("{}, so what was changed here cannot be told", look.why.clone().unwrap_or_default()), |h| format!("changed here since the import: {}", listed(h.clone()).join("; ")));
                let keep = if look.can_keep() { "pass \"keep\": true to keep those changes, or " } else { "pass " };
                return Err(Error::Refused(format!("nothing was loaded: {what}. {keep}\"keep\": false to drop everything changed here")));
            }
            Some(true) if !look.can_keep() => {
                let what = look.why.clone().unwrap_or_else(|| format!("changed both here and in Altium: {}", listed(look.clashes().to_vec()).join("; ")));
                if look.asks().next().is_some() {
                    return Err(Error::Refused(format!("nothing was loaded: {what}. {FROM_EXPORT}")));
                }
                return Err(Error::Refused(format!("nothing was loaded, as the changes here cannot be kept: {what}. Pass \"keep\": false to load Altium's version and drop the changes here, or undo the ones named here and try again")));
            }
            _ => {}
        }
        // With nothing changed here, what is here is kept all the same: Altium's files hold it a
        // hair off, and not the fill of a new pour.
        let kept = a.keep == Some(true) || a.keep.is_none() && look.can_keep();
        let otherwise = look.says_otherwise(true).into_iter().chain(look.says_beside(true)).filter(|_| kept).collect::<Vec<_>>();
        let (theirs, here) = (listed(look.theirs), look.here.map(listed));
        let project = match look.sides {
            Some((_, both)) if kept => both.project,
            Some((sides, _)) => Project { name: s.project.name.clone(), ..sides.theirs },
            None => {
                let p = &s.project;
                Project { name: p.name.clone(), libraries: p.libraries.clone(), logo: p.logo.clone(), logo_missing: p.logo_missing, templates: p.templates.clone(), stamp: p.stamp.clone(), change_orders: p.change_orders.clone(), ..look.now.project }
            }
        };
        let top = |p: &Project| top_sheet(p).map(|t| p.sheets[t].name.clone());
        let no_top = top(&s.project).filter(|_| top(&project).is_none()).map(|name| format!("{name} was the top sheet and is not any more, so every sheet is in the netlist now: name the top sheet with sch.set_top_sheet"));
        // Of the files that were loaded until now.
        let damaged = damaged_exports(s).filter(|_| kept);
        s.swap_project(project);
        let warnings: Vec<String> = look.now.warnings.into_iter().chain(otherwise).chain(damaged).chain(no_top).chain(keep_imported(s)).chain(unkept).collect();
        Ok(json!({"files": files, "loaded": theirs, "kept": if kept { here.clone() } else { Some(vec![]) }, "dropped": if kept { Some(vec![]) } else { here }, "warnings": warnings, "info": look.now.info, "next": "design.check {} checks the result; export.altium writes the changes made here back"}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_altium::pcb::{PcbDoc, Primitive};
    use coppercraft_model::impedance::{BASIS, Source, sources};
    use coppercraft_model::pcb::{Board, Kind, PadClass, PairClass, PolygonClass, StackKind, Text, TextBox};
    use coppercraft_model::rules::{Rule, RuleKind};
    use serde_json::{Value, json};
    use std::path::{Path, PathBuf};

    mod again;
    mod comments;
    mod copies;
    mod frames;
    mod folders;

    /// A design in Altium files under a folder of its own, and a session that keeps copies there.
    struct Bench {
        root: PathBuf,
        prj: PathBuf,
    }

    impl Bench {
        fn new(name: &str) -> Bench {
            let root = std::env::temp_dir().join(format!("coppercraft-altium-reload-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let mut s = crate::session();
            s.run("project.new", json!({"name": "L"})).unwrap();
            s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
            for (k, r) in ["R1", "R2", "R3"].iter().enumerate() {
                s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{}mil", 1000 * (k + 1)), "1000mil"], "designator": r})).unwrap();
            }
            s.run("pcb.board.add", json!({"name": "Board"})).unwrap();
            s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "40mm"]})).unwrap();
            s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
            for (k, r) in ["R1", "R2", "R3"].iter().enumerate() {
                s.run("pcb.component.place", json!({"board": 0, "designator": r, "at": [format!("{}mm", 10 * (k + 1)), "10mm"]})).unwrap();
            }
            for k in 0..4 {
                s.run("pcb.place.via", json!({"board": 0, "at": [format!("{}mm", 10 + 5 * k), "30mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
            }
            let prj = root.join("altium/L.PrjPcb");
            s.run("export.altium", json!({"dir": root.join("altium")})).unwrap();
            Bench { root, prj }
        }

        fn session(&self) -> Session {
            let mut s = crate::session();
            s.altium_originals = Some(self.root.join("store"));
            s
        }

        /// The design as someone opens it here, saved and opened again.
        fn open(&self) -> Session {
            let mut s = self.session();
            s.run("project.import_altium", json!({"path": self.prj})).unwrap();
            let file = self.root.join("cc/L.ccprj");
            s.run("project.save", json!({"path": file, "overwrite": true})).unwrap();
            let mut s = self.session();
            s.run("project.open", json!({"path": file})).unwrap();
            s
        }

        /// Write the design as Altium files and put them where Altium's are.
        fn to_altium(&self, s: &mut Session, new_files: bool) {
            let out = self.root.join("out");
            s.run("export.altium", json!({"dir": out, "new_files": new_files})).unwrap();
            for f in std::fs::read_dir(&out).unwrap().flatten() {
                std::fs::copy(f.path(), self.prj.with_file_name(f.file_name())).unwrap();
            }
            std::fs::remove_dir_all(out).unwrap();
        }

        /// Change the files as Altium would.
        fn in_altium(&self, edit: impl FnOnce(&mut Session)) {
            let mut s = crate::session();
            s.run("project.import_altium", json!({"path": self.prj})).unwrap();
            edit(&mut s);
            let out = self.root.join("edited");
            s.run("export.altium", json!({"dir": out})).unwrap();
            for f in std::fs::read_dir(&out).unwrap().flatten() {
                std::fs::copy(f.path(), self.prj.with_file_name(f.file_name())).unwrap();
            }
            std::fs::remove_dir_all(out).unwrap();
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn place(s: &mut Session, r: &str, x: &str, y: &str) {
        s.run("pcb.component.place", json!({"board": 0, "designator": r, "at": [x, y]})).unwrap();
    }

    fn at(s: &Session, r: &str) -> (i64, i64) {
        let c = s.project.boards[0].components.iter().find(|c| c.designator == r).unwrap();
        (c.placement.at.x / 1_000_000, c.placement.at.y / 1_000_000)
    }

    fn vias(s: &Session) -> usize {
        s.project.boards[0].items.iter().filter(|i| matches!(i.kind, Kind::Via(_))).count()
    }

    fn delete_via(s: &mut Session, n: usize) {
        let id = s.project.boards[0].items.iter().filter(|i| matches!(i.kind, Kind::Via(_))).nth(n).unwrap().id;
        s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": id}]})).unwrap();
    }

    fn changes(s: &mut Session) -> Value {
        s.run("project.altium_changes", json!({})).unwrap()
    }

    fn same_files(a: &Path, b: &Path) -> bool {
        ["L.PrjPcb", "Main.SchDoc", "Board.PcbDoc"].iter().all(|f| std::fs::read(a.join(f)).unwrap() == std::fs::read(b.join(f)).unwrap())
    }

    /// Opened and saved here, with nothing edited, nothing was changed here: Altium's version loads
    /// without a question.
    #[test]
    fn an_untouched_design_just_loads() {
        let b = Bench::new("plain");
        let mut s = b.open();
        assert_eq!(changes(&mut s)["state"], "same");
        let e = s.run("project.reload_altium", json!({})).unwrap_err().to_string();
        assert!(e.contains("nothing to load"), "{e}");
        // A via gone from the front moves the record of every via after it.
        b.in_altium(|s| {
            delete_via(s, 0);
            place(s, "R2", "25mm", "10mm");
        });
        let r = changes(&mut s);
        assert_eq!((&r["state"], &r["here"], &r["both"]), (&json!("changed"), &json!([]), &json!([])), "{r}");
        let theirs = r["theirs"].as_array().unwrap();
        assert!(theirs.len() == 2 && theirs[0].as_str().unwrap().starts_with("R2 moved") && theirs[1].as_str().unwrap().contains("via"), "{r}");
        s.run("project.reload_altium", json!({})).unwrap();
        assert_eq!((at(&s, "R2"), vias(&s)), ((25, 10), 3));
        assert_eq!(changes(&mut s)["state"], "same");
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!((at(&s, "R2"), vias(&s)), ((20, 10), 4));
        assert_eq!(changes(&mut s)["state"], "changed");
    }

    /// Changes on both sides that do not meet are both kept, go back to Altium's files, and can be
    /// followed by another round.
    #[test]
    fn both_sets_of_changes_are_kept() {
        let b = Bench::new("keep");
        let mut s = b.open();
        place(&mut s, "R1", "10mm", "20mm");
        s.run("sch.parameters.apply", json!({"changes": [{"designator": "R1", "name": "Tolerance", "value": "1%"}]})).unwrap();
        delete_via(&mut s, 3);
        b.in_altium(|s| {
            delete_via(s, 0);
            place(s, "R2", "25mm", "10mm");
            s.run("pcb.place.via", json!({"board": 0, "at": ["50mm", "30mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        });
        let r = changes(&mut s);
        assert_eq!((&r["can_keep"], &r["both"]), (&json!(true), &json!([])), "{r}");
        assert!(r["here"].as_array().unwrap().iter().any(|x| x.as_str().unwrap().starts_with("R1 moved")), "{r}");
        let e = s.run("project.reload_altium", json!({})).unwrap_err().to_string();
        assert!(e.contains("R1 moved") && e.contains("\"keep\": true"), "{e}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        assert_eq!((at(&s, "R1"), at(&s, "R2"), vias(&s)), ((10, 20), (25, 10), 3));
        let r = changes(&mut s);
        assert_eq!(r["state"], "same", "{r}");

        // Written back, the files hold both, and only what was changed here differs from Altium's.
        let out = b.root.join("out");
        let w = s.run("export.altium", json!({"dir": out})).unwrap();
        assert_eq!(w["deleted"], json!({"Vias6": 1}), "{w}");
        let mut t = crate::session();
        t.run("project.import_altium", json!({"path": out.join("L.PrjPcb")})).unwrap();
        assert_eq!((at(&t, "R1"), at(&t, "R2"), vias(&t)), ((10, 20), (25, 10), 3));

        // Another round: what was kept is still known as changed here.
        b.in_altium(|s| place(s, "R3", "35mm", "10mm"));
        let r = changes(&mut s);
        assert!(r["here"].as_array().unwrap().iter().any(|x| x.as_str().unwrap().starts_with("R1 moved")) && r["theirs"].as_array().unwrap().len() == 1, "{r}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        assert_eq!((at(&s, "R1"), at(&s, "R2"), at(&s, "R3")), ((10, 20), (25, 10), (35, 10)));
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    type Classes = (Vec<PadClass>, Vec<PolygonClass>, Vec<PairClass>);

    fn classes(b: &Board) -> Classes {
        (b.pad_classes.clone(), b.polygon_classes.clone(), b.pair_classes.clone())
    }

    /// Give Altium's files a pour, a pad, a polygon and a pair class, and a rule for each class.
    fn in_classes(b: &Bench) {
        b.in_altium(|s| {
            s.run("pcb.pour.add", json!({"board": 0, "layer": "top", "points": [["5mm", "5mm"], ["55mm", "5mm"], ["55mm", "35mm"], ["5mm", "35mm"]]})).unwrap();
            let id = s.project.boards[0].items.iter().find(|i| matches!(i.kind, Kind::Pour(_))).unwrap().id;
            s.run("pcb.pour.set", json!({"board": 0, "id": id, "name": "rim"})).unwrap();
            let b = &mut *s.project.boards[0];
            b.pad_classes = vec![PadClass { name: "Hot".into(), pads: names(&["R1-1", "R2-1"]) }];
            b.polygon_classes = vec![PolygonClass { name: "ToEdge".into(), polygons: names(&["rim"]) }];
            b.pair_classes = vec![PairClass { name: "USB".into(), pairs: names(&["D"]) }];
            for (n, scope) in SCOPES.into_iter().enumerate() {
                let mut r = Rule::new(RuleKind::Clearance, scope, n as i64 + 1);
                r.set_scope1(scope);
                b.rules.push(r);
            }
            // Written as new files: pair classes do not go into a file that is there.
            s.project.altium = None;
        });
    }

    const SCOPES: [&str; 3] = ["InPadClass('Hot')", "InPolygonClass('ToEdge')", "InDifferentialPairClass('USB')"];

    /// The design as an import from before those classes were read has it.
    fn older(b: &Bench) -> Session {
        let mut s = b.open();
        let b = &mut *s.project.boards[0];
        assert!(!b.pad_classes.is_empty() && !b.polygon_classes.is_empty() && !b.pair_classes.is_empty());
        (b.pad_classes, b.polygon_classes, b.pair_classes) = Default::default();
        s
    }

    /// Exported over Altium's files with no reload first, it leaves the classes in them, their
    /// members under the names used here, and the rules for them.
    #[test]
    fn classes_an_older_import_did_not_read_stay_in_the_files() {
        let b = Bench::new("classes-out");
        in_classes(&b);
        let exported = |s: &mut Session, name: &str| {
            let out = b.root.join(name);
            s.run("export.altium", json!({"dir": out})).unwrap();
            let mut back = crate::session();
            back.run("project.import_altium", json!({"path": out.join("L.PrjPcb")})).unwrap();
            let b = &back.project.boards[0];
            for scope in SCOPES {
                assert!(b.rules.iter().any(|r| r.get("SCOPE1EXPRESSION").as_deref() == Some(scope)), "{scope} is gone");
            }
            classes(b)
        };
        let was = classes(&b.open().project.boards[0]);
        let mut s = older(&b);
        assert_eq!(exported(&mut s, "same"), was);
        assert!(same_files(&b.root.join("same"), &b.root.join("altium")));
        place(&mut s, "R2", "25mm", "10mm");
        assert_eq!(exported(&mut s, "moved"), was);
        s.run("pcb.component.set", json!({"board": 0, "designator": "R1", "new_designator": "R9"})).unwrap();
        let id = s.project.boards[0].items.iter().find(|i| matches!(i.kind, Kind::Pour(_))).unwrap().id;
        s.run("pcb.pour.set", json!({"board": 0, "id": id, "name": "edge"})).unwrap();
        let (pads, polygons, pairs) = exported(&mut s, "renamed");
        assert_eq!((&pads[0].pads, &polygons[0].polygons, pairs), (&names(&["R9-1", "R2-1"]), &names(&["edge"]), was.2));
    }

    /// A design imported before pad, polygon and pair classes were read has none, while the files
    /// read now give some: that is no change on either side. Loading a real change brings them in,
    /// their members under the names used here.
    #[test]
    fn classes_an_older_import_did_not_read_are_no_change() {
        let b = Bench::new("classes");
        in_classes(&b);
        let old = || older(&b);
        let (mut plain, mut renamed, mut fresh) = (old(), old(), b.open());
        renamed.run("pcb.component.set", json!({"board": 0, "designator": "R1", "new_designator": "R9"})).unwrap();
        let was = classes(&fresh.project.boards[0]);
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        let want = changes(&mut fresh);
        let r = changes(&mut plain);
        assert_eq!((&r["here"], &r["both"], &r["theirs"]), (&json!([]), &json!([]), &want["theirs"]), "{r}");
        assert!(!r["theirs"].to_string().contains("class"), "{r}");
        plain.run("project.reload_altium", json!({})).unwrap();
        assert_eq!((at(&plain, "R2"), classes(&plain.project.boards[0])), ((25, 10), was));

        let r = changes(&mut renamed);
        assert!(r["can_keep"] == true && !r["here"].to_string().contains("USB") && !r["here"].to_string().contains("ToEdge"), "{r}");
        renamed.run("project.reload_altium", json!({"keep": true})).unwrap();
        let now = &renamed.project.boards[0];
        assert_eq!((now.pad_classes[0].pads.clone(), now.polygon_classes[0].polygons.clone()), (names(&["R9-1", "R2-1"]), names(&["rim"])));
        assert_eq!(at(&renamed, "R2"), (25, 10));

        // A class changed in Altium itself is told of, and taken in.
        let mut s = old();
        b.in_altium(|s| s.project.boards[0].pad_classes[0].pads.push("R3-2".into()));
        let r = changes(&mut s);
        assert!(r["here"] == json!([]) && r["theirs"].to_string().contains("Hot"), "{r}");
        s.run("project.reload_altium", json!({})).unwrap();
        assert_eq!(s.project.boards[0].pad_classes[0].pads, ["R1-1", "R2-1", "R3-2"]);
    }

    /// The revision that tells documents of one name apart reads all else as the one before it: a
    /// design of that one still takes in Altium's changes, unless its project has such documents.
    #[test]
    fn a_design_of_the_revision_before_still_takes_changes_in() {
        let older = |s: &mut Session| {
            s.project.sheets.iter_mut().for_each(|x| x.imported = 2);
            s.project.boards.iter_mut().for_each(|x| x.imported = 9);
        };
        let b = Bench::new("older");
        let mut s = b.open();
        older(&mut s);
        place(&mut s, "R1", "10mm", "20mm");
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        let r = changes(&mut s);
        assert_eq!((&r["can_keep"], r["here"].as_array().map(Vec::len), r["theirs"].as_array().map(Vec::len)), (&json!(true), Some(1), Some(1)), "{r}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        assert_eq!((at(&s, "R1"), at(&s, "R2")), ((10, 20), (25, 10)));
        assert_eq!(changes(&mut s)["state"], "same");

        let mut prj = "[Design]\r\nVersion=1.0\r\n".to_string();
        for (k, (dir, file)) in [("A", "Main.SchDoc"), ("A", "Board.PcbDoc"), ("B", "Main.SchDoc")].into_iter().enumerate() {
            let to = b.prj.with_file_name(dir);
            std::fs::create_dir_all(&to).unwrap();
            std::fs::copy(b.prj.with_file_name(file), to.join(file)).unwrap();
            prj += &format!("\r\n[Document{}]\r\nDocumentPath={dir}\\{file}\r\n", k + 1);
        }
        std::fs::write(&b.prj, prj).unwrap();
        let mut s = b.session();
        s.run("project.import_altium", json!({"path": b.prj})).unwrap();
        s.project.sheets.iter_mut().for_each(|x| x.file = "Main.SchDoc".into());
        older(&mut s);
        let mut t = crate::session();
        t.run("project.import_altium", json!({"path": b.prj})).unwrap();
        place(&mut t, "R3", "35mm", "10mm");
        t.run("export.altium", json!({"dir": b.root.join("moved")})).unwrap();
        std::fs::copy(b.root.join("moved/A/Board.PcbDoc"), b.root.join("altium/A/Board.PcbDoc")).unwrap();
        let r = changes(&mut s);
        let why = r["why"].as_str().unwrap_or_default();
        assert!(r["can_keep"] == false && why.contains("more than one document called Main.SchDoc") && why.contains("import it again"), "{r}");
    }

    /// Before revision 11 a part of a repeated sheet had its name on the sheet. A design read so
    /// cannot tell a new name from that one; without repeated sheets nothing was read otherwise.
    #[test]
    fn an_older_import_of_repeated_sheets_is_to_be_imported_again() {
        let b = Bench::new("one-of-each");
        let mut s = b.open();
        s.project.boards[0].imported = 10;
        place(&mut s, "R1", "10mm", "20mm");
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        assert_eq!((at(&s, "R1"), at(&s, "R2")), ((10, 20), (25, 10)));

        let b = Bench::new("repeated");
        let mut s = crate::session();
        s.run("project.new", json!({"name": "L"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Child"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", "5000mil"], "name": "Repeat(Ch, 1, 2)", "file": "Child", "entries": []})).unwrap();
        s.run("pcb.board.add", json!({"name": "Board"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "40mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        std::fs::remove_dir_all(b.root.join("altium")).unwrap();
        s.run("export.altium", json!({"dir": b.root.join("altium")})).unwrap();
        let (mut now, mut older) = (b.open(), b.open());
        let names: Vec<String> = now.project.boards[0].components.iter().map(|c| c.designator.clone()).collect();
        assert!(names.len() == 2 && names.iter().all(|n| n != "R1") && names[0] != names[1], "{names:?}");
        older.project.boards[0].imported = 10;
        older.project.boards[0].components.iter_mut().for_each(|c| c.designator = "R1".into());
        b.in_altium(|s| place(s, &names[1], "25mm", "10mm"));
        let r = changes(&mut now);
        assert!(r["can_keep"] == true && r["here"] == json!([]), "{r}");
        let r = changes(&mut older);
        let why = r["why"].as_str().unwrap_or_default();
        assert!(r["can_keep"] == false && why.contains("repeated sheets") && why.contains("(R1)") && why.contains("import it again"), "{r}");
    }

    /// A design imported before the islands of polygons were read lacks them, which is no change that
    /// anybody made: a change to the pour here and one made in Altium are both kept, and they come in.
    #[test]
    fn islands_that_were_not_read_are_no_change() {
        let b = Bench::new("islands");
        let mut s = b.open();
        s.run("pcb.pour.add", json!({"board": 0, "layer": "bottom", "points": [["1mm", "1mm"], ["59mm", "1mm"], ["59mm", "39mm"], ["1mm", "39mm"]]})).unwrap();
        b.to_altium(&mut s, true);
        let file = b.prj.with_file_name("Board.PcbDoc");
        let mut doc = PcbDoc::read(&file).unwrap();
        doc.polygons_mut()[0].set("AREATHRESHOLD", "250000000000.000000");
        doc.to_compound().write(&file).unwrap();
        let settings = |s: &mut Session| s.project.boards[0].items.iter_mut().find_map(|i| if let Kind::Pour(p) = &mut i.kind { Some((p.name.clone(), p.settings.min_island.take())) } else { None }).unwrap();
        let older = || {
            let mut s = b.open();
            assert_eq!(settings(&mut s).1, Some(1_612_900_000_000));
            s.project.boards[0].imported = coppercraft_altium_import::ISLANDS_REV - 1;
            s
        };
        let (mut plain, mut named) = (older(), older());
        let id = named.project.boards[0].items.iter().find(|i| matches!(i.kind, Kind::Pour(_))).unwrap().id.0;
        named.run("pcb.pour.set", json!({"board": 0, "id": id, "name": "rim"})).unwrap();
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        for (s, here, name) in [(&mut plain, 0, None), (&mut named, 1, Some("rim"))] {
            let r = changes(s);
            assert_eq!((&r["can_keep"], r["here"].as_array().map(Vec::len), r["theirs"].as_array().map(Vec::len)), (&json!(true), Some(here), Some(1)), "{r:#}");
            s.run("project.reload_altium", json!({"keep": true})).unwrap();
            assert_eq!(at(s, "R2"), (25, 10));
            let (now, least) = settings(s);
            assert!(least == Some(1_612_900_000_000) && name.is_none_or(|n| n == now), "{now} {least:?}");
        }
    }

    /// A design imported before tracks with settings of their own were noted gets them, and that is
    /// no change that anybody made.
    #[test]
    fn tracks_with_settings_of_their_own_come_in() {
        let b = Bench::new("own-settings");
        let mut s = b.open();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", "35mm"], ["15mm", "35mm"]], "width": "0.25mm"})).unwrap();
        b.to_altium(&mut s, false);
        let file = b.prj.with_file_name("Board.PcbDoc");
        let mut doc = PcbDoc::read(&file).unwrap();
        let t = doc.tracks_mut().iter_mut().find(|t| t.component().is_none() && t.layer_id() == 1).unwrap();
        t.set_flags(t.flags() & !4);
        doc.to_compound().write(&file).unwrap();
        let mut s = b.open();
        let own = s.project.boards[0].own_settings.clone();
        assert_eq!(own.len(), 1);
        s.project.boards[0].own_settings.clear();
        s.project.boards[0].imported = coppercraft_altium_import::OWN_REV - 1;
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        let r = changes(&mut s);
        assert_eq!((&r["can_keep"], &r["here"]), (&json!(true), &json!([])), "{r:#}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        assert_eq!((at(&s, "R2"), &s.project.boards[0].own_settings), ((25, 10), &own));
    }

    /// Before revision 13 a pad was read at its own place, not where its copper is. Only the files
    /// tell, so the kept copy of them is asked.
    #[test]
    fn an_older_import_with_pads_off_their_centre_is_to_be_imported_again() {
        let b = Bench::new("pad-offset");
        let file = b.prj.with_file_name("Board.PcbDoc");
        let mut doc = PcbDoc::read(&file).unwrap();
        assert!(doc.pads_mut()[0].patch_size_shape(275, &100_000i32.to_le_bytes().repeat(32)));
        doc.to_compound().write(&file).unwrap();
        let (mut now, mut older) = (b.open(), b.open());
        older.project.boards[0].imported = 12;
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        let r = changes(&mut now);
        assert!(r["can_keep"] == true && r["here"] == json!([]), "{r}");
        let r = changes(&mut older);
        let why = r["why"].as_str().unwrap_or_default();
        assert!(r["can_keep"] == false && why.contains("wrong place on Board") && why.contains("import it again"), "{r}");
    }

    /// One part moved on both sides is named and never merged; dropping the changes here gives
    /// Altium's files.
    #[test]
    fn a_clash_is_refused_by_name() {
        let b = Bench::new("clash");
        let mut s = b.open();
        place(&mut s, "R1", "10mm", "20mm");
        place(&mut s, "R3", "30mm", "20mm");
        b.in_altium(|s| place(s, "R1", "15mm", "10mm"));
        let r = changes(&mut s);
        let both = r["both"].as_array().unwrap();
        assert!(r["can_keep"] == false && both.len() == 1 && both[0].as_str().unwrap().contains("R1"), "{r}");
        let e = s.run("project.reload_altium", json!({"keep": true})).unwrap_err().to_string();
        assert!(e.contains("R1") && !e.contains("R3") && e.contains("\"keep\": false"), "{e}");
        assert_eq!(at(&s, "R1"), (10, 20));
        s.run("project.reload_altium", json!({"keep": false})).unwrap();
        assert_eq!((at(&s, "R1"), at(&s, "R3")), ((15, 10), (30, 10)));
        s.run("export.altium", json!({"dir": b.root.join("out")})).unwrap();
        assert!(same_files(&b.root.join("out"), &b.root.join("altium")));
    }

    /// With no copy of the files as imported, what changed here is not known, and nothing is guessed.
    #[test]
    fn without_a_copy_nothing_is_kept_by_guess() {
        let b = Bench::new("nocopy");
        let mut s = b.open();
        s.altium_originals = None;
        b.in_altium(|s| place(s, "R1", "15mm", "10mm"));
        let r = changes(&mut s);
        assert!(r["here"].is_null() && r["can_keep"] == false && r["why"].as_str().unwrap().contains("no copy"), "{r}");
        for a in [json!({}), json!({"keep": true})] {
            let e = s.run("project.reload_altium", a).unwrap_err().to_string();
            assert!(e.contains("no copy") && e.contains("\"keep\": false"), "{e}");
        }
        s.run("project.reload_altium", json!({"keep": false})).unwrap();
        assert_eq!(at(&s, "R1"), (15, 10));

        std::fs::remove_file(b.prj.with_file_name("Main.SchDoc")).unwrap();
        let r = changes(&mut s);
        assert!(r["state"] == "missing" && r["why"].as_str().unwrap().contains("Main.SchDoc"), "{r}");
        let mut none = crate::session();
        assert_eq!(changes(&mut none)["state"], "none");
    }

    /// A copy that cannot be written is told of by whatever would have made it, and nothing else fails.
    #[test]
    fn a_copy_that_cannot_be_written_is_said() {
        let b = Bench::new("full");
        std::fs::write(b.root.join("store"), "").unwrap();
        let mut s = b.session();
        let said = |r: &Value| r["warnings"].as_array().unwrap().iter().filter(|w| w.as_str().unwrap().contains("no copy of the Altium files")).count();
        assert_eq!(said(&s.run("project.import_altium", json!({"path": b.prj})).unwrap()), 1);
        assert_eq!(said(&changes(&mut s)), 1);
        b.in_altium(|s| place(s, "R1", "15mm", "10mm"));
        assert_eq!(said(&s.run("project.reload_altium", json!({"keep": false})).unwrap()), 1);
        std::fs::remove_file(b.root.join("store")).unwrap();
        assert_eq!(said(&changes(&mut s)), 0);
        b.in_altium(|s| place(s, "R1", "25mm", "20mm"));
        assert_eq!(changes(&mut s)["here"], json!([]));
    }

    /// Each kind of edit on its own counts as a change here: it is named, the plain load asks, and
    /// `keep` keeps it. Some have no line in a comparison of two designs.
    #[test]
    fn no_edit_is_lost_without_a_word() {
        let edits = [
            ("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": "50R"})),
            ("pcb.stackup", json!({"board": 0, "finish": "ENIG", "mask": "black"})),
            ("pcb.board.options", json!({"board": 0, "origin": ["5mm", "5mm"]})),
            ("pcb.place.drill_table", json!({"board": 0, "at": ["40mm", "30mm"]})),
            ("sch.guide.add", json!({"sheet": 0, "axis": "x", "at": "1000mil"})),
            ("sch.harness.type", json!({"name": "SPI", "signals": ["SCK", "MOSI"]})),
            ("sch.sheet.set", json!({"sheet": 0, "size": "A3"})),
        ];
        let b = Bench::new("words");
        let mut open: Vec<(Session, &str)> = vec![];
        for (id, v) in edits {
            let mut s = b.open();
            s.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"));
            open.push((s, id));
        }
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        let mut lost = vec![];
        for (mut s, id) in open {
            let mine = s.project.clone();
            let r = changes(&mut s);
            if r["here"].as_array().is_none_or(Vec::is_empty) || s.run("project.reload_altium", json!({})).is_ok() {
                lost.push(id);
                continue;
            }
            let r = s.run("project.reload_altium", json!({"keep": true})).unwrap_or_else(|e| panic!("{id}: {e}"));
            assert!(!r["kept"].as_array().unwrap().is_empty() && r["dropped"] == json!([]), "{id}: {r}");
            let (p, q) = (&s.project, &mine);
            let (x, y) = (&p.boards[0], &q.boards[0]);
            let same = (&x.impedance, &x.fab, &x.options, &x.tables) == (&y.impedance, &y.fab, &y.options, &y.tables) && (&p.sheets[0].guides, p.sheets[0].size, &p.harness_types) == (&q.sheets[0].guides, q.sheets[0].size, &q.harness_types);
            assert!(same && at(&s, "R2") == (25, 10), "{id}");
        }
        assert_eq!(lost, [""; 0]);
    }

    const ALTIUM_ID: &str = "{BDEF7C71-D2E7-4D47-A912-49F6A8C457FD}";

    /// Rule `Z` of a design, and where its size comes from on each signal layer.
    fn impedance(s: &Session) -> (Rule, Vec<Source>) {
        let b = &s.project.boards[0];
        let z = b.rules.iter().find(|r| r.name() == "Z").unwrap();
        (z.clone(), sources(z, &b.stack, &b.impedance).into_iter().map(|x| x.1).collect())
    }

    /// The board between the two layers made thicker.
    fn thicken(s: &mut Session) {
        let core = s.project.boards[0].stack.layers.iter().find(|l| l.kind == StackKind::Dielectric).unwrap().name.clone();
        s.run("pcb.stackup.layer", json!({"board": 0, "layer": core, "thickness": "0.5mm"})).unwrap();
    }

    /// What Altium worked the sizes of a rule out for is a note of ours. It is no change in Altium
    /// or here that a design imported before the note was kept has none, nor that it follows the
    /// stack; and it goes with Altium's sizes.
    #[test]
    fn our_note_on_impedance_rules_is_no_change() {
        let b = Bench::new("impedance");
        b.in_altium(|s| {
            s.run("rules.set", json!({"name": "Z", "kind": "Width", "scope1": "All", "priority": 1, "values": {"MINLIMIT": "0.1mm", "MAXLIMIT": "0.1mm", "PREFEREDWIDTH": "0.1mm"}})).unwrap();
        });
        let file = b.prj.with_file_name("Board.PcbDoc");
        let mut doc = PcbDoc::read(&file).unwrap();
        for (k, v) in [("ID", ALTIUM_ID), ("NAME", "50R"), ("IMPEDANCE", "50.000000"), ("ISDIFFPAIR", "FALSE")] {
            doc.board_records_mut()[0].set(&format!("V9_IMPEDANCEPROFILE0_{k}"), v);
        }
        let z = doc.rules_mut().iter_mut().find(|r| r.get("NAME").as_deref() == Some("Z")).unwrap();
        for (k, v) in [("IMPEDANCEPROFILEDRIVEN", "TRUE"), ("IMPEDANCEPROFILEID", ALTIUM_ID), ("IMPEDANCEPROFILEVALUE", "50.000000")] {
            z.set(k, v);
        }
        doc.to_compound().write(&file).unwrap();
        let files = ["L.PrjPcb", "Main.SchDoc", "Board.PcbDoc"].map(|f| (b.prj.with_file_name(f), std::fs::read(b.prj.with_file_name(f)).unwrap()));

        type Edit = fn(&mut Session);
        let wider: Edit = |s| { s.run("rules.set", json!({"name": "Z", "values": {"MAXLIMIT": "0.2mm"}})).unwrap(); };
        let cases: [(&str, Edit, Edit); 4] = [
            ("nothing about it", |s| place(s, "R1", "10mm", "20mm"), |_| {}),
            ("the rule in Altium", |s| place(s, "R1", "10mm", "20mm"), wider),
            ("the stack here", thicken, |_| {}),
            ("the stack in Altium", |s| place(s, "R1", "10mm", "20mm"), thicken),
        ];
        for known in [true, false] {
            for (what, here, there) in cases {
                files.iter().for_each(|(f, bytes)| std::fs::write(f, bytes).unwrap());
                let mut s = b.open();
                let note = impedance(&s).0.get(BASIS).unwrap().to_string();
                if !known {
                    s.project.boards[0].rules.iter_mut().for_each(|r| r.remove(BASIS));
                }
                here(&mut s);
                b.in_altium(|s| {
                    place(s, "R2", "25mm", "10mm");
                    there(s);
                });
                let r = changes(&mut s);
                let rules = |k: &str| r[k].as_array().unwrap().iter().filter(|x| x.as_str().unwrap().contains("rule")).count();
                assert_eq!((rules("theirs"), rules("here")), (usize::from(what == "the rule in Altium"), 0), "{what} {known}: {r:#}");
                assert_eq!((&r["can_keep"], &r["both"]), (&json!(true), &json!([])), "{what} {known}: {r:#}");
                s.run("project.reload_altium", json!({"keep": true})).unwrap();
                assert_eq!(at(&s, "R2"), (25, 10));
                let (z, from) = impedance(&s);
                assert_eq!(z.length("MAXLIMIT").unwrap().0, if what == "the rule in Altium" { 200_000 } else { 100_000 });
                // Only a stack changed here is another one than Altium's sizes are for.
                assert_eq!(z.get(BASIS) == Some(&note), what != "the stack in Altium", "{what} {known}");
                assert_eq!(from.iter().all(|x| *x == Source::Altium), what != "the stack here", "{what} {known}: {from:?}");
            }
        }
    }

    /// An Altium board can have two nets of one name. Here they are one once the design was saved
    /// and opened, which is no change that anybody made.
    #[test]
    fn two_nets_of_one_name_are_no_change() {
        let b = Bench::new("nets");
        b.in_altium(|s| {
            let nets = &mut s.project.boards[0].nets;
            nets.extend(["TWICE", "TWICE"].map(|n| coppercraft_model::pcb::Net { name: n.into() }));
            let second = coppercraft_model::pcb::NetId(nets.len() as u32 - 1);
            s.run("pcb.place.via", json!({"board": 0, "at": ["50mm", "20mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
            let via = s.project.boards[0].items.iter_mut().rfind(|i| matches!(i.kind, Kind::Via(_))).unwrap();
            via.net = Some(second);
        });
        let mut s = b.open();
        assert_eq!(s.project.boards[0].nets.iter().filter(|n| n.name == "TWICE").count(), 2);
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        let r = changes(&mut s);
        assert_eq!((&r["here"], r["theirs"].as_array().unwrap().len()), (&json!([]), 1), "{r:#}");
        s.run("project.reload_altium", json!({})).unwrap();
        assert_eq!((vias(&s), at(&s, "R2")), (5, (25, 10)));
    }

    /// A design imported before part heights were read has none, which is no change that anybody
    /// made. A height set in Altium comes in.
    #[test]
    fn a_height_that_was_not_read_is_no_change() {
        use coppercraft_model::pcb::COMPONENT_HEIGHT;
        let b = Bench::new("heights");
        let mut s = b.open();
        for c in &mut s.project.boards[0].components {
            c.params.retain(|p| p.name != COMPONENT_HEIGHT);
        }
        place(&mut s, "R1", "10mm", "20mm");
        b.in_altium(|s| {
            let c = s.project.boards[0].components.iter_mut().find(|c| c.designator == "R2").unwrap();
            c.params.iter_mut().find(|p| p.name == COMPONENT_HEIGHT).unwrap().value = "55mil".into();
            place(s, "R1", "10mm", "20mm");
            place(s, "R3", "30mm", "20mm");
        });
        let r = changes(&mut s);
        assert!(r["can_keep"] == true && !r.to_string().contains(&format!("{COMPONENT_HEIGHT} removed")), "{r:#}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        let part = |d: &str| s.project.boards[0].components.iter().find(|c| c.designator == d).unwrap().clone();
        let height = |d: &str| coppercraft_model::param(&part(d).params, COMPONENT_HEIGHT).unwrap_or("none").to_string();
        assert_eq!((height("R1"), height("R2"), at(&s, "R1"), at(&s, "R3")), ("0mil".into(), "55mil".into(), (10, 20), (30, 20)));
    }

    /// Every text of the boards, those in footprints too.
    fn each_text(s: &mut Session, mut f: impl FnMut(&mut Text)) {
        for b in &mut s.project.boards {
            let b = &mut **b;
            let free = b.items.iter_mut().map(|i| &mut **i);
            for i in free.chain(b.components.iter_mut().flat_map(|c| c.footprint.items.iter_mut())) {
                if let Kind::Text(t) = &mut i.kind {
                    f(t);
                }
            }
        }
    }

    /// A design imported before the boxes of texts were read has none, which is no change that
    /// anybody made, on the board or in a part. A text changed here still is one.
    #[test]
    fn a_text_box_that_was_not_read_is_no_change() {
        let b = Bench::new("boxes");
        let mut s = b.open();
        for (x, t) in [("2mm", "REV A"), ("20mm", "REV B")] {
            s.run("pcb.place.text", json!({"board": 0, "at": [x, "2mm"], "text": t, "layer": "top_silk", "height": "1mm"})).unwrap();
        }
        let a_box = Some(TextBox { width: 12_700_000, height: 2_540_000, justify: 3 });
        each_text(&mut s, |t| t.text_box = a_box);
        b.to_altium(&mut s, true);
        let older = || {
            let mut s = b.open();
            let (mut free, mut parts) = (0, 0);
            each_text(&mut s, |t| {
                assert_eq!(t.text_box.take(), a_box, "{}", t.text);
                *(if t.text.starts_with("REV") { &mut free } else { &mut parts }) += 1;
            });
            assert!(free == 2 && parts > 0, "{free} {parts}");
            s
        };
        let (mut plain, mut part, mut text, mut clash) = (older(), older(), older(), older());
        let retext = |s: &mut Session, from: &str, to: &str| each_text(s, |t| if t.text == from { t.text = to.into() });
        let in_r1 = |s: &mut Session| {
            let c = s.project.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap();
            let t = c.footprint.items.iter_mut().find_map(|i| if let Kind::Text(t) = &mut i.kind { Some(t) } else { None }).unwrap();
            t.height += 100_000;
        };
        in_r1(&mut part);
        retext(&mut text, "REV B", "REV D");
        retext(&mut clash, "REV A", "REV E");
        b.in_altium(|s| {
            place(s, "R2", "25mm", "10mm");
            retext(s, "REV A", "REV C");
        });

        let r = changes(&mut plain);
        assert_eq!((&r["here"], &r["both"], r["theirs"].as_array().unwrap().len()), (&json!([]), &json!([]), 2), "{r:#}");
        plain.run("project.reload_altium", json!({})).unwrap();
        for (s, what) in [(&mut part, "R1"), (&mut text, "REV D")] {
            let r = changes(s);
            let here = r["here"].as_array().unwrap();
            assert!(r["can_keep"] == true && here.len() == 1 && here[0].as_str().unwrap().contains(what), "{r:#}");
            s.run("project.reload_altium", json!({"keep": true})).unwrap();
        }
        for (s, want) in [(&mut plain, ["REV C", "REV B"]), (&mut part, ["REV C", "REV B"]), (&mut text, ["REV C", "REV D"])] {
            assert_eq!(at(s, "R2"), (25, 10));
            let mut free = vec![];
            each_text(s, |t| {
                assert_eq!(t.text_box, a_box, "{}", t.text);
                free.extend(Some(t.text.clone()).filter(|t| t.starts_with("REV")));
            });
            assert_eq!(free, want);
        }
        let r = changes(&mut clash);
        assert!(r["can_keep"] == false && r["both"].as_array().unwrap().len() == 1, "{r:#}");
        clash.run("project.reload_altium", json!({"keep": true})).unwrap_err();
    }

    /// The way between the two programs: what is made here goes to Altium and comes back. It is one
    /// object, not two.
    #[test]
    fn what_came_back_from_altium_is_not_doubled() {
        loop_through_altium("loop", false);
    }

    /// The same when the files that come back were written afresh, so the new part is on the sheet there too.
    #[test]
    fn what_came_back_in_new_files_is_not_doubled() {
        loop_through_altium("loop-new", true);
    }

    fn loop_through_altium(name: &str, new_files: bool) {
        let b = Bench::new(name);
        let mut s = b.open();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["4000mil", "1000mil"], "designator": "R4"})).unwrap();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [["1000mil", "2000mil"], ["1500mil", "2000mil"]]})).unwrap();
        s.run("sch.place.net_label", json!({"sheet": 0, "at": ["1200mil", "2000mil"], "text": "SDA"})).unwrap();
        s.run("sch.place.power_port", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "net": "GND"})).unwrap();
        s.run("sch.place.text", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "text": "Power input"})).unwrap();
        s.run("sch.place.drawing_tools.note", json!({"sheet": 0, "a": ["1000mil", "5000mil"], "b": ["3000mil", "4000mil"], "text": "Check"})).unwrap();
        s.run("sch.place.drawing_tools.rectangle", json!({"sheet": 0, "a": ["4000mil", "3000mil"], "b": ["5000mil", "4000mil"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        // Off Altium's grid of 2.54 nm, which moves each of them a little.
        place(&mut s, "R4", "40.123456mm", "10.000001mm");
        place(&mut s, "R1", "10.123457mm", "20mm");
        for (id, v) in [
            ("pcb.place.via", json!({"board": 0, "at": ["50.123456mm", "30.000001mm"], "diameter": "0.6mm", "hole": "0.3mm"})),
            ("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["40.1234mm", "20mm"], ["45.0001mm", "20mm"]], "width": "0.2001mm", "net": "GND"})),
            ("pcb.place.arc", json!({"board": 0, "layer": "top_silk", "centre": ["30.1234mm", "20mm"], "radius": "2mm", "start": 0, "end": 180, "width": "0.2mm"})),
            ("pcb.place.pad", json!({"board": 0, "at": ["20.1234mm", "20mm"], "size": ["1.6mm", "1.6mm"], "hole": "0.8mm", "shape": "round", "name": "TP1"})),
            ("pcb.place.fill", json!({"board": 0, "layer": "top", "a": ["5.1234mm", "25mm"], "b": ["8mm", "28mm"]})),
            ("pcb.place.region", json!({"board": 0, "kind": "copper", "layer": "top", "points": [["50.1234mm", "5mm"], ["55mm", "5mm"], ["55mm", "9mm"]]})),
            ("pcb.place.text", json!({"board": 0, "at": ["2.1234mm", "2mm"], "text": "REV A", "layer": "top_silk", "height": "1mm"})),
            ("pcb.pour.add", json!({"board": 0, "layer": "top", "points": [["45mm", "33mm"], ["50mm", "33mm"], ["50mm", "38mm"]]})),
            ("pcb.pour.add", json!({"board": 0, "net": "GND", "layer": "bottom", "points": [["1.1234mm", "1mm"], ["59mm", "1mm"], ["59mm", "39mm"], ["1mm", "39mm"]]})),
        ] {
            s.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        for (id, v) in [
            ("rules.set", json!({"board": 0, "name": "Wide", "kind": "Width", "scope1": "InNet('GND')", "values": {"MINLIMIT": "0.3mm", "MAXLIMIT": "1.2mm", "PREFEREDWIDTH": "0.4mm"}})),
            ("pcb.class.set", json!({"board": 0, "name": "Slow", "nets": ["GND"]})),
            ("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["61.1234mm", "40mm"]})),
        ] {
            s.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        let count = |s: &Session| {
            let mut n = std::collections::BTreeMap::new();
            let (b, p) = (&s.project.boards[0], &s.project.sheets[0]);
            for k in b.items.iter().map(|i| coppercraft_vcs::pcb_object(&i.kind)) { *n.entry(k).or_insert(0) += 1; }
            for k in p.items.iter().map(|i| coppercraft_vcs::sch_object(&i.kind)) { *n.entry(k).or_insert(0) += 1; }
            n.insert("parts on the board", b.components.len());
            n.insert("rules", b.rules.len());
            n.insert("classes", b.classes.len());
            n
        };
        let was = count(&s);
        let out = b.root.join("out");
        s.run("export.altium", json!({"dir": out, "new_files": new_files})).unwrap();
        for f in std::fs::read_dir(&out).unwrap().flatten() {
            std::fs::copy(f.path(), b.prj.with_file_name(f.file_name())).unwrap();
        }
        // More work in Altium on top of it, and more here.
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        place(&mut s, "R3", "35mm", "10mm");
        let r = changes(&mut s);
        assert_eq!((&r["can_keep"], &r["both"]), (&json!(true), &json!([])), "{r:#}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        assert_eq!(count(&s), was);
        assert_eq!((vias(&s), at(&s, "R1"), at(&s, "R2"), at(&s, "R3"), at(&s, "R4")), (5, (10, 20), (25, 10), (35, 10), (40, 10)));
        assert_eq!(changes(&mut s)["state"], "same");
        // Every part on the board still has its part on the sheet.
        let r = s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        assert_eq!(count(&s), was, "{r}");
        // And round again: Altium moves what was made here, which nobody touched here since.
        let r4 = s.project.sheets[0].items.iter().find(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.designator == "R4")).unwrap().id;
        s.run("sch.set_property", json!({"sheet": 0, "id": r4, "name": "MPN", "value": "ABC"})).unwrap();
        b.in_altium(|s| {
            place(s, "R4", "42.5mm", "12.5mm");
            let via = s.project.boards[0].items.iter_mut().rfind(|i| matches!(i.kind, Kind::Via(_))).unwrap();
            if let Kind::Via(v) = &mut via.kind { v.at.x += 2_000_000; }
        });
        let r = changes(&mut s);
        assert_eq!((&r["can_keep"], &r["both"]), (&json!(true), &json!([])), "{r:#}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        assert_eq!((count(&s), at(&s, "R4")), (was, (42, 12)));
        let moved = |s: &Session| s.project.boards[0].items.iter().any(|i| matches!(&i.kind, Kind::Via(v) if (v.at.x - 52_123_456).abs() < 10));
        assert!(moved(&s));
        assert!(s.project.sheets[0].items.iter().any(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.designator == "R4" && c.params.iter().any(|p| p.value == "ABC"))));
    }

    /// A deleted part, another footprint, a new sheet and a changed variant all go to Altium and come
    /// back as what they are: the one change made there is the only one, and nothing is there twice.
    #[test]
    fn deleted_swapped_and_added_things_come_back_as_they_are() {
        let b = Bench::new("whole");
        b.in_altium(|s| {
            s.run("project.variant.add", json!({"name": "Lite"})).unwrap();
            s.run("project.variant.fit", json!({"variant": "Lite", "designators": ["R1"], "fitted": false})).unwrap();
        });
        let mut s = b.open();
        let on_sheet = |s: &Session, r: &str| s.project.sheets[0].items.iter().find(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.designator == r)).map(|i| i.id);
        let part = s.project.boards[0].components.iter().find(|c| c.designator == "R3").unwrap().id;
        let drawn = on_sheet(&s, "R3").unwrap();
        s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": part}, {"in": "sheet", "sheet": 0, "id": drawn}]})).unwrap();
        s.run("pcb.component.set", json!({"designator": "R1", "footprint": "RES-0805"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Power"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 1, "part": "CAP-0805", "at": ["2000mil", "2000mil"], "designator": "C1"})).unwrap();
        s.run("sch.place.text", json!({"sheet": 1, "at": ["1000mil", "3000mil"], "text": "Supply"})).unwrap();
        s.run("project.variant.fit", json!({"variant": "Lite", "designators": ["R1"], "fitted": true})).unwrap();
        s.run("project.variant.fit", json!({"variant": "Lite", "designators": ["R2"], "fitted": false})).unwrap();
        let state = |s: &Session| {
            let p = &s.project;
            let mut parts: Vec<_> = p.boards[0].components.iter().map(|c| (c.designator.clone(), c.footprint.items.len(), c.footprint.items.iter().find_map(|i| match &i.kind { Kind::Pad(p) => Some(p.size.x / 10_000), _ => None }))).collect();
            parts.sort();
            let sheets: Vec<_> = p.sheets.iter().map(|x| (x.name.clone(), x.items.len())).collect();
            let variants: Vec<_> = p.variants.iter().map(|v| (v.name.clone(), v.not_fitted.clone())).collect();
            (parts, sheets, variants, p.boards[0].items.len())
        };
        let was = state(&s);
        let out = b.root.join("out");
        s.run("export.altium", json!({"dir": out})).unwrap();
        for f in std::fs::read_dir(&out).unwrap().flatten() {
            std::fs::copy(f.path(), b.prj.with_file_name(f.file_name())).unwrap();
        }
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        let r = changes(&mut s);
        assert_eq!((&r["can_keep"], &r["both"]), (&json!(true), &json!([])), "{r:#}");
        let theirs: Vec<_> = r["theirs"].as_array().unwrap().iter().filter(|x| !r["here"].as_array().unwrap().contains(x)).collect();
        assert!(theirs.len() == 1 && theirs[0].as_str().unwrap().starts_with("R2 moved"), "{r:#}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        assert_eq!(state(&s), was);
        assert_eq!((at(&s, "R2"), on_sheet(&s, "R3")), ((25, 10), None));
        assert_eq!(changes(&mut s)["state"], "same");
        // The next change there is told on its own too.
        b.in_altium(|s| place(s, "R1", "15mm", "15mm"));
        let r = changes(&mut s);
        assert_eq!((r["theirs"].as_array().unwrap().len(), &r["both"]), (1, &json!([])), "{r:#}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        assert_eq!((state(&s), at(&s, "R1")), (was, (15, 15)));
    }

    /// Turned by any angle, a new part's pads and lines come back a nanometre or two off, also
    /// where they are at 0 in the part.
    #[test]
    fn a_new_part_at_any_angle_is_not_doubled() {
        let b = Bench::new("angles");
        let mut s = b.open();
        for k in 0..24 {
            let (part, angle, bottom) = (["CAP-0805", "HDR-1x02-2.54", "RES-0603"][k % 3], 37.3 + 15.1 * k as f64, k % 2 == 1);
            let angle = (angle % 360.0 * 10.0).round() / 10.0;
            s.run("pcb.place.footprint", json!({"board": 0, "part": part, "at": [format!("{}.123456mm", 5 + 2 * k), "35.000001mm"], "designator": format!("N{k}"), "rotation": angle, "bottom": bottom})).unwrap();
            let c = s.project.boards[0].components.last().unwrap();
            assert_eq!((c.placement.rotation, c.placement.mirror), (angle, bottom));
        }
        let was = s.project.boards[0].components.len();
        let out = b.root.join("out");
        s.run("export.altium", json!({"dir": out})).unwrap();
        for f in std::fs::read_dir(&out).unwrap().flatten() {
            std::fs::copy(f.path(), b.prj.with_file_name(f.file_name())).unwrap();
        }
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        let r = changes(&mut s);
        assert_eq!((&r["can_keep"], &r["both"]), (&json!(true), &json!([])), "{r:#}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        assert_eq!((s.project.boards[0].components.len(), at(&s, "R2")), (was, (25, 10)));
    }

    /// A new part of one name on both sides is one object when it is the same part, and is refused
    /// by name when it is not.
    #[test]
    fn a_new_part_on_both_sides_that_differs_is_refused_by_name() {
        let b = Bench::new("twins");
        let mut s = b.open();
        let add = |s: &mut Session, part: &str| s.run("pcb.place.footprint", json!({"board": 0, "part": part, "at": ["40mm", "10mm"], "designator": "R9"})).unwrap();
        add(&mut s, "RES-0603");
        b.in_altium(|s| { add(s, "CAP-0805"); });
        let r = changes(&mut s);
        let both = r["both"].as_array().unwrap();
        assert!(r["can_keep"] == false && both.len() == 1 && both[0].as_str().unwrap().contains("R9"), "{r}");
        let e = s.run("project.reload_altium", json!({"keep": true})).unwrap_err().to_string();
        assert!(e.contains("R9"), "{e}");
    }
}
