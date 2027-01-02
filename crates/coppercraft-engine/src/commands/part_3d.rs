//! 3D for library parts: the extruded bodies of a footprint (Altium's component body objects)
//! and a STEP model kept beside the library, as the PCB library editor's 3D Body tool does.
//!
//! A part's model is a file next to its .cclib (`models/<name>.step`), so it is versioned with
//! the library in git and a part opens anywhere the library does. Update PCB embeds the STEP
//! file into the board project, so a board does not need the library folder to show it in 3D.

use super::carry::{Carry, stock};
use super::part::{edit, fp_layer, open_part, summary};
use super::{Len, P};
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::geom::{Point, Rect, mm, pt};
use coppercraft_model::{Model, Param, Project, pcb};
use coppercraft_engine_core::footprints::same_file;
use coppercraft_parts::{Part, whole_paths};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub fn all() -> Vec<&'static Command> {
    vec![&PART_BODY_ADD, &PART_BODY_SET, &PART_BODY_REMOVE, &PART_MODEL_SET]
}

fn corners(r: Rect) -> Vec<Point> {
    vec![r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)]
}

/// The box round a footprint's pads, empty when it has none.
pub fn pad_box(fp: &pcb::Footprint) -> Rect {
    fp.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(coppercraft_parts::tidy::pad_rect(p)) } else { None }).fold(Rect::EMPTY, Rect::union)
}

/// The bounding box of the tracks on `layers`.
pub(super) fn track_box(fp: &pcb::Footprint, layers: &[pcb::Layer]) -> Rect {
    let mut r = Rect::EMPTY;
    for i in &fp.items {
        if let pcb::Kind::Track { layer, a, b, .. } = &i.kind
            && layers.contains(layer)
        {
            r.add(*a);
            r.add(*b);
        }
    }
    r
}

/// The outline a body takes when none is given: where `from` says. `auto` is the assembly
/// drawing (Mechanical 13) if the footprint has one, else the silk outline, else the pads.
fn outline_from(p: &Part, from: &str) -> Result<Vec<Point>> {
    let fp = &p.footprint;
    let assembly = || track_box(fp, &[pcb::Layer::Mechanical(13)]);
    let silk = || track_box(fp, &[pcb::Layer::TopOverlay]);
    let r = match from.to_ascii_lowercase().as_str() {
        "auto" | "" => [assembly(), silk(), pad_box(fp)].into_iter().find(|r| !r.is_empty()).unwrap_or(Rect::EMPTY),
        "assembly" => assembly(),
        "silk" => silk(),
        "pads" => pad_box(fp),
        "courtyard" => track_box(fp, &[pcb::Layer::COURTYARD]),
        f => return Err(Error::Refused(format!("`from` is auto, assembly, silk, pads or courtyard, not \"{f}\""))),
    };
    if r.is_empty() {
        return Err(Error::Refused(format!("`{}` has nothing on `{from}` to take the outline from; draw it first (part.graphic.add, part.pad.add), or give `rect` or `outline`", p.id)));
    }
    Ok(corners(r))
}

#[derive(Deserialize, Default)]
struct Shape {
    rect: Option<[P; 2]>,
    outline: Option<Vec<P>>,
    from: Option<String>,
}

impl Shape {
    fn given(&self) -> bool {
        self.rect.is_some() || self.outline.is_some() || self.from.is_some()
    }
    fn resolve(&self, p: &Part) -> Result<Vec<Point>> {
        match (&self.rect, &self.outline, &self.from) {
            (Some([a, b]), None, None) => {
                let (a, b) = (a.pt(), b.pt());
                if a.x == b.x || a.y == b.y {
                    return Err(Error::Refused("`rect` needs two corners that differ both ways".into()));
                }
                Ok(corners([a, b].into_iter().collect()))
            }
            (None, Some(o), None) if o.len() >= 3 => Ok(o.iter().map(|q| q.pt()).collect()),
            (None, Some(_), None) => Err(Error::Refused("`outline` needs at least 3 points".into())),
            (None, None, from) => outline_from(p, from.as_deref().unwrap_or("auto")),
            _ => Err(Error::Refused("give one of `rect` ([a, b]), `outline` (points) or `from`".into())),
        }
    }
}

fn bodies_json(p: &Part) -> Value {
    json!(p.footprint.bodies.iter().enumerate().map(|(i, b)| json!({
        "body": i + 1, "layer": format!("{:?}", b.layer), "height": b.height, "standoff": b.standoff,
        "points": b.outline.len(), "model": b.has_model(), "file": b.file, "placement": b.placement,
    })).collect::<Vec<_>>())
}

fn body_index(p: &Part, n: Option<usize>) -> Result<usize> {
    let count = p.footprint.bodies.len();
    let n = n.unwrap_or(1);
    if n == 0 || n > count {
        return Err(Error::Refused(if count == 0 { format!("`{}` has no 3D body; add one with part.body.add", p.id) } else { format!("`{}` has {count} 3D bod{} (numbered from 1), not {n}", p.id, if count == 1 { "y" } else { "ies" }) }));
    }
    Ok(n - 1)
}

cmd!(PART_BODY_ADD, "part.body.add", "Place 3D Body", "Add an extruded 3D body to an open part's footprint, as Place > 3D Body in the PCB library editor does: the package's outline, `height` above the board (from the datasheet's package drawing) and `standoff` (the gap under the body, zero or more, default 0). The outline is `rect` ([a, b] corners), `outline` (3 or more points), or taken from the footprint with `from`: assembly (Mechanical 13), silk, pads or courtyard; with none of these it is the assembly drawing if there is one, else the silk outline, else the pads. `layer` (default assembly, Mechanical 13) is a mechanical layer. The 3D view, STEP export and the DRC height checks use the body. The part turns Unverified. Returns the `bodies`, numbered from 1.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "rect": [["-0.8mm", "-0.4mm"], ["0.8mm", "0.4mm"]], "height": "0.45mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, height: Len, standoff: Option<Len>, layer: Option<String>, #[serde(flatten)] shape: Shape }
        let a: A = params("part.body.add", v)?;
        if a.height.0 <= 0 {
            return Err(Error::Refused("`height` is the body's height above the board, more than 0 (take it from the datasheet's package drawing)".into()));
        }
        if a.standoff.is_some_and(|l| l.0 < 0) {
            return Err(Error::Refused("`standoff` is the gap under the body, zero or more (leave it out for 0)".into()));
        }
        let layer = a.layer.as_deref().map(fp_layer).transpose()?.unwrap_or(pcb::Layer::Mechanical(13));
        let p = super::part::draw(s, &a.part)?;
        let outline = a.shape.resolve(p)?;
        p.footprint.bodies.push(pcb::Body { layer, outline, standoff: a.standoff.map_or(0, |l| l.0), height: a.height.0, ..pcb::Body::for_model(vec![], None) });
        let mut out = summary(p);
        out["bodies"] = bodies_json(p);
        Ok(out)
    });

cmd!(PART_BODY_SET, "part.body.set", "3D Body Properties", "Change a 3D body of an open part (`body`, numbered from 1, default 1): `height`, `standoff` (zero or more), `layer`, the outline (`rect`, `outline` or `from`, as part.body.add), and where its STEP model sits: `offset` ([x, y] of the model origin), `angle` (degrees about Z), `rotation` ([x, y, z] degrees about the model's own axes), `dz` (height of the model origin above the body's layer) and `scale` ([x, y, z] along the model's own axes, 1 for its real size; negative mirrors it). Only the fields you give change. The part turns Unverified.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "body": 1, "height": "0.5mm", "dz": "0mm"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, body: Option<usize>, height: Option<Len>, standoff: Option<Len>, layer: Option<String>, offset: Option<P>, angle: Option<f64>, rotation: Option<[f64; 3]>, dz: Option<Len>, scale: Option<[f64; 3]>, #[serde(flatten)] shape: Shape }
        let a: A = params("part.body.set", v)?;
        if a.height.is_some_and(|h| h.0 <= 0) {
            return Err(Error::Refused("`height` is more than 0".into()));
        }
        if a.standoff.is_some_and(|l| l.0 < 0) {
            return Err(Error::Refused("`standoff` is the gap under the body, zero or more".into()));
        }
        if a.scale.is_some_and(|k| k.contains(&0.0)) {
            return Err(Error::Refused("`scale` has no 0 in it: [1, 1, 1] is the model's real size".into()));
        }
        let layer = a.layer.as_deref().map(fp_layer).transpose()?;
        let p = edit(s, &a.part)?;
        let i = body_index(p, a.body)?;
        let outline = a.shape.given().then(|| a.shape.resolve(p)).transpose()?;
        let b = &mut p.footprint.bodies[i];
        if let Some(h) = a.height { b.height = h.0 }
        if let Some(h) = a.standoff { b.standoff = h.0 }
        if let Some(l) = layer { b.layer = l }
        if let Some(o) = outline { b.outline = o }
        if a.offset.is_some() || a.angle.is_some() || a.rotation.is_some() || a.dz.is_some() || a.scale.is_some() {
            let mut m = b.model_place();
            if let Some(o) = a.offset { m.offset = o.pt() }
            if let Some(x) = a.angle { m.angle = x }
            if let Some(x) = a.rotation { m.rotation = x }
            if let Some(x) = a.dz { m.dz = x.0 }
            if let Some(x) = a.scale { m.scale = x }
            b.placement = Some(m);
        }
        let mut out = summary(p);
        out["bodies"] = bodies_json(p);
        Ok(out)
    });

cmd!(PART_BODY_REMOVE, "part.body.remove", "Remove 3D Body", "Remove a 3D body of an open part (`body`, numbered from 1, default 1). The part turns Unverified.", edits: true,
    example: json!({"part": "RES-0603-WIDE", "body": 1}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, body: Option<usize> }
        let a: A = params("part.body.remove", v)?;
        let p = edit(s, &a.part)?;
        let i = body_index(p, a.body)?;
        p.footprint.bodies.remove(i);
        let mut out = summary(p);
        out["bodies"] = bodies_json(p);
        Ok(out)
    });

/// The folder a part's models are in: beside the library file it comes from, or, for the one open
/// in the editor, beside the file `part.save` writes.
pub(super) fn library_dir(s: &Session, part: &Part) -> Option<PathBuf> {
    let listed = s.library.get(&part.id).is_some_and(|p| p == part || !s.part_files.contains_key(&part.id)) || s.footprints.iter().any(|f| f.part == *part);
    if listed && !s.editing.contains(part) { return s.listed_dir(part) }
    super::part_fp::save_path(s, &part.id)?.parent().map(Path::to_path_buf)
}

/// Where a part's model file is: `${VAR}` paths expand, relative ones sit beside the library.
fn resolve(dir: Option<&Path>, model: &str) -> Option<PathBuf> {
    let p = Path::new(model);
    let file = if model.starts_with("${") { coppercraft_models::expand(model) } else if p.is_absolute() { Some(p.to_path_buf()) } else { dir.map(|d| d.join(p)) };
    file.map(coppercraft_models::step_file)
}

/// Make `part`'s model paths whole, for use away from its library. In the library `into` it names
/// the models that one has as it does.
pub(super) fn whole_model_paths(s: &Session, part: &mut Part, into: Option<PathBuf>) {
    let Some(dir) = library_dir(s, part) else { return };
    if into.as_deref().and_then(Path::parent).is_some_and(|to| same_file(to, &dir)) { return }
    whole_paths(&dir, part.models_mut());
    if let Some(file) = into { Carry::new(s, &file).take(part.models_mut(), false) }
}

fn checked_step(name: &str, bytes: Vec<u8>) -> Result<Vec<u8>> {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext != "step" && ext != "stp" {
        return Err(Error::Refused(format!("{name} is not a STEP file (.step or .stp); export the model from your CAD tool as STEP AP214 or AP203")));
    }
    if !bytes.iter().take(64).copied().collect::<Vec<u8>>().windows(12).any(|w| w == b"ISO-10303-21") {
        return Err(Error::Refused(format!("{name} does not start like a STEP file (ISO-10303-21); export it again as STEP")));
    }
    Ok(bytes)
}

pub(super) fn check_step(path: &Path) -> Result<Vec<u8>> {
    let bytes = std::fs::read(path).map_err(|e| Error::Refused(format!("cannot read {}: {e}", path.display())))?;
    checked_step(&path.display().to_string(), bytes)
}

cmd!(PART_MODEL_SET, "part.model.set", "3D Model", "Attach a STEP model to an open part, or remove it (`path` empty). `path` is a .step or .stp file, absolute or relative to the library folder. A file outside the library folder is copied into `<library folder>/models/` (unless `copy` is false), so the model travels with the .cclib in git; the part keeps the path relative to the library. It gets another name when a part there names a missing file of that name. Save the project first so the library folder is known. With `copy` false a model inside the library's or the project's folder stays a link, and one outside is copied there at the next save. A `${VAR}` path (a KiCad model folder) is kept as given, and a file of KiCad's own model folder is named by such a path, never copied. Update PCB embeds the model in the board, shown in the 3D view and STEP export; place it with part.body.set (`offset`, `rotation`, `dz`, `scale`) once the part has a body (part.body.add). A part can have more models: give the `body` (numbered from 1, see part.body.set) that places each further one, and an empty `path` with a `body` takes it off again. The part turns Unverified.", edits: true, effect: Files,
    example: json!({"part": "RES-0603-WIDE", "path": "models/R_0603.step"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, path: String, body: Option<usize>, #[serde(default = "yes")] copy: bool }
        fn yes() -> bool { true }
        let a: A = params("part.model.set", v)?;
        super::footprint::needs_part(&a.part)?;
        let p = open_part(s, &a.part)?;
        let body = a.body.map(|n| body_index(p, Some(n))).transpose()?;
        if let Some(i) = body && p.model3d.is_empty() && !a.path.trim().is_empty() {
            return Err(Error::Refused(format!("`{}` has no model yet: attach the first one without `body`, then a further one to body {}", p.id, i + 1)));
        }
        // The part's own model needs a body too, before others take them all.
        let own = body.map(|_| p.footprint.clone().carrier(|_| vec![]));
        if body.is_some() && own == body && !a.path.trim().is_empty() {
            return Err(Error::Refused(format!("body {} places the part's own model: leave `body` out to change that one, or add a body for this one (part.body.add)", a.body.unwrap_or(1))));
        }
        let set = |p: &mut Part, path: &str| match body {
            Some(i) => if let Some(b) = p.footprint.bodies.get_mut(i) { b.file = path.to_string() },
            None => p.model3d = path.to_string(),
        };
        let path = a.path.trim();
        if path.is_empty() {
            let p = edit(s, &a.part)?;
            set(p, "");
            let mut out = summary(p);
            out["model"] = json!("");
            return Ok(out);
        }
        let lib = super::part_fp::save_path(s, &a.part);
        let dir = lib.as_ref().and_then(|f| f.parent().map(|d| super::carry::here(d).to_path_buf()));
        let Some(file) = resolve(dir.as_deref(), path) else {
            return Err(Error::Refused(if path.starts_with("${") { format!("{path} names a folder variable that is not set; set it, or give a path to the file") } else { "save the project first (project.save), so the library folder is known, or give an absolute `path`".into() }));
        };
        let bytes = check_step(&file)?;
        let mut stored = path.to_string();
        if !path.starts_with("${") {
            if let Some(name) = stock(&file) {
                stored = name;
            } else if let (Some(lib), Some(dir)) = (&lib, dir.as_deref()) {
                let inside = file.canonicalize().ok().zip(dir.canonicalize().ok()).and_then(|(f, d)| f.strip_prefix(d).ok().map(Path::to_path_buf));
                match inside {
                    Some(rel) => stored = rel.to_string_lossy().replace('\\', "/"),
                    None if a.copy => {
                        let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        stored = format!("models/{name}");
                        let there = super::carry::spelled(dir, &stored);
                        let dest = dir.join(&stored);
                        if there.iter().map(|n| dir.join(n)).chain([dest]).any(|f| f.exists() && std::fs::read(f).ok().as_deref() != Some(bytes.as_slice())) {
                            return Err(Error::Refused(format!("{} already holds a different model named {name}; rename the file you are attaching, or attach the one there (`path`: \"models/{name}\")", dir.join("models").display())));
                        }
                        stored = match there.into_iter().next() {
                            Some(same) => same,
                            None => super::carry::attach(s, lib, &a.part, &file, &bytes, |p| set(p, ""))
                                .ok_or_else(|| Error::Refused(format!("cannot copy {name} into {}: check that you may write there and that the disk is not full", dir.join("models").display())))?,
                        };
                    }
                    None => stored = file.to_string_lossy().to_string(),
                }
            } else {
                stored = file.to_string_lossy().to_string();
            }
        }
        let p = edit(s, &a.part)?;
        set(p, &stored);
        let mut out = summary(p);
        out["model"] = json!(stored);
        out["bytes"] = json!(bytes.len());
        if p.footprint.bodies.is_empty() {
            out["note"] = json!("the part has no 3D body yet: Update PCB adds one around the pads; part.body.add draws it from the package drawing");
        }
        Ok(out)
    });

/// A part's footprint for a board: the library copy, with the part's STEP models embedded in the
/// project and linked from the bodies that place them (one is added around the pads when there is
/// none). Returns a warning when a model cannot be read; with none the board shows a generated body.
pub fn footprint_with_model(s: &mut Session, part: &Part) -> (pcb::Footprint, Option<String>) {
    let dir = library_dir(s, part);
    embed_model(&mut s.project, dir.as_deref(), part)
}

/// [`footprint_with_model`] for looking at a part without placing it: the session is left alone,
/// and the models the footprint uses come back in a project of their own.
pub fn preview_footprint(s: &Session, part: &Part) -> (pcb::Footprint, Project) {
    let used = |id| part.footprint.bodies.iter().any(|b| b.model == Some(id));
    let models = s.project.models.iter().filter(|m| used(m.id)).cloned().collect::<Vec<_>>();
    let mut scratch = Project { models: models.into(), next_id: s.project.next_id, ..Default::default() };
    let (fp, _) = embed_model(&mut scratch, library_dir(s, part).as_deref(), part);
    (fp, scratch)
}

fn embed_model(project: &mut Project, dir: Option<&Path>, part: &Part) -> (pcb::Footprint, Option<String>) {
    let mut fp = part.footprint.clone();
    if fp.bodies.iter().any(|b| b.model.is_some()) {
        return (fp, None);
    }
    let mut why = vec![];
    let own = part.model3d.as_str();
    if own.starts_with("${") {
        // Read where it is. A footprint that says nothing about models shows KiCad's stock ones.
        if fp.bodies.iter().any(|b| b.placement.is_some() || !b.file.is_empty()) {
            let at = carrier(&mut fp);
            fp.bodies[at].file = own.into();
        }
    } else if !own.is_empty() {
        match embed(project, dir, own, None) {
            Ok(id) => link_model(&mut fp, id),
            Err(e) => why.push(format!("{}: 3D model {own} not used ({e}); the board shows a generated body", part.id)),
        }
    }
    for b in fp.bodies.iter_mut().filter(|b| !b.file.is_empty() && !b.file.starts_with("${")) {
        let file = std::mem::take(&mut b.file);
        match embed(project, dir, &file, None) {
            Ok(id) => b.model = Some(id),
            Err(e) => why.push(format!("{}: further 3D model {file} of footprint {} not used ({e}); the board goes without it", part.id, part.footprint.name)),
        }
    }
    (fp, (!why.is_empty()).then(|| why.join("; ")))
}

fn remember(project: &mut Project, name: String, bytes: Vec<u8>, kicad: Option<String>) -> coppercraft_model::Id {
    if let Some(m) = project.models.iter().find(|m| m.name == name && m.step == bytes && (kicad.is_none() || m.kicad == kicad)) {
        return m.id;
    }
    let id = project.new_id();
    project.models.push(Model { kicad, ..Model::new(id, name, bytes) });
    id
}

/// The STEP file at `path` as a model of `project`, added unless it has it.
fn embed(project: &mut Project, dir: Option<&Path>, path: &str, kicad: Option<String>) -> Result<coppercraft_model::Id> {
    let (bytes, name) = read_model(dir, path)?;
    Ok(remember(project, name, bytes, kicad))
}

/// A STEP model given by its bytes, as one embedded in a KiCad board, added unless the project has it.
pub(super) fn embed_bytes(project: &mut Project, name: &str, bytes: Vec<u8>, kicad: Option<String>) -> Result<coppercraft_model::Id> {
    let bytes = checked_step(name, bytes)?;
    Ok(remember(project, name.to_string(), bytes, kicad))
}

/// A model file's bytes and name.
pub(super) fn read_model(dir: Option<&Path>, path: &str) -> Result<(Vec<u8>, String)> {
    let file = resolve(dir, path).ok_or_else(|| Error::Refused(if path.starts_with("${") { "its folder variable is not set" } else { "it is relative to the library folder, which is not known here (save the project first)" }.into()))?;
    Ok((check_step(&file)?, file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))
}

/// Embed the models that `project`'s boards name by their files, such as those with a `${VAR}` path
/// for a file format that holds only the models themselves. `place` gives where to read each, or
/// None to leave it. The ones that cannot be read stay as they are; returns those files.
pub(super) fn embed_named(project: &mut Project, place: impl Fn(&str) -> Option<String>, kicad: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let mut done = std::collections::BTreeMap::new();
    for bi in 0..project.boards.len() {
        for ci in 0..project.boards[bi].components.len() {
            for i in 0..project.boards[bi].components[ci].footprint.bodies.len() {
                let b = &project.boards[bi].components[ci].footprint.bodies[i];
                if b.model.is_some() || b.file.is_empty() {
                    continue;
                }
                let file = b.file.clone();
                let Some(from) = place(&file) else { continue };
                let tag = kicad(&file);
                let id = *done.entry(file).or_insert_with(|| embed(project, None, &from, tag).ok());
                if id.is_some() {
                    let b = &mut project.boards[bi].components[ci].footprint.bodies[i];
                    (b.model, b.file) = (id, String::new());
                }
            }
        }
    }
    done.into_iter().filter(|(_, id)| id.is_none()).map(|(file, _)| file).collect()
}

/// Embed the `kicad-embed://` models of a KiCad board whose bytes `read` gives. Returns the files
/// no model could be made from.
pub(super) fn embed_embedded(project: &mut Project, read: impl Fn(&str) -> Option<Vec<u8>>, kicad: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let mut done: std::collections::BTreeMap<String, Option<coppercraft_model::Id>> = Default::default();
    for bi in 0..project.boards.len() {
        for ci in 0..project.boards[bi].components.len() {
            for i in 0..project.boards[bi].components[ci].footprint.bodies.len() {
                let b = &project.boards[bi].components[ci].footprint.bodies[i];
                let file = b.file.clone();
                if b.model.is_some() || !file.starts_with("kicad-embed://") {
                    continue;
                }
                let id = *done.entry(file.clone()).or_insert_with(|| {
                    let name = file.strip_prefix("kicad-embed://")?;
                    let bytes = read(name)?;
                    embed_bytes(project, name, bytes, kicad(&file)).ok()
                });
                if let Some(id) = id {
                    let b = &mut project.boards[bi].components[ci].footprint.bodies[i];
                    (b.model, b.file) = (Some(id), String::new());
                }
            }
        }
    }
    done.into_iter().filter(|(_, id)| id.is_none()).map(|(file, _)| file).collect()
}

/// STEP models by the footprint name that uses them and their path: the model's name and its bytes.
pub type Models = std::collections::BTreeMap<(String, String), (String, Vec<u8>)>;

/// The STEP files of `parts` by footprint name and path, as (file name, bytes), for a library
/// export, and a warning for each model that could not be read. `library` is the .cclib the parts
/// came from (its folder holds their `models/`); without it each part's own library folder is used.
pub fn models_by_footprint(s: &Session, library: Option<&Path>, parts: &[Part]) -> (Models, Vec<String>) {
    let (mut out, mut warnings) = (Models::new(), vec![]);
    for p in parts.iter().filter(|p| !p.symbol_only()) {
        let dir = library.and_then(Path::parent).map(Path::to_path_buf).or_else(|| library_dir(s, p));
        for model in p.models() {
            let key = (p.footprint.name.clone(), model.to_string());
            if out.contains_key(&key) {
                continue;
            }
            match read_model(dir.as_deref(), model) {
                Ok((bytes, name)) => drop(out.insert(key, (name, bytes))),
                Err(e) => warnings.push(format!("{}: 3D model {model} of footprint {} left out: {e}", p.id, p.footprint.name)),
            }
        }
    }
    // A library of parts that link models this machine does not have says so once.
    if warnings.len() > 5 {
        warnings = vec![format!("{} 3D models were left out because their files could not be read; the first: {}", warnings.len(), warnings[0])];
    }
    (out, warnings)
}

/// Give `fp` the models `old`, a copy of it, has: the first on the carrier, each further one on the
/// body with its number.
pub(super) fn keep_models(fp: &mut pcb::Footprint, old: &pcb::Footprint) {
    let mut had = old.bodies.iter().enumerate().filter_map(|(i, b)| b.model.map(|id| (i, id)));
    if let Some((_, id)) = had.next() {
        link_model(fp, id);
    }
    for (i, id) in had {
        if let Some(b) = fp.bodies.get_mut(i).filter(|b| !b.has_model()) {
            b.model = Some(id);
        }
    }
}

/// Link model `id` from the body that carries the part's model.
pub fn link_model(fp: &mut pcb::Footprint, id: coppercraft_model::Id) {
    let at = carrier(fp);
    fp.bodies[at].model = Some(id);
}

/// The body that carries a part's own model, added around the pads when there is none.
pub(super) fn carrier(fp: &mut pcb::Footprint) -> usize {
    fp.carrier(|fp| Some(pad_box(fp)).filter(|r| !r.is_empty()).map(corners).unwrap_or_default())
}

/// Give a freshly generated footprint a body, as Altium's footprint wizards do: the outline of
/// its assembly or silk drawing (else its pads) at a height the package name suggests. The height
/// is an estimate and the body says so; part.body.set puts in the datasheet's number.
pub fn add_estimated_body(fp: &mut pcb::Footprint) {
    if !fp.bodies.is_empty() {
        return;
    }
    let r = [track_box(fp, &[pcb::Layer::Mechanical(13)]), track_box(fp, &[pcb::Layer::TopOverlay]), pad_box(fp)].into_iter().find(|r| !r.is_empty());
    let Some(r) = r else { return };
    let c = pcb::Component { part: Default::default(),
        id: coppercraft_model::Id(0), origin: None, designator: "X".into(),
        placement: coppercraft_model::geom::BoardPlacement { at: pt(0, 0), rotation: 0.0, mirror: false },
        footprint: fp.clone(), params: vec![], unique_id: String::new(), locked: false,
    };
    let height = coppercraft_3d::bodies::default_height(&c);
    fp.bodies.push(pcb::Body {
        height: mm(height),
        params: vec![Param { name: "Source".into(), value: "estimated from the package name; set the datasheet height with part.body.set".into() }],
        ..pcb::Body::for_model(corners(r), None)
    });
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    const STEP: &[u8] = b"ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";

    fn project(name: &str) -> (Session, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("coppercraft-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
        (s, dir)
    }

    fn part(s: &mut Session) {
        s.run("part.new", json!({"id": "BOX-1", "prefix": "U"})).unwrap();
        s.run("part.pin.add", json!({"part": "BOX-1", "at": ["-300mil", "0mil"], "side": "left", "name": "A"})).unwrap();
        s.run("part.pin.add", json!({"part": "BOX-1", "at": ["300mil", "0mil"], "side": "right", "name": "B"})).unwrap();
        s.run("part.pad.add", json!({"part": "BOX-1", "at": ["-1mm", "0mm"], "size": ["0.8mm", "0.8mm"], "name": "1"})).unwrap();
        s.run("part.pad.add", json!({"part": "BOX-1", "at": ["1mm", "0mm"], "size": ["0.8mm", "0.8mm"], "name": "2"})).unwrap();
    }

    #[test]
    fn bodies_are_added_changed_and_removed() {
        let (mut s, dir) = project("part-body");
        part(&mut s);
        let e = s.run("part.body.add", json!({"part": "BOX-1", "height": "0mm"})).unwrap_err().to_string();
        assert!(e.contains("more than 0"), "{e}");
        // With no outline given it follows the pads, as the part has no assembly drawing.
        let r = s.run("part.body.add", json!({"part": "BOX-1", "height": "1.2mm", "standoff": "0.1mm"})).unwrap();
        assert_eq!(r["bodies"][0]["body"], 1);
        assert_eq!(r["bodies"][0]["points"], 4);
        let b = &super::open_part(&mut s, "BOX-1").unwrap().footprint.bodies[0];
        assert_eq!((b.height, b.standoff), (1_200_000, 100_000));
        assert_eq!(b.outline[0].x, -1_400_000);
        s.run("part.body.add", json!({"part": "BOX-1", "rect": [["-1mm", "-1mm"], ["1mm", "1mm"]], "height": "2mm", "layer": "mechanical1"})).unwrap();
        let r = s.run("part.body.set", json!({"part": "BOX-1", "body": 2, "height": "3mm", "dz": "0.2mm", "rotation": [0, 0, 90]})).unwrap();
        assert_eq!(r["bodies"][1]["height"], 3_000_000);
        assert!(r["bodies"][1]["placement"]["dz"] == 200_000, "{r}");
        let e = s.run("part.body.set", json!({"part": "BOX-1", "body": 3, "height": "1mm"})).unwrap_err().to_string();
        assert!(e.contains("2 3D bodies"), "{e}");
        assert!(s.run("part.body.add", json!({"part": "BOX-1", "height": "1mm", "from": "assembly"})).unwrap_err().to_string().contains("nothing on `assembly`"));
        assert!(s.run("part.body.add", json!({"part": "BOX-1", "height": "1mm", "from": "pads", "rect": [[0, 0], [1, 1]]})).unwrap_err().to_string().contains("give one of"));
        s.run("part.body.remove", json!({"part": "BOX-1", "body": 1})).unwrap();
        assert_eq!(super::open_part(&mut s, "BOX-1").unwrap().footprint.bodies.len(), 1);
        s.run("part.body.remove", json!({"part": "BOX-1"})).unwrap();
        assert!(s.run("part.body.remove", json!({"part": "BOX-1"})).unwrap_err().to_string().contains("no 3D body"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_pcb_embeds_no_model_for_a_part_already_on_the_board() {
        let (mut s, dir) = project("unused-model");
        part(&mut s);
        s.run("part.save", json!({"part": "BOX-1"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "BOX-1", "at": ["1000mil", "1000mil"]})).unwrap();
        s.run("sch.tools.annotate", json!({})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        // The part gains a model after it was placed: the placed footprint keeps its own bodies.
        std::fs::write(dir.join("late.step"), STEP).unwrap();
        s.run("part.model.set", json!({"part": "BOX-1", "path": "late.step"})).unwrap();
        s.run("part.save", json!({"part": "BOX-1"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert!(s.project.models.is_empty(), "nothing on the board uses it");
        // A part that is added gets it.
        s.run("sch.place.part", json!({"sheet": 0, "part": "BOX-1", "at": ["2000mil", "1000mil"]})).unwrap();
        s.run("sch.tools.annotate", json!({})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert_eq!(s.project.models.len(), 1);
        let used = s.project.boards[0].components.iter().filter(|c| c.footprint.bodies.iter().any(|b| b.model == Some(s.project.models[0].id))).count();
        assert_eq!(used, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_step_model_is_copied_beside_the_library_and_reaches_the_board() {
        let (mut s, dir) = project("part-model");
        part(&mut s);
        let outside = std::env::temp_dir().join(format!("coppercraft-part-model-src-{}", std::process::id()));
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("box.step"), STEP).unwrap();
        std::fs::write(outside.join("notes.txt"), b"hello").unwrap();
        let e = s.run("part.model.set", json!({"part": "BOX-1", "path": outside.join("notes.txt")})).unwrap_err().to_string();
        assert!(e.contains("not a STEP file"), "{e}");
        std::fs::write(outside.join("fake.step"), b"hello").unwrap();
        assert!(s.run("part.model.set", json!({"part": "BOX-1", "path": outside.join("fake.step")})).unwrap_err().to_string().contains("ISO-10303-21"));
        assert!(s.run("part.model.set", json!({"part": "BOX-1", "path": "models/nope.step"})).unwrap_err().to_string().contains("cannot read"));
        let r = s.run("part.model.set", json!({"part": "BOX-1", "path": outside.join("box.step")})).unwrap();
        assert_eq!(r["model"], "models/box.step");
        assert_eq!(std::fs::read(dir.join("models/box.step")).unwrap(), STEP);
        // Another file with the same name is not silently overwritten.
        std::fs::write(outside.join("box.step"), b"ISO-10303-21; other").unwrap();
        assert!(s.run("part.model.set", json!({"part": "BOX-1", "path": outside.join("box.step")})).unwrap_err().to_string().contains("different model"));
        // The same part from a relative path works and keeps the relative path.
        let r = s.run("part.model.set", json!({"part": "BOX-1", "path": "models/box.step"})).unwrap();
        assert_eq!(r["model"], "models/box.step");
        s.run("part.save", json!({"part": "BOX-1"})).unwrap();
        assert_eq!(coppercraft_parts::cclib::load(&dir.join("t.cclib")).unwrap()[0].model3d, "models/box.step");
        // Update PCB puts the model in the board, linked from a body.
        s.run("sch.place.part", json!({"sheet": 0, "part": "BOX-1", "at": ["1000mil", "1000mil"]})).unwrap();
        s.run("sch.tools.annotate", json!({})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert_eq!(s.project.models.len(), 1);
        assert_eq!(s.project.models[0].step, STEP);
        let body = &s.project.boards[0].components[0].footprint.bodies[0];
        assert_eq!(body.model, Some(s.project.models[0].id));
        // Clearing the model.
        let r = s.run("part.model.set", json!({"part": "BOX-1", "path": ""})).unwrap();
        assert_eq!(r["model"], "");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn a_model_without_a_body_is_up_to_date_and_is_kept_when_its_file_goes() {
        let (mut s, dir) = project("part-model-nobody");
        part(&mut s);
        let step = dir.join("box.step");
        std::fs::write(&step, STEP).unwrap();
        s.run("part.model.set", json!({"part": "BOX-1", "path": step})).unwrap();
        s.run("part.save", json!({"part": "BOX-1"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "BOX-1", "at": ["1000mil", "1000mil"]})).unwrap();
        s.run("sch.tools.annotate", json!({})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "30mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        let w = s.run("library.where_used", json!({"part": "BOX-1"})).unwrap();
        assert_eq!(w["out_of_date"], 0, "{w}");
        let r = s.run("pcb.tools.update_from_library", json!({})).unwrap();
        assert_eq!(r["count"], 0, "{r}");
        // The file goes missing: reloading says so and keeps the board's model.
        std::fs::remove_file(&step).unwrap();
        let d = s.project.boards[0].components[0].designator.clone();
        let name = s.project.boards[0].components[0].footprint.name.clone();
        let r = s.run("pcb.component.set", json!({"designator": d, "footprint": name})).unwrap();
        assert!(r["component"]["warnings"][0].as_str().is_some_and(|w| w.contains("box.step") && w.contains("is kept")), "{r}");
        assert!(s.project.boards[0].components[0].footprint.bodies.iter().any(|b| b.model.is_some()));
        let r = s.run("pcb.tools.update_footprint_from_library", json!({"designators": [d]})).unwrap();
        assert_eq!(r["warnings"].as_array().map(Vec::len), Some(1), "{r}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_project_without_its_model_files_opens_and_names_them() {
        let (mut s, dir) = project("model-gone");
        s.project.models.push(coppercraft_model::Model::new(coppercraft_model::Id(900), "tall-box".into(), STEP.to_vec()));
        let path = dir.join("Gone/Gone.ccprj");
        s.run("project.save", json!({"path": path})).unwrap();
        let file = path.with_file_name("models").join(format!("{}.step", s.project.models[0].sha256()));
        std::fs::remove_file(&file).unwrap();
        let r = s.run("project.open", json!({"path": path})).unwrap();
        let said = r["warnings"][0].as_str().unwrap();
        assert!(said.contains("tall-box") && said.contains(&*file.file_name().unwrap().to_string_lossy()), "{r}");
        std::fs::write(&file, STEP).unwrap();
        assert_eq!(s.run("project.open", json!({"path": path})).unwrap()["warnings"], json!([]));
    }

    #[test]
    fn a_models_placement_survives_altium_export_and_library_import() {
        let (mut s, dir) = project("part-altium-model");
        part(&mut s);
        let step = dir.join("box.step");
        std::fs::write(&step, STEP).unwrap();
        s.run("part.body.add", json!({"part": "BOX-1", "height": "2mm", "standoff": "0.3mm"})).unwrap();
        s.run("part.body.set", json!({"part": "BOX-1", "body": 1, "offset": ["0.5mm", "-0.25mm"], "angle": 90, "rotation": [90, 0, 180], "dz": "0.2mm"})).unwrap();
        s.run("part.model.set", json!({"part": "BOX-1", "path": step})).unwrap();
        s.run("part.save", json!({"part": "BOX-1"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "BOX-1", "at": ["1000mil", "1000mil"]})).unwrap();
        s.run("sch.tools.annotate", json!({})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "30mm"]})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        let out = dir.join("altium");
        s.run("export.altium", json!({"dir": out})).unwrap();
        let find = |ext: &str| std::fs::read_dir(&out).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))).unwrap_or_else(|| panic!("no .{ext} written"));
        let lib = dir.join("imported.cclib");
        let r = s.run("library.import.altium", json!({"files": [find("SchDoc"), find("PcbDoc")], "out": lib})).unwrap();
        assert_eq!(r["imported"], 1, "{r}");
        assert_eq!(r["models"], 1, "{r}");
        let part = coppercraft_parts::cclib::load(&lib).unwrap().remove(0);
        assert!(part.model3d.starts_with("models/") && dir.join(&part.model3d).is_file(), "{}", part.model3d);
        assert_eq!(std::fs::read(dir.join(&part.model3d)).unwrap(), STEP);
        let b = &part.footprint.bodies[0];
        let near = |a: i64, b: i64| (a - b).abs() < 20_000;
        let mp = b.placement.expect("the model keeps its placement");
        assert!(near(b.standoff, 300_000) && near(b.height, 2_000_000), "{b:?}");
        assert!(near(mp.offset.x, 500_000) && near(mp.offset.y, -250_000) && near(mp.dz, 200_000), "{mp:?}");
        assert!((mp.angle - 90.0).abs() < 0.01 && (mp.rotation[0] - 90.0).abs() < 0.01 && mp.rotation[1].abs() < 0.01 && (mp.rotation[2] - 180.0).abs() < 0.01, "{mp:?}");
        // Another model under the name the import wants is left alone.
        let first = dir.join(&part.model3d);
        std::fs::write(&first, b"ISO-10303-21; mine").unwrap();
        let r = s.run("library.import.altium", json!({"files": [find("SchDoc"), find("PcbDoc")], "out": lib})).unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), b"ISO-10303-21; mine", "{r}");
        let again = coppercraft_parts::cclib::load(&lib).unwrap().remove(0);
        assert_ne!(again.model3d, part.model3d, "{r}");
        assert_eq!(std::fs::read(dir.join(&again.model3d)).unwrap(), STEP);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_generated_footprint_comes_with_an_estimated_body() {
        let (mut s, dir) = project("part-gen-body");
        s.run("part.new", json!({"id": "IC-8", "prefix": "U"})).unwrap();
        s.run("part.footprint.generate", json!({"part": "IC-8", "kind": "soic", "dims": {"pins": 8}})).unwrap();
        let p = super::open_part(&mut s, "IC-8").unwrap();
        assert_eq!(p.footprint.bodies.len(), 1);
        let b = &p.footprint.bodies[0];
        assert!(b.height > 1_000_000 && b.outline.len() == 4 && b.params[0].value.contains("estimated"), "{b:?}");
        // The datasheet's height replaces the estimate.
        s.run("part.body.set", json!({"part": "IC-8", "height": "1.55mm"})).unwrap();
        assert_eq!(super::open_part(&mut s, "IC-8").unwrap().footprint.bodies[0].height, 1_550_000);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
