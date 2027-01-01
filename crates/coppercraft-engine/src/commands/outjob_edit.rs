//! Editing an Export Set file, as Altium's OutJob editor: add, delete, rename, reorder and turn
//! outputs on or off, and change an output's settings. The .ccoutjob is a project file, not part of
//! the design, so these keep their own history: `outjob.undo` and `outjob.redo` step through the
//! edits of one job file.

use super::design::project_dir;
use crate::{Command, Error, params};
use coppercraft_outjob::{Kind, OutJob};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub fn all() -> Vec<&'static Command> {
    vec![&OUTJOB_SETUP, &OUTJOB_ADD, &OUTJOB_DELETE, &OUTJOB_RENAME, &OUTJOB_MOVE, &OUTJOB_ENABLE, &OUTJOB_SET, &OUTJOB_LINK, &OUTJOB_SOURCE, &CONTAINER_ADD, &CONTAINER_SET, &CONTAINER_DELETE, &OUTJOB_UNDO, &OUTJOB_REDO]
}

/// One edit of a job file: (file, text before, text after, what it was).
type Step = (PathBuf, String, String, String);

/// The undo and redo lists of every job file edited in this run of the program.
static HISTORY: Mutex<(Vec<Step>, Vec<Step>)> = Mutex::new((vec![], vec![]));

fn history<R>(f: impl FnOnce(&mut (Vec<Step>, Vec<Step>)) -> R) -> R {
    f(&mut HISTORY.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The job file `job` names: relative paths are taken from the project folder.
pub(super) fn job_path(s: &crate::Session, job: &Path) -> PathBuf {
    match s.path.as_deref() {
        Some(p) if job.is_relative() => project_dir(p).join(job),
        _ => job.to_path_buf(),
    }
}

/// Read and parse a job file.
pub(super) fn read(path: &Path) -> Result<OutJob, Error> {
    let text = std::fs::read_to_string(path).map_err(|e| Error::Refused(format!("could not read {}: {e} (add one with project.add_template)", path.display())))?;
    OutJob::parse(&text).map_err(|e| Error::Refused(format!("{}: {e}", path.display())))
}

/// Find `output` in `job`: "Container/Output" or a name only one container has.
pub(super) fn find_output(path: &Path, job: &OutJob, output: &str) -> Result<(usize, usize), Error> {
    let want = output.trim();
    let (c_want, o_want) = want.split_once('/').map_or((None, want), |(c, o)| (Some(c.trim()), o.trim()));
    let found: Vec<(usize, usize)> = job.containers.iter().enumerate().flat_map(|(ci, c)| c.outputs.iter().enumerate().map(move |(oi, o)| (ci, oi, c, o)))
        .filter(|(_, _, c, o)| o.name.eq_ignore_ascii_case(o_want) && c_want.is_none_or(|w| c.name.eq_ignore_ascii_case(w)))
        .map(|(ci, oi, _, _)| (ci, oi)).collect();
    let names = || job.containers.iter().flat_map(|c| c.outputs.iter().map(move |o| format!("{}/{}", c.name, o.name))).collect::<Vec<_>>().join(", ");
    match found[..] {
        [(ci, oi)] => Ok((ci, oi)),
        [] => Err(Error::Refused(format!("{} has no output {want}: use one of {}", path.display(), names()))),
        _ => Err(Error::Refused(format!("more than one container has {want}: name it as Container/Output, one of {}", names()))),
    }
}

/// Read the job at `job` (relative to the project folder) and find `output` in it: "Container/Output"
/// or a name only one container has. Returns the file, the job and the output's place.
fn open(s: &crate::Session, job: &Path, output: &str) -> Result<(PathBuf, OutJob, usize, usize), Error> {
    let path = job_path(s, job);
    let job = read(&path)?;
    let (ci, oi) = find_output(&path, &job, output)?;
    Ok((path, job, ci, oi))
}

/// Write the job and record the edit for `outjob.undo`.
fn write(path: &Path, job: &OutJob, what: &str) -> Result<(), Error> {
    let before = std::fs::read_to_string(path).unwrap_or_default();
    let after = job.to_text();
    std::fs::write(path, &after).map_err(|e| Error::Refused(format!("could not write {}: {e}", path.display())))?;
    if before != after {
        history(|(undo, redo)| {
            undo.push((path.to_path_buf(), before, after, what.to_string()));
            redo.retain(|x| x.0 != path);
        });
    }
    Ok(())
}

fn full_name(job: &OutJob, ci: usize, oi: usize) -> String {
    format!("{}/{}", job.containers[ci].name, job.containers[ci].outputs[oi].name)
}

#[derive(Deserialize)]
struct One {
    job: PathBuf,
    output: String,
}

cmd!(OUTJOB_SETUP, "outjob.setup", "Output Setup", "Find the settings of the Gerber or NC Drill output the Gerber Setup and NC Drill Setup dialogs edit. `kind` is gerber or nc_drill. It uses the first Export Set file in the project (or `job`), writes the default job into the project folder when the project has none, and adds an output of that kind when the job has none (so it writes files). Returns the job, the output (\"Container/Output\") and its current settings; change them with outjob.output.set, so the dialog, the Export Set document and agents all edit the same settings.", edits: false, effect: Files,
    example: json!({"kind": "gerber"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { kind: String, job: Option<PathBuf> }
        let a: A = params("outjob.setup", v)?;
        let id = a.kind.trim().to_ascii_lowercase();
        if id != "gerber" && id != "nc_drill" {
            return Err(Error::Refused(format!("outjob.setup handles gerber and nc_drill, not {}", a.kind)));
        }
        let path = match a.job {
            Some(j) => job_path(s, &j),
            None => {
                let p = s.path.as_deref().ok_or_else(|| Error::Refused("save the project first: an Export Set is a file in the project folder".into()))?;
                let dir = project_dir(p);
                match OutJob::files_in(&dir).into_iter().next() {
                    Some(f) => f,
                    None => OutJob::create_default_in(&dir, &s.project.name).map_err(|e| Error::Refused(format!("could not write the default Export Set in {}: {e}", dir.display())))?,
                }
            }
        };
        let job = read(&path)?;
        let has = job.containers.iter().any(|c| c.outputs.iter().any(|o| o.kind.id() == id));
        if !has {
            (OUTJOB_ADD.run)(s, json!({"job": path, "kind": id}))?;
        }
        let job = read(&path)?;
        let (ci, oi) = job.containers.iter().enumerate().flat_map(|(ci, c)| c.outputs.iter().enumerate().map(move |(oi, o)| (ci, oi, o))).find(|(_, _, o)| o.kind.id() == id).map(|(ci, oi, _)| (ci, oi)).ok_or_else(|| Error::Refused(format!("{} has no {id} output", path.display())))?;
        let settings = serde_json::to_value(&job.containers[ci].outputs[oi].kind).ok().map(|v| v["settings"].clone()).unwrap_or(Value::Null);
        Ok(json!({"job": path, "output": full_name(&job, ci, oi), "kind": id, "settings": settings}))
    });

cmd!(OUTJOB_ADD, "outjob.output.add", "Add Output", "Add an output to an Export Set file, as Add New ... Output in the Export Set editor. `kind` is one of gerber, nc_drill, gerber_job, fab_notes, fab_drawing_pdf, ipc2581, pick_and_place, assembly_pdf, schematic_pdf, step, bom, netlist, drc_report, erc_report, design_check; it starts with default settings (change them with outjob.output.set). It goes at the end of `container`, else of the container that already holds outputs of its group (Fabrication, Assembly, Documentation, Report, Validation, Export), else of a container named after the group, or a new one. `name` defaults to the kind's usual name, numbered if taken. `job` is the .ccoutjob (relative to the project folder). outjob.undo takes it back out.", edits: false, effect: Files,
    example: json!({"job": "JLCPCB.ccoutjob", "kind": "drc_report"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { job: PathBuf, kind: String, name: Option<String>, container: Option<String> }
        let a: A = params("outjob.output.add", v)?;
        let path = job_path(s, &a.job);
        let mut job = read(&path)?;
        let id = a.kind.trim().to_ascii_lowercase();
        let kind = Kind::from_id(&id).ok_or_else(|| Error::Refused(format!("no output kind {}: use one of {}", a.kind, Kind::IDS.join(", "))))?;
        if !kind.is_made() {
            return Err(Error::Refused(format!("{id} outputs cannot be made yet: use one of {}", Kind::IDS.iter().filter(|k| Kind::from_id(k).is_some_and(|k| k.is_made())).copied().collect::<Vec<_>>().join(", "))));
        }
        let group = kind.category();
        let ci = match &a.container {
            Some(want) => find_container(&path, &job, want)?,
            None => match job.containers.iter().position(|c| c.outputs.iter().any(|o| o.kind.category() == group)) {
                Some(ci) => ci,
                None => match job.containers.iter().position(|c| c.name.eq_ignore_ascii_case(group)) {
                    Some(ci) => ci,
                    None => {
                        job.containers.push(coppercraft_outjob::Container { name: group.into(), folder: format!("{group}/{{project}}-{{date}}"), zip: false, outputs: vec![], extra: Default::default() });
                        job.containers.len() - 1
                    }
                },
            },
        };
        let base = a.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(kind.default_name()).to_string();
        if base.contains('/') {
            return Err(Error::Refused(format!("an output name cannot hold `/` ({base}): it separates the container from the output")));
        }
        let taken = |n: &str| job.containers[ci].outputs.iter().any(|o| o.name.eq_ignore_ascii_case(n));
        let name = (1..).map(|i| if i == 1 { base.clone() } else { format!("{base} {i}") }).find(|n| !taken(n)).unwrap_or(base);
        job.containers[ci].outputs.push(coppercraft_outjob::Output::new(&name, kind));
        let oi = job.containers[ci].outputs.len() - 1;
        let full = full_name(&job, ci, oi);
        write(&path, &job, &format!("Add {full}"))?;
        let message = format!("Added {name} to {}", job.containers[ci].name);
        Ok(json!({"job": path, "output": full, "kind": id, "group": group, "message": message}))
    });

cmd!(OUTJOB_DELETE, "outjob.output.delete", "Delete Output", "Remove an output from an Export Set file. `output` is \"Container/Output\" or an output name only one container has; `job` is the .ccoutjob (relative to the project folder). outjob.undo puts it back.", edits: false, effect: Files,
    example: json!({"job": "JLCPCB.ccoutjob", "output": "Documentation/Schematic"}),
    run: |s, v| {
        let a: One = params("outjob.output.delete", v)?;
        let (path, mut job, ci, oi) = open(s, &a.job, &a.output)?;
        let full = full_name(&job, ci, oi);
        let message = format!("Deleted {} from {}", job.containers[ci].outputs[oi].name, job.containers[ci].name);
        job.containers[ci].outputs.remove(oi);
        write(&path, &job, &format!("Delete {full}"))?;
        Ok(json!({"job": path, "deleted": full, "message": message}))
    });

cmd!(OUTJOB_RENAME, "outjob.output.rename", "Rename Output", "Rename an output of an Export Set file. `output` is \"Container/Output\" or an output name only one container has, `name` the new name (unique in its container, no `/`); `job` is the .ccoutjob (relative to the project folder).", edits: false, effect: Files,
    example: json!({"job": "JLCPCB.ccoutjob", "output": "Assembly/Bill of Materials", "name": "BOM"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { job: PathBuf, output: String, name: String }
        let a: A = params("outjob.output.rename", v)?;
        let (path, mut job, ci, oi) = open(s, &a.job, &a.output)?;
        let name = a.name.trim();
        if name.is_empty() || name.contains('/') {
            return Err(Error::Refused(format!("`{name}` is not an output name: give a name with no `/`")));
        }
        if job.containers[ci].outputs.iter().enumerate().any(|(i, o)| i != oi && o.name.eq_ignore_ascii_case(name)) {
            return Err(Error::Refused(format!("{} already has an output {name}: choose another name", job.containers[ci].name)));
        }
        let was = full_name(&job, ci, oi);
        let message = format!("Renamed {} to {name}", job.containers[ci].outputs[oi].name);
        job.containers[ci].outputs[oi].name = name.into();
        let now = full_name(&job, ci, oi);
        write(&path, &job, &format!("Rename {was}"))?;
        Ok(json!({"job": path, "was": was, "output": now, "message": message}))
    });

cmd!(OUTJOB_MOVE, "outjob.output.move", "Move Output", "Move an output up or down in its container's list, as dragging it in the Export Set editor: `by` -1 is up one, 1 down one; it stops at either end. `output` is \"Container/Output\" or an output name only one container has; `job` is the .ccoutjob (relative to the project folder).", edits: false, effect: Files,
    example: json!({"job": "JLCPCB.ccoutjob", "output": "Fabrication/Drill", "by": -1}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { job: PathBuf, output: String, by: i64 }
        let a: A = params("outjob.output.move", v)?;
        let (path, mut job, ci, oi) = open(s, &a.job, &a.output)?;
        let list = &mut job.containers[ci].outputs;
        let len = list.len();
        let to = (oi as i64).saturating_add(a.by).clamp(0, len as i64 - 1) as usize;
        let o = list.remove(oi);
        list.insert(to, o);
        let full = full_name(&job, ci, to);
        write(&path, &job, &format!("Move {full}"))?;
        let message = match to.cmp(&oi) {
            std::cmp::Ordering::Less => format!("Moved {} up", job.containers[ci].outputs[to].name),
            std::cmp::Ordering::Greater => format!("Moved {} down", job.containers[ci].outputs[to].name),
            std::cmp::Ordering::Equal => {
                let at = if to == 0 { "at the top" } else if to + 1 == len { "at the bottom" } else { "in the middle" };
                format!("{} is already {at} of {}", job.containers[ci].outputs[to].name, job.containers[ci].name)
            }
        };
        Ok(json!({"job": path, "output": full, "index": to, "message": message}))
    });

cmd!(OUTJOB_ENABLE, "outjob.output.enable", "Enable Output", "Turn one output of an Export Set file on or off: a disabled output is skipped by outjob.run. `job` is the .ccoutjob (relative to the project folder), `output` is \"Container/Output\" or an output name that only one container has.", edits: false, effect: Files,
    example: json!({"job": "JLCPCB.ccoutjob", "output": "Assembly/Assembly Drawing", "enabled": false}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { job: PathBuf, output: String, enabled: bool }
        let a: A = params("outjob.output.enable", v)?;
        let (path, mut job, ci, oi) = open(s, &a.job, &a.output)?;
        job.containers[ci].outputs[oi].enabled = a.enabled;
        let full = full_name(&job, ci, oi);
        write(&path, &job, &format!("{} {full}", if a.enabled { "Enable" } else { "Disable" }))?;
        let message = format!("Turned {} {}", job.containers[ci].outputs[oi].name, if a.enabled { "on" } else { "off" });
        Ok(json!({"job": path, "output": full, "enabled": a.enabled, "message": message}))
    });

cmd!(OUTJOB_SET, "outjob.output.set", "Set Output Settings", "Change an output's settings in an Export Set file, as its Configure dialog or the Properties panel in the Export Set editor: Gerber layers and expansions, BOM columns and grouping, pick and place units and columns, file names. `settings` holds only the values to change; the rest stay. `job` is the .ccoutjob (relative to the project folder), `output` is \"Container/Output\" or an output name only one container has. A wrong setting name is refused with the names that output has, and so is a Gerber layer (`layers`, `exclude`) that no Gerber has.", edits: false, effect: Files,
    example: json!({"job": "JLCPCB.ccoutjob", "output": "Assembly/Pick and Place", "settings": {"units": "mil"}}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { job: PathBuf, output: String, settings: serde_json::Map<String, Value> }
        let a: A = params("outjob.output.set", v)?;
        let (path, mut job, ci, oi) = open(s, &a.job, &a.output)?;
        let o = &mut job.containers[ci].outputs[oi];
        let mut whole = serde_json::to_value(&o.kind).map_err(|e| Error::Refused(e.to_string()))?;
        let Some(now) = whole.get_mut("settings").and_then(Value::as_object_mut) else {
            return Err(Error::Refused(format!("{} has no settings to change: it always writes the whole design", o.name)));
        };
        let known = o.kind.setting_names();
        for (k, val) in &a.settings {
            now.insert(k.clone(), val.clone());
        }
        let kind: Kind = serde_json::from_value(whole.clone()).map_err(|e| {
            let asked = a.settings.keys().cloned().collect::<Vec<_>>().join(", ");
            Error::Refused(format!("{}: {e} (setting {asked}; the settings are {})", o.name, known.join(", ")))
        })?;
        // Settings are read with defaults, so a misspelt name would be dropped without a word.
        // A key the parsed output does not show is either a setting left at its default (a value
        // that is not of its type fails to parse) or a name the output has not got.
        let back = serde_json::to_value(&kind).map_err(|e| Error::Refused(e.to_string()))?;
        let unknown = a.settings.keys().map(String::as_str).find(|k| {
            if back.get("settings").and_then(|s| s.get(*k)).is_some() {
                return false;
            }
            let mut probe = whole.clone();
            if let Some(s) = probe.get_mut("settings").and_then(Value::as_object_mut) {
                s.insert((*k).to_string(), json!([[[{}]]]));
            }
            serde_json::from_value::<Kind>(probe).is_ok()
        });
        if let Some(k) = unknown {
            return Err(Error::Refused(format!("{} has no setting {k}: use one of {}", o.name, known.join(", "))));
        }
        if let Kind::Gerber(g) = &kind {
            g.check_layers().map_err(|e| Error::Refused(format!("{}: {e}", o.name)))?;
        }
        o.kind = kind;
        let full = full_name(&job, ci, oi);
        write(&path, &job, &format!("Change {full}"))?;
        let message = format!("Changed {} of {}", a.settings.keys().map(|k| k.replace('_', " ")).collect::<Vec<_>>().join(", "), job.containers[ci].outputs[oi].name);
        Ok(json!({"job": path, "output": full, "settings": back["settings"], "message": message}))
    });

/// Find container `want` (its name, any case) in `job`.
fn find_container(path: &Path, job: &OutJob, want: &str) -> Result<usize, Error> {
    job.containers.iter().position(|c| c.name.eq_ignore_ascii_case(want.trim())).ok_or_else(|| {
        Error::Refused(format!("{} has no container {want}: use one of {}", path.display(), job.containers.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ")))
    })
}

cmd!(OUTJOB_LINK, "outjob.output.link", "Write Output To", "Make an output of an Export Set write into another container, as relinking it in the Export Set editor: it moves to the end of `container`'s list and from then on is written into that container's folder or zip. `output` is \"Container/Output\" or an output name only one container has; `job` is the .ccoutjob (relative to the project folder).", edits: false, effect: Files,
    example: json!({"job": "JLCPCB.ccoutjob", "output": "Assembly/Assembly Drawing", "container": "Documentation"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { job: PathBuf, output: String, container: String }
        let a: A = params("outjob.output.link", v)?;
        let (path, mut job, ci, oi) = open(s, &a.job, &a.output)?;
        let to = find_container(&path, &job, &a.container)?;
        let name = job.containers[ci].outputs[oi].name.clone();
        if to == ci {
            return Ok(json!({"job": path, "output": full_name(&job, ci, oi), "message": format!("{name} already writes to {}", job.containers[ci].name)}));
        }
        if job.containers[to].outputs.iter().any(|o| o.name.eq_ignore_ascii_case(&name)) {
            return Err(Error::Refused(format!("{} already has an output {name}: rename one of them first (outjob.output.rename)", job.containers[to].name)));
        }
        let was = full_name(&job, ci, oi);
        let o = job.containers[ci].outputs.remove(oi);
        job.containers[to].outputs.push(o);
        let full = full_name(&job, to, job.containers[to].outputs.len() - 1);
        write(&path, &job, &format!("Link {was} to {}", job.containers[to].name))?;
        Ok(json!({"job": path, "was": was, "output": full, "message": format!("{name} now writes to {}", job.containers[to].name)}))
    });

cmd!(OUTJOB_SOURCE, "outjob.output.source", "Set Data Source", "Choose the board an output of an Export Set is made from, as the Data Source column of the Export Set editor: `source` is a board name, or null for the board the job runs for. Outputs made from the whole project (schematic prints, netlist) and the check reports have no board to choose. `output` is \"Container/Output\" or an output name only one container has; `job` is the .ccoutjob (relative to the project folder).", edits: false, effect: Files,
    example: json!({"job": "JLCPCB.ccoutjob", "output": "Fabrication/Gerber", "source": null}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { job: PathBuf, output: String, source: Option<String> }
        let a: A = params("outjob.output.source", v)?;
        let (path, mut job, ci, oi) = open(s, &a.job, &a.output)?;
        let o = &mut job.containers[ci].outputs[oi];
        if !o.kind.from_board() {
            return Err(Error::Refused(format!("{} is made from the whole project, so it has no board to choose", o.name)));
        }
        let source = a.source.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        if let Some(n) = &source && !s.project.boards.iter().any(|b| b.name == *n) {
            return Err(Error::Refused(format!("the project has no board {n}: use one of {}", s.project.boards.iter().map(|b| b.name.as_str()).collect::<Vec<_>>().join(", "))));
        }
        o.source = source.clone();
        let name = o.name.clone();
        let full = full_name(&job, ci, oi);
        write(&path, &job, &format!("Data source of {full}"))?;
        let message = match &source {
            Some(n) => format!("{name} is made from board {n}"),
            None => format!("{name} is made from the board the job runs for"),
        };
        Ok(json!({"job": path, "output": full, "source": source, "message": message}))
    });

cmd!(CONTAINER_ADD, "outjob.container.add", "Add Output Container", "Add an output container to an Export Set, as Add New Output Container in the Export Set editor. `kind` is \"folder\" (Folder Structure: each output's files in a folder) or \"zip\" (one zip file). `name` defaults to the kind's name, numbered if taken; the folder is `<name>/{project}-{date}` under Project Outputs (change it with outjob.container.set). Link outputs to it with outjob.output.link. `job` is the .ccoutjob (relative to the project folder).", edits: false, effect: Files,
    example: json!({"job": "JLCPCB.ccoutjob", "kind": "zip", "name": "Release"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { job: PathBuf, kind: String, name: Option<String> }
        let a: A = params("outjob.container.add", v)?;
        let path = job_path(s, &a.job);
        let mut job = read(&path)?;
        let (zip, base) = match a.kind.trim().to_ascii_lowercase().as_str() {
            "folder" | "folder_structure" => (false, "Folder Structure"),
            "zip" => (true, "Zip"),
            "pdf" => return Err(Error::Refused("PDF containers (every print in one PDF) cannot be made yet: use folder or zip".into())),
            k => return Err(Error::Refused(format!("no container kind {k}: use folder or zip"))),
        };
        let base = a.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(base).to_string();
        if base.contains('/') {
            return Err(Error::Refused(format!("a container name cannot hold `/` ({base}): it separates the container from the output")));
        }
        let taken = |n: &str| job.containers.iter().any(|c| c.name.eq_ignore_ascii_case(n));
        let name = (1..).map(|i| if i == 1 { base.clone() } else { format!("{base} {i}") }).find(|n| !taken(n)).unwrap_or(base);
        job.containers.push(coppercraft_outjob::Container { name: name.clone(), folder: format!("{name}/{{project}}-{{date}}"), zip, outputs: vec![], extra: Default::default() });
        write(&path, &job, &format!("Add container {name}"))?;
        Ok(json!({"job": path, "container": name, "zip": zip, "message": format!("Added container {name}")}))
    });

cmd!(CONTAINER_SET, "outjob.container.set", "Output Container Properties", "Change an output container of an Export Set: `name` renames it, `folder` is where it writes under Project Outputs ({project}, {date}, {variant} and {board} expand; in a project with more than one board or panel, a folder without {board} gets the board's name added, so one board's files do not overwrite another's), `zip` true writes one zip file instead of a folder. Only the values you give change. `job` is the .ccoutjob (relative to the project folder).", edits: false, effect: Files,
    example: json!({"job": "JLCPCB.ccoutjob", "container": "Assembly", "zip": true}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { job: PathBuf, container: String, name: Option<String>, folder: Option<String>, zip: Option<bool> }
        let a: A = params("outjob.container.set", v)?;
        let path = job_path(s, &a.job);
        let mut job = read(&path)?;
        let ci = find_container(&path, &job, &a.container)?;
        let was = job.containers[ci].name.clone();
        let mut said = vec![];
        if let Some(n) = a.name.as_deref().map(str::trim) {
            if n.is_empty() || n.contains('/') {
                return Err(Error::Refused(format!("`{n}` is not a container name: give a name with no `/`")));
            }
            if job.containers.iter().enumerate().any(|(i, c)| i != ci && c.name.eq_ignore_ascii_case(n)) {
                return Err(Error::Refused(format!("the job already has a container {n}: choose another name")));
            }
            job.containers[ci].name = n.into();
            said.push(format!("renamed it {n}"));
        }
        if let Some(f) = a.folder.as_deref().map(str::trim) {
            if f.is_empty() || Path::new(f).is_absolute() || f.split(['/', '\\']).any(|p| p == "..") {
                return Err(Error::Refused(format!("`{f}` is not a folder inside Project Outputs: give a relative path such as Fab/{{project}}-{{date}}")));
            }
            job.containers[ci].folder = f.into();
            said.push(format!("it writes to {f}"));
        }
        if let Some(z) = a.zip {
            job.containers[ci].zip = z;
            said.push(if z { "it writes one zip file" } else { "it writes a folder" }.into());
        }
        if said.is_empty() {
            return Err(Error::Refused("give `name`, `folder` or `zip` to change".into()));
        }
        write(&path, &job, &format!("Change container {was}"))?;
        let c = &job.containers[ci];
        Ok(json!({"job": path, "container": c.name, "folder": c.folder, "zip": c.zip, "message": format!("{was}: {}", said.join(", "))}))
    });

cmd!(CONTAINER_DELETE, "outjob.container.delete", "Delete Output Container", "Remove an output container from an Export Set. A container that still has outputs is refused: link them to another container (outjob.output.link) or delete them first. `job` is the .ccoutjob (relative to the project folder); outjob.undo puts it back.", edits: false, effect: Files,
    example: json!({"job": "JLCPCB.ccoutjob", "container": "Zip"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { job: PathBuf, container: String }
        let a: A = params("outjob.container.delete", v)?;
        let path = job_path(s, &a.job);
        let mut job = read(&path)?;
        let ci = find_container(&path, &job, &a.container)?;
        let c = &job.containers[ci];
        if !c.outputs.is_empty() {
            return Err(Error::Refused(format!("{} still has {} outputs ({}): link them to another container (outjob.output.link) or delete them first", c.name, c.outputs.len(), c.outputs.iter().map(|o| o.name.as_str()).collect::<Vec<_>>().join(", "))));
        }
        let name = job.containers.remove(ci).name;
        write(&path, &job, &format!("Delete container {name}"))?;
        Ok(json!({"job": path, "deleted": name, "message": format!("Deleted container {name}")}))
    });

/// Step one edit of `job` back (`undo`) or forward again.
fn step(s: &crate::Session, job: &Path, undo: bool) -> Result<Value, Error> {
    let path = job_path(s, job);
    let found = history(|(u, r)| {
        let from = if undo { &mut *u } else { &mut *r };
        let i = from.iter().rposition(|x| x.0 == path)?;
        Some(from[i].clone())
    });
    let word = if undo { "undo" } else { "redo" };
    let Some((p, before, after, what)) = found else {
        return Err(Error::Refused(format!("nothing to {word} in {}", path.display())));
    };
    let (want, put) = if undo { (&after, &before) } else { (&before, &after) };
    let now = std::fs::read_to_string(&p).unwrap_or_default();
    if now != *want {
        return Err(Error::Refused(format!("{} was changed outside CopperCraft since \"{what}\", so it cannot {word} it: open the file again", p.display())));
    }
    std::fs::write(&p, put).map_err(|e| Error::Refused(format!("could not write {}: {e}", p.display())))?;
    let mut out = json!({"job": p});
    out[word] = json!(what);
    out["message"] = json!(format!("{} \"{what}\"", if undo { "Undid" } else { "Redid" }));
    history(|(u, r)| {
        let (from, to) = if undo { (&mut *u, &mut *r) } else { (&mut *r, &mut *u) };
        if let Some(i) = from.iter().rposition(|x| x.0 == p && x.1 == before && x.2 == after) {
            from.remove(i);
        }
        to.push((p, before, after, what));
    });
    Ok(out)
}

cmd!(OUTJOB_UNDO, "outjob.undo", "Undo Export Set Edit", "Take back the last edit of an Export Set file (outjob.output.add, delete, rename, move, enable, set). `job` is the .ccoutjob (relative to the project folder). Refused when the file changed outside CopperCraft since.", edits: false, effect: Files,
    example: json!({"job": "JLCPCB.ccoutjob"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { job: PathBuf }
        let a: A = params("outjob.undo", v)?;
        step(s, &a.job, true)
    });

cmd!(OUTJOB_REDO, "outjob.redo", "Redo Export Set Edit", "Make again the last Export Set edit outjob.undo took back. `job` is the .ccoutjob (relative to the project folder).", edits: false, effect: Files,
    example: json!({"job": "JLCPCB.ccoutjob"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { job: PathBuf }
        let a: A = params("outjob.redo", v)?;
        step(s, &a.job, false)
    });

use coppercraft_outjob::xml_escape as esc;

/// An HTML report page: a title, the project, board and date, a verdict and one table.
/// `meta` is the project, board and date.
fn page(title: &str, meta: [&str; 3], ok: bool, verdict: &str, head: &[&str], rows: &[(bool, Vec<String>)]) -> Vec<u8> {
    let [project, board, date] = meta;
    let mut h = format!("<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>{t}</title>\n<style>\nbody{{font-family:Segoe UI,Helvetica,Arial,sans-serif;margin:24px;color:#222}}\nh1{{font-size:20px;margin:0 0 4px}}\ntable{{border-collapse:collapse;min-width:520px}}th,td{{border:1px solid #bbb;padding:4px 10px;text-align:left;font-size:13px;vertical-align:top}}\nth{{background:#e8edf3}}tr.bad td{{background:#fdecea}}tr.ok td{{background:#eaf6ea}}\n.meta{{color:#555;font-size:13px}}.pass{{font-weight:600;color:#1a7f37}}.fail{{font-weight:600;color:#b42318}}\n</style></head><body>\n<h1>{t}</h1>\n", t = esc(title));
    h.push_str(&format!("<p class=\"meta\">Date: {}<br>Project: {}<br>Board: {}</p>\n", esc(date), esc(project), esc(board)));
    h.push_str(&format!("<p class=\"{}\">{}</p>\n", if ok { "pass" } else { "fail" }, esc(verdict)));
    if !rows.is_empty() {
        h.push_str("<table>\n<tr>");
        for c in head {
            h.push_str(&format!("<th>{}</th>", esc(c)));
        }
        h.push_str("</tr>\n");
        for (good, cells) in rows {
            h.push_str(&format!("<tr class=\"{}\">", if *good { "ok" } else { "bad" }));
            for c in cells {
                h.push_str(&format!("<td>{}</td>", esc(c)));
            }
            h.push_str("</tr>\n");
        }
        h.push_str("</table>\n");
    }
    h.push_str("</body></html>\n");
    h.into_bytes()
}

/// A check detail in words: a string, or an object's message.
fn detail(v: &Value) -> String {
    v.as_str().map(String::from).or_else(|| v.get("message").and_then(Value::as_str).map(String::from)).unwrap_or_else(|| v.to_string())
}

/// The files of the job's check reports (drc_report, erc_report, design_check) that `outjob.run`
/// will write for board `board`, by kind id: only those enabled and chosen by `only`.
/// They go by kind and, for the design check, by the variant it looked at.
/// The second part is what failed, in words: design rules errors, electrical rules errors and the
/// blocking design checks that do not pass.
pub(super) type Reports = (std::collections::HashMap<(&'static str, Option<String>), Vec<(String, Vec<u8>)>>, Vec<String>);

pub(super) fn check_reports(s: &mut crate::Session, job: &OutJob, board: usize, only: Option<&str>) -> Result<Reports, Error> {
    let active = s.project.active_variant().map(|v| v.name.as_str());
    let wanted: Vec<(&'static str, Option<String>)> = job.containers.iter().flat_map(|c| c.outputs.iter().map(move |o| (c, o)))
        .filter(|(c, o)| o.enabled && only.is_none_or(|w| c.name.eq_ignore_ascii_case(w) || o.name.eq_ignore_ascii_case(w)))
        .filter(|(_, o)| matches!(o.kind, Kind::DrcReport | Kind::ErcReport | Kind::DesignCheck))
        .map(|(_, o)| (o.kind.id(), job.builds(Some(o), active).filter(|_| o.kind.follows_variant()).map(str::to_string))).collect();
    let mut out = std::collections::HashMap::new();
    let mut failed: Vec<String> = vec![];
    if wanted.is_empty() {
        return Ok((out, failed));
    }
    let name = super::design::output_name(s);
    // The runner skips board-only outputs for the default board in a schematic-only project.
    let boardless = s.project.boards.is_empty() && board == 0;
    let board_name = match s.project.boards.get(board).map(|b| b.name.clone()) {
        Some(n) => n,
        None if boardless => name.clone(),
        None => return Err(Error::Refused(format!("the project has no board {board} (it has {})", s.project.boards.len()))),
    };
    let date = coppercraft_outjob::today();
    for (id, variant) in wanted {
        if (boardless && id != "erc_report") || out.contains_key(&(id, variant.clone())) {
            continue;
        }
        let file = match id {
            "drc_report" => {
                let drc = super::design::drc_result(s, board, Some(0), false)?;
                if drc.errors != 0 {
                    let (count, errors) = (drc.count as u64, drc.errors as u64);
                    failed.push(format!("design rules check: {}", crate::check_summary("Design rule check", count, errors, count - errors)));
                }
                (format!("{name}-DRC.html"), super::drc_report::html(&name, &board_name, &date, &json!(drc)).0.into_bytes())
            }
            "erc_report" => {
                use coppercraft_connect::erc_options::Level;

                let found = super::check::erc_with_library(s);
                let rows: Vec<(bool, Vec<String>)> = found.iter().enumerate().map(|(i, x)| {
                    let level = Level::parse(x.severity).unwrap_or(Level::Warning);
                    (!level.blocking(), vec![(i + 1).to_string(), level.name().into(), x.message.clone(), x.fix.clone()])
                }).collect();
                let errors = found.iter().filter(|x| x.blocking()).count();
                if errors > 0 {
                    failed.push(format!("electrical rules check: {errors} error(s)"));
                }
                let verdict = if found.is_empty() { "ERC passed: no violations".to_string() } else { format!("ERC finished: {errors} error(s), {} warning(s)", found.len() - errors) };
                (format!("{name}-ERC.html"), page("Electrical Rules Check Report", [&name, &board_name, &date], errors == 0, &verdict, &["No.", "Severity", "Message", "How to fix"], &rows))
            }
            _ => {
                let check = super::check::design_check(s, board, Some(variant.as_deref().unwrap_or("")), 0)?;
                if !check.ready {
                    failed.push(format!("design check{}: {}", variant.as_ref().map_or(String::new(), |v| format!(" of variant {v}")), check.failing.join(", ")));
                }
                let rows: Vec<(bool, Vec<String>)> = check.checks.iter().map(|c| {
                    let ok = c.ok;
                    let details: Vec<String> = c.details.iter().map(detail).collect();
                    let what = if ok { "Passed".to_string() } else { format!("{} found", c.count) };
                    (ok || !c.blocking, vec![c.name.to_string(), what, details.join("; "), if ok { String::new() } else { c.fix.clone() }])
                }).collect();
                let verdict = if check.ready { "Ready to order: every blocking check passes".to_string() } else { format!("Not ready to order: {} blocking check(s) fail", check.failing.len()) };
                (format!("{name}-Design-Check.html"), page("Design Check Report", [&name, &variant.as_ref().map_or(board_name.clone(), |v| format!("{board_name}, variant {v}")), &date], check.ready, &verdict, &["Check", "Result", "Details", "How to fix"], &rows))
            }
        };
        out.insert((id, variant), vec![file]);
    }
    Ok((out, failed))
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    fn project(tag: &str) -> (std::path::PathBuf, Session) {
        project_with_board(tag, true)
    }

    fn project_with_board(tag: &str, with_board: bool) -> (std::path::PathBuf, Session) {
        let dir = std::env::temp_dir().join(format!("coppercraft-outjob-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = crate::session();
        if with_board {
            s.run("pcb.board.add", json!({"name": "b"})).unwrap();
        }
        s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
        s.run("project.add_template", json!({"kind": "outjob", "name": "JLCPCB"})).unwrap();
        (dir, s)
    }

    fn job(dir: &std::path::Path) -> coppercraft_outjob::OutJob {
        coppercraft_outjob::OutJob::parse(&std::fs::read_to_string(dir.join("JLCPCB.ccoutjob")).unwrap()).unwrap()
    }

    #[test]
    fn setup_returns_the_output_settings_and_adds_what_is_missing() {
        let (dir, mut s) = project("setup");
        let r = s.run("outjob.setup", json!({"kind": "gerber"})).unwrap();
        let output = r["output"].as_str().unwrap().to_string();
        assert!(r["settings"].is_object());
        s.run("outjob.output.set", json!({"job": r["job"], "output": output, "settings": {"mask_expansion_mm": 0.1}})).unwrap();
        let again = s.run("outjob.setup", json!({"kind": "gerber"})).unwrap();
        assert_eq!(again["output"], r["output"]);
        assert_eq!(again["settings"]["mask_expansion_mm"], json!(0.1));
        assert!(s.run("outjob.setup", json!({"kind": "step"})).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_output_is_turned_off_in_the_file_and_a_wrong_name_lists_the_outputs() {
        let (dir, mut s) = project("enable");
        let before = job(&dir);
        let (c, o) = (&before.containers[0].name, &before.containers[0].outputs[0].name);
        let r = s.run("outjob.output.enable", json!({"job": "JLCPCB.ccoutjob", "output": format!("{c}/{o}"), "enabled": false})).unwrap();
        assert_eq!(r["enabled"], false);
        let after = job(&dir);
        assert!(!after.containers[0].outputs[0].enabled);
        assert_eq!(after.containers[0].outputs[1..], before.containers[0].outputs[1..]);
        let err = s.run("outjob.output.enable", json!({"job": "JLCPCB.ccoutjob", "output": "Nope", "enabled": true})).unwrap_err().to_string();
        assert!(err.contains("no output Nope") && err.contains(&format!("{c}/{o}")), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_setting_changes_in_the_file_and_a_wrong_name_lists_the_settings() {
        let (dir, mut s) = project("configure");
        let pnp = |dir: &std::path::Path| {
            job(dir).containers.iter().flat_map(|c| c.outputs.iter().map(move |o| (format!("{}/{}", c.name, o.name), o.kind.clone()))).find(|(_, k)| matches!(k, coppercraft_outjob::Kind::PickAndPlace(_))).unwrap()
        };
        let (name, _) = pnp(&dir);
        let r = s.run("outjob.output.set", json!({"job": "JLCPCB.ccoutjob", "output": name, "settings": {"units": "mil"}})).unwrap();
        assert_eq!(r["settings"]["units"], "mil");
        let coppercraft_outjob::Kind::PickAndPlace(p) = pnp(&dir).1 else { unreachable!() };
        assert_eq!(p.units, coppercraft_outjob::Units::Mil);
        let err = s.run("outjob.output.set", json!({"job": "JLCPCB.ccoutjob", "output": name, "settings": {"unitz": "mm"}})).unwrap_err().to_string();
        assert!(err.contains("no setting unitz") && err.contains("units"), "{err}");
        let err = s.run("outjob.output.set", json!({"job": "JLCPCB.ccoutjob", "output": name, "settings": {"units": "inch"}})).unwrap_err().to_string();
        assert!(err.contains("units"), "{err}");
        let gerber = s.run("outjob.setup", json!({"kind": "gerber"})).unwrap();
        let mut set = |settings: serde_json::Value| s.run("outjob.output.set", json!({"job": gerber["job"], "output": gerber["output"], "settings": settings}));
        let err = set(json!({"layers": ["F_Cu", "Top Solder"]})).unwrap_err().to_string();
        assert!(err.contains("Top Solder") && err.contains("F_Mask"), "{err}");
        assert_eq!(set(json!({"exclude": ["Mechanical_1", "in2_cu"]})).unwrap()["settings"]["exclude"], json!(["Mechanical_1", "in2_cu"]));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn every_kind_id_makes_its_kind() {
        for id in coppercraft_outjob::Kind::IDS {
            assert_eq!(coppercraft_outjob::Kind::from_id(id).map(|k| k.id()), Some(id));
        }
    }

    #[test]
    fn outputs_are_added_renamed_moved_deleted_and_undone() {
        let (dir, mut s) = project("rows");
        let start = std::fs::read_to_string(dir.join("JLCPCB.ccoutjob")).unwrap();
        // The template has a Validation container; a validation output joins it, and a second one is numbered.
        let r = s.run("outjob.output.add", json!({"job": "JLCPCB.ccoutjob", "kind": "design_check"})).unwrap();
        assert_eq!(r["output"], "Validation/Design Check 2");
        assert_eq!(r["message"], "Added Design Check 2 to Validation");
        let r = s.run("outjob.output.add", json!({"job": "JLCPCB.ccoutjob", "kind": "design_check"})).unwrap();
        assert_eq!(r["output"], "Validation/Design Check 3");
        // A fabrication output joins the container that has the fabrication outputs.
        let fab = job(&dir).containers.iter().find(|c| c.outputs.iter().any(|o| o.kind.category() == "Fabrication")).unwrap().name.clone();
        let r = s.run("outjob.output.add", json!({"job": "JLCPCB.ccoutjob", "kind": "gerber_job", "name": "Job 2"})).unwrap();
        assert_eq!(r["output"], format!("{fab}/Job 2"));
        let err = s.run("outjob.output.add", json!({"job": "JLCPCB.ccoutjob", "kind": "gerbers"})).unwrap_err().to_string();
        assert!(err.contains("no output kind gerbers") && err.contains("drc_report"), "{err}");
        let err = s.run("outjob.output.add", json!({"job": "JLCPCB.ccoutjob", "kind": "odb_plus_plus"})).unwrap_err().to_string();
        assert!(err.contains("cannot be made yet"), "{err}");

        s.run("outjob.output.rename", json!({"job": "JLCPCB.ccoutjob", "output": "Validation/Design Check 3", "name": "Order check"})).unwrap();
        let err = s.run("outjob.output.rename", json!({"job": "JLCPCB.ccoutjob", "output": "Validation/Order check", "name": "Design Check"})).unwrap_err().to_string();
        assert!(err.contains("already has an output Design Check"), "{err}");
        let r = s.run("outjob.output.move", json!({"job": "JLCPCB.ccoutjob", "output": "Validation/Order check", "by": -1})).unwrap();
        assert_eq!(r["index"], 3);
        assert_eq!(r["message"], "Moved Order check up");
        let names = |dir: &std::path::Path| job(dir).containers.iter().find(|c| c.name == "Validation").unwrap().outputs.iter().map(|o| o.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&dir), ["Design Rules Check", "Electrical Rules Check", "Design Check", "Order check", "Design Check 2"]);
        s.run("outjob.output.delete", json!({"job": "JLCPCB.ccoutjob", "output": "Validation/Design Check 2"})).unwrap();
        assert_eq!(names(&dir), ["Design Rules Check", "Electrical Rules Check", "Design Check", "Order check"]);

        // Undo walks back to the template; redo walks forward again.
        let r = s.run("outjob.undo", json!({"job": "JLCPCB.ccoutjob"})).unwrap();
        assert_eq!(r["undo"], "Delete Validation/Design Check 2");
        assert_eq!(r["message"], "Undid \"Delete Validation/Design Check 2\"");
        assert_eq!(names(&dir), ["Design Rules Check", "Electrical Rules Check", "Design Check", "Order check", "Design Check 2"]);
        s.run("outjob.redo", json!({"job": "JLCPCB.ccoutjob"})).unwrap();
        assert_eq!(names(&dir), ["Design Rules Check", "Electrical Rules Check", "Design Check", "Order check"]);
        while s.run("outjob.undo", json!({"job": "JLCPCB.ccoutjob"})).is_ok() {}
        assert_eq!(std::fs::read_to_string(dir.join("JLCPCB.ccoutjob")).unwrap(), start);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn moving_by_zero_says_where_the_output_already_is() {
        let (dir, mut s) = project("move-zero");
        for (output, want) in [
            ("Validation/Design Rules Check", "Design Rules Check is already at the top of Validation"),
            ("Validation/Electrical Rules Check", "Electrical Rules Check is already in the middle of Validation"),
            ("Validation/Design Check", "Design Check is already at the bottom of Validation"),
        ] {
            let r = s.run("outjob.output.move", json!({"job": "JLCPCB.ccoutjob", "output": output, "by": 0})).unwrap();
            assert_eq!(r["message"], want, "{r}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_undo_or_redo_refused_for_an_outside_change_keeps_its_history() {
        let (dir, mut s) = project("undo-outside");
        let file = dir.join("JLCPCB.ccoutjob");
        let before = std::fs::read_to_string(&file).unwrap();
        let output = "Validation/Electrical Rules Check";
        let r = s.run("outjob.output.enable", json!({"job": "JLCPCB.ccoutjob", "output": output, "enabled": false})).unwrap();
        assert_eq!(r["enabled"], false, "{r}");
        let after = std::fs::read_to_string(&file).unwrap();
        assert_ne!(before, after);
        std::fs::write(&file, format!("{after}\n")).unwrap();
        let e = s.run("outjob.undo", json!({"job": "JLCPCB.ccoutjob"})).unwrap_err().to_string();
        assert!(e.contains("changed outside CopperCraft"), "{e}");
        std::fs::write(&file, &after).unwrap();
        let r = s.run("outjob.undo", json!({"job": "JLCPCB.ccoutjob"})).unwrap();
        assert_eq!(r["undo"], format!("Disable {output}"), "{r}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
        std::fs::write(&file, format!("{before}\n")).unwrap();
        let e = s.run("outjob.redo", json!({"job": "JLCPCB.ccoutjob"})).unwrap_err().to_string();
        assert!(e.contains("changed outside CopperCraft"), "{e}");
        std::fs::write(&file, &before).unwrap();
        let r = s.run("outjob.redo", json!({"job": "JLCPCB.ccoutjob"})).unwrap();
        assert_eq!(r["redo"], format!("Disable {output}"), "{r}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), after);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn containers_are_added_linked_changed_and_deleted() {
        let (dir, mut s) = project("links");
        let start = std::fs::read_to_string(dir.join("JLCPCB.ccoutjob")).unwrap();
        let r = s.run("outjob.container.add", json!({"job": "JLCPCB.ccoutjob", "kind": "zip"})).unwrap();
        assert_eq!(r["container"], "Zip");
        assert_eq!(r["message"], "Added container Zip");
        let r = s.run("outjob.container.add", json!({"job": "JLCPCB.ccoutjob", "kind": "zip"})).unwrap();
        assert_eq!(r["container"], "Zip 2");
        let err = s.run("outjob.container.add", json!({"job": "JLCPCB.ccoutjob", "kind": "pdf"})).unwrap_err().to_string();
        assert!(err.contains("cannot be made yet"), "{err}");
        let j = job(&dir);
        let (c, o) = (j.containers[0].name.clone(), j.containers[0].outputs[0].name.clone());
        let r = s.run("outjob.output.link", json!({"job": "JLCPCB.ccoutjob", "output": format!("{c}/{o}"), "container": "zip"})).unwrap();
        assert_eq!(r["message"], format!("{o} now writes to Zip"));
        assert_eq!(job(&dir).containers.iter().find(|c| c.name == "Zip").unwrap().outputs[0].name, o);
        let err = s.run("outjob.container.delete", json!({"job": "JLCPCB.ccoutjob", "container": "Zip"})).unwrap_err().to_string();
        assert!(err.contains("still has 1 outputs") && err.contains("outjob.output.link"), "{err}");
        let r = s.run("outjob.container.set", json!({"job": "JLCPCB.ccoutjob", "container": "Zip", "name": "Release", "zip": false})).unwrap();
        assert_eq!(r["message"], "Zip: renamed it Release, it writes a folder");
        let err = s.run("outjob.container.set", json!({"job": "JLCPCB.ccoutjob", "container": "Release", "folder": "../x"})).unwrap_err().to_string();
        assert!(err.contains("not a folder inside Project Outputs"), "{err}");
        s.run("outjob.container.delete", json!({"job": "JLCPCB.ccoutjob", "container": "Zip 2"})).unwrap();
        // A board output can be pointed at a board; an unknown one lists the boards.
        let gerber = job(&dir).containers.iter().flat_map(|c| c.outputs.iter().map(move |o| (format!("{}/{}", c.name, o.name), o.kind.from_board()))).find(|(_, b)| *b).unwrap().0;
        let r = s.run("outjob.output.source", json!({"job": "JLCPCB.ccoutjob", "output": gerber, "source": "b"})).unwrap();
        assert_eq!(r["source"], "b");
        let err = s.run("outjob.output.source", json!({"job": "JLCPCB.ccoutjob", "output": gerber, "source": "zz"})).unwrap_err().to_string();
        assert!(err.contains("no board zz") && err.contains('b'), "{err}");
        while s.run("outjob.undo", json!({"job": "JLCPCB.ccoutjob"})).is_ok() {}
        assert_eq!(std::fs::read_to_string(dir.join("JLCPCB.ccoutjob")).unwrap(), start);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_check_reports_are_written_by_outjob_run() {
        let (dir, mut s) = project("reports");
        // The template stops on validation errors: this board has no outline, so nothing but the
        // reports is made, and the refusal names what failed.
        for options in [json!({"job": "JLCPCB.ccoutjob"}), json!({"job": "JLCPCB.ccoutjob", "only": "Fabrication"})] {
            let err = s.run("outjob.run", options).unwrap_err().to_string();
            assert!(err.contains("validation failed") && err.contains("design check") && err.contains("outline"), "{err}");
        }
        assert!(!dir.join("Project Outputs/Fab").exists());
        assert!(std::fs::read_dir(dir.join("Project Outputs/Validation")).unwrap().flatten().any(|e| e.path().is_dir()), "the reports are written");
        // With the stop turned off the reports are made like any output.
        let text = std::fs::read_to_string(dir.join("JLCPCB.ccoutjob")).unwrap().replace("\"stop_on_validation_errors\": true", "\"stop_on_validation_errors\": false");
        std::fs::write(dir.join("JLCPCB.ccoutjob"), text).unwrap();
        let r = s.run("outjob.run", json!({"job": "JLCPCB.ccoutjob", "only": "Validation"})).unwrap();
        let files: Vec<String> = r["outputs"].as_array().unwrap().iter().flat_map(|o| o["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap().to_string())).collect();
        assert_eq!(files.len(), 3, "{r}");
        assert!(files.iter().any(|f| f.ends_with("-DRC.html")) && files.iter().any(|f| f.ends_with("-ERC.html")) && files.iter().any(|f| f.ends_with("-Design-Check.html")), "{files:?}");
        let folder = std::path::PathBuf::from(r["outputs"][0]["path"].as_str().unwrap());
        let html = std::fs::read_to_string(folder.join(files.iter().find(|f| f.ends_with("-Design-Check.html")).unwrap())).unwrap();
        assert!(html.contains("Design Check Report") && html.contains("outline"), "{html}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_boardless_job_writes_erc_and_pdf_with_board_checks_enabled() {
        let (dir, mut s) = project_with_board("boardless", false);
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        let report = s.run("outjob.run", json!({"job": "JLCPCB.ccoutjob"})).unwrap();
        let outputs = report["outputs"].as_array().unwrap();
        let files: Vec<&str> = outputs.iter().flat_map(|o| o["files"].as_array().unwrap())
            .map(|f| f.as_str().unwrap()).collect();
        assert!(files.iter().any(|f| f.ends_with("-ERC.html")), "{report}");
        assert!(files.iter().any(|f| f.ends_with("-Schematic.pdf")), "{report}");
        assert!(!files.iter().any(|f| f.ends_with("-DRC.html") || f.ends_with("-Design-Check.html")), "{report}");
        assert!(report["warnings"].as_array().unwrap().iter().any(|w| {
            w.as_str() == Some("needs a board, and the project has none yet")
        }), "{report}");
        let error = s.run("outjob.run", json!({"job": "JLCPCB.ccoutjob", "board": 1})).unwrap_err();
        assert!(error.to_string().contains("no board 1"), "{error}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn settings_at_their_defaults_are_known_and_unknown_ones_are_refused_whatever_their_value() {
        let (dir, mut s) = project("settings");
        let outputs = || -> Vec<(String, coppercraft_outjob::Kind)> {
            let j = job(&dir);
            j.containers.iter().flat_map(|c| c.outputs.iter().map(move |o| (format!("{}/{}", c.name, o.name), o.kind.clone()))).collect()
        };
        let bom = outputs().into_iter().find(|(_, k)| matches!(k, coppercraft_outjob::Kind::Bom(_))).unwrap().0;
        s.run("outjob.output.set", json!({"job": "JLCPCB.ccoutjob", "output": bom, "settings": {"group_by": ["Comment", "Footprint", "MPN"]}})).unwrap();
        let now = job(&dir);
        let b = now.containers.iter().flat_map(|c| &c.outputs).find_map(|o| match &o.kind { coppercraft_outjob::Kind::Bom(b) => Some(b), _ => None }).unwrap();
        assert_eq!(b.group_by, ["Comment", "Footprint", "MPN"]);
        let added = s.run("outjob.output.add", json!({"job": "JLCPCB.ccoutjob", "kind": "netlist"})).unwrap();
        let net = added["output"].as_str().unwrap().to_string();
        s.run("outjob.output.set", json!({"job": "JLCPCB.ccoutjob", "output": net, "settings": {"format": "text"}})).unwrap();
        for bad in [json!(false), json!([]), json!(null), json!(1)] {
            let e = s.run("outjob.output.set", json!({"job": "JLCPCB.ccoutjob", "output": bom, "settings": {"nope": bad}})).unwrap_err().to_string();
            assert!(e.contains("no setting nope"), "{bad}: {e}");
        }
        let gerber = outputs().into_iter().find(|(_, k)| matches!(k, coppercraft_outjob::Kind::Gerber(_))).unwrap().0;
        let e = s.run("outjob.output.set", json!({"job": "JLCPCB.ccoutjob", "output": gerber, "settings": {"nope": 1}})).unwrap_err().to_string();
        assert!(e.contains("no setting nope") && e.contains("exclude") && e.contains("absolute"), "{e}");
        s.run("outjob.output.set", json!({"job": "JLCPCB.ccoutjob", "output": gerber, "settings": {"exclude": [], "absolute": false}})).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_output_move_by_a_huge_number_stays_in_its_container() {
        let (dir, mut s) = project("movehuge");
        let j = job(&dir);
        let c = j.containers.iter().find(|c| c.outputs.len() > 1).unwrap();
        let (cname, oname, last) = (c.name.clone(), c.outputs[1].name.clone(), c.outputs.len() - 1);
        let output = format!("{cname}/{oname}");
        let r = s.run("outjob.output.move", json!({"job": "JLCPCB.ccoutjob", "output": output, "by": i64::MAX})).unwrap();
        assert_eq!(r["index"], last);
        assert_eq!(job(&dir).containers.iter().find(|c| c.name == cname).unwrap().outputs[last].name, oname);
        let r = s.run("outjob.output.move", json!({"job": "JLCPCB.ccoutjob", "output": output, "by": i64::MIN})).unwrap();
        assert_eq!(r["index"], 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn moving_an_output_by_zero_in_the_middle_does_not_say_it_is_at_an_end() {
        let (dir, mut s) = project("movezero");
        let mut j = coppercraft_outjob::OutJob::new("z");
        let outputs = ["A", "B", "C"].map(|n| coppercraft_outjob::Output::new(n, coppercraft_outjob::Kind::Netlist(Default::default()))).to_vec();
        j.containers.push(coppercraft_outjob::Container { name: "C".into(), folder: "c".into(), zip: false, outputs, extra: Default::default() });
        std::fs::write(dir.join("z.ccoutjob"), j.to_text()).unwrap();
        let r = s.run("outjob.output.move", json!({"job": "z.ccoutjob", "output": "C/B", "by": 0})).unwrap();
        assert_eq!(r["index"], 1);
        assert_eq!(r["message"], "B is already in the middle of C");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_undo_refused_for_an_outside_change_keeps_its_history() {
        let (dir, mut s) = project("undo-outside");
        let file = dir.join("JLCPCB.ccoutjob");
        let before = std::fs::read_to_string(&file).unwrap();
        let output = "Validation/Electrical Rules Check";
        let r = s.run("outjob.output.enable", json!({"job": "JLCPCB.ccoutjob", "output": output, "enabled": false})).unwrap();
        assert_eq!(r["enabled"], false, "{r}");
        let after = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, format!("{after}\n")).unwrap();
        let e = s.run("outjob.undo", json!({"job": "JLCPCB.ccoutjob"})).unwrap_err().to_string();
        assert!(e.contains("changed outside CopperCraft"), "{e}");
        std::fs::write(&file, &after).unwrap();
        let r = s.run("outjob.undo", json!({"job": "JLCPCB.ccoutjob"})).unwrap();
        assert_eq!(r["undo"], format!("Disable {output}"), "{r}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
        std::fs::write(&file, format!("{before}\n")).unwrap();
        let e = s.run("outjob.redo", json!({"job": "JLCPCB.ccoutjob"})).unwrap_err().to_string();
        assert!(e.contains("changed outside CopperCraft"), "{e}");
        std::fs::write(&file, &before).unwrap();
        let r = s.run("outjob.redo", json!({"job": "JLCPCB.ccoutjob"})).unwrap();
        assert_eq!(r["redo"], format!("Disable {output}"), "{r}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), after);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn adding_to_a_group_uses_a_container_with_that_name() {
        let (dir, mut s) = project("samename");
        let mut j = coppercraft_outjob::OutJob::new("e");
        j.containers.push(coppercraft_outjob::Container { name: "Validation".into(), folder: "Validation/{project}-{date}".into(), zip: false, outputs: vec![], extra: Default::default() });
        std::fs::write(dir.join("empty.ccoutjob"), j.to_text()).unwrap();
        let r = s.run("outjob.output.add", json!({"job": "empty.ccoutjob", "kind": "design_check"})).unwrap();
        assert_eq!(r["output"], "Validation/Design Check");
        let now = coppercraft_outjob::OutJob::parse(&std::fs::read_to_string(dir.join("empty.ccoutjob")).unwrap()).unwrap();
        assert_eq!(now.containers.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_job_that_refuses_halfway_writes_no_output() {
        let (dir, mut s) = project("atomic");
        let mut j = coppercraft_outjob::OutJob::new("a");
        j.containers.push(coppercraft_outjob::Container { name: "Fab".into(), folder: "fab".into(), zip: false, outputs: vec![coppercraft_outjob::Output::new("G", coppercraft_outjob::Kind::Gerber(Default::default()))], extra: Default::default() });
        j.containers.push(coppercraft_outjob::Container { name: "Model".into(), folder: "model".into(), zip: false, outputs: vec![coppercraft_outjob::Output::new("S", coppercraft_outjob::Kind::Step)], extra: Default::default() });
        std::fs::write(dir.join("atomic.ccoutjob"), j.to_text()).unwrap();
        let out = dir.join("out");
        let e = s.run("outjob.run", json!({"job": "atomic.ccoutjob", "dir": out})).unwrap_err().to_string();
        assert!(e.contains("no outline"), "{e}");
        assert!(!out.exists(), "an output before the refusal was written");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_export_set_names_the_path_and_the_fix() {
        let (dir, mut s) = project("missingjob");
        let e = s.run("outjob.run", json!({"job": "Nope.ccoutjob", "dir": dir.join("out")})).unwrap_err().to_string();
        assert!(e.contains("could not read") && e.contains("Nope.ccoutjob") && e.contains("project.add_template"), "{e}");
        assert!(!dir.join("out").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn running_a_job_with_an_unknown_only_refuses_and_names_the_choices() {
        let (dir, mut s) = project("onlyname");
        let e = s.run("outjob.run", json!({"job": "JLCPCB.ccoutjob", "only": "Nope"})).unwrap_err().to_string();
        assert!(e.contains("Nope") && e.contains("Gerber"), "{e}");
        assert!(!dir.join("Project Outputs").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
