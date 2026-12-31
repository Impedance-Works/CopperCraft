//! Altium libraries into parts: SchLib symbols paired with PcbLib footprints (an IntLib holds
//! both), and the parts placed in SchDoc, PcbDoc and PrjPcb designs harvested the same way.
//!
//! Footprints are brought into one canonical form (item ids from 1, no nets, no origins, the
//! designator and comment strings as `.Designator` and `.Comment`), so a footprint used by fifty
//! parts or placed fifty times serialises the same each time and a `.cclib` keeps it once.

use crate::sch::{component, fonts};
use crate::{Error, file_name, pcb::board, prj};
use coppercraft_altium::sch::{Record, RecordType as T};
use coppercraft_model::pcb::{Footprint, Kind};
use coppercraft_model::sch::Component;
use coppercraft_model::{Id, Param, Project};
use coppercraft_parts::Part;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What a harvest found.
#[derive(Debug, Default)]
pub struct Harvest {
    pub parts: Vec<Part>,
    /// (symbol, reason) for symbols that did not become parts.
    pub skipped: Vec<(String, String)>,
    pub warnings: Vec<String>,
    /// Distinct footprints read (by name and geometry), before pairing.
    pub footprints: usize,
    /// Footprint names read; more footprints than names means some placed copies differ.
    pub footprint_names: usize,
    /// The STEP models of the parts' footprints (name, bytes). A body that holds one has its index
    /// here as its `file`, for the importer to put the file's own path in.
    pub models: Vec<(String, Vec<u8>)>,
}

/// A symbol and what it says about its part, before pairing with a footprint.
struct Sym {
    lib_ref: String,
    description: String,
    designator: String,
    params: Vec<Param>,
    units: Vec<coppercraft_model::sch::Symbol>,
    footprints: Vec<String>,
    /// For a placed part: its UniqueId, to find its own footprint on the board.
    unique_id: String,
    source: String,
}

#[derive(Default)]
struct Found {
    syms: Vec<Sym>,
    /// Footprints by name, each distinct geometry once, in the order first seen.
    fps: BTreeMap<String, Vec<Footprint>>,
    /// Board footprints by the UniqueId of their schematic part.
    placed: Vec<(String, Footprint)>,
    warnings: Vec<String>,
    dropped_models: usize,
    models: Vec<(String, Vec<u8>)>,
}

fn ext(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

fn read_err(p: &Path) -> impl Fn(coppercraft_altium::Error) -> Error + '_ {
    move |e| Error::Read { path: file_name(p), msg: e.to_string() }
}

/// Coordinates to 10 nm and angles to a millionth of a degree: placing a footprint rotated and
/// reading it back leaves a few nanometres of rounding that would make each copy look different.
fn snap(v: &mut serde_json::Value, coord: bool) {
    use serde_json::Value;
    match v {
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                snap(x, matches!(k.as_str(), "x" | "y" | "width" | "radius" | "diameter" | "hole" | "height" | "stroke" | "standoff" | "dz" | "a" | "b" | "at" | "centre" | "size" | "outline" | "holes" | "polygon"));
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| snap(x, coord)),
        Value::Number(n) if coord && n.is_i64() => *v = ((n.as_i64().unwrap_or(0) as f64 / 10.0).round() as i64 * 10).into(),
        Value::Number(n) if n.is_f64() => {
            let f = (n.as_f64().unwrap_or(0.0) * 1e6).round() / 1e6;
            *v = serde_json::Number::from_f64(if f == 0.0 { 0.0 } else { f }).map_or(Value::Null, Value::Number);
        }
        _ => {}
    }
}

/// Two footprints the same within rounding: same structure and text, lengths within 1 um (well below
/// any fab tolerance) and angles within a thousandth of a degree. Altium stores placed copies
/// rotated and moved, so they differ from the library by a fraction of a micron.
pub fn close(a: &Footprint, b: &Footprint) -> bool {
    use serde_json::Value;
    fn same(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w))),
            (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(v, w)| same(v, w)),
            (Value::Number(x), Value::Number(y)) if x.is_i64() && y.is_i64() => x.as_i64().unwrap_or(0).abs_diff(y.as_i64().unwrap_or(0)) <= 1000,
            (Value::Number(x), Value::Number(y)) => (x.as_f64().unwrap_or(0.0) - y.as_f64().unwrap_or(0.0)).abs() <= 1e-3,
            _ => a == b,
        }
    }
    a == b || (a.items.len() == b.items.len() && same(&serde_json::to_value(a).unwrap_or_default(), &serde_json::to_value(b).unwrap_or_default()))
}

/// A footprint in canonical form, as a library holds it: no nets, ids or origins; the placed
/// designator and comment strings (`designator`, `comment`) and their positions replaced by one
/// `.Designator` above the pads; geometry snapped (see [`snap`]), track ends and arcs in one
/// direction and items in a fixed order; the STEP models left out (counted in `dropped`; `harvest` keeps the files apart) but their placement kept on the body.
pub fn canonical(f: Footprint, designator: &str, comment: Option<&str>, dropped: &mut usize) -> Footprint {
    let mut f = f;
    f.items.retain(|it| !matches!(&it.kind, Kind::Text(t) if t.text == designator || t.text == ".Designator" || t.text == ".Comment" || comment == Some(t.text.as_str())));
    for b in &mut f.bodies {
        let had = b.model.take().is_some();
        *dropped += usize::from(had);
        b.origin = None;
        // The model's offset, rotation and height stay with the body, so a part that links the STEP file puts it where the design had it.
        if !had {
            b.placement = None;
        }
    }
    let mut v = serde_json::to_value(&f).expect("footprints serialize");
    snap(&mut v, false);
    let mut f: Footprint = serde_json::from_value(v).expect("a snapped footprint reads back");
    for it in &mut f.items {
        it.origin = None;
        it.net = None;
        match &mut it.kind {
            Kind::Pad(p) => p.net = None,
            Kind::Track { a, b, .. } if (a.x, a.y) > (b.x, b.y) => std::mem::swap(a, b),
            Kind::Arc { arc, .. } => {
                if arc.sweep < 0.0 {
                    arc.start = (arc.start + arc.sweep).rem_euclid(360.0);
                    arc.sweep = -arc.sweep;
                }
                // A full circle starts anywhere.
                if arc.sweep >= 360.0 {
                    arc.start = 0.0;
                }
            }
            _ => {}
        }
    }
    // Sort on lengths rounded to 0.1 mm so a copy a fraction of a micron off sorts the same way.
    fn coarse(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(o) => o.values_mut().for_each(coarse),
            serde_json::Value::Array(a) => a.iter_mut().for_each(coarse),
            serde_json::Value::Number(n) if n.is_i64() => *v = (n.as_i64().unwrap_or(0) as f64 / 1e5).round().into(),
            _ => {}
        }
    }
    let key = |it: &coppercraft_model::pcb::Item| serde_json::to_value(&it.kind).map(|mut v| { coarse(&mut v); v.to_string() }).unwrap_or_default();
    f.items.sort_by_cached_key(key);
    // One designator above the pads (or the origin), 1 mm high on the top silk.
    let top = f.items.iter().filter_map(|it| if let Kind::Pad(p) = &it.kind { Some(p.at.y + p.size.x.max(p.size.y) / 2) } else { None }).max().unwrap_or(0);
    f.items.push(coppercraft_model::pcb::Item { id: Id(0), origin: None, net: None, kind: Kind::Text(coppercraft_model::pcb::Text { layer: coppercraft_model::pcb::Layer::TopOverlay, at: coppercraft_model::geom::pt(0, top + 1_000_000), text: ".Designator".into(), height: 1_000_000, stroke: 150_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None }) });
    for (k, it) in f.items.iter_mut().enumerate() {
        it.id = Id(k as u64 + 1);
    }
    f
}

impl Found {
    /// Keep `f` under its name unless a copy within rounding is already there; gives the copy kept.
    fn footprint(&mut self, f: Footprint) -> Footprint {
        let v = self.fps.entry(f.name.clone()).or_default();
        if let Some(same) = v.iter().find(|g| close(g, &f)) {
            return same.clone();
        }
        v.push(f.clone());
        f
    }

    /// Every component footprint of a board (or a library footprint read as a one-part board).
    fn board(&mut self, doc: &coppercraft_altium::pcb::PcbDoc, file: &str) {
        let mut p = Project::new("harvest");
        let mut w = vec![];
        let b = board(&mut p, doc, file, &mut w);
        self.warnings.extend(crate::pcb::uneven_pads(doc, file, |c| b.components[c].footprint.name.clone()));
        self.warnings.extend(crate::pcb::not_held(doc, file, |c| b.components[c].footprint.name.clone()));
        for mut c in b.components.into_iter().map(|c| c.into_inner()) {
            for body in &mut c.footprint.bodies {
                let Some(m) = body.model.and_then(|id| p.models.iter().find(|m| m.id == id)).filter(|m| !m.step.is_empty()) else { continue };
                let at = self.models.iter().position(|(_, step)| *step == m.step).unwrap_or_else(|| {
                    self.models.push((m.name.clone(), m.step.clone()));
                    self.models.len() - 1
                });
                body.file = at.to_string();
            }
            let comment = coppercraft_model::param(&c.params, "Comment").map(str::to_string);
            let f = canonical(c.footprint, &c.designator, comment.as_deref(), &mut self.dropped_models);
            let f = self.footprint(f);
            if !c.unique_id.is_empty() {
                self.placed.push((c.unique_id.clone(), f));
            }
        }
    }

    fn pcblib(&mut self, lib: &coppercraft_altium::pcb::PcbLib, file: &str) {
        for f in lib.footprints() {
            self.board(&f.doc, file);
        }
    }

    /// Records of one symbol (or a whole sheet): every component, with all its parts.
    fn components(&mut self, objs: &[Record], head: Option<&Record>, file: &str) {
        for units in drawn(objs, head, true) {
            let first = &units[0];
            self.syms.push(Sym {
                lib_ref: first.lib_ref.clone(),
                description: first.description.clone(),
                designator: first.designator.clone(),
                params: first.params.clone(),
                footprints: first.footprints.clone(),
                unique_id: first.unique_id.clone(),
                source: format!("{file}:{}", first.lib_ref),
                units: units.into_iter().map(|c| c.symbol).collect(),
            });
        }
    }

    /// A SchLib: each symbol stream is one component whose children carry no OwnerIndex, and whose
    /// pins are binary records.
    fn schlib(&mut self, lib: &coppercraft_altium::sch::SchLib, file: &str) {
        let head = lib.header.records.first();
        for (_, rs) in &lib.symbols {
            let objs = owned(&rs.records);
            if objs.first().and_then(Record::kind) == Some(T::Component) {
                self.components(&objs, head, file);
            }
        }
    }

    fn intlib(&mut self, c: &coppercraft_altium::ole::Compound, file: &str) {
        let mut n = 0;
        let mut left = coppercraft_altium::MAX_UNPACKED;
        for s in &c.streams {
            let Some(b) = coppercraft_altium::pcb::zlib_decompress_within(&s.data, left) else { continue };
            left -= b.len();
            let Ok(inner) = coppercraft_altium::ole::Compound::from_bytes(&b) else { continue };
            let head = inner.stream("/FileHeader").map(|h| String::from_utf8_lossy(h).to_ascii_lowercase()).unwrap_or_default();
            if head.contains("schematic library") {
                if let Ok(l) = coppercraft_altium::sch::SchLib::from_compound(inner) {
                    self.schlib(&l, file);
                    n += 1;
                }
            } else if head.contains("pcb") && head.contains("library") {
                self.pcblib(&coppercraft_altium::pcb::PcbLib::from_compound(inner), file);
                n += 1;
            }
        }
        if n == 0 {
            self.warnings.push(format!("{file}: no schematic or PCB library was found inside"));
        }
    }

    fn read(&mut self, path: &Path) -> Result<(), Error> {
        let file = file_name(path);
        match ext(path).as_str() {
            "prjpcb" => {
                let text = std::fs::read(path).map_err(|e| Error::Read { path: file.clone(), msg: e.to_string() })?;
                let prj = prj::Prj::parse(&String::from_utf8_lossy(&text));
                let dir = path.parent().unwrap_or(Path::new("."));
                for d in prj.documents() {
                    let p = crate::document(dir, &d);
                    if !matches!(ext(&p).as_str(), "schdoc" | "pcbdoc" | "schlib" | "pcblib" | "intlib") {
                        continue;
                    }
                    if p.is_file() {
                        self.read(&p)?;
                    } else {
                        self.warnings.push(format!("{} is listed in the project but was not found", file_name(&p)));
                    }
                }
            }
            "schdoc" => {
                let d = coppercraft_altium::sch::SchDoc::read(path).map_err(read_err(path))?;
                let objs = d.objects();
                let head = objs.iter().find(|r| r.kind() == Some(T::Sheet));
                self.components(objs, head, &file);
            }
            "pcbdoc" => self.board(&coppercraft_altium::pcb::PcbDoc::read(path).map_err(read_err(path))?, &file),
            "schlib" => self.schlib(&coppercraft_altium::sch::SchLib::read(path).map_err(read_err(path))?, &file),
            "pcblib" => self.pcblib(&coppercraft_altium::pcb::PcbLib::read(path).map_err(read_err(path))?, &file),
            "intlib" => self.intlib(&coppercraft_altium::ole::Compound::read(path).map_err(read_err(path))?, &file),
            _ => return Err(Error::NotAltiumLibrary(file)),
        }
        Ok(())
    }
}

/// The components of a symbol or a sheet: each with all its parts, or with the one it shows.
pub(crate) fn drawn(objs: &[Record], head: Option<&Record>, all: bool) -> Vec<Vec<Component>> {
    let mut children: Vec<Vec<usize>> = vec![vec![]; objs.len()];
    for (i, r) in objs.iter().enumerate() {
        if let Some(o) = r.owner_index().filter(|&o| o < objs.len()) {
            children[o].push(i);
        }
    }
    let fonts = fonts(head);
    let whole = |(_, r): &(usize, &Record)| r.kind() == Some(T::Component) && r.owner_index().is_none();
    let parts = |r: &Record| if all { (1..=(r.get_i64("PARTCOUNT").unwrap_or(2) - 1).max(1)).map(Some).collect() } else { vec![None] };
    objs.iter().enumerate().filter(whole).map(|(i, r)| parts(r).into_iter().map(|n| component(objs, &children, i, &fonts, n)).collect()).collect()
}

/// The records of one symbol of a SchLib as a sheet would hold them: its pins as text, and what
/// has no owner owned by the component.
pub(crate) fn owned(records: &[Record]) -> Vec<Record> {
    let mut objs: Vec<Record> = records.iter().map(|r| binary_pin(r).unwrap_or_else(|| r.clone())).collect();
    for r in objs.iter_mut().skip(1) {
        if r.owner_index().is_none() {
            r.set("OWNERINDEX", "0");
        }
    }
    objs
}

/// A SchLib binary pin record as the text record a SchDoc would hold. Layout: i32 record id (2),
/// u8, i16 owner part, u8 display mode, four u8 symbol decorations, Pascal description, u8 formal
/// type, u8 electrical type, u8 conglomerate flags, i16 length, i16 x, i16 y (10 mil units), i32
/// colour, then Pascal name and designator.
fn binary_pin(r: &Record) -> Option<Record> {
    if r.binary_record_id()? != 2 {
        return None;
    }
    let d = r.payload();
    let i16_at = |k: usize| d.get(k..k + 2).map(|b| i16::from_le_bytes([b[0], b[1]]) as i64);
    let owner_part = i16_at(5)?;
    let mode = *d.get(7)?;
    let mut k = 12 + 1 + *d.get(12)? as usize;
    let electrical = *d.get(k + 1)?;
    let conglom = *d.get(k + 2)?;
    let (len, x, y) = (i16_at(k + 3)?, i16_at(k + 5)?, i16_at(k + 7)?);
    k += 13;
    let mut pascal = || {
        let n = *d.get(k)? as usize;
        let s = d.get(k + 1..k + 1 + n)?.to_vec();
        k += 1 + n;
        Some(s)
    };
    let (name, designator) = (pascal()?, pascal()?);
    let f = |k: &str, v: String| (k.to_string(), v.into_bytes());
    Some(Record::new_text(vec![
        f("RECORD", "2".into()),
        f("OWNERPARTID", owner_part.to_string()),
        f("OWNERPARTDISPLAYMODE", mode.to_string()),
        f("ELECTRICAL", electrical.to_string()),
        f("PINCONGLOMERATE", conglom.to_string()),
        f("PINLENGTH", len.to_string()),
        f("LOCATION.X", x.to_string()),
        f("LOCATION.Y", y.to_string()),
        ("NAME".into(), name),
        ("DESIGNATOR".into(), designator),
    ]))
}

fn param(params: &[Param], keys: &[&str]) -> String {
    keys.iter().find_map(|k| params.iter().find(|p| p.name.eq_ignore_ascii_case(k)).map(|p| p.value.trim())).filter(|v| !v.is_empty() && *v != "*").unwrap_or_default().to_string()
}

/// Every symbol pin number must be a pad, as library.create_part insists.
fn pairing(units: &[coppercraft_model::sch::Symbol], f: &Footprint) -> Result<(), String> {
    let missing = f.pins_without_pad(units.iter().flat_map(|s| &s.pins).map(|q| q.number.as_str()));
    if missing.is_empty() { Ok(()) } else { Err(format!("pins {} have no pad on footprint {}", missing.join(", "), f.name)) }
}

/// Make one part from a symbol (its units) and the footprint it uses.
fn part_of(id: String, s: Sym, fp: Footprint) -> Part {
    let prefix: String = s.designator.chars().take_while(|c| c.is_alphabetic()).collect();
    let datasheet = param(&s.params, &["Datasheet", "ComponentLink1URL", "HelpURL"]);
    let skip = ["Comment", "Datasheet", "ComponentLink1URL", "ComponentLink1Description", "HelpURL", "Manufacturer", "Manufacturer Part Number", "MPN", "Description"];
    Part {
        id,
        mpn: param(&s.params, &["Manufacturer Part Number", "MPN", "Manufacturer Part Number 1", "Mfr Part Number", "Part Number"]),
        manufacturer: param(&s.params, &["Manufacturer", "Manufacturer 1", "Mfr"]),
        description: if s.description.is_empty() { param(&s.params, &["Description"]) } else { s.description },
        prefix: if prefix.is_empty() { "U".into() } else { prefix },
        params: s.params.into_iter().filter(|p| !skip.iter().any(|k| p.name.eq_ignore_ascii_case(k)) && !p.value.trim().is_empty() && p.value.trim() != "*").collect(),
        symbol: s.units[0].clone(),
        units: if s.units.len() > 1 { s.units } else { vec![] },
        footprint: fp,
        datasheet: if datasheet.starts_with("http") { datasheet } else { String::new() },
        source: format!("imported from Altium {}", s.source),
        ..Part::default()
    }
}

/// Parts for a project's own library from the parts placed in an imported design: each library
/// reference on a sheet with its symbol and the footprint its board has. A part already in a
/// library is left to the caller, as are parts whose pins have no pad on their footprint.
pub fn from_project(p: &Project) -> Vec<Part> {
    let mut groups: BTreeMap<&str, Vec<(&str, &Component)>> = BTreeMap::new();
    for (sheet, c) in p.sch_components() {
        if !c.lib_ref.is_empty() {
            groups.entry(c.lib_ref.as_str()).or_default().push((sheet.file.as_str(), c));
        }
    }
    let mut out = vec![];
    for (lib_ref, comps) in groups {
        // The first designator placed, with all its units.
        let designator = comps[0].1.designator.as_str();
        let mut units: Vec<&Component> = comps.iter().map(|(_, c)| *c).filter(|c| c.designator == designator).collect();
        units.sort_by_key(|c| c.part);
        units.dedup_by_key(|c| c.part);
        let first = units[0];
        let symbols: Vec<coppercraft_model::sch::Symbol> = units.iter().map(|c| c.symbol.clone()).collect();
        let uids: Vec<&str> = comps.iter().map(|(_, c)| c.unique_id.as_str()).filter(|u| !u.is_empty()).collect();
        let same_name = |bc: &&coppercraft_model::Shared<coppercraft_model::pcb::Component>| first.footprints.is_empty() || first.footprints.iter().any(|n| n.eq_ignore_ascii_case(&bc.footprint.name));
        let placed = p.boards.iter().flat_map(|b| &b.components).find(|bc| same_name(bc) && uids.iter().any(|u| bc.unique_id.ends_with(u)))
            .or_else(|| p.boards.iter().flat_map(|b| &b.components).find(|bc| same_name(bc) && bc.designator == designator));
        let mut dropped = 0;
        let fp = match placed {
            Some(bc) => canonical(bc.footprint.clone(), &bc.designator, coppercraft_model::param(&bc.params, "Comment"), &mut dropped),
            None if first.footprints.is_empty() => Footprint::default(),
            None => continue,
        };
        if !fp.name.is_empty() && pairing(&symbols, &fp).is_err() {
            continue;
        }
        let file = comps[0].0;
        let sym = Sym {
            lib_ref: lib_ref.to_string(),
            description: first.description.clone(),
            designator: designator.to_string(),
            params: first.params.clone(),
            units: symbols,
            footprints: first.footprints.clone(),
            unique_id: first.unique_id.clone(),
            source: format!("{file}:{lib_ref}"),
        };
        out.push(part_of(lib_ref.to_string(), sym, fp));
    }
    out
}

/// Read Altium libraries and designs and pair their symbols with footprints into parts.
/// `only` keeps the named symbols (LibReference) when not empty.
pub fn harvest(paths: &[PathBuf], only: &[String]) -> Result<Harvest, Error> {
    let mut f = Found::default();
    for p in paths {
        f.read(p)?;
    }
    let mut out = Harvest { footprints: f.fps.values().map(Vec::len).sum(), footprint_names: f.fps.len(), warnings: std::mem::take(&mut f.warnings), models: std::mem::take(&mut f.models), ..Default::default() };
    // Parts by id; a symbol already taken with the same footprint is the same part placed again.
    let mut by_id: BTreeMap<String, Part> = BTreeMap::new();
    for s in f.syms {
        if !only.is_empty() && !only.contains(&s.lib_ref) {
            continue;
        }
        // The part's own board footprint when it was placed, else the library one it names.
        let own = (!s.unique_id.is_empty()).then(|| f.placed.iter().find(|(u, fp)| u.ends_with(s.unique_id.as_str()) && (s.footprints.is_empty() || s.footprints.contains(&fp.name)))).flatten().map(|(_, fp)| fp.clone());
        let fp = own.or_else(|| s.footprints.iter().find_map(|n| f.fps.get(n).and_then(|v| v.first().cloned())));
        // A symbol with pins and no footprint is a legal Altium part (a net tie, a generic
        // symbol): it comes over as a symbol-only part, which the rule check flags.
        let fp = match fp {
            None if s.footprints.is_empty() && s.units.iter().any(|u| !u.pins.is_empty()) => Some(Footprint::default()),
            other => other,
        };
        // A copy with no models takes those of another of its name, body for body.
        let fp = fp.map(|mut fp| {
            let bare = |f: &Footprint| f.bodies.iter().all(|b| b.file.is_empty());
            if bare(&fp) && let Some(other) = f.fps.get(&fp.name).and_then(|v| v.iter().find(|o| !bare(o) && o.bodies.len() == fp.bodies.len())) {
                for (b, o) in fp.bodies.iter_mut().zip(&other.bodies) {
                    (b.file, b.placement) = (o.file.clone(), o.placement);
                }
            }
            fp
        });
        let Some(fp) = fp else {
            let why = if s.units.iter().all(|u| u.pins.is_empty()) && s.footprints.is_empty() {
                "has no pins and no footprint (a drawing such as a title block)".to_string()
            } else if s.footprints.is_empty() { "names no footprint".to_string() } else { format!("footprint {} is in none of the files given (add its PcbLib)", s.footprints.join(" or ")) };
            out.skipped.push((s.lib_ref, why));
            continue;
        };
        if let Err(e) = (!fp.name.is_empty()).then(|| pairing(&s.units, &fp)).unwrap_or(Ok(())) {
            out.skipped.push((s.lib_ref, e));
            continue;
        }
        if s.lib_ref.is_empty() && fp.name.is_empty() {
            out.skipped.push((String::new(), "has no name and no footprint".to_string()));
            continue;
        }
        let mut id = if s.lib_ref.is_empty() { fp.name.clone() } else { s.lib_ref.clone() };
        if by_id.get(&id).is_some_and(|p| p.footprint.name != fp.name) {
            id = format!("{id}-{}", fp.name);
        }
        if by_id.contains_key(&id) {
            continue;
        }
        let part = part_of(id.clone(), s, fp);
        by_id.insert(id, part);
    }
    let symbol_only = by_id.values().filter(|p| p.symbol_only()).count();
    if symbol_only > 0 {
        out.warnings.push(format!("{symbol_only} parts are symbol-only (they name no footprint): they place on schematics, stay off the board, and sch.tools.component_rule_check flags them"));
    }
    if f.dropped_models > 0 {
        out.warnings.push(format!("{} placed 3D models were not linked to a part (the body outlines and heights are kept)", f.dropped_models));
    }
    out.parts = by_id.into_values().collect();
    // A symbol placed many times is skipped once.
    let mut seen = std::collections::HashSet::new();
    out.skipped.retain(|k| seen.insert(k.clone()));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_binary_pin_reads_like_a_text_pin() {
        // As in a real SchLib: part 1, description "GND", passive, 300 mil long at (60, -10).
        let mut d = vec![2, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 3];
        d.extend(b"GND");
        d.extend([1, 4, 0x38, 30, 0, 60, 0, 0xf6, 0xff, 0, 0, 0, 0, 3]);
        d.extend(b"SDO");
        d.extend([1, b'1', 0, 3]);
        d.extend(b"|&|");
        let r = Record::from_payload(coppercraft_altium::sch::FLAG_BINARY, d);
        let t = binary_pin(&r).unwrap();
        assert_eq!(t.kind(), Some(T::Pin));
        assert_eq!((t.get_i64("PINLENGTH"), t.get_i64("LOCATION.X"), t.get_i64("LOCATION.Y")), (Some(30), Some(60), Some(-10)));
        assert_eq!((t.get_str("NAME").unwrap(), t.get_str("DESIGNATOR").unwrap()), ("SDO".to_string(), "1".to_string()));
        assert_eq!((t.get_i64("ELECTRICAL"), t.get_i64("OWNERPARTID")), (Some(4), Some(1)));
    }
}
