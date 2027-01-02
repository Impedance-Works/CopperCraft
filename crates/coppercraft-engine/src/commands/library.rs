//! Making parts that are not in the library yet.

use super::carry::Named;
use crate::{no_params, refuse_unknown, Command, Error, Result, Session, params};
use coppercraft_engine_core::footprints::same_file;
use coppercraft_model::Param;
use coppercraft_parts::make::{self, PinSpec, Recipe};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&LIB_CREATE_PART, &LIB_IMPORT_KICAD, &LIB_IMPORT_ALTIUM, &PART_CREATE, &LIB_IMPORT_PINS, &LIB_FOOTPRINTS, &LIB_VERIFY, &LIB_UNVERIFY, &LIB_UPDATE_FROM]
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Params {
    List(Vec<Param>),
    Map(std::collections::BTreeMap<String, String>),
}

/// The footprint of a part: `{"generator": "soic", "pins": 8}` or the id of a library part to copy it from.
#[derive(Deserialize)]
#[serde(untagged)]
pub enum FootprintArg {
    Part(String),
    Gen(Value),
}

#[derive(Deserialize)]
struct CreatePart {
    #[serde(default)]
    id: Option<String>,
    mpn: String,
    #[serde(default)]
    manufacturer: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    value: String,
    #[serde(default)]
    prefix: String,
    #[serde(default)]
    datasheet: String,
    #[serde(default)]
    params: Option<Params>,
    #[serde(default)]
    pins: Vec<PinSpec>,
    /// A pasted pin table (see library.import_pins), used when `pins` is empty.
    #[serde(default)]
    pins_csv: Option<String>,
    #[serde(default)]
    footprint: Option<FootprintArg>,
    /// Where the part goes, read by library.create_part itself.
    #[serde(default)]
    replace: Option<bool>,
    #[serde(default)]
    library: Option<String>,
    #[serde(default)]
    file: Option<String>,
}

/// The names of `pins` or `pins_csv` are missing: a symbol of bare numbers cannot be wired safely.
pub(super) fn unnamed(part: &coppercraft_parts::Part) -> Option<Error> {
    coppercraft_parts::supplier::needs_pin_names(part).then(|| Error::Refused(format!("the pins of {} have numbers but no names, so nobody could tell which is which; give each its name from the datasheet: `pins_csv` as \"1, GND, power_in\\n2, VOUT, power_out\"", part.id)))
}

/// Build (but do not store) the part a wizard form describes.
pub fn build_part(s: &Session, a: &Value) -> Result<(coppercraft_parts::Part, Vec<String>)> {
    build_part_on(s, a, None)
}

/// [`build_part`] on a footprint already `drawn`, for a caller that knows the package.
pub(super) fn build_part_on(s: &Session, a: &Value, drawn: Option<coppercraft_model::pcb::Footprint>) -> Result<(coppercraft_parts::Part, Vec<String>)> {
    let a: CreatePart = params("library.create_part", a.clone())?;
    let mut guessed = vec![];
    let mut pins = if !a.pins.is_empty() {
        a.pins
    } else if let Some(t) = &a.pins_csv {
        let (p, g) = make::parse_pin_table(t).map_err(Error::Refused)?;
        guessed = g;
        p
    } else {
        return Err(Error::Refused("give the symbol's pins: `pins` as [{number, name, type}] or `pins_csv` pasted from the datasheet".into()));
    };
    let mut source = None;
    let footprint = match a.footprint {
        None => drawn.ok_or_else(|| Error::Refused("give `footprint`: {\"generator\": \"soic\", \"pins\": 8}, {\"ipc\": \"qfn\", \"dims\": {...}} or the id of a library part to copy it from".into()))?,
        Some(FootprintArg::Part(id)) => s.library.get(&id).map(|p| p.footprint.clone()).ok_or_else(|| Error::Refused(format!("no library part `{id}` to take a footprint from (try library.search, or send {{\"generator\": \"soic\", \"pins\": 8}})")))?,
        // Datasheet numbers through the IPC-7351B equations, as part.footprint.generate.
        Some(FootprintArg::Gen(v)) if v.get("ipc").is_some() => {
            let kind = v["ipc"].as_str().ok_or_else(|| Error::Refused(format!("`ipc` is a package kind: {}", coppercraft_parts::ipc::KINDS.iter().map(|k| k.0).collect::<Vec<_>>().join(", "))))?;
            refuse_unknown("library.create_part", "footprint.", &v, &["ipc", "dims", "density"])?;
            let dims = v.get("dims").unwrap_or(&Value::Null);
            refuse_unknown("library.create_part", "footprint.dims.", dims, coppercraft_parts::ipc::dims_of(kind))?;
            let density = coppercraft_parts::ipc::Density::parse(v.get("density").and_then(Value::as_str).unwrap_or("")).map_err(Error::Refused)?;
            let (fp, record) = coppercraft_parts::ipc::generate_at(kind, dims, density).map_err(Error::Refused)?;
            if let Some(number) = record["dims"]["ep_name"].as_str()
                && !pins.iter().any(|pin| pin.number == number)
            {
                pins.push(PinSpec { number: number.into(), name: "EP".into(), kind: make::Kind2::Passive, side: Some(make::SideName::Bottom) });
            }
            source = Some(record);
            let mut fp = fp;
            super::part_3d::add_estimated_body(&mut fp);
            fp
        }
        Some(FootprintArg::Gen(v)) => {
            let g = v.get("generator").and_then(Value::as_str).ok_or_else(|| Error::Refused(format!("`footprint` is {{\"generator\": name, ...params}} or a library part id; generators: {}", coppercraft_parts::generate::GENERATORS.iter().map(|g| g.0).collect::<Vec<_>>().join(", "))))?;
            // An unknown generator has no names to check: `footprint_for` says which ones there are.
            let known = coppercraft_parts::generate::params_of(g);
            if !known.is_empty() {
                refuse_unknown("library.create_part", "footprint.", &v, &[known, &["generator"]].concat())?;
            }
            let mut fp = coppercraft_parts::generate::footprint_for(g, &v).map_err(Error::Refused)?;
            super::part_3d::add_estimated_body(&mut fp);
            fp
        }
    };
    let params = match a.params {
        None => vec![],
        Some(Params::List(l)) => l,
        Some(Params::Map(m)) => m.into_iter().map(|(name, value)| Param { name, value }).collect(),
    };
    let mut part = make::make_part(Recipe { id: a.id, mpn: a.mpn, manufacturer: a.manufacturer, description: a.description, value: a.value, prefix: a.prefix, datasheet: a.datasheet, params, pins, footprint }).map_err(Error::Refused)?;
    if source.is_some() {
        part.footprint_source = source;
    }
    Ok((part, guessed))
}

cmd!(LIB_CREATE_PART, "library.create_part", "Make Part", "Make a part that is not in the library (an MCU, a connector, any IC) and add it to the project's library (<project>.cclib beside the .ccprj), where library.search and sch.place.part find it. Give the pins as a table (`pins`, or `pins_csv` pasted from the datasheet) and the footprint as a generator (`{\"generator\": \"soic\", \"pins\": 8}`; soic, tssop, sot23, chip, pin_header, jst_ph, qfn, dfn, qfp) or the id of a library part to copy it from. With the datasheet's package numbers, give `{\"ipc\": kind, \"dims\": {...}, \"density\": \"B\"}` instead: the IPC-7351B equations of part.footprint.generate (chip, soic, tssop, msop, sot23, sot223, qfn, dfn, qfp, header, bga; ranges as [min, max] in mm), or usbc with the numbers of a USB-C receptacle's land drawing as drawn; osccc and sodfl take a crystal's or flat-lead diode's recommended land as drawn. With `library` (a pinned library's name, and `file` for one that pins a folder) the part goes into that library's checkout instead, ready for library.commit to share it. A pin name can carry an overbar: `~{CS}`, `~CS`, `C\\S\\` or `/C/S`. Refused when pin numbers and named pad names differ (unnamed pads such as locating holes are not pins); the error lists which. A `library` part is refused when the project's own library has its id, which would hide it; a project part with a pinned library's id wins, and `warnings` names the clash. A part `id` has no slashes or quotes. Save the project first.", edits: false, effect: Files,

    example: json!({"mpn": "ATTINY85-20SU", "manufacturer": "Microchip", "description": "8-bit AVR MCU, 8 KB flash, SOIC-8", "prefix": "U", "datasheet": "https://ww1.microchip.com/downloads/en/DeviceDoc/ATtiny25-45-85-DataSheet-DS40002196G.pdf",
        "pins": [{"number": "1", "name": "PB5", "type": "bidir"}, {"number": "2", "name": "PB3", "type": "bidir"}, {"number": "3", "name": "PB4", "type": "bidir"}, {"number": "4", "name": "GND", "type": "power_in"},
                 {"number": "5", "name": "PB0", "type": "bidir"}, {"number": "6", "name": "PB1", "type": "bidir"}, {"number": "7", "name": "PB2", "type": "bidir"}, {"number": "8", "name": "VCC", "type": "power_in"}],
        "footprint": {"generator": "soic", "pins": 8}}),
    run: |s, v| {
        let opts: CreatePart = params("library.create_part", v.clone())?;
        let replace = opts.replace.unwrap_or(false);
        let (mut part, guessed) = build_part(s, &v)?;
        super::part::check_id(&part.id)?;
        // Into a pinned library's checkout (shared with library.commit), or the project's own library.
        let pinned = match opts.library.as_deref().filter(|l| !l.is_empty()) {
            Some(name) => Some(super::libs::target_file(s, name, opts.file.as_deref())?),
            None => None,
        };
        let lib = match &pinned {
            Some((_, f)) => f.clone(),
            None => project_lib(s)?,
        };
        // Ids that differ only in capitals are one part: `get` finds either.
        let in_pinned = s.pinned.iter().find(|(k, _)| k.eq_ignore_ascii_case(&part.id)).map(|(k, (from, _))| (k.clone(), from.clone()));
        let in_project = s.project_parts.iter().find(|p| p.eq_ignore_ascii_case(&part.id)).cloned();
        // A pinned library's parts can be hidden in the session by the project's own copy of an id.
        let in_target = match &pinned {
            Some((_, f)) => coppercraft_parts::cclib::read(f).ok().and_then(|c| c.parts.into_iter().find(|p| p.id.eq_ignore_ascii_case(&part.id)).map(|p| p.id)),
            None => None,
        };
        if let Some((name, _)) = &pinned {
            if !replace && let Some(id) = &in_target {
                return Err(Error::Refused(format!("library `{name}` already has a part `{id}`; send \"replace\": true to overwrite it, or give another `id`")));
            }
            if let Some(id) = &in_project {
                return Err(Error::Refused(format!("the project's own library has a part `{id}`, which would hide the one in `{name}`; give this one another `id`")));
            }
        } else if !replace && let Some(id) = &in_project {
            return Err(Error::Refused(format!("the project already has a part `{id}`; send \"replace\": true to overwrite it, or give another `id`")));
        }
        if let Some(id) = match &pinned {
            Some(_) => in_target,
            None => in_project.or(in_pinned.map(|(id, _)| id)),
        } {
            part.id = id; // replaced under the name it has
        }
        let linked_before = if pinned.is_none() {
            s.pinned.iter().find(|(k, _)| k.eq_ignore_ascii_case(&part.id)).and_then(|(_, (name, _))| Some((name.clone(), s.library.get(&part.id)?.clone())))
        } else {
            None
        };
        if let Some(b) = coppercraft_parts::builtin().iter().find(|b| b.id.eq_ignore_ascii_case(&part.id) || (!part.mpn.is_empty() && b.mpn.eq_ignore_ascii_case(&part.mpn))) {
            return Err(Error::Refused(format!("the library already has `{}` (MPN {}); place that part with sch.place.part, or give this one another `id` and `mpn`", b.id, b.mpn)));
        }
        super::carry::merge(s, &lib, std::slice::from_mut(&mut part))?;
        let result = json!({"id": part.id, "path": lib, "pins": part.symbol.pins.len(), "footprint": part.footprint.name,
            "pads": part.footprint.items.iter().filter(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Pad(_))).count(), "guessed_types": guessed,
            "next": format!("sch.place.part {{\"sheet\": 0, \"part\": \"{}\", \"at\": [...]}}", part.id)});
        if let Some((name, _)) = pinned {
            s.load_project_parts();
            let mut result = result;
            result["library"] = json!(name);
            result["warnings"] = json!(s.tell_clashes(false));
            result["share"] = json!(format!("library.commit {{\"name\": \"{name}\"}} commits and pushes it and moves the pin"));
            return Ok(result);
        }
        let clash = linked_before.filter(|(_, q)| *q != part).map(|(name, _)| name);
        let id = part.id.clone();
        s.add_project_part(part);
        s.mark_from_project(&id);
        let mut result = result;
        if let Some(name) = clash {
            s.add_clash(&name, &id);
            result["warnings"] = json!(s.tell_clashes(false));
        }
        Ok(result)
    });

/// The project's own library file, which needs a saved project to sit beside.
fn project_lib(s: &Session) -> Result<std::path::PathBuf> {
    s.project_lib_path().ok_or_else(|| Error::Refused("save the project first (project.save {\"path\": \"design.ccprj\"}); its parts are kept in design.cclib beside it".into()))
}

/// Where an import goes: `out` (a .cclib) or the project's own library. Merges `parts` in and, for the
/// project's library, makes them searchable now. Returns the file written.
pub(super) fn store_import(s: &mut Session, out: Option<&str>, mut parts: Vec<coppercraft_parts::Part>) -> Result<std::path::PathBuf> {
    let (file, into_project) = import_file(s, out)?;
    if !parts.is_empty() {
        super::carry::merge(s, &file, &mut parts)?;
    }
    if into_project {
        for p in parts {
            s.add_project_part(p);
        }
    }
    Ok(file)
}

/// Whether two paths name the same file, even when the file has not been written yet.
fn same_library_path(a: &std::path::Path, b: &std::path::Path) -> bool {
    if same_file(a, b) {
        return true;
    }
    let near = |p: &std::path::Path| {
        let full = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
        let dir = full.parent().filter(|d| !d.as_os_str().is_empty()).map(std::path::Path::to_path_buf);
        match dir.as_deref().and_then(|d| d.canonicalize().ok()) {
            Some(dir) => dir.join(full.file_name().unwrap_or_default()),
            None => full,
        }
    };
    near(a) == near(b)
}

/// The library file an import writes (`out`, or the project's own), and whether that is the
/// project's own.
fn import_file(s: &mut Session, out: Option<&str>) -> Result<(std::path::PathBuf, bool)> {
    let own = s.project_lib_path();
    Ok(match out {
        Some(o) => {
            let f = std::path::PathBuf::from(o);
            if f.extension().is_none_or(|e| e != coppercraft_parts::cclib::EXT) {
                return Err(Error::Refused(format!("`out` is one library file ending in .cclib, not {o}; for example \"KiCad-Device.cclib\"")));
            }
            let same = own.as_ref().is_some_and(|own| same_library_path(own, &f));
            (f, same)
        }
        None => (project_lib(s)?, true),
    })
}

/// Name a STEP file in `dir` for each model of the parts (a body's `file` is its index in
/// `models`), and link it. A name that holds different bytes, on disk or for another model of this
/// import, or that the libraries there have (`named`), is left alone and the next of `name-2.step`, `name-3.step`... is used. Returns the files
/// to write and what was renamed.
fn model_files(dir: &std::path::Path, parts: &mut [coppercraft_parts::Part], models: &[(String, Vec<u8>)], named: &Named) -> (Vec<(String, Vec<u8>)>, Vec<String>) {
    let (mut write, mut renamed): (Vec<(String, Vec<u8>)>, Vec<String>) = (vec![], vec![]);
    let mut chosen: Vec<(String, &[u8])> = vec![];
    for p in parts {
        let stem: String = p.footprint.name.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.+".contains(c) { c } else { '_' }).collect();
        for body in p.footprint.bodies.iter_mut().filter(|b| !b.file.is_empty()) {
            let Some((_, step)) = std::mem::take(&mut body.file).parse().ok().and_then(|i: usize| models.get(i)) else { continue };
            let file = model_file(dir, &stem, step, named, &mut chosen, &mut write);
            if !p.model3d.is_empty() {
                body.file = format!("models/{file}");
                continue;
            }
            if file != format!("{stem}.step") {
                let why = format!("the model of footprint {} is models/{file}: models/{stem}.step {}", p.footprint.name, if named.has(&format!("models/{stem}.step")) && !dir.join(format!("{stem}.step")).exists() { "is the missing model of another part" } else { "holds a different one" });
                if !renamed.contains(&why) {
                    renamed.push(why);
                }
            }
            p.model3d = format!("models/{file}");
        }
    }
    (write, renamed)
}

/// The file `step` goes in: `<stem>.step`, or the next number when that holds a different model.
fn model_file<'a>(dir: &std::path::Path, stem: &str, step: &'a [u8], named: &Named, chosen: &mut Vec<(String, &'a [u8])>, write: &mut Vec<(String, Vec<u8>)>) -> String {
    let mut k = 1;
    // One that is there needs no new name.
    let there = std::fs::read(dir.join(format!("{stem}.step"))).is_ok_and(|b| b == step);
    let stem = if there { stem.into() } else { named.stem(stem, step) };
    loop {
        let file = if k == 1 { format!("{stem}.step") } else { format!("{stem}-{k}.step") };
        k += 1;
        // Some file systems ignore case.
        if let Some((n, b)) = chosen.iter().find(|(n, _)| n.eq_ignore_ascii_case(&file)) {
            if *b == step {
                return n.clone();
            }
            continue;
        }
        let dest = dir.join(&file);
        if dest.exists() {
            if std::fs::read(&dest).ok().as_deref() != Some(step) {
                continue;
            }
        } else if named.has(&format!("models/{file}")) {
            continue;
        } else {
            write.push((file.clone(), step.to_vec()));
        }
        chosen.push((file.clone(), step));
        return file;
    }
}

/// A path, or a list of them.
#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    fn list(self) -> Vec<std::path::PathBuf> {
        match self {
            OneOrMany::One(p) => vec![p.into()],
            OneOrMany::Many(l) => l.into_iter().map(Into::into).collect(),
        }
    }
}

/// Entries of `dir` with the extension `ext` (without the dot; folders count), sorted.
fn entries(dir: &std::path::Path, ext: &str) -> Vec<std::path::PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == ext)).collect();
    v.sort();
    v
}

cmd!(LIB_IMPORT_KICAD, "library.import.kicad", "Import KiCad Library", "Turn KiCad symbol libraries (`symbols`: a `.kicad_sym` file, a list of them, or a folder of them such as KiCad's SharedSupport/symbols) and footprint libraries (`footprints`: `.pretty` folders, or a folder of them such as SharedSupport/footprints) into parts, added to the library file `out` (a .cclib; default: the project's own library, where library.search finds them). Each symbol is paired with the footprint named in its Footprint property; for symbols that name none (Device:R) pass `footprint`, such as \"R_0603_1608Metric\". Multi-unit symbols, pin types, graphics, every pad shape (roundrect and custom too), courtyard, silk, fab and the 3D model reference come across. `only` limits it to named symbols. Parts come in Unverified with their source recorded; check them against the datasheet before library.verify. Power symbols and symbols with no usable footprint are listed in `skipped` with the reason. `warnings` names each part and what of its KiCad files has no equivalent here (the first 100; `warnings_count` is how many there are). A symbol or footprint file over 1 GB is refused before it is read, naming the file, its size and the limit; a symbol whose footprint file is too large is skipped with that reason, and the import is refused with it when no part comes in. To bind one symbol to one chosen footprint use part.create.", edits: false, effect: Files,
    example: json!({"symbols": "/path/to/Device.kicad_sym", "footprints": ["/path/to/Resistor_SMD.pretty"], "only": ["R"], "footprint": "R_0603_1608Metric"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            symbols: OneOrMany,
            #[serde(default)]
            footprints: Option<OneOrMany>,
            #[serde(default)]
            out: Option<String>,
            #[serde(default)]
            only: Vec<String>,
            #[serde(default)]
            footprint: Option<String>,
        }
        let a: A = params("library.import.kicad", v)?;
        let mut dirs: Vec<std::path::PathBuf> = vec![];
        for d in a.footprints.map(OneOrMany::list).unwrap_or_default() {
            if !d.exists() {
                return Err(Error::Refused(format!("no footprint folder at {} (give a .pretty folder; KiCad's are in SharedSupport/footprints)", d.display())));
            }
            let inner = if d.extension().is_some_and(|e| e == "pretty") || d.is_file() { vec![] } else { entries(&d, "pretty") };
            if inner.is_empty() { dirs.push(d) } else { dirs.extend(inner) }
        }
        let mut files: Vec<std::path::PathBuf> = vec![];
        for p in a.symbols.list() {
            if p.is_dir() {
                files.extend(entries(&p, "kicad_sym"));
            } else if p.is_file() {
                files.push(p);
            } else {
                return Err(Error::Refused(format!("no symbol library at {} (give the path of a .kicad_sym file or a folder of them; KiCad's are in its SharedSupport/symbols folder)", p.display())));
            }
        }
        if files.is_empty() {
            return Err(Error::Refused("no .kicad_sym files found in `symbols`".into()));
        }
        let opts = coppercraft_kicad::import::Options { only: a.only, footprint: a.footprint };
        let (mut parts, mut ids, mut warned, mut skipped) = (vec![], vec![], vec![], vec![]);
        let (mut skipped_count, mut warnings_count) = (0, 0);
        for f in &files {
            let report = coppercraft_kicad::import::import(f, &dirs, &opts).map_err(Error::Refused)?;
            skipped_count += report.skipped.len();
            let lib = f.file_stem().and_then(|x| x.to_str()).unwrap_or("").to_string();
            skipped.extend(report.skipped.iter().take(100usize.saturating_sub(skipped.len())).map(|(n, why)| json!({"symbol": if files.len() > 1 { format!("{lib}:{n}") } else { n.clone() }, "reason": why})));
            for imp in report.parts {
                ids.push(imp.part.id.clone());
                warnings_count += imp.warnings.len();
                warned.extend(imp.warnings.iter().take(100usize.saturating_sub(warned.len())).map(|w| format!("{}: {w}", imp.part.id)));
                parts.push(imp.part);
            }
        }
        let file = store_import(s, a.out.as_deref(), parts)?;
        Ok(json!({"imported": ids.len(), "ids": ids, "out": file, "libraries": files.len(), "skipped": skipped, "skipped_count": skipped_count, "warnings": warned, "warnings_count": warnings_count,
            "next": "library.search {\"query\": ...} finds them; sch.place.part {\"part\": id}. They are Unverified until library.verify."}))
    });

cmd!(LIB_IMPORT_ALTIUM, "library.import.altium", "Import Altium Library", "Turn Altium libraries and designs into parts, added to the library file `out` (a .cclib; default: the project's own library, where library.search finds them). `files` is a .SchLib, .PcbLib, .IntLib, .SchDoc, .PcbDoc or .PrjPcb, or a list of them: a project brings in every part placed in its sheets and board. Each symbol is paired with the footprint it names, found in the PcbLibs or boards given; a footprint used many times is stored once. `only` limits it to named symbols (library references). A footprint's embedded STEP model is written to models/<footprint>.step beside `out` and linked as the part's 3D model (as <footprint>-2.step and so on when that name already holds a different model) with its offset, rotation about X, Y and Z, and standoff kept on the part's body. Parts come in Unverified with their source recorded; check them against the datasheet before library.verify. Title blocks and symbols whose footprint is in none of the files are listed in `skipped` with the reason.", edits: false, effect: Files,
    example: json!({"files": ["/path/to/Parts.SchLib", "/path/to/Parts.PcbLib"], "out": "Altium-Parts.cclib"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            files: OneOrMany,
            #[serde(default)]
            out: Option<String>,
            #[serde(default)]
            only: Vec<String>,
        }
        let a: A = params("library.import.altium", v)?;
        let files = a.files.list();
        if let Some(f) = files.iter().find(|f| !f.is_file()) {
            return Err(Error::Refused(format!("no file at {} (give the path of a .SchLib, .PcbLib, .IntLib, .SchDoc, .PcbDoc or .PrjPcb)", f.display())));
        }
        let mut h = coppercraft_altium_import::library::harvest(&files, &a.only).map_err(|e| Error::Refused(e.to_string()))?;
        // Each part whose footprint had an embedded STEP model links it as models/<footprint>.step beside the library.
        let file = import_file(s, a.out.as_deref())?.0;
        let dir = file.parent().unwrap_or(std::path::Path::new(".")).join("models");
        // The parts that come in again take their names with them.
        let named = Named::in_folder(dir.parent().unwrap_or(&dir), |f, c| if same_file(f, &file) { c.parts.retain(|p| !h.parts.iter().any(|q| q.id == p.id)) });
        let (models, renamed) = model_files(&dir, &mut h.parts, &h.models, &named);
        h.warnings.extend(renamed);
        let ids: Vec<String> = h.parts.iter().map(|p| p.id.clone()).collect();
        let skipped: Vec<_> = h.skipped.iter().take(100).map(|(n, why)| json!({"symbol": n, "reason": why})).collect();
        if !models.is_empty() {
            std::fs::create_dir_all(&dir).map_err(|e| Error::Refused(format!("cannot create {}: {e}", dir.display())))?;
            for (n, b) in &models {
                std::fs::write(dir.join(n), b).map_err(|e| Error::Refused(format!("cannot write {}: {e}", dir.join(n).display())))?;
            }
        }
        let model_count = h.parts.iter().flat_map(|p| p.models()).collect::<std::collections::BTreeSet<_>>().len();
        let file = store_import(s, a.out.as_deref(), h.parts.clone())?;
        Ok(json!({"imported": ids.len(), "ids": ids, "out": file, "models": model_count, "files": files.len(), "footprints": h.footprint_names, "skipped": skipped, "skipped_count": h.skipped.len(), "warnings": h.warnings,
            "next": "library.search {\"query\": ...} finds them; sch.place.part {\"part\": id}. They are Unverified until library.verify."}))
    });

cmd!(PART_CREATE, "part.create", "Pair Symbol and Footprint", "Bind one KiCad symbol to one footprint you choose and add the part to `out` (a .cclib; default the project's library). `symbol` is `\"/path/Device.kicad_sym:R\"` (file, colon, symbol name) or the id of a library part to take the symbol from; `footprint` is a `.kicad_mod` file or the id of a library part to take the footprint from. Refused, naming the pins, when a symbol pin has no pad. The part comes in Unverified; `warnings` lists what was left out of the KiCad files. A KiCad file over 1 GB is refused before it is read, naming the file, its size and the limit. `mpn`, `id` (without slashes or quotes), `manufacturer`, `description` are optional.", edits: false, effect: Files,
    example: json!({"symbol": "/path/to/Device.kicad_sym:R", "footprint": "/path/to/Resistor_SMD.pretty/R_0603_1608Metric.kicad_mod", "id": "R-0603-IMPORT", "mpn": "RC0603FR-0710KL"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            symbol: String,
            footprint: String,
            #[serde(default)]
            id: Option<String>,
            #[serde(default)]
            mpn: Option<String>,
            #[serde(default)]
            manufacturer: Option<String>,
            #[serde(default)]
            description: Option<String>,
            #[serde(default)]
            out: Option<String>,
        }
        let a: A = params("part.create", v)?;
        let sym_file = a.symbol.rsplit_once(':').filter(|(f, _)| f.ends_with(".kicad_sym"));
        let fp_file = a.footprint.ends_with(".kicad_mod").then(|| std::path::PathBuf::from(&a.footprint));
        let mut warnings: Vec<String> = vec![];
        let mut part = match (sym_file, &fp_file) {
            (Some((f, n)), Some(m)) => {
                let imp = coppercraft_kicad::import::pair(std::path::Path::new(f), n, m).map_err(Error::Refused)?;
                warnings = imp.warnings;
                imp.part
            }
            _ => {
                let from = |id: &str, what: &str| s.library.get(id).cloned().ok_or_else(|| Error::Refused(format!("no part `{id}` in the library to take the {what} from (library.search finds ids), and it is not a `file.kicad_sym:Name` or a .kicad_mod file")));
                let mut part = match sym_file {
                    Some((f, n)) => {
                        let text = coppercraft_kicad::read_text(std::path::Path::new(f)).map_err(Error::Refused)?;
                        let (all, _) = coppercraft_kicad::import::parse_symbols(&text, "x").map_err(|e| Error::Refused(format!("{f}: {e}")))?;
                        let imp = all.into_iter().find(|(i, _)| i.part.source.rsplit(':').next() == Some(n)).ok_or_else(|| Error::Refused(format!("no symbol `{n}` in {f}")))?.0;
                        warnings.extend(imp.warnings);
                        imp.part
                    }
                    None => from(&a.symbol, "symbol")?,
                };
                match &fp_file {
                    Some(m) => {
                        let p = coppercraft_kicad::import::read_footprint(m).map_err(Error::Refused)?;
                        part.footprint = p.footprint;
                        part.model3d = p.model3d;
                        warnings.extend(p.warnings);
                    }
                    None => {
                        let mut other = from(&a.footprint, "footprint")?;
                        super::part_3d::whole_model_paths(s, &mut other, None);
                        (part.footprint, part.model3d) = (other.footprint, other.model3d);
                    }
                }
                coppercraft_kicad::import::check_pairing(&part).map_err(Error::Refused)?;
                part
            }
        };
        if let Some(id) = a.id {
            let id = id.trim().to_string();
            super::part::check_id(&id)?;
            part.id = id;
        }
        if let Some(m) = a.mpn { part.mpn = m; }
        if let Some(m) = a.manufacturer { part.manufacturer = m; }
        if let Some(d) = a.description { part.description = d; }
        part.verified = None;
        if part.source.is_empty() { part.source = format!("paired {} with {}", a.symbol, a.footprint); }
        let id = part.id.clone();
        let file = store_import(s, a.out.as_deref(), vec![part])?;
        Ok(json!({"id": id, "out": file, "warnings": warnings, "next": "sch.place.part {\"part\": id}; library.verify after checking it against the datasheet"}))
    });

cmd!(LIB_IMPORT_PINS, "library.import_pins", "Import Pin Table", "Parse a pin table pasted from a datasheet (lines of `number, name, type, side`, separated by commas, tabs or semicolons; type and side are optional) into the `pins` list library.create_part takes. Types: in, out, bidir, power_in, power_out, passive, nc. A missing type is guessed from the name and listed in `guessed`. Quotes around a cell are dropped, and a separator inside quotes stays in the cell; an empty or repeated pin number is refused.", edits: false, effect: Reads,
    example: json!({"csv": "1, PB5, bidir\n2, PB3, bidir\n3, PB4, bidir\n4, GND, power_in\n5, PB0, bidir\n6, PB1, bidir\n7, PB2, bidir\n8, VCC, power_in"}),
    run: |_, v| {
        #[derive(Deserialize)]
        struct A { csv: String }
        let a: A = params("library.import_pins", v)?;
        let (pins, guessed) = make::parse_pin_table(&a.csv).map_err(Error::Refused)?;
        Ok(json!({"pins": pins, "count": pins.len(), "guessed": guessed}))
    });

cmd!(LIB_FOOTPRINTS, "library.footprints", "Footprint Generators", "List the footprint generators library.create_part knows and the params each takes: the quick ones (`generator`) and the IPC-7351B ones from datasheet numbers (`ipc`, with the `dims` they read and an example).", edits: false, effect: Reads,
    example: json!({}),
    run: |_, v| {
        no_params("library.footprints", v)?;
        Ok(Value::Array(coppercraft_parts::generate::GENERATORS.iter().map(|(n, p)| json!({"generator": n, "params": p}))
        .chain(coppercraft_parts::ipc::KINDS.iter().map(|(k, d, ex)| json!({"ipc": k, "dims": d, "example": serde_json::from_str::<Value>(ex).unwrap_or(Value::Null)}))).collect()))
    });

/// Which kind of part id a verification change may touch: only parts kept in the project's library can change.
fn project_part(s: &Session, id: &str) -> Result<coppercraft_parts::Part> {
    let part = s.library.get(id).cloned().ok_or_else(|| Error::Refused(format!("no part `{id}` in the library (try library.search)")))?;
    if !s.project_parts.contains(&part.id) {
        return Err(Error::Refused(format!("`{id}` is a built-in part; its trust is fixed in the program. Make your own copy with library.create_part (a new `id`, `\"footprint\": \"{id}\"`), check it against the datasheet, then library.verify the copy")));
    }
    Ok(part)
}

/// Save a changed project part and refresh the `Verified` parameter of every placed instance of it.
fn store_trust(s: &mut Session, mut part: coppercraft_parts::Part) -> Result<Value> {
    super::carry::merge(s, &project_lib(s)?, std::slice::from_mut(&mut part))?;
    super::choosefp::trust_open(s, &part);
    let label = part.trust().label();
    let set = |ps: &mut Vec<Param>| match ps.iter_mut().find(|p| p.name.eq_ignore_ascii_case("Verified")) {
        Some(p) => p.value = label.into(),
        None => ps.push(Param { name: "Verified".into(), value: label.into() }),
    };
    // A component given another footprint stays Unverified whatever its part is.
    let others: Vec<String> = s.project.sch_components().filter(|(_, c)| super::choosefp::changed(s, c)).map(|(_, c)| c.designator.clone()).collect();
    let mut designators = vec![];
    for sheet in &mut s.project.sheets {
        for item in &mut sheet.items {
            if let coppercraft_model::sch::Kind::Component(c) = &mut item.kind && c.lib_ref == part.id && !others.contains(&c.designator) {
                set(&mut c.params);
                designators.push(c.designator.clone());
            }
        }
    }
    for b in &mut s.project.boards {
        for c in b.components.iter_mut().filter(|c| designators.contains(&c.designator)) {
            set(&mut c.params);
        }
    }
    let out = json!({"id": part.id, "status": part.trust().label(), "verified": part.verified, "datasheet": part.datasheet, "datasheet_rev": part.datasheet_rev, "updated_instances": designators});
    let id = part.id.clone();
    s.add_project_part(part);
    s.mark_from_project(&id);
    super::variants::refresh_trust(s);
    Ok(out)
}

cmd!(LIB_VERIFY, "library.verify", "Verify Part", "Record that you checked a project part's symbol (pin names and numbers) and footprint (pad positions and sizes) against the manufacturer's datasheet. Refused when the part has no datasheet URL; pass `datasheet` (and `datasheet_rev`) to set one. Only do this after reading the datasheet: unverified parts are flagged by design.check and in the BOM. A KiCad-library comparison is not verification.", edits: true, effect: Files,
    example: json!({"part": "ATTINY85-20SU", "by": "sam", "notes": "pinout and SOIC-8 land pattern checked against DS40002196G", "datasheet": "https://ww1.microchip.com/downloads/en/DeviceDoc/ATtiny25-45-85-DataSheet-DS40002196G.pdf", "datasheet_rev": "G"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String, by: String, #[serde(default)] notes: String, #[serde(default)] datasheet: Option<String>, #[serde(default)] datasheet_rev: Option<String> }
        let a: A = params("library.verify", v)?;
        let mut part = project_part(s, &a.part)?;
        if let Some(d) = a.datasheet { part.datasheet = d }
        if let Some(r) = a.datasheet_rev { part.datasheet_rev = r }
        if part.datasheet.trim().is_empty() {
            return Err(Error::Refused(format!("`{}` has no datasheet URL, so there is nothing to verify against; send `datasheet` (the manufacturer's PDF link) with library.verify", part.id)));
        }
        if a.by.trim().is_empty() {
            return Err(Error::Refused("say who checked it: `by`".into()));
        }
        let against = if part.datasheet_rev.is_empty() { part.datasheet.clone() } else { format!("{} rev {}", part.datasheet, part.datasheet_rev) };
        part.verified = Some(coppercraft_parts::Verification { by: a.by, date: coppercraft_parts::trust::today(), against, notes: a.notes });
        store_trust(s, part)
    });

cmd!(LIB_UNVERIFY, "library.unverify", "Unverify Part", "Remove the verification record of a project part, for example after its pins or footprint were edited.", edits: true, effect: Files,
    example: json!({"part": "ATTINY85-20SU"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { part: String }
        let a: A = params("library.unverify", v)?;
        let mut part = project_part(s, &a.part)?;
        part.verified = None;
        store_trust(s, part)
    });

/// How a part differs between two libraries, in words a reviewer can act on.
pub(super) fn part_diff(old: &coppercraft_parts::Part, new: &coppercraft_parts::Part) -> Vec<&'static str> {
    let mut d = vec![];
    if old.symbol != new.symbol || old.units != new.units {
        d.push("symbol");
    }
    if old.footprint != new.footprint {
        d.push("footprint");
    }
    if old.params != new.params || old.mpn != new.mpn || old.manufacturer != new.manufacturer || old.description != new.description || old.prefix != new.prefix {
        d.push("fields");
    }
    if old.verified != new.verified || old.datasheet != new.datasheet || old.datasheet_rev != new.datasheet_rev || old.checked_against != new.checked_against {
        d.push("verification");
    }
    if d.is_empty() && old != new {
        d.push("other");
    }
    d
}

cmd!(LIB_UPDATE_FROM, "library.update_from", "Update From Library", "Bring the project's own parts up to date from another library file (`library`: a .cclib, such as a pinned team library checked out on disk, or the name of a library listed in the project). Without `apply` it only shows the per-part difference: `changed` (with what differs: symbol, footprint, fields, verification), `new` (in the other library only) and `same`. With `apply: true` it copies the changed parts into the project's library, and the new ones too when `add: true`; `only` limits it to named parts. Components already placed keep the copy they have.", edits: false, effect: Files,
    example: json!({"library": "/path/to/team.cclib"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { library: String, #[serde(default)] apply: bool, #[serde(default)] add: bool, #[serde(default)] only: Vec<String> }
        let a: A = params("library.update_from", v)?;
        let mut file = std::path::PathBuf::from(&a.library);
        if !file.is_file()
            && let Some(pin) = s.project.libraries.iter().find(|l| l.name.eq_ignore_ascii_case(&a.library))
        {
            // A git library is in its checkout; a local one is beside the project file.
            if !pin.url.is_empty() {
                super::libs::check_pin(pin)?;
                file = s.cache.join(&pin.name).join(&pin.path);
            } else if let Some(dir) = s.path.as_ref().map(|p| coppercraft_model::file::locate(p).unwrap_or_else(|_| p.clone())).and_then(|f| f.parent().map(std::path::Path::to_path_buf)) {
                file = dir.join(&pin.path);
            }
        }
        // A git library can pin a folder: every .cclib under it.
        let files = if file.is_dir() { crate::cclib_files(&file) } else if file.is_file() { vec![file.clone()] } else { vec![] };
        if files.is_empty() {
            return Err(Error::Refused(format!("no library file at {} (give the path of a .cclib, or the name of a library listed in the project; library.update fetches a git library that has no checkout)", file.display())));
        }
        let own = project_lib(s)?;
        let mut look = super::carry::Carry::new(s, &own);
        let mut other = vec![];
        for f in &files {
            for raw in coppercraft_parts::cclib::load(f).map_err(|e| Error::Refused(format!("cannot read {}: {e}", f.display())))? {
                let mut part = raw.clone();
                coppercraft_parts::whole_paths(f.parent().unwrap_or(std::path::Path::new("")), part.models_mut());
                look.take(part.models_mut(), false);
                other.push((raw, part));
            }
        }
        let mine: Vec<coppercraft_parts::Part> = s.project_parts.iter().filter_map(|i| s.library.get(i).cloned()).collect();
        let (mut changed, mut new, mut same) = (vec![], vec![], vec![]);
        let mut copy = vec![];
        for (raw, o) in other.into_iter().filter(|(_, o)| a.only.is_empty() || a.only.iter().any(|n| n.eq_ignore_ascii_case(&o.id))) {
            match mine.iter().find(|m| m.id == o.id) {
                Some(m) if *m == o || *m == raw && o.models().any(|f| std::path::Path::new(f).is_absolute() && !std::path::Path::new(f).is_file()) => same.push(o.id.clone()),
                Some(m) => {
                    changed.push(json!({"id": o.id, "differs": part_diff(m, &o)}));
                    copy.push(o);
                }
                None => {
                    new.push(o.id.clone());
                    if a.add {
                        copy.push(o);
                    }
                }
            }
        }
        let copied: Vec<String> = copy.iter().map(|p| p.id.clone()).collect();
        if a.apply && !copy.is_empty() {
            super::carry::merge(s, &own, &mut copy)?;
            for p in copy {
                let id = p.id.clone();
                s.add_project_part(p);
                s.mark_from_project(&id);
            }
        }
        Ok(json!({"library": file, "changed": changed, "new": new, "same": same.len(), "applied": a.apply, "copied": if a.apply { copied } else { vec![] },
            "next": if a.apply { "parts placed from now on use the updated library" } else { "run again with \"apply\": true to copy the changed parts (and \"add\": true for the new ones)" }}))
    });

#[cfg(test)]
mod tests {
    #[test]
    fn footprints_whose_names_make_one_file_name_keep_their_own_models() {
        let base = crate::session().library.get("RES-0603").expect("a built-in resistor").clone();
        let mut parts: Vec<coppercraft_parts::Part> = ["A/B", "A:B", "A/B"].iter().map(|n| {
            let mut p = base.clone();
            p.footprint.name = n.to_string();
            p.model3d.clear();
            p.footprint.bodies = vec![coppercraft_model::pcb::Body { file: u8::from(*n == "A:B").to_string(), ..coppercraft_model::pcb::Body::for_model(vec![], None) }];
            p
        }).collect();
        let models = ["one", "two"].map(|b| (b.to_string(), b.as_bytes().to_vec()));
        let dir = std::env::temp_dir().join(format!("coppercraft-no-models-{}", std::process::id()));
        let (write, renamed) = super::model_files(&dir, &mut parts, &models, &Default::default());
        assert_eq!(write, [("A_B.step".to_string(), b"one".to_vec()), ("A_B-2.step".to_string(), b"two".to_vec())]);
        assert_eq!(parts.iter().map(|p| p.model3d.as_str()).collect::<Vec<_>>(), ["models/A_B.step", "models/A_B-2.step", "models/A_B.step"]);
        assert_eq!(renamed.len(), 1, "{renamed:?}");
        // The name of a model that a library there misses.
        let gap = coppercraft_parts::cclib::Contents { parts: vec![coppercraft_parts::Part { model3d: "models/a_b.step".into(), ..base }], ..Default::default() };
        parts.truncate(1);
        parts[0].model3d.clear();
        parts[0].footprint.bodies[0].file = "0".into();
        let (write, renamed) = super::model_files(&dir, &mut parts, &models, &super::Named::of([Some(gap)]));
        assert_eq!((write[0].0.as_str(), parts[0].model3d.as_str()), ("A_B-2.step", "models/A_B-2.step"));
        assert!(renamed[0].contains("the missing model of another part"), "{renamed:?}");
    }

    use crate::Session;
    use serde_json::json;

    fn attiny() -> serde_json::Value {
        crate::commands::all().into_iter().find(|c| c.id == "library.create_part").map(|c| (c.example)()).unwrap()
    }
    fn ap2112() -> serde_json::Value {
        json!({"mpn": "TEST-LDO-3.3", "manufacturer": "Diodes Inc", "description": "600 mA LDO, 3.3 V, SOT-23-5", "prefix": "U", "value": "TEST-LDO-3.3",
            "pins_csv": "1, VIN, power_in\n2, GND, power_in\n3, EN, in\n4, NC, nc\n5, VOUT, power_out", "footprint": {"generator": "sot23", "pins": 5}})
    }

    /// A new folder, removed when the first value is dropped.
    fn dir(tag: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let t = tempfile::Builder::new().prefix(tag).tempdir().unwrap();
        let d = t.path().to_path_buf();
        (t, d)
    }

    #[test]
    fn symbol_only_parts_place_stay_off_the_board_and_are_flagged() {
        let (_tmp, d) = dir("symonly");
        let mut s = crate::session();
        let mut p = s.library.get("RES-0603").unwrap().clone();
        (p.id, p.footprint, p.mpn) = ("NET-TIE".into(), Default::default(), String::new());
        assert!(p.symbol_only());
        s.library.add([p]);
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "NET-TIE", "at": ["1000mil", "1000mil"], "designator": "NT1"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["3000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
        let r = s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert_eq!(r["no_footprint"], json!(["NT1"]), "{r}");
        assert_eq!(r["added"].as_array().map_or(0, |a| a.len()), 1, "{r}");
        let c = s.run("sch.tools.component_rule_check", json!({})).unwrap().to_string();
        assert!(c.contains("missing_footprint") && c.contains("NT1"), "{c}");
        // A library file keeps it.
        let path = d.join("sy.cclib");
        coppercraft_parts::cclib::save(&path, &s.library.parts.iter().filter(|p| p.id == "NET-TIE").cloned().collect::<Vec<_>>()).unwrap();
        let back = coppercraft_parts::cclib::load(&path).unwrap();
        assert!(back.len() == 1 && back[0].symbol_only());
    }

    #[test]
    fn search_filters_limits_and_flags_duplicates() {
        let mut s = crate::session();
        let all = s.run("library.search", json!({})).unwrap();
        assert_eq!(all.as_array().unwrap().len(), 25, "the default limit");
        assert!(all[0]["pins"].is_number(), "a count, not a pin dump");
        let r = s.run("library.search", json!({"category": "Resistor", "limit": 100})).unwrap();
        let r = r.as_array().unwrap();
        assert!(!r.is_empty() && r.iter().all(|p| p["category"] == "Resistor"));
        let small = s.run("library.search", json!({"category": "Resistor", "limit": 2})).unwrap();
        assert_eq!(small.as_array().unwrap().len(), 2);
        let pkg = s.run("library.search", json!({"package": "0603", "limit": 200})).unwrap();
        let pkg = pkg.as_array().unwrap();
        assert!(!pkg.is_empty() && pkg.iter().all(|p| p["package"].as_str().unwrap().contains("0603")));
        let none = s.run("library.search", json!({"trust": "verified"})).unwrap();
        assert!(none.as_array().unwrap().is_empty(), "nothing built in is verified");
        assert!(s.run("library.search", json!({"trust": "maybe"})).unwrap_err().to_string().contains("reference-checked"));
        let with = s.run("library.search", json!({"query": "stm32", "pins": true})).unwrap();
        assert!(with[0]["pins"].is_array());
        let no_mpn = s.run("library.search", json!({"has_mpn": false, "limit": 500})).unwrap();
        let no_mpn = no_mpn.as_array().unwrap();
        assert!(!no_mpn.is_empty() && no_mpn.iter().all(|p| p["mpn"] == ""));
    }

    #[test]
    fn made_parts_place_wire_and_reach_the_board() {
        let (_tmp, d) = dir("make");
        let mut s = crate::session();
        s.run("project.new", json!({"name": "Mk"})).unwrap();
        let err = s.run("library.create_part", attiny()).unwrap_err().to_string();
        assert!(err.contains("save the project first"), "{err}");
        s.run("project.save", json!({"path": d.join("mk.ccprj")})).unwrap();
        s.run("library.create_part", attiny()).unwrap();
        s.run("library.create_part", ap2112()).unwrap();
        assert!(d.join("mk.cclib").exists());
        assert_eq!(s.run("library.search", json!({"query": "attiny"})).unwrap().as_array().unwrap().len(), 1);
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "ATTINY85-20SU", "at": ["4000mil", "3000mil"], "designator": "U1"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "TEST-LDO-3.3", "at": ["1500mil", "3000mil"], "designator": "U2"})).unwrap();
        s.run("sch.connect", json!({"from": "U2.5", "to": "U1.8"})).unwrap();
        s.run("sch.connect", json!({"from": "U2.2", "to": "U1.4"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        let b = &s.project.boards[0];
        let net_of = |des: &str, pad: &str| {
            let c = b.components.iter().find(|c| c.designator == des).unwrap();
            c.footprint.items.iter().find_map(|i| match &i.kind {
                coppercraft_model::pcb::Kind::Pad(p) if p.name == pad => p.net.map(|n| b.nets[n.0 as usize].name.clone()),
                _ => None,
            })
        };
        assert!(net_of("U1", "8").is_some() && net_of("U1", "8") == net_of("U2", "5"), "VCC joins VOUT");
        assert!(net_of("U1", "4").is_some() && net_of("U1", "4") == net_of("U2", "2"), "grounds join");
        // A new session in the same folder finds the parts again.
        let mut t = crate::session();
        t.run("project.open", json!({"path": d.join("mk.ccprj")})).unwrap();
        assert!(t.library.get("ATTINY85-20SU").is_some());
    }

    /// A QFN from its datasheet numbers: the IPC equations make the land pattern, the exposed pad
    /// becomes a pin, the numbers used are kept with the part, and it places and reaches the board.
    #[test]
    fn a_qfn_made_from_datasheet_numbers_places_on_the_board() {
        let (_tmp, d) = dir("ipcqfn");
        let mut s = crate::session();
        s.run("project.new", json!({"name": "Q"})).unwrap();
        s.run("project.save", json!({"path": d.join("q.ccprj")})).unwrap();
        let pins: String = (1..=36).map(|n| format!("{n}, P{n}, bidir\n")).collect();
        let dims = json!({"pins": 36, "pitch": 0.5, "body": [5.9, 6.1], "lead_len": [0.5, 0.75], "lead_w": [0.18, 0.3], "ep": [3.7, 3.7]});
        let r = s.run("library.create_part", json!({"mpn": "TEST-QFN36", "manufacturer": "Test", "description": "QFN-36 6x6", "pins_csv": pins, "footprint": {"ipc": "qfn", "dims": dims}})).unwrap();
        assert_eq!((r["pins"].as_u64(), r["pads"].as_u64()), (Some(37), Some(37)), "{r}");
        let part = s.library.get("TEST-QFN36").unwrap();
        let ep = part.symbol.pins.iter().find(|pin| pin.number == "37").unwrap();
        assert_eq!(ep.name, "EP");
        let src = part.footprint_source.clone().unwrap();
        assert!(src["standard"].as_str().unwrap().contains("IPC-7351B"), "{src}");
        assert_eq!(src["dims"]["body"], json!([5.9, 6.1]));
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "TEST-QFN36", "at": ["4000mil", "3000mil"], "designator": "U1"})).unwrap();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        let c = s.project.boards[0].components.iter().find(|c| c.designator == "U1").unwrap();
        assert_eq!(c.footprint.items.iter().filter(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Pad(_))).count(), 37);
        let e = s.run("library.create_part", json!({"mpn": "TEST-QFN36B", "pins_csv": "1, A", "footprint": {"ipc": "qfn", "dims": {"pins": 36}}})).unwrap_err().to_string();
        assert!(e.contains("pitch"), "a QFN needs its pitch: {e}");
        let list = s.run("library.footprints", json!({})).unwrap();
        assert!(list.as_array().unwrap().iter().any(|g| g["ipc"] == "qfn" && g["example"]["pins"] == 16));
    }

    /// The project's library holds every part the design uses, is listed in the .ccprj, and a
    /// copy of the folder opens with nothing else on disk.
    #[test]
    fn the_project_library_travels_with_the_project() {
        let (_tmp, d) = dir("travel");
        let mut s = crate::session();
        s.run("project.new", json!({"name": "T"})).unwrap();
        s.run("project.save", json!({"path": d.join("t.ccprj")})).unwrap();
        s.run("library.create_part", attiny()).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "ATTINY85-20SU", "at": ["4000mil", "3000mil"], "designator": "U1"})).unwrap();
        s.run("project.save", json!({})).unwrap();
        let text = std::fs::read_to_string(d.join("t.cclib")).unwrap();
        assert!(text.starts_with("{\"format\":\"cclib 1\"}\n"), "{}", &text[..40]);
        assert_eq!(text.lines().filter(|l| l.starts_with("{\"part\"")).count(), 2, "the part the design uses and the one made for it");
        assert!(std::fs::read_to_string(d.join("t.ccprj")).unwrap().contains("t.cclib"), "listed in the project file");
        assert!(!d.join("parts").exists(), "no parts folder");
        // Saving again writes the same bytes.
        s.run("project.save", json!({})).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("t.cclib")).unwrap(), text);
        // Copy the folder somewhere else: it opens and places from the library file alone.
        let (_e, e) = dir("travel2");
        for f in std::fs::read_dir(&d).unwrap().map(|f| f.unwrap().path()).filter(|f| f.is_file()) {
            std::fs::copy(&f, e.join(f.file_name().unwrap())).unwrap();
        }
        let mut t = crate::session();
        t.run("project.open", json!({"path": e.join("t.ccprj")})).unwrap();
        assert_eq!(t.project_parts, vec!["ATTINY85-20SU".to_string()], "the built-in RES-0603 stays the built-in");
        let found = t.run("library.search", json!({"query": "attiny"})).unwrap();
        assert_eq!(found.as_array().unwrap().len(), 1);
        // The project's own parts come first in a search.
        assert_eq!(t.library.search("").next().unwrap().id, "ATTINY85-20SU");
        t.run("part.open", json!({"path": e.join("t.cclib"), "part": "ATTINY85-20SU"})).unwrap();
        assert_eq!(t.editing.len(), 1);
        let err = t.run("part.open", json!({"path": e.join("t.cclib")})).unwrap_err().to_string();
        assert!(err.contains("holds 2 parts") && err.contains("say which"), "{err}");
    }

    #[test]
    fn update_from_shows_the_difference_before_copying() {
        let (_tmp, d) = dir("upd");
        let mut s = crate::session();
        s.run("project.save", json!({"path": d.join("u.ccprj")})).unwrap();
        s.run("library.create_part", attiny()).unwrap();
        s.run("library.create_part", ap2112()).unwrap();
        // A team library with a changed footprint on one part, a changed field on the other, and a new part.
        let mut theirs = vec![];
        for mut p in coppercraft_parts::cclib::load(&d.join("u.cclib")).unwrap() {
            if p.id == "ATTINY85-20SU" {
                p.footprint.description.push_str(" revised");
            } else {
                p.description.push_str(" rev B");
            }
            theirs.push(p);
        }
        let mut extra = theirs[0].clone();
        extra.id = "NEWPART".into();
        theirs.push(extra);
        let team = d.join("team.cclib");
        coppercraft_parts::cclib::save(&team, &theirs).unwrap();
        let before = std::fs::read_to_string(d.join("u.cclib")).unwrap();
        let r = s.run("library.update_from", json!({"library": team})).unwrap();
        assert_eq!(r["changed"].as_array().unwrap().len(), 2, "{r}");
        let by_id = |id: &str| r["changed"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap()["differs"].clone();
        assert_eq!(by_id("ATTINY85-20SU"), json!(["footprint"]));
        assert_eq!(by_id("TEST-LDO-3.3"), json!(["fields"]));
        assert_eq!(r["new"], json!(["NEWPART"]));
        assert_eq!(std::fs::read_to_string(d.join("u.cclib")).unwrap(), before, "showing the diff changes nothing");
        let r = s.run("library.update_from", json!({"library": team, "apply": true})).unwrap();
        assert_eq!(r["copied"].as_array().unwrap().len(), 2);
        assert!(s.library.get("NEWPART").is_none(), "new parts only come with add");
        assert!(s.library.get("ATTINY85-20SU").unwrap().footprint.description.ends_with("revised"));
        let r = s.run("library.update_from", json!({"library": team, "apply": true, "add": true})).unwrap();
        assert_eq!(r["copied"], json!(["NEWPART"]));
        assert!(coppercraft_parts::cclib::load(&d.join("u.cclib")).unwrap().iter().any(|p| p.id == "NEWPART"));
        let e = s.run("library.update_from", json!({"library": "nothing.cclib"})).unwrap_err().to_string();
        assert!(e.contains("no library file"), "{e}");
    }

    #[test]
    fn mismatches_are_refused_with_the_fix() {
        let (_tmp, d) = dir("bad");
        let mut s = crate::session();
        s.run("project.save", json!({"path": d.join("x.ccprj")})).unwrap();
        let mut a = attiny();
        a["footprint"] = json!({"generator": "soic", "pins": 14});
        let err = s.run("library.create_part", a).unwrap_err().to_string();
        assert!(err.contains("pads with no pin"), "{err}");
        let err = s.run("library.create_part", json!({"mpn": "X", "pins_csv": "1, A", "footprint": {"generator": "bogus"}})).unwrap_err().to_string();
        assert!(err.contains("no footprint generator"), "{err}");
    }

    #[test]
    fn imports_a_pasted_pin_table_and_guesses_types() {
        let mut s = crate::session();
        let r = s.run("library.import_pins", json!({"csv": "Pin\tName\tType\n1\tVCC\n2\tSDA\tbidir\n3\tGND"})).unwrap();
        assert_eq!(r["count"], 3);
        assert_eq!(r["pins"][0]["type"], "power_in");
        assert_eq!(r["guessed"], json!(["1", "3"]));
    }

    #[test]
    fn exposed_pad_packages_get_an_ep_pin() {
        let (_tmp, d) = dir("qfn");
        let mut s = crate::session();
        s.run("project.save", json!({"path": d.join("q.ccprj")})).unwrap();
        let pins: Vec<_> = (1..=16).map(|i| json!({"number": i.to_string(), "name": if i == 1 { "VDD".to_string() } else { format!("P{i}") }, "type": if i == 1 { "power_in" } else { "bidir" }})).collect();
        let r = s.run("library.create_part", json!({"mpn": "QFN16-TEST", "pins": pins, "footprint": {"generator": "qfn", "pins": 16, "pitch": 0.5, "body": 3.0, "ep": [1.7, 1.7]}})).unwrap();
        assert_eq!(r["pins"], 17);
        assert_eq!(r["pads"], 17);
    }

    #[test]
    fn builtin_ids_and_mpns_are_refused() {
        let (_tmp, d) = dir("dup");
        let mut s = crate::session();
        s.run("project.new", json!({"name": "Dup"})).unwrap();
        s.run("project.save", json!({"path": d.join("d.ccprj")})).unwrap();
        let e = s.run("library.create_part", json!({"mpn": "AP2112K-3.3TRG1", "prefix": "U", "pins_csv": "1,A,in\n2,B,in\n3,C,in\n4,D,in\n5,E,out", "footprint": {"generator": "sot23", "pins": 5}})).unwrap_err().to_string();
        assert!(e.contains("already has") && e.contains("sch.place.part"), "{e}");
    }

    #[test]
    fn verifying_needs_a_datasheet_and_reaches_placed_parts() {
        let (_tmp, d) = dir("verify");
        let mut s = crate::session();
        s.run("project.new", json!({"name": "V"})).unwrap();
        s.run("project.save", json!({"path": d.join("v.ccprj")})).unwrap();
        let mut no_ds = attiny();
        no_ds.as_object_mut().unwrap().remove("datasheet");
        no_ds["mpn"] = json!("NODS-1");
        s.run("library.create_part", no_ds).unwrap();
        let err = s.run("library.verify", json!({"part": "NODS-1", "by": "t"})).unwrap_err().to_string();
        assert!(err.contains("no datasheet URL"), "{err}");
        let err = s.run("library.verify", json!({"part": "RP2040", "by": "t"})).unwrap_err().to_string();
        assert!(err.contains("built-in"), "{err}");
        s.run("library.create_part", attiny()).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "ATTINY85-20SU", "at": ["4000mil", "3000mil"], "designator": "U1"})).unwrap();
        let verified = |s: &Session| s.project.sch_components().find(|(_, c)| c.designator == "U1").map(|(_, c)| coppercraft_model::param(&c.params, "Verified").unwrap().to_string()).unwrap();
        assert_eq!(verified(&s), "no");
        let r = s.run("library.verify", json!({"part": "ATTINY85-20SU", "by": "sam", "notes": "checked", "datasheet_rev": "G"})).unwrap();
        assert_eq!(r["status"], "yes");
        assert_eq!(r["verified"]["date"], coppercraft_outjob::today(), "the local day, as on reports");
        assert_eq!(verified(&s), "yes");
        let text = std::fs::read_to_string(d.join("v.cclib")).unwrap();
        assert!(text.contains("\"verified\"") && text.contains("rev G"), "saved with the record");
        s.run("library.unverify", json!({"part": "ATTINY85-20SU"})).unwrap();
        assert_eq!(verified(&s), "no");
    }

    /// Wires never run over a pin end they should not join, and ERC flags one drawn by hand.
    #[test]
    fn connect_detours_around_neighbouring_pins_and_erc_flags_wires_over_pins() {
        let (_tmp, d) = dir("route");
        let mut s = crate::session();
        s.run("project.new", json!({"name": "R"})).unwrap();
        s.run("project.save", json!({"path": d.join("r.ccprj")})).unwrap();
        s.run("library.create_part", attiny()).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "ATTINY85-20SU", "at": ["4000mil", "3000mil"], "designator": "U1"})).unwrap();
        let pins = s.run("inspect.pins", json!({"designator": "U1"})).unwrap();
        let xy = |v: &serde_json::Value| if v.is_array() { (v[0].as_i64().unwrap(), v[1].as_i64().unwrap()) } else { (v["x"].as_i64().unwrap(), v["y"].as_i64().unwrap()) };
        let at = |n: &str| xy(&pins["pins"].as_array().unwrap().iter().find(|p| p["pin"] == n).unwrap()["at"]);
        // Pin 4 to a point level with pin 2's column: the straight L would run through pin 3's end.
        let (p2, p4) = (at("2"), at("4"));
        s.run("sch.connect", json!({"from": "U1.4", "to": [p2.0, p4.1 - 5_080_000]})).unwrap();
        s.run("sch.connect", json!({"from": "U1.2", "to": [p2.0 + 5_080_000, p2.1 - 10_160_000]})).unwrap();
        let nl = s.run("design.netlist", json!({})).unwrap();
        for net in nl["nets"].as_array().unwrap() {
            let pins = net["pins"].as_array().unwrap();
            assert!(!(pins.iter().any(|p| p["pin"] == "2") && pins.iter().any(|p| p["pin"] == "4")) && !(pins.iter().any(|p| p["pin"] == "3") && pins.iter().any(|p| p["pin"] == "4")), "shorted: {net}");
        }
        // A hand-drawn wire straight over pin 3's end connects it, as in Altium.
        let h = at("3");
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[h.0, h.1 - 1_000_000], [h.0, h.1 + 1_000_000]]})).unwrap();
        s.run("sch.place.power_port", json!({"sheet": 0, "at": [h.0, h.1 + 1_000_000], "net": "OVER"})).unwrap();
        assert_eq!(coppercraft_connect::netlist(&s.project).net_of("U1", "3"), Some("OVER"));
        let erc = s.run("sch.erc", json!({})).unwrap().to_string();
        assert!(erc.contains("wire_over_pin") && erc.contains("U1.3"), "{erc}");
        // Nothing clean to do: refuse with a hint.
        let e = s.run("sch.connect", json!({"from": "U1.1", "to": "U1.1"})).unwrap_err().to_string();
        assert!(e.contains("same point"), "{e}");
    }

    /// A missing or non-Altium file is refused, naming it.
    #[test]
    fn library_import_altium_refuses_with_the_fix() {
        let mut s = crate::session();
        let e = s.run("library.import.altium", json!({"files": "/no/such/Parts.SchLib", "out": "x.cclib"})).unwrap_err().to_string();
        assert!(e.contains("no file at /no/such/Parts.SchLib"), "{e}");
        let f = std::env::temp_dir().join(format!("coppercraft-import-altium-{}.txt", std::process::id()));
        std::fs::write(&f, "not altium").unwrap();
        let e = s.run("library.import.altium", json!({"files": f, "out": "x.cclib"})).unwrap_err().to_string();
        assert!(e.contains("not an Altium library"), "{e}");
        std::fs::remove_file(f).ok();
    }

    /// A tiny hand-written KiCad library becomes parts in the folder asked for, unverified, with the reasons for skips.
    #[test]
    fn library_import_kicad_makes_unverified_parts() {
        let dir = std::env::temp_dir().join(format!("coppercraft-import-kicad-{}", std::process::id()));
        let pretty = dir.join("Fix.pretty");
        std::fs::create_dir_all(&pretty).unwrap();
        std::fs::write(dir.join("Fix.kicad_sym"), "(kicad_symbol_lib (symbol \"R\" (property \"Reference\" \"R\") (property \"Value\" \"R\") (property \"Footprint\" \"Fix:RES\") (symbol \"R_1_1\" (pin passive line (at 0 3.81 270) (length 1.27) (name \"~\") (number \"1\")) (pin passive line (at 0 -3.81 90) (length 1.27) (name \"~\") (number \"2\")))) (symbol \"X\" (property \"Reference\" \"U\") (symbol \"X_1_1\" (pin input line (at 0 0 0) (length 1) (name \"A\") (number \"1\")))))").unwrap();
        std::fs::write(pretty.join("RES.kicad_mod"), "(footprint \"RES\" (clearance 0.3) (pad \"1\" smd rect (at -0.8 0) (size 0.9 0.9) (layers \"F.Cu\")) (pad \"2\" smd rect (at 0.8 0) (size 0.9 0.9) (layers \"F.Cu\")))").unwrap();
        let mut s = crate::session();
        let out = dir.join("out.cclib");
        let r = s.run("library.import.kicad", json!({"symbols": dir.join("Fix.kicad_sym"), "footprints": pretty, "out": out})).unwrap();
        assert_eq!(r["imported"], 1, "{r}");
        assert_eq!(r["skipped"][0]["symbol"], "X");
        let w: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
        assert!(w.len() == 1 && w[0].starts_with("Fix_R: ") && w[0].contains("own clearance") && r["warnings_count"] == 1, "{r}");
        let part = coppercraft_parts::cclib::load(&out).unwrap().into_iter().find(|p| p.id == "Fix_R").unwrap();
        assert_eq!(part.trust(), coppercraft_parts::Trust::Unverified);
        assert_eq!(part.source, "imported from KiCad Fix:R");
        let e = s.run("library.import.kicad", json!({"symbols": dir.join("missing.kicad_sym")})).unwrap_err().to_string();
        assert!(e.contains("no symbol library"), "{e}");
    }

    #[test]
    fn kicad_symbol_files_over_the_limit_are_refused_before_reading() {
        let dir = std::env::temp_dir().join(format!("coppercraft-import-large-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let symbols = dir.join("Big.kicad_sym");
        let file = std::fs::File::create(&symbols).unwrap();
        file.set_len((1u64 << 30) + 1).unwrap();
        drop(file);
        let mut s = crate::session();
        let e = s.run("library.import.kicad", json!({"symbols": symbols, "out": dir.join("x.cclib")})).unwrap_err().to_string();
        assert!(e.contains("Big.kicad_sym") && e.contains("limit") && e.contains("import again"), "{e}");
        let e = s.run("part.create", json!({"symbol": format!("{}:R", symbols.display()), "footprint": "RES-0603"})).unwrap_err().to_string();
        assert!(e.contains("Big.kicad_sym") && e.contains("limit") && e.contains("import again"), "{e}");
    }

    #[test]
    fn kicad_footprint_files_over_the_limit_are_refused_before_reading() {
        let (_root, root) = dir("kicad-large-footprint");
        let (syms, pretty) = (root.join("Fix.kicad_sym"), root.join("Fix.pretty"));
        std::fs::create_dir_all(&pretty).unwrap();
        std::fs::write(&syms, SYM).unwrap();
        let big = pretty.join("Big.kicad_mod");
        let file = std::fs::File::create(&big).unwrap();
        file.set_len((1u64 << 30) + 1).unwrap();
        drop(file);
        let mut s = crate::session();
        let out = root.join("x.cclib");
        let e = s.run("library.import.kicad", json!({"symbols": &syms, "footprints": &pretty, "footprint": "Big", "out": &out})).unwrap_err().to_string();
        assert!(e.contains("Big.kicad_mod") && e.contains("limit") && e.contains("import again"), "{e}");
        assert!(!out.exists(), "a refused import writes no library");
        let e = s.run("part.create", json!({"symbol": format!("{}:R", syms.display()), "footprint": &big, "out": &out})).unwrap_err().to_string();
        assert!(e.contains("Big.kicad_mod") && e.contains("limit") && e.contains("import again"), "{e}");
        let e = s.run("part.create", json!({"symbol": "RES-0603", "footprint": &big, "out": &out})).unwrap_err().to_string();
        assert!(e.contains("Big.kicad_mod") && e.contains("limit") && e.contains("import again"), "{e}");
        assert!(!out.exists());
    }

    const SYM: &str = r##"(kicad_symbol_lib (version 20241209)
  (symbol "R" (property "Reference" "R") (property "Value" "R") (property "Footprint" "") (property "Description" "Resistor")
    (symbol "R_1_1"
      (pin passive line (at 0 3.81 270) (length 1.27) (name "~" (effects)) (number "1" (effects)))
      (pin passive line (at 0 -3.81 90) (length 1.27) (name "~" (effects)) (number "2" (effects))))))
"##;
    const MOD: &str = r#"(footprint "RES2" (descr "two pads")
  (fp_rect (start -1.6 -0.8) (end 1.6 0.8) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
  (pad "1" smd roundrect (at -0.8 0) (size 0.9 0.95) (layers "F.Cu" "F.Mask" "F.Paste") (roundrect_rratio 0.25))
  (pad "2" smd roundrect (at 0.8 0) (size 0.9 0.95) (layers "F.Cu" "F.Mask" "F.Paste") (roundrect_rratio 0.25))
  (model "${KICAD10_3DMODEL_DIR}/X.3dshapes/RES2.step"))
"#;

    #[test]
    fn kicad_folders_import_and_symbol_binds_to_a_chosen_footprint() {
        let (_root, root) = dir("kicad-folders");
        let (syms, fps) = (root.join("symbols"), root.join("footprints/Fix.pretty"));
        std::fs::create_dir_all(&syms).unwrap();
        std::fs::create_dir_all(&fps).unwrap();
        std::fs::write(syms.join("Fix.kicad_sym"), SYM).unwrap();
        std::fs::write(fps.join("RES2.kicad_mod"), MOD).unwrap();
        let mut s = crate::session();
        // A symbol that names no footprint is skipped with the fix...
        let r = s.run("library.import.kicad", json!({"symbols": syms, "footprints": root.join("footprints"), "out": root.join("a.cclib")})).unwrap();
        assert_eq!(r["imported"], 0, "{r}");
        assert!(r["skipped"][0]["reason"].as_str().unwrap().contains("pass `footprint`"), "{r}");
        // ...whole folders import when told which footprint, every part unverified with its source.
        let r = s.run("library.import.kicad", json!({"symbols": syms, "footprints": root.join("footprints"), "footprint": "RES2", "out": root.join("a.cclib")})).unwrap();
        assert_eq!((r["imported"].as_i64(), r["libraries"].as_i64()), (Some(1), Some(1)), "{r}");
        let parts = coppercraft_parts::cclib::load(&root.join("a.cclib")).unwrap();
        assert!(parts[0].verified.is_none() && parts[0].source.contains("KiCad") && parts[0].model3d.ends_with("RES2.step"));
        // part.create binds the symbol to a footprint file, with an mpn, into its own library.
        let r = s.run("part.create", json!({"symbol": format!("{}:R", syms.join("Fix.kicad_sym").display()), "footprint": fps.join("RES2.kicad_mod"), "id": "R-BOUND", "mpn": "X-1", "out": root.join("b.cclib")})).unwrap();
        assert_eq!(r["id"], "R-BOUND");
        let b = coppercraft_parts::cclib::load(&root.join("b.cclib")).unwrap();
        assert_eq!((b[0].mpn.as_str(), b[0].footprint.name.as_str()), ("X-1", "RES2"));
        // Pins without pads refuse, naming them; unknown ids say where to look.
        std::fs::write(fps.join("ONE.kicad_mod"), MOD.replace("(pad \"2\"", "(pad \"9\"")).unwrap();
        let e = s.run("part.create", json!({"symbol": format!("{}:R", syms.join("Fix.kicad_sym").display()), "footprint": fps.join("ONE.kicad_mod"), "out": root.join("c.cclib")})).unwrap_err().to_string();
        assert!(e.contains("pins 2 have no pad"), "{e}");
        let e = s.run("part.create", json!({"symbol": "NOPE", "footprint": "RES-0603"})).unwrap_err().to_string();
        assert!(e.contains("library.search"), "{e}");
    }

    #[test]
    fn a_placed_project_part_survives_a_linked_library_gaining_its_id() {
        let (_tmp, d) = dir("placed-clash");
        let mut s = crate::session();
        let file = d.join("p.ccprj");
        s.run("project.save", json!({"path": file})).unwrap();
        s.run("library.create_part", attiny()).unwrap();
        let mine = s.library.get("ATTINY85-20SU").unwrap().clone();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "ATTINY85-20SU", "at": ["4000mil", "3000mil"], "designator": "U1"})).unwrap();
        s.run("project.save", json!({})).unwrap();
        // An older file has no source library on its parts; loading and saving leaves it as it is.
        let sheet = d.join("Main.ccsch");
        let text = std::fs::read_to_string(&sheet).unwrap();
        let at = text.find(",\"attrs\":{").expect("the component has attributes");
        let end = at + text[at..].find("}}").unwrap() + 1;
        let old = format!("{}{}", &text[..at], &text[end..]);
        std::fs::write(&sheet, &old).unwrap();
        let bytes = || [file.clone(), sheet.clone(), d.join("p.cclib")].map(|f| std::fs::read(f).unwrap());
        let before = bytes();
        let mut older = crate::session();
        older.run("project.open", json!({"path": file})).unwrap();
        older.run("project.save", json!({})).unwrap();
        assert_eq!(bytes(), before, "a project with no clash is saved as it was");
        let mut s = older;

        // The linked library later gets a different part under the same id.
        let mut theirs = mine.clone();
        theirs.id = "ATTINY85-20SU".into();
        theirs.description = "THEIRS".into();
        theirs.mpn = "THEIR-MPN".into();
        let team = d.join("team.cclib");
        coppercraft_parts::cclib::save(&team, &[theirs]).unwrap();
        let r = s.run("library.add", json!({"path": team, "use_library": true})).unwrap();
        assert_eq!(s.library.get("ATTINY85-20SU").unwrap().description, mine.description);
        assert_eq!(s.part_source("ATTINY85-20SU"), "Project");
        assert!(r["warnings"].to_string().contains("ATTINY85-20SU") && r["warnings"].to_string().contains("team"), "{r}");
        let r = s.run("project.save", json!({})).unwrap();
        assert_eq!(r["warnings"], json!([]), "said once, not on every save");
        let mut again = crate::session();
        let r = again.run("project.open", json!({"path": file})).unwrap();
        assert!(r["warnings"].to_string().contains("clash with library `team`"), "{r}");
        let r = again.run("project.save", json!({})).unwrap();
        assert_eq!(r["warnings"], json!([]));
        let saved = coppercraft_parts::cclib::load(&d.join("p.cclib")).unwrap();
        assert_eq!(saved.iter().find(|p| p.id == "ATTINY85-20SU").unwrap().description, mine.description);

        let mut again = crate::session();
        let opened = again.run("project.open", json!({"path": file})).unwrap();
        assert!(opened["warnings"].to_string().contains("ATTINY85-20SU"), "{opened}");
        assert_eq!(again.library.get("ATTINY85-20SU").unwrap().description, mine.description);
        assert_eq!(again.part_source("ATTINY85-20SU"), "Project");
        assert_eq!(again.project.sch_components().next().unwrap().1.lib_ref, "ATTINY85-20SU");
    }

    #[test]
    fn placed_components_record_the_library_they_came_from() {
        let (_tmp, d) = dir("source-record");
        let mut s = crate::session();
        let file = d.join("p.ccprj");
        s.run("project.save", json!({"path": file})).unwrap();
        let mut theirs = coppercraft_parts::builtin().into_iter().find(|p| p.id == "RES-0603").unwrap();
        (theirs.id, theirs.mpn, theirs.description) = ("TEAM-R1".into(), "TEAM".into(), "team resistor".into());
        let lib = d.join("team.cclib");
        coppercraft_parts::cclib::save(&lib, &[theirs]).unwrap();
        s.run("library.add", json!({"path": lib})).unwrap();
        s.run("library.create_part", attiny()).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "TEAM-R1", "at": ["2000mil", "1000mil"], "designator": "R2"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "ATTINY85-20SU", "at": ["4000mil", "3000mil"], "designator": "U1"})).unwrap();
        let source = |s: &Session, des: &str| s.project.sch_components().find(|(_, c)| c.designator == des).unwrap().1.attrs.library.to_string();
        assert_eq!((source(&s, "R1").as_str(), source(&s, "R2").as_str(), source(&s, "U1").as_str()), ("Built-in", "team", "Project"));
        // A libreference set by hand has no known source, as in an older project.
        s.run("sch.component.set_param", json!({"designator": "R2", "name": "libreference", "value": "TEAM-R1"})).unwrap();
        assert!(source(&s, "R2").is_empty());
        s.run("project.save", json!({})).unwrap();
        let text = std::fs::read_to_string(d.join("Main.ccsch")).unwrap();
        assert!(text.contains("\"library\":\"Built-in\"") && text.contains("\"library\":\"Project\"") && !text.contains("\"library\":\"team\""), "{text}");
        let mut again = crate::session();
        again.run("project.open", json!({"path": file})).unwrap();
        assert_eq!((source(&again, "R1").as_str(), source(&again, "R2").as_str(), source(&again, "U1").as_str()), ("Built-in", "", "Project"));
    }

    #[test]
    fn a_part_placed_from_a_linked_library_follows_it_until_the_project_uses_the_id_too() {
        let (_tmp, d) = dir("linked-follow");
        let mut s = crate::session();
        let file = d.join("p.ccprj");
        s.run("project.save", json!({"path": file})).unwrap();
        let mut theirs = coppercraft_parts::builtin().into_iter().find(|p| p.id == "RES-0603").unwrap();
        (theirs.id, theirs.mpn, theirs.description) = ("TEAM-R1".into(), "TEAM".into(), "theirs".into());
        let lib = d.join("team.cclib");
        coppercraft_parts::cclib::save(&lib, &[theirs]).unwrap();
        s.run("library.add", json!({"path": lib})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "TEAM-R1", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("project.save", json!({})).unwrap();
        // The project's own library later gets another part under the same id.
        let own = d.join("p.cclib");
        let mut parts = coppercraft_parts::cclib::load(&own).unwrap();
        parts.iter_mut().find(|p| p.id == "TEAM-R1").unwrap().mpn = "MINE".into();
        coppercraft_parts::cclib::save(&own, &parts).unwrap();
        let mut t = crate::session();
        let r = t.run("project.open", json!({"path": file})).unwrap();
        assert_eq!(t.library.get("TEAM-R1").unwrap().mpn, "TEAM", "the copy placed from the library keeps following it");
        assert_eq!(t.part_source("TEAM-R1"), "team");
        assert!(t.library_clashes.is_empty(), "{:?}", t.library_clashes);
        assert!(!r["warnings"].to_string().contains("clash"), "{r}");
        // A component that did not come from the library makes the project's copy win.
        for item in t.project.sheets.iter_mut().flat_map(|s| s.items.iter_mut()) {
            if let coppercraft_model::sch::Kind::Component(c) = &mut item.kind {
                c.attrs.library = Default::default();
            }
        }
        t.load_project_parts();
        assert_eq!(t.library.get("TEAM-R1").unwrap().mpn, "MINE");
        assert!(t.library_clashes.iter().any(|c| c.contains("TEAM-R1") && c.contains("team")), "{:?}", t.library_clashes);
        t.run("project.save", json!({})).unwrap();
        let mut u = crate::session();
        let r = u.run("project.open", json!({"path": file})).unwrap();
        assert!(r["warnings"].to_string().contains("clash with library `team`") && r["warnings"].to_string().contains("TEAM-R1"), "{r}");
        assert_eq!(u.library.get("TEAM-R1").unwrap().mpn, "MINE");
    }

    #[test]
    fn a_part_id_in_other_letters_is_the_same_id_for_a_project_part_and_a_library() {
        let (_tmp, d) = dir("case-clash");
        let mut s = crate::session();
        let file = d.join("p.ccprj");
        s.run("project.save", json!({"path": file})).unwrap();
        let mut theirs = coppercraft_parts::builtin().into_iter().find(|p| p.id == "RES-0603").unwrap();
        (theirs.id, theirs.mpn, theirs.description) = ("Component_1".into(), "THEIRS".into(), "theirs".into());
        let team = d.join("team.cclib");
        coppercraft_parts::cclib::save(&team, &[theirs]).unwrap();
        s.run("library.add", json!({"path": team})).unwrap();
        let mut a = attiny();
        a["id"] = json!("component_1");
        a["mpn"] = json!("LOCAL-1");
        let r = s.run("library.create_part", a).unwrap();
        assert!(r["warnings"].to_string().contains("Component_1") && r["warnings"].to_string().contains("team"), "{r}");
        assert_eq!(s.library.parts.iter().filter(|p| p.id.eq_ignore_ascii_case("component_1")).count(), 1);
        assert_eq!(s.library.get("Component_1").unwrap().mpn, "LOCAL-1");
        assert_eq!((s.part_source("component_1").as_str(), s.part_source("Component_1").as_str()), ("Project", "Project"));
        s.run("project.save", json!({})).unwrap();
        let mut t = crate::session();
        let r = t.run("project.open", json!({"path": file})).unwrap();
        assert!(r["warnings"].to_string().contains("Component_1") && r["warnings"].to_string().contains("team"), "{r}");
        assert_eq!(t.library.parts.iter().filter(|p| p.id.eq_ignore_ascii_case("component_1")).count(), 1);
        assert_eq!(t.library.get("Component_1").unwrap().mpn, "LOCAL-1");
    }

    #[test]
    fn a_built_in_part_in_the_project_library_wins_over_a_different_linked_part() {
        let (_tmp, d) = dir("builtin-clash");
        let mut s = crate::session();
        let file = d.join("p.ccprj");
        s.run("project.save", json!({"path": file})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("project.save", json!({})).unwrap();
        let builtin = s.library.get("RES-0603").unwrap().clone();
        let mut theirs = builtin.clone();
        (theirs.mpn, theirs.description) = ("THEIRS".into(), "theirs".into());
        let team = d.join("team.cclib");
        coppercraft_parts::cclib::save(&team, &[theirs]).unwrap();
        let r = s.run("library.add", json!({"path": team, "use_library": true})).unwrap();
        assert!(r["warnings"].to_string().contains("RES-0603") && r["warnings"].to_string().contains("team"), "{r}");
        assert_eq!(s.library.get("RES-0603").unwrap().description, builtin.description);
        assert_eq!(s.part_source("RES-0603"), "Built-in");
        assert!(!s.project_parts.contains(&"RES-0603".to_string()));
        s.run("project.save", json!({})).unwrap();
        let mut t = crate::session();
        let r = t.run("project.open", json!({"path": file})).unwrap();
        assert!(r["warnings"].to_string().contains("clash with library `team`") && r["warnings"].to_string().contains("RES-0603"), "{r}");
        assert_eq!(t.library.get("RES-0603").unwrap().description, builtin.description);
        assert_eq!(t.part_source("RES-0603"), "Built-in");
    }

    #[test]
    fn undo_and_redo_a_clashing_library_and_undo_its_removal() {
        let (_tmp, d) = dir("clash-undo");
        let mut s = crate::session();
        let file = d.join("p.ccprj");
        s.run("project.save", json!({"path": file})).unwrap();
        s.run("library.create_part", attiny()).unwrap();
        let mine = s.library.get("ATTINY85-20SU").unwrap().clone();
        let mut theirs = mine.clone();
        (theirs.description, theirs.mpn) = ("THEIRS".into(), "THEIR-MPN".into());
        let team = d.join("team.cclib");
        coppercraft_parts::cclib::save(&team, &[theirs]).unwrap();
        let r = s.run("library.add", json!({"path": team, "use_library": true})).unwrap();
        assert!(r["warnings"].to_string().contains("ATTINY85-20SU"), "{r}");
        assert_eq!(s.project.libraries.len(), 1);
        assert_eq!(s.library.get("ATTINY85-20SU").unwrap().description, mine.description);
        s.undo();
        assert!(s.project.libraries.is_empty());
        assert!(s.library_clashes.is_empty(), "{:?}", s.library_clashes);
        assert_eq!(s.library.get("ATTINY85-20SU").unwrap().description, mine.description);
        let e = s.run("library.add", json!({"path": team})).unwrap_err().to_string();
        assert!(e.contains("ATTINY85-20SU") && e.contains("Project"), "{e}");
        assert!(s.project.libraries.is_empty(), "a refused add changes nothing");
        s.redo();
        assert_eq!(s.project.libraries.len(), 1);
        assert_eq!(s.library.get("ATTINY85-20SU").unwrap().description, mine.description);
        assert!(s.library_clashes.iter().any(|c| c.contains("ATTINY85-20SU")), "{:?}", s.library_clashes);
        let r = s.run("library.remove", json!({"name": "team"})).unwrap();
        assert_eq!(r["removed"], "team");
        assert!(s.project.libraries.is_empty());
        assert_eq!(s.library.get("ATTINY85-20SU").unwrap().description, mine.description);
        s.undo();
        assert_eq!(s.project.libraries.len(), 1);
        assert_eq!(s.library.get("ATTINY85-20SU").unwrap().description, mine.description);
    }

    #[test]
    fn an_import_with_another_spelling_of_the_project_library_reloads_the_session() {
        let (_root, root) = dir("import-own");
        let (syms, fps) = (root.join("symbols"), root.join("footprints/Fix.pretty"));
        std::fs::create_dir_all(&syms).unwrap();
        std::fs::create_dir_all(&fps).unwrap();
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(syms.join("Fix.kicad_sym"), SYM).unwrap();
        std::fs::write(fps.join("RES2.kicad_mod"), MOD).unwrap();
        let mut s = crate::session();
        s.run("project.save", json!({"path": root.join("p.ccprj")})).unwrap();
        let symbol = format!("{}:R", syms.join("Fix.kicad_sym").display());
        let footprint = fps.join("RES2.kicad_mod");
        let r = s.run("part.create", json!({"symbol": symbol, "footprint": footprint, "id": "SECOND", "out": root.join("sub/../p.cclib")})).unwrap();
        assert!(s.library.get("SECOND").is_some(), "{r}");
        assert_eq!(s.run("library.search", json!({"query": "SECOND"})).unwrap().as_array().unwrap().len(), 1);
    }

    #[test]
    fn part_ids_that_differ_only_in_case_do_not_duplicate_a_pinned_or_project_part() {
        let (_tmp, d) = dir("case-id");
        let mut s = crate::session();
        s.run("project.save", json!({"path": d.join("c.ccprj")})).unwrap();
        let mut pinned = s.library.get("RES-0603").unwrap().clone();
        pinned.id = "TEAM-R1".into();
        s.library.add([pinned]);
        s.pinned.insert("TEAM-R1".into(), ("team".into(), d.join("team.cclib")));
        let mut made = ap2112();
        made["id"] = json!("team-r1");
        // A part of the project's own wins over a linked one, under the id that one has.
        assert_eq!(s.run("library.create_part", made).unwrap()["id"], "TEAM-R1");
        let mut first = ap2112();
        first["id"] = json!("TEAM-R2");
        first["mpn"] = json!("TEST-LDO-CASE-A");
        s.run("library.create_part", first).unwrap();
        let mut second = ap2112();
        second["id"] = json!("team-r2");
        second["mpn"] = json!("TEST-LDO-CASE-B");
        let e = s.run("library.create_part", second.clone()).unwrap_err().to_string();
        assert!(e.contains("already has a part `TEAM-R2`"), "{e}");
        second["replace"] = json!(true);
        assert_eq!(s.run("library.create_part", second).unwrap()["id"], "TEAM-R2");
        let kept = coppercraft_parts::cclib::load(&d.join("c.cclib")).unwrap();
        assert_eq!(kept.iter().filter(|p| p.id.eq_ignore_ascii_case("team-r2")).count(), 1);
    }
}
