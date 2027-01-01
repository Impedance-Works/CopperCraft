//! Sheets from files: Add Sheet From File, device sheets (reusable sheets kept in a folder) and
//! updating them, and port cross references.

use crate::{Command, Error, Result, Session, params};
use coppercraft_model::{Id, Param, sch};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub fn all() -> Vec<&'static Command> {
    vec![&SCH_ADD_SHEET_FROM_FILE, &DEVICE_SHEET_FOLDERS, &SCH_DEVICE_SHEET, &SCH_UPDATE_DEVICE_SHEETS, &PORT_XREF_ADD, &PORT_XREF_REMOVE]
}

/// The sheet parameter that records the device sheet file a sheet came from.
pub(super) const DEVICE: &str = "DeviceSheet";

/// The folder of the open project's file, if it was saved.
fn project_dir(s: &Session) -> Option<PathBuf> {
    s.path.as_deref().and_then(|p| coppercraft_model::file::locate(p).ok()).and_then(|f| f.parent().map(Path::to_path_buf))
}

/// Add the sheets of `path` to the project and place a sheet symbol for the first on `sheet`.
fn place_from(s: &mut Session, sheet: usize, at: Value, path: &Path) -> Result<(Value, usize, Value)> {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(coppercraft_parts::cclib::EXT)) {
        return Err(Error::Refused(format!("{} is a parts library (.cclib), not a sheet; give a .ccsch or a project whose first sheet is used", path.display())));
    }
    let r = s.run_within("project.add_existing_to_project", json!({"path": path}))?;
    let Some(child) = r["sheets"].get(0).and_then(Value::as_u64).map(|i| i as usize) else {
        return Err(Error::Refused(format!("{} has no schematic sheet; pick a .ccsch file", path.display())));
    };
    // A copy, never saved over the file it came from.
    let id = s.project.sheets[child].id;
    s.project.left.forget(id);
    let sym = s.run_within("sch.place.sheet_symbol", json!({"sheet": sheet, "at": at, "child_sheet": child}))?;
    Ok((sym, child, r["warnings"].clone()))
}

cmd!(SCH_ADD_SHEET_FROM_FILE, "sch.place.add_sheet_from_file", "Add Sheet From File", "Copy the sheet saved in another file (`path`: a .ccsch, or a project whose first sheet is used) into this project and place a sheet symbol for it with its top left corner at `at`, with an entry for each port on that sheet. A relative path is read from the project's folder. `warnings` names what that project has that did not come along, such as its variants.", edits: true,
    example: json!({"sheet": 0, "at": ["1600mil", "1400mil"], "path": "Power.ccsch"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, at: Value, path: PathBuf }
        let a: A = params("sch.place.add_sheet_from_file", v)?;
        let (sym, child, warnings) = place_from(s, a.sheet, a.at, &a.path)?;
        Ok(json!({"id": sym["id"], "entries": sym["entries"], "child_sheet": child, "name": s.project.sheets[child].name, "warnings": warnings}))
    });

/// The folders searched for device sheets: `folder` if given, else `Device Sheets` beside the
/// project, the Device Sheets preference and, for scripts, the folders in
/// `COPPERCRAFT_DEVICE_SHEETS` (separated like PATH).
fn device_folders(s: &Session, folder: Option<PathBuf>) -> Vec<PathBuf> {
    if let Some(f) = folder {
        return vec![f];
    }
    let mut v: Vec<PathBuf> = project_dir(s).map(|d| d.join("Device Sheets")).into_iter().collect();
    v.extend(s.device_sheet_folders.iter().cloned());
    if let Some(env) = std::env::var_os("COPPERCRAFT_DEVICE_SHEETS") {
        v.extend(std::env::split_paths(&env));
    }
    v
}

/// Every `.ccsch` in `folders`, as (name, path), sorted by name.
fn device_sheets(folders: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut v: Vec<(String, PathBuf)> = folders
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ccsch")))
        .filter_map(|p| Some((p.file_stem()?.to_string_lossy().into_owned(), p)))
        .collect();
    v.sort();
    v
}

cmd!(DEVICE_SHEET_FOLDERS, "preferences.device_sheets", "Device Sheet Folders", "The folders Device Sheet Symbol looks in for ready-made sheets (.ccsch files), as in Preferences > Data Management > Device Sheets. Give `folders` to set the list; leave it out to read it. A Device Sheets folder beside the project is always searched too.", edits: false, effect: Selects,
    example: json!({"folders": ["/path/to/Device Sheets"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { folders: Option<Vec<PathBuf>> }
        let a: A = params("preferences.device_sheets", v)?;
        if let Some(f) = a.folders {
            s.device_sheet_folders = f.into_iter().filter(|p| !p.as_os_str().is_empty()).collect();
        }
        let found = device_sheets(&device_folders(s, None));
        Ok(json!({"folders": s.device_sheet_folders, "device_sheets": found.iter().map(|(n, p)| json!({"name": n, "path": p})).collect::<Vec<_>>()}))
    });

cmd!(SCH_DEVICE_SHEET, "sch.place.device_sheet_symbol", "Device Sheet Symbol", "Place a sheet symbol for a device sheet: a ready-made sheet (`name`) kept in a shared folder so many designs can reuse it. The sheet is copied into the project and remembers its file, so Update Schematics in Sheet can refresh it later. Folders searched: `folder`, else `Device Sheets` beside the project the folders set with preferences.device_sheets (Preferences > Data Management > Device Sheets) and, for scripts, the folders in the COPPERCRAFT_DEVICE_SHEETS environment variable (separated as in PATH). Without `name` the result lists the device sheets found.", edits: true,
    example: json!({"sheet": 0, "at": ["1600mil", "1400mil"], "name": "USB-C Power", "folder": "/path/to/Device Sheets"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, at: Option<Value>, name: Option<String>, folder: Option<PathBuf> }
        let a: A = params("sch.place.device_sheet_symbol", v)?;
        let folders = device_folders(s, a.folder);
        let found = device_sheets(&folders);
        let Some(name) = a.name else {
            return Ok(json!({"device_sheets": found.iter().map(|(n, p)| json!({"name": n, "path": p})).collect::<Vec<_>>()}));
        };
        let Some((_, path)) = found.iter().find(|(n, _)| n.eq_ignore_ascii_case(&name)) else {
            let names: Vec<&str> = found.iter().map(|(n, _)| n.as_str()).collect();
            let dirs: Vec<String> = folders.iter().map(|d| d.display().to_string()).collect();
            return Err(Error::Refused(if names.is_empty() {
                format!("no device sheets found in {}; give `folder`, or put .ccsch files in a Device Sheets folder beside the project", if dirs.is_empty() { "any folder (save the project first)".into() } else { dirs.join(", ") })
            } else {
                format!("no device sheet named {name}; the device sheets are {}", names.join(", "))
            }));
        };
        let Some(at) = a.at else { return Err(Error::Refused("give `at`, the symbol's top left corner".into())) };
        let path = path.canonicalize().unwrap_or_else(|_| path.clone());
        let (sym, child, _) = place_from(s, a.sheet, at, &path)?;
        super::sheets::set_param(&mut s.project.sheets[child].params, DEVICE, path.display().to_string());
        if let Some(file) = coppercraft_model::file::open(&path).ok().and_then(|p| p.sheets.into_iter().next()) {
            remember(&mut s.project.sheets[child], &file.items);
        }
        Ok(json!({"id": sym["id"], "entries": sym["entries"], "child_sheet": child, "name": s.project.sheets[child].name, "path": path}))
    });

/// What the file has for one of its objects, kept to find the object again at the next update.
fn file_item(it: &sch::Item) -> sch::DeviceItem {
    match &it.kind {
        sch::Kind::Component(c) => sch::DeviceItem { id: it.id, params: c.params.clone(), footprints: c.footprints.clone(), description: c.description.clone(), attrs: c.attrs.clone(), pins: pin_numbers(c) },
        _ => sch::DeviceItem { id: it.id, ..Default::default() },
    }
}

fn pin_numbers(c: &sch::Component) -> Vec<String> {
    c.symbol.pins.iter().map(|p| p.number.clone()).collect()
}

/// Remember which of the file's objects each object of a device sheet just copied in is.
fn remember(sheet: &mut sch::Sheet, file: &[coppercraft_model::Shared<sch::Item>]) {
    sheet.device_items = sheet.items.iter().zip(file).map(|(here, there)| (here.id, file_item(there))).collect();
}

/// A part's parameters after its device sheet's file changed: a value set here stays, the rest
/// follow the file. `base` is what the file had last time; without it every value here stays.
fn merge_params(here: &[Param], base: Option<&[Param]>, file: &[Param]) -> Vec<Param> {
    let of = |list: &[Param], name: &str| list.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(|p| p.value.clone());
    let mut out: Vec<Param> = here.iter().filter_map(|p| match base {
        Some(b) if of(b, &p.name).as_ref() == Some(&p.value) => of(file, &p.name).map(|value| Param { name: p.name.clone(), value }),
        _ => Some(p.clone()),
    }).collect();
    // What the file has that is new; a parameter deleted here stays deleted.
    out.extend(file.iter().filter(|p| of(here, &p.name).is_none() && base.is_none_or(|b| of(b, &p.name).is_none())).cloned());
    out
}

/// Was the part replaced in this project since `base`? The mark can also have come with the file.
fn replaced_here(here: &sch::Component, base: Option<&sch::DeviceItem>, file: &sch::Component) -> bool {
    super::replace::mark(&here.params).is_some_and(|m| Some(m) != super::replace::mark(base.map_or(&file.params, |b| &b.params)))
}

/// Give `new`, a part as its device sheet's file has it, what `here`, the same part on the sheet,
/// is in this project: its designator, its unique id and what was set here since `base`, which is
/// what the file had last time. Without a base what the part has here stays.
fn keep_local(here: &sch::Component, base: Option<&sch::DeviceItem>, new: &mut sch::Component) {
    new.designator.clone_from(&here.designator);
    if !here.unique_id.is_empty() {
        new.unique_id.clone_from(&here.unique_id);
    }
    // Pins swapped here (sch.update_from_pcb), while the file still has the ones it had.
    let (mine, theirs) = (pin_numbers(here), pin_numbers(new));
    let sorted = |v: &[String]| { let mut v = v.to_vec(); v.sort_unstable(); v };
    if mine != theirs && base.map_or_else(|| sorted(&mine) == sorted(&theirs), |b| b.pins == theirs) {
        new.symbol = here.symbol.clone();
    }
    new.params = merge_params(&here.params, base.map(|b| b.params.as_slice()), &new.params);
    if base.is_none_or(|b| b.footprints != here.footprints) {
        new.footprints.clone_from(&here.footprints);
    }
    if base.is_none_or(|b| b.description != here.description) {
        new.description.clone_from(&here.description);
    }
    if base.is_none_or(|b| b.attrs != here.attrs) {
        new.attrs = here.attrs.clone();
    }
}

fn described(it: &sch::Item) -> Value {
    let mut v = json!({"id": it.id.0, "kind": it.kind.title()});
    if let sch::Kind::Component(c) = &it.kind {
        v["designator"] = json!(c.designator);
    }
    v
}

/// What reloading a device sheet did, apart from bringing the file's drawing in.
#[derive(Default)]
struct Reloaded {
    added: Vec<Id>,
    /// The added ones that are another unit of a part the sheet has.
    joined: Vec<Id>,
    removed: Vec<Value>,
    /// Parts replaced in this project, which stay as they are here.
    kept: Vec<String>,
}

/// Which of `old` (the sheet's objects) each of the file's objects is: a part by its unique id,
/// any object by the id it has in the file (`was`). A sheet placed before those were remembered
/// has no `was`: there a part is found by library part and place, an object by being the same,
/// and then by an id the file still has.
fn matched(old: &[coppercraft_model::Shared<sch::Item>], was: &BTreeMap<Id, sch::DeviceItem>, file: &[coppercraft_model::Shared<sch::Item>]) -> Vec<Option<usize>> {
    let part = |it: &sch::Item| match &it.kind { sch::Kind::Component(c) => Some(((c.unique_id.clone(), c.part), c.lib_ref.clone(), c.placement.at)), _ => None };
    let alike = |a: &sch::Item, b: &sch::Item| std::mem::discriminant(&a.kind) == std::mem::discriminant(&b.kind);
    let mut is: Vec<Option<usize>> = vec![None; file.len()];
    let mut used = vec![false; old.len()];
    let mut claim = |rule: &dyn Fn(&sch::Item, &sch::Item) -> bool| {
        for (f, new) in file.iter().enumerate() {
            if is[f].is_none() && let Some(k) = (0..old.len()).find(|&k| !used[k] && rule(&old[k], new)) {
                (is[f], used[k]) = (Some(k), true);
            }
        }
    };
    // The units of a part, and a copy of it, can have one unique id: the file's id settles it.
    let same_uid = |o: &sch::Item, n: &sch::Item| part(o).zip(part(n)).is_some_and(|(o, n)| !o.0.0.is_empty() && o.0 == n.0);
    let same_id = |o: &sch::Item, n: &sch::Item| was.get(&o.id).is_some_and(|d| d.id == n.id) && alike(o, n);
    claim(&|o, n| same_uid(o, n) && same_id(o, n));
    claim(&same_uid);
    claim(&same_id);
    if was.is_empty() {
        claim(&|o, n| part(o).zip(part(n)).is_some_and(|(o, n)| (o.1, o.2) == (n.1, n.2)));
        claim(&|o, n| part(o).is_none() && o.kind == n.kind);
        claim(&|o, n| o.id == n.id && alike(o, n));
    }
    is
}

/// Bring a device sheet in line with its file's objects. An object the sheet already has keeps
/// its id; a part also keeps its designator, unique id and the values set here. Objects drawn
/// on the sheet in this project stay.
fn reload(sheet: &mut sch::Sheet, file: Vec<coppercraft_model::Shared<sch::Item>>, mut new_id: impl FnMut() -> Id) -> Reloaded {
    let old = std::mem::take(&mut sheet.items);
    let was = std::mem::take(&mut sheet.device_items);
    let is = matched(&old, &was, &file);
    let mut out = Reloaded::default();
    // A new unit of a part that has another name here takes that name.
    let mut names: HashMap<String, String> = HashMap::new();
    for (new, k) in file.iter().zip(&is) {
        if let (sch::Kind::Component(n), Some(sch::Kind::Component(o))) = (&new.kind, k.map(|k| &old[k].kind)) && n.part_count > 1 && !n.designator.ends_with('?') {
            names.insert(n.designator.clone(), o.designator.clone());
        }
    }
    for (new, k) in file.into_iter().zip(&is) {
        let mut it = new.into_inner();
        let there = file_item(&it);
        match k.map(|k| &old[k]) {
            Some(o) => {
                it.id = o.id;
                if let (sch::Kind::Component(n), sch::Kind::Component(c)) = (&mut it.kind, &o.kind) {
                    let base = was.get(&o.id);
                    if replaced_here(c, base, n) {
                        out.kept.push(c.designator.clone());
                        *n = c.clone();
                    } else {
                        keep_local(c, base, n);
                    }
                }
            }
            None => {
                it.id = new_id();
                if let sch::Kind::Component(n) = &mut it.kind && let Some(here) = names.get(&n.designator) {
                    n.designator.clone_from(here);
                    out.joined.push(it.id);
                }
                out.added.push(it.id);
            }
        }
        sheet.device_items.insert(it.id, there);
        sheet.items.push(it.into());
    }
    let from_file = |o: &sch::Item| was.is_empty() || was.contains_key(&o.id);
    for (_, o) in old.into_iter().enumerate().filter(|(k, _)| !is.contains(&Some(*k))) {
        if from_file(&o) { out.removed.push(described(&o)) } else { sheet.items.push(o) }
    }
    out
}

/// Take the number off each part just added to sheet `i` whose designator is in use, so Annotate
/// gives it one of its own: a unit that joined its part when that unit is there already, any
/// other when some part had the name before.
fn unnumber_clashes(p: &mut coppercraft_model::Project, i: usize, r: &Reloaded) {
    let mut count: HashMap<(String, u32), usize> = HashMap::new();
    let mut before: HashSet<String> = HashSet::new();
    for it in p.sheets.iter().flat_map(|s| s.items.iter()) {
        let sch::Kind::Component(c) = &it.kind else { continue };
        *count.entry((c.designator.clone(), c.part)).or_default() += 1;
        if !r.added.contains(&it.id) {
            before.insert(c.designator.clone());
        }
    }
    for it in p.sheets[i].items.iter_mut().filter(|it| r.added.contains(&it.id)) {
        let sch::Kind::Component(c) = &it.kind else { continue };
        let clash = count.get(&(c.designator.clone(), c.part)).is_some_and(|n| *n > 1) || !r.joined.contains(&it.id) && before.contains(&c.designator);
        if clash
            && let Some(new) = super::reset_designators::unnumbered(&c.designator)
            && let sch::Kind::Component(c) = &mut it.kind
        {
            c.designator = new;
        }
    }
}

cmd!(SCH_UPDATE_DEVICE_SHEETS, "sch.design.update_schematics_in_sheet", "Update Schematics in Sheet", "Reload device sheets from their files, so changes made to a shared device sheet reach this design. With `sheet`, the device sheets placed on that sheet (and the sheet itself if it is one); without, every device sheet in the project. Each sheet takes the file's drawing, and what it already has is kept as the same object: a part keeps its designator and the values, footprint, type and swapped pins set in this project (what was not changed here follows the file), so the board's footprints stay where they are at the next Update PCB. A part replaced here with sch.component.replace stays as it is (`kept`), and so does anything drawn on the sheet in this project; an object deleted here that the file still has comes back. For each sheet `added` and `removed` list what came and went; a new part whose designator is taken here comes as `R?`, so run sch.tools.annotate, then pcb.update_from_schematic.", edits: true,
    example: json!({"sheet": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: Option<usize> }
        let a: A = params("sch.design.update_schematics_in_sheet", v)?;
        let device = |sh: &sch::Sheet| sh.params.iter().find(|p| p.name.eq_ignore_ascii_case(DEVICE)).map(|p| p.value.clone());
        let mut targets: Vec<usize> = match a.sheet {
            Some(i) => {
                let sh = s.project.sheets.get(i).ok_or_else(|| Error::Refused(format!("no sheet {i}")))?;
                let mut t: Vec<usize> = sh.items.iter().filter_map(|it| if let sch::Kind::SheetSymbol(ss) = &it.kind { coppercraft_connect::child_sheet(&s.project, ss) } else { None }).collect();
                t.push(i);
                t
            }
            None => (0..s.project.sheets.len()).collect(),
        };
        targets.sort();
        targets.dedup();
        targets.retain(|&i| device(&s.project.sheets[i]).is_some());
        if targets.is_empty() {
            return Err(Error::Refused("no device sheets to update here (sch.place.device_sheet_symbol places one)".into()));
        }
        let (mut updated, mut missing) = (vec![], vec![]);
        for i in targets {
            let path = device(&s.project.sheets[i]).unwrap_or_default();
            let inc = match coppercraft_model::file::open(Path::new(&path)) {
                Ok(p) if !p.sheets.is_empty() => p,
                Ok(_) => { missing.push(json!({"sheet": i, "path": path, "problem": "the file has no sheet"})); continue }
                Err(e) => { missing.push(json!({"sheet": i, "path": path, "problem": e.to_string()})); continue }
            };
            let items = inc.sheets.into_iter().next().map(|x| x.items.clone()).unwrap_or_default();
            // The sheet is out of the project while new ids are handed out.
            let mut sheet = std::mem::take(&mut *s.project.sheets[i]);
            let r = reload(&mut sheet, items, || s.project.new_id());
            *s.project.sheets[i] = sheet;
            unnumber_clashes(&mut s.project, i, &r);
            let sheet = &s.project.sheets[i];
            let added: Vec<Value> = sheet.items.iter().filter(|it| r.added.contains(&it.id)).map(|it| described(it)).collect();
            let mut u = json!({"sheet": i, "name": sheet.name, "items": sheet.items.len(), "added": added, "removed": r.removed});
            if !r.kept.is_empty() {
                u["kept"] = json!(r.kept);
            }
            updated.push(u);
        }
        Ok(json!({"updated": updated, "missing": missing}))
    });

// ---- port cross references

/// The sheets of `targets`: `sheet`, or every sheet.
fn xref_sheets(s: &Session, sheet: Option<usize>) -> Result<Vec<usize>> {
    match sheet {
        Some(i) if i < s.project.sheets.len() => Ok(vec![i]),
        Some(i) => Err(Error::Refused(format!("no sheet {i}"))),
        None => Ok((0..s.project.sheets.len()).collect()),
    }
}

/// Show or hide the port cross references of `sheet` (or every sheet); returns what they read.
fn show_xrefs(s: &mut Session, sheet: Option<usize>, on: bool) -> Result<Value> {
    let mut shown = vec![];
    for i in xref_sheets(s, sheet)? {
        s.project.sheets[i].port_xrefs = on;
        shown.extend(coppercraft_connect::xref::port_xrefs(&s.project, i).into_iter().map(|x| json!({"sheet": i, "port": x.port.0, "text": x.text})));
    }
    Ok(json!({"shown": shown}))
}

cmd!(PORT_XREF_ADD, "reports.port_cross_reference.add_to_sheet", "Port Cross Reference: Add to Sheet", "Show beside each port the sheets and zones (like [Power 3B]) where the same signal continues: ports of that name on other sheets, and the sheet symbol entry above it. They are worked out whenever the sheet is drawn or printed, so they follow renamed sheets and moved ports. Give `sheet`, or leave it out for every sheet; returns the references now shown.", edits: true,
    example: json!({"sheet": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: Option<usize> }
        let a: A = params("reports.port_cross_reference.add_to_sheet", v)?;
        show_xrefs(s, a.sheet, true)
    });

cmd!(PORT_XREF_REMOVE, "reports.port_cross_reference.remove_from_sheet", "Port Cross Reference: Remove From Sheet", "Stop showing port cross references. Give `sheet`, or leave it out for every sheet.", edits: true,
    example: json!({"sheet": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: Option<usize> }
        let a: A = params("reports.port_cross_reference.remove_from_sheet", v)?;
        show_xrefs(s, a.sheet, false)
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn sheets_from_files_device_sheets_and_port_cross_references() {
        let dir = std::env::temp_dir().join(format!("coppercraft-sheetfiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Device Sheets")).unwrap();
        // A device sheet with two ports.
        let mut d = crate::session();
        d.run("project.new", json!({"name": "Dev"})).unwrap();
        d.run("sch.sheet.add", json!({"name": "Regulator"})).unwrap();
        d.run("sch.place.port", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "name": "VIN", "io": "input"})).unwrap();
        d.run("sch.place.port", json!({"sheet": 0, "at": ["4000mil", "3000mil"], "name": "VOUT", "io": "output"})).unwrap();
        let dev = dir.join("Device Sheets").join("Regulator.ccsch");
        d.run("project.save", json!({"path": dev})).unwrap();

        let mut s = crate::session();
        s.run("project.new", json!({"name": "Top"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("project.save", json!({"path": dir.join("Top.ccprj")})).unwrap();
        // Without a name it lists what it found; an unknown name is refused with the list.
        let r = s.run("sch.place.device_sheet_symbol", json!({"sheet": 0})).unwrap();
        assert_eq!(r["device_sheets"][0]["name"], "Regulator");
        // Folders from the Device Sheets preference are searched as well.
        std::fs::create_dir_all(dir.join("Shared")).unwrap();
        std::fs::copy(&dev, dir.join("Shared").join("Buck.ccsch")).unwrap();
        let r = s.run("preferences.device_sheets", json!({"folders": [dir.join("Shared")]})).unwrap();
        assert_eq!((r["folders"].as_array().map(Vec::len), r["device_sheets"].as_array().map(Vec::len)), (Some(1), Some(2)), "{r}");
        assert!(!s.dirty, "a preference is not a design change");
        let e = s.run("sch.place.device_sheet_symbol", json!({"sheet": 0, "at": [0, 0], "name": "Nope"})).unwrap_err().to_string();
        assert!(e.contains("Regulator"), "{e}");
        let r = s.run("sch.place.device_sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "5000mil"], "name": "regulator"})).unwrap();
        assert_eq!((r["entries"].as_u64(), r["child_sheet"].as_u64()), (Some(2), Some(1)));
        assert_eq!(s.project.sheets[1].items.len(), 2);

        // Add Sheet From File copies a plain sheet in and places its symbol.
        let r = s.run("sch.place.add_sheet_from_file", json!({"sheet": 0, "at": ["4000mil", "5000mil"], "path": dev})).unwrap();
        assert_eq!((r["child_sheet"].as_u64(), r["entries"].as_u64()), (Some(2), Some(2)));
        assert!(s.run("sch.place.add_sheet_from_file", json!({"sheet": 0, "at": [0, 0], "path": dir.join("nope.ccsch")})).is_err());

        // A change to the device sheet file reaches the design on update.
        d.run("sch.place.port", json!({"sheet": 0, "at": ["4000mil", "2000mil"], "name": "PG", "io": "output"})).unwrap();
        d.run("project.save", json!({"path": dev})).unwrap();
        let r = s.run("sch.design.update_schematics_in_sheet", json!({"sheet": 0})).unwrap();
        assert_eq!(r["updated"][0]["items"], 3, "{r}");
        assert_eq!(s.project.sheets[2].items.len(), 2, "a sheet added from a file is not a device sheet");

        // Port cross references name the sheet symbol entry above each port, follow a rename, and
        // only a flag on the sheet is stored.
        let items = s.project.sheets[1].items.len();
        let r = s.run("reports.port_cross_reference.add_to_sheet", json!({"sheet": 1})).unwrap();
        let shown = r["shown"].as_array().unwrap();
        assert_eq!(shown.len(), 2, "{r}");
        assert!(shown[0]["text"].as_str().unwrap().starts_with("[Main"), "{r}");
        assert_eq!(s.project.sheets[1].items.len(), items, "nothing is placed");
        s.project.sheets[0].name = "Top Level".into();
        assert!(coppercraft_connect::xref::port_xrefs(&s.project, 1)[0].text.starts_with("[Top Level"));
        s.run("reports.port_cross_reference.remove_from_sheet", json!({})).unwrap();
        assert!(coppercraft_connect::xref::port_xrefs(&s.project, 1).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
