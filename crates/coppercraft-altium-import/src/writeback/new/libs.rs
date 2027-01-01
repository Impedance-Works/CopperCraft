//! Parts as an Altium library pair: a SchLib with one symbol per part and a PcbLib with one
//! footprint per footprint name. Symbols go through the sheet writer and footprints through the
//! board writer, as a from-scratch SchDoc and PcbDoc would, and are then cut into the library
//! layout that `library::harvest` reads back: each symbol a storage whose `Data` holds the
//! component record and its children (no OwnerIndex on direct children, pins as binary records),
//! each footprint a storage whose `Data` holds its name and its primitives with no component.

use super::{BTreeMap, BTreeSet, Component, Face, Frame, LabelRoom, PinType, Placement, R, Report, T, W, board_doc, quarter};
use crate::Error;
use coppercraft_altium::ole::{Compound, Stream};
use coppercraft_altium::pcb::record::Record as _;
use coppercraft_altium::pcb::{PcbDoc, Primitive, PropRecord};
use coppercraft_altium::sch::{FLAG_BINARY, Record, RecordStream};
use coppercraft_model::geom::Point;
use coppercraft_model::sch::Symbol;
use coppercraft_model::{Id, Param};
use coppercraft_parts::Part;
use std::path::Path;

impl W {
    /// The pins and graphics of one part (`unit`) of component record `me`, which has more than one
    /// when `multi`: a pin that every part shares is then part 0's.
    /// A pin's Connect To net is the parameter a sheet keeps under the pin.
    pub(super) fn unit(&mut self, me: usize, symbol: &Symbol, unit: u32, multi: bool, f: &Frame, seed: &str) {
        for (k, p) in symbol.pins.iter().enumerate() {
            let electrical = [PinType::Input, PinType::Io, PinType::Output, PinType::OpenCollector, PinType::Passive, PinType::HiZ, PinType::OpenEmitter, PinType::Power].iter().position(|&t| t == if p.electrical == PinType::PowerOutput { PinType::Power } else { p.electrical }).unwrap_or(4); // Altium has no Power Output
            let conglom = quarter(f.angle(p.angle)) | if p.hidden { 4 } else { 0 } | if p.hide_name { 0 } else { 8 } | if p.hide_number { 0 } else { 16 };
            let part = if p.part == 0 && !multi { unit } else { p.part };
            let (at, length) = self.ends.pin(f.p(p.at), f.p(p.hot()), super::super::ends::way(conglom));
            let mut r = R::new(T::Pin).owner(Some((me, part))).s("FORMALTYPE", 1).int("ELECTRICAL", electrical as i64).s("PINCONGLOMERATE", conglom).steps("PINLENGTH", length).steps("LOCATION.X", at.0).steps("LOCATION.Y", at.1).text("NAME", &p.name).text("DESIGNATOR", &p.number);
            for (size, face, conglom, id) in [
                (p.number_size, p.number_font.as_ref(), "PINDESIGNATOR_POSITIONCONGLOMERATE", "DESIGNATOR_CUSTOMFONTID"),
                (p.name_size, p.name_font.as_ref(), "PINNAME_POSITIONCONGLOMERATE", "NAME_CUSTOMFONTID"),
            ] {
                if size > 0 || face.is_some() {
                    let font = self.pin_font(size, face);
                    r = r.int(conglom, 16).int(id, font);
                }
            }
            // OWNERINDEX counts objects, which start after the header record.
            let pin = self.push(r.done()) - 1;
            if !self.library {
                let seed = format!("{seed}/unit {unit}/pin {k}");
                let (own, id) = (self.unique("", &seed), self.unique("", &format!("{seed}/id")));
                self.push(R::new(T::Parameter).s("OWNERINDEX", pin).s("OWNERPARTID", -1).steps("LOCATION.X", at.0).steps("LOCATION.Y", at.1).s("COLOR", 8_388_608).s("FONTID", 1).flag("ISHIDDEN", true).s("TEXT", own).s("NAME", "PinUniqueId").s("UNIQUEID", id).done());
            }
            if let Some(net) = &p.hidden_net {
                self.push(R::new(T::Parameter).s("OWNERINDEX", pin).s("OWNERPARTID", -1).s("COLOR", 8_388_608).s("FONTID", 1).text("TEXT", net).text("NAME", crate::sch::HIDDEN_NET).done());
            }
        }
        for (k, s) in symbol.shapes.iter().enumerate() {
            self.shape(s, &symbol.style(k), f, Some((me, unit)));
        }
    }
}

/// The STEP files of the footprints' 3D models: footprint name and the model's path in the part to
/// (model name, bytes).
pub type Models = BTreeMap<(String, String), (String, Vec<u8>)>;

/// Write `parts` as `<name>.SchLib` and `<name>.PcbLib` into `dir`. Both files are rendered and
/// checked first, then staged beside their destinations and renamed into place together, so a
/// refused or failed export leaves any existing library as it was. `models` are embedded in the
/// PcbLib, each on its footprint's body.
pub fn export_library(parts: &[Part], models: &Models, name: &str, dir: &Path) -> Result<Report, Error> {
    let (files, report) = render_library(parts, models, name)?;
    super::super::put_files(&files, dir)?;
    Ok(report)
}

/// A SchLib pin is a binary record that holds ASCII only, so a name or number outside it would
/// come back as `?`. Refuse it by name rather than write it wrong.
fn check_pin_text(parts: &[Part]) -> Result<(), Error> {
    for p in parts {
        for u in 1..=p.unit_count() {
            for pin in &p.unit(u).pins {
                for (what, text) in [("name", &pin.name), ("number", &pin.number)] {
                    if !text.is_ascii() {
                        return Err(Error::Read { path: p.id.clone(), msg: format!("pin {} has the {what} `{text}`, which a SchLib cannot hold (its pin records are ASCII only); rename it with plain letters before exporting", pin.number) });
                    }
                }
            }
        }
    }
    Ok(())
}

/// The SchLib and PcbLib bytes for `parts`, named `<name>.SchLib` and `<name>.PcbLib`.
pub fn render_library(parts: &[Part], models: &Models, name: &str) -> Result<super::Rendered, Error> {
    let mut report = Report::default();
    check_pin_text(parts)?;
    let base = super::safe(name, "Library");
    let (sch, pcb) = (format!("{base}.SchLib"), format!("{base}.PcbLib"));
    let s = schlib(parts, &BTreeMap::new(), &sch, &mut report).map_err(|e| Error::Read { path: sch.clone(), msg: e.to_string() })?;
    let p = pcblib(parts, models, &pcb, &mut report).map_err(|msg| Error::Read { path: pcb.clone(), msg })?;
    report.files = vec![sch.clone(), pcb.clone()];
    Ok((vec![(sch, s), (pcb, p)], report))
}

/// Storage names as Altium makes them: at most 31 characters, `/ \ : !` as `_`, a counter on
/// the end when two collide (or one is a reserved name).
pub(super) fn storage_name(name: &str, taken: &mut BTreeSet<String>) -> String {
    let cut = |s: &str, n: usize| s.chars().take(n).map(|c| if "/\\:!".contains(c) { '_' } else { c }).collect::<String>();
    let mut s = if name.is_empty() { "_".to_string() } else { cut(name, 31) };
    let mut k = 1;
    while taken.contains(&s.to_ascii_uppercase()) || s.ends_with(' ') {
        let suffix = k.to_string();
        s = format!("{}{suffix}", cut(name, 31 - suffix.len()));
        k += 1;
    }
    taken.insert(s.to_ascii_uppercase());
    s
}

pub(super) fn stream(path: String, data: Vec<u8>) -> Stream {
    Stream { path, data }
}

/// The parameters a library symbol carries: the part's own, then its MPN, maker and datasheet
/// under the names Altium libraries use (and the importer reads).
fn symbol_params(p: &Part) -> Vec<Param> {
    let mut out = p.params.clone();
    let mut add = |name: &str, value: &str| {
        if !value.is_empty() && !out.iter().any(|q| q.name.eq_ignore_ascii_case(name)) {
            out.push(Param { name: name.into(), value: value.into() });
        }
    };
    add("Manufacturer", &p.manufacturer);
    add("Manufacturer Part Number", &p.mpn);
    add("Datasheet", &p.datasheet);
    out
}

/// A text pin record as the binary pin a SchLib holds (the layout `library::binary_pin` reads),
/// or `None` when a coordinate is off the 10 mil grid the binary form stores.
fn binary_pin(r: &Record) -> Option<Record> {
    if ["PINLENGTH_FRAC", "LOCATION.X_FRAC", "LOCATION.Y_FRAC"].iter().any(|k| r.get_i64(k).unwrap_or(0) != 0) {
        return None;
    }
    let int = |k: &str| r.get_i64(k).unwrap_or(0);
    let i16_of = |k: &str| i16::try_from(int(k)).ok();
    let pascal = |out: &mut Vec<u8>, b: &[u8]| {
        let b = &b[..b.len().min(255)];
        out.push(b.len() as u8);
        out.extend_from_slice(b);
    };
    let mut d = 2i32.to_le_bytes().to_vec();
    d.push(0);
    d.extend((int("OWNERPARTID") as i16).to_le_bytes());
    d.push(0); // display mode
    d.extend([0, 0, 0, 0]); // symbol decorations
    pascal(&mut d, b""); // description
    d.push(1); // formal type
    d.push(int("ELECTRICAL") as u8);
    d.push(int("PINCONGLOMERATE") as u8);
    for k in ["PINLENGTH", "LOCATION.X", "LOCATION.Y"] {
        d.extend(i16_of(k)?.to_le_bytes());
    }
    d.extend(0i32.to_le_bytes()); // colour
    pascal(&mut d, r.get("NAME").unwrap_or_default());
    pascal(&mut d, r.get("DESIGNATOR").unwrap_or_default());
    pascal(&mut d, b""); // swap id
    pascal(&mut d, b"|&|"); // part and pin swap ids
    pascal(&mut d, b""); // default value: Altium refuses the whole file when a pin ends before it
    Some(Record::from_payload(FLAG_BINARY, d))
}

/// `places` is where the units of a part go in the frame of its symbol, by part and unit: a unit
/// that is not in it stays as it is drawn.
pub(super) fn schlib(parts: &[Part], places: &super::fit::Places, file: &str, report: &mut Report) -> coppercraft_altium::Result<Vec<u8>> {
    let mut w = W { recs: vec![], fonts: vec![Face::plain(10)], ids: BTreeSet::new(), skipped: BTreeMap::new(), links: Default::default(), pictures: vec![], named: BTreeMap::new(), ends: Default::default(), library: true };
    let room = LabelRoom::new(&Default::default());
    let mut c = Compound::default();
    let mut taken: BTreeSet<String> = ["FILEHEADER", "SECTIONKEYS", "STORAGE"].map(String::from).into();
    let (mut keys, mut off_grid, mut weight, mut sized, mut power_out, mut nets) = (vec![], 0, 0, 0, 0, 0);
    let mut head: Vec<(String, Vec<u8>)> = vec![];
    for (i, p) in parts.iter().enumerate() {
        // A stand-in header record at 0 so the component is object 0, as in a SchLib stream.
        w.recs = vec![R(vec![]).done()];
        let units = p.unit_count();
        // A library's pins have not been seen with a Connect To net, so none is written.
        let symbol = |u: u32| {
            let mut s = p.unit(u);
            s.pins.iter_mut().for_each(|pin| pin.hidden_net = None);
            s
        };
        let place = |u: u32| places.get(&(p.id.clone(), u)).copied().unwrap_or_default();
        let comp = Component {
            designator: format!("{}?", if p.prefix.is_empty() { "U" } else { &p.prefix }),
            part: 1,
            part_count: units,
            placement: place(1),
            symbol: symbol(1),
            lib_ref: p.id.clone(),
            description: p.description.clone(),
            params: symbol_params(p),
            footprints: if p.symbol_only() { vec![] } else { vec![p.footprint.name.clone()] },
            unique_id: String::new(),
            shown: None,
            attrs: Default::default(),
        };
        w.component(Id::default(), &comp, &room, &format!("{file}/{}", p.id));
        for u in 2..=units {
            w.unit(0, &symbol(u), u, true, &Frame(place(u)), "");
        }
        for pin in (1..=units).flat_map(|u| p.unit(u).pins) {
            sized += usize::from(pin.number_size > 0 || pin.name_size > 0 || pin.number_font.is_some() || pin.name_font.is_some());
            power_out += usize::from(pin.electrical == PinType::PowerOutput);
            nets += usize::from(pin.hidden && pin.hidden_net.is_some_and(|n| n != pin.name));
        }
        let mut recs: Vec<Record> = w.recs.drain(1..).collect();
        // The symbol itself is at the origin of the library, whatever its first unit is moved by.
        if place(1) != Placement::default() && let Some(r) = recs.first_mut() {
            for k in ["LOCATION.X", "LOCATION.Y", "LOCATION.X_FRAC", "LOCATION.Y_FRAC", "ORIENTATION", "ISMIRRORED"] {
                r.remove(k);
            }
        }
        for r in recs.iter_mut().skip(1) {
            if r.owner_index() == Some(0) {
                r.remove("OWNERINDEX");
            }
            if r.kind() == Some(T::Pin) {
                match binary_pin(r) {
                    Some(b) => *r = b,
                    None => off_grid += 1,
                }
            }
        }
        weight += recs.len();
        let storage = storage_name(&p.id, &mut taken);
        if storage != p.id {
            keys.push((p.id.clone(), storage.clone()));
        }
        c.storages.push(format!("/{storage}"));
        c.streams.push(stream(format!("/{storage}/Data"), RecordStream { records: recs, trailing: vec![] }.encode()?));
        head.push((format!("LIBREF{i}"), p.id.as_bytes().to_vec()));
        if !p.description.is_empty() {
            head.push((format!("COMPDESCR{i}"), p.description.as_bytes().to_vec()));
        }
        head.push((format!("PARTCOUNT{i}"), (units + 1).to_string().into_bytes()));
    }
    for (n, what) in [
        (off_grid, "pins off the 10 mil grid were written as text records, which Altium may not read in a library"),
        (sized, "pins lose the text size or font set for their name or number (a library pin record has no place for it)"),
        (nets, "hidden pins lose the net they connect to and join the net of their own name instead: set Connect To in Altium"),
        (power_out, "power output pins are written as power pins (Altium has no power output type)"),
    ] {
        if n > 0 {
            report.warnings.push(format!("{file}: {n} {what}"));
        }
    }
    for (what, n) in std::mem::take(&mut w.skipped) {
        report.warnings.push(format!("{file}: {n} {what} not written (Altium files from scratch do not carry these yet)"));
    }
    let h = R(vec![("HEADER".into(), b"Protel for Windows - Schematic Library Editor Binary File Version 5.0".to_vec())])
        .s("WEIGHT", weight + 1)
        .s("MINORVERSION", 9)
        .s("UNIQUEID", super::letters(file, 0));
    let mut h = w.font_table(h)
        .s("USEMBCS", "T")
        .s("ISBOC", "T")
        .s("SHEETSTYLE", 9)
        .s("BORDERON", "T")
        .s("SHEETNUMBERSPACESIZE", 12)
        .s("AREACOLOR", 16_317_695)
        .s("SNAPGRIDON", "T")
        .s("SNAPGRIDSIZE", 10)
        .s("VISIBLEGRIDON", "T")
        .s("VISIBLEGRIDSIZE", 10)
        .s("CUSTOMX", 18_000)
        .s("CUSTOMY", 18_000)
        .s("USECUSTOMSHEET", "T")
        .s("REFERENCEZONESON", "T")
        .s("DISPLAY_UNIT", 0)
        .s("COMPCOUNT", parts.len());
    h.0.extend(head);
    let header = RecordStream { records: vec![h.done()], trailing: vec![] };
    c.streams.insert(0, stream("/FileHeader".into(), header.encode()?));
    if !keys.is_empty() {
        let mut k = R(vec![]).s("KEYCOUNT", keys.len());
        for (i, (name, storage)) in keys.iter().enumerate() {
            k = k.s(&format!("LIBREF{i}"), name).s(&format!("SECTIONKEY{i}"), storage);
        }
        c.streams.insert(1, stream("/SectionKeys".into(), RecordStream { records: vec![k.done()], trailing: vec![] }.encode()?));
    }
    let storage = RecordStream { records: vec![R(vec![("HEADER".into(), b"Icon storage".to_vec())]).done()], trailing: vec![] };
    c.streams.push(stream("/Storage".into(), storage.encode()?));
    c.to_bytes()
}

/// `u32 (n + 1)`, `u8 n`, then the bytes: Altium's string block.
fn string_block(out: &mut Vec<u8>, s: &str) {
    let b = &s.as_bytes()[..s.len().min(255)];
    out.extend((b.len() as u32 + 1).to_le_bytes());
    out.push(b.len() as u8);
    out.extend_from_slice(b);
}

/// Texts6 byte 40 marks a comment string and 41 a designator: the component's own labels, which a
/// library footprint does not hold.
fn label(t: &coppercraft_altium::pcb::Text) -> bool {
    let m = t.main();
    m.get(40).is_some_and(|&b| b != 0) || m.get(41).is_some_and(|&b| b != 0)
}

/// The primitives of `list` that belong to component `own` and pass `keep`, with no component,
/// onto `data`.
fn cut<P: Primitive + coppercraft_altium::pcb::record::Record + Clone>(list: &[P], own: Option<u16>, keep: impl Fn(&P) -> bool, data: &mut Vec<u8>, count: &mut u32) {
    for x in list.iter().filter(|x| x.component() == own && keep(x)) {
        let mut x = x.clone();
        x.set_component(None);
        data.extend_from_slice(x.raw());
        *count += 1;
    }
}

/// The id of the STEP model `name` in `steps`. The same file used twice is stored once.
fn step_id(name: &str, step: &[u8], steps: &mut Vec<coppercraft_model::Model>) -> Id {
    match steps.iter().find(|m| m.name == name && m.step == step) {
        Some(m) => m.id,
        None => {
            let id = Id(steps.len() as u64 + 1);
            steps.push(coppercraft_model::Model::new(id, name.into(), step.to_vec()));
            id
        }
    }
}

/// Point `f`'s bodies at their models in `steps`: the part's `own`, and the further ones they name.
fn link_models(f: &mut coppercraft_model::pcb::Footprint, own: &str, models: &Models, steps: &mut Vec<coppercraft_model::Model>) {
    let name = f.name.clone();
    let mut id = |path: &str| models.get(&(name.clone(), path.to_string())).map(|(file, step)| step_id(file, step, steps));
    let own = id(own);
    for body in &mut f.bodies {
        body.model = id(&body.file);
    }
    if own.is_some() {
        let at = f.carrier(|_| vec![]);
        f.bodies[at].model = own;
    }
    f.bodies.iter_mut().for_each(|body| body.file.clear());
}

/// `f` without the names of its model files, which may differ between copies of one footprint.
fn drawn(f: &coppercraft_model::pcb::Footprint) -> coppercraft_model::pcb::Footprint {
    let mut f = f.clone();
    f.bodies.iter_mut().for_each(|b| b.file.clear());
    f
}

/// `/Library/Data`: the settings of the board the footprints are drawn on, as in Altium's own
/// libraries, then the footprints' names. Altium does not load a library without the settings.
fn library_data(doc: &PcbDoc, file: &str, names: &[String]) -> Vec<u8> {
    let mut settings: Vec<(String, String)> = [("FILENAME", file), ("KIND", "Protel_Advanced_PCB_Library"), ("VERSION", "3.00")].map(|(k, v)| (k.into(), v.into())).into();
    settings.extend(doc.board_records().iter().flat_map(|r| r.pairs()));
    let mut out = PropRecord::from_pairs(&settings).raw().to_vec();
    out.extend((names.len() as u32).to_le_bytes());
    for n in names {
        string_block(&mut out, n);
    }
    out
}

fn pcblib(parts: &[Part], models: &Models, file: &str, report: &mut Report) -> Result<Vec<u8>, String> {
    // One footprint per name, the first part's copy.
    let mut fps: Vec<coppercraft_model::pcb::Footprint> = vec![];
    let mut owners: Vec<&Part> = vec![];
    for p in parts.iter().filter(|p| !p.symbol_only()) {
        match fps.iter().position(|f| f.name == p.footprint.name) {
            None => {
                fps.push(p.footprint.clone());
                owners.push(p);
            }
            Some(i) if fps[i] != p.footprint && drawn(&fps[i]) != drawn(&p.footprint) => {
                return Err(format!("{} and {} both use a footprint called `{}` but draw it differently; rename one footprint (or export them separately) so no symbol points at the wrong pads", owners[i].id, p.id, p.footprint.name));
            }
            Some(_) => {}
        }
    }
    // Every footprint at the origin of one board, written as any board is, then cut apart.
    let mut b = coppercraft_model::pcb::Board { name: "Library".into(), ..Default::default() };
    let mut steps: Vec<coppercraft_model::Model> = vec![];
    for (i, f) in fps.iter().enumerate() {
        let mut f = f.clone();
        link_models(&mut f, &owners[i].model3d, models, &mut steps);
        b.components.push(coppercraft_model::pcb::Component {
            id: Id(i as u64 + 1),
            origin: None,
            designator: format!("U{}", i + 1),
            placement: coppercraft_model::geom::BoardPlacement { at: Point::ZERO, rotation: 0.0, mirror: false },
            footprint: f,
            params: vec![],
            unique_id: String::new(),
            locked: false,
            part: String::new(),
        }.into());
    }
    // A part's model is named by its footprint: one with a model and no footprint, or whose file was not given, goes without.
    let dropped: BTreeSet<&str> = parts.iter().flat_map(|p| p.models().map(move |m| (&p.footprint.name, m))).filter(|(f, m)| !models.contains_key(&(f.to_string(), m.to_string()))).map(|(_, m)| m).collect();
    if !dropped.is_empty() {
        report.warnings.push(format!("{file}: {} 3D models were left out because their STEP files were not read (body outlines and heights are kept)", dropped.len()));
    }
    let doc = PcbDoc::from_bytes(&board_doc(&b, &steps, file, &BTreeMap::new(), report)?).map_err(|e| e.to_string())?;
    // A library keeps its models under /Library/Models, shared by every footprint.
    let shared: Vec<Stream> = doc.compound.streams.iter().filter_map(|s| s.path.strip_prefix("/Models/").map(|rest| stream(format!("/Library/Models/{rest}"), s.data.clone()))).collect();
    let mut c = Compound::default();
    let mut taken: BTreeSet<String> = ["FILEHEADER", "SECTIONKEYS", "LIBRARY", "FILEVERSIONINFO"].map(String::from).into();
    let (mut keys, mut names) = (vec![], vec![]);
    for (i, f) in fps.iter().enumerate() {
        let mut data = vec![];
        string_block(&mut data, &f.name);
        let mut count = 0;
        let own = Some(i as u16);
        cut(doc.arcs(), own, |_| true, &mut data, &mut count);
        cut(doc.pads(), own, |_| true, &mut data, &mut count);
        cut(doc.vias(), own, |_| true, &mut data, &mut count);
        cut(doc.tracks(), own, |_| true, &mut data, &mut count);
        cut(doc.texts(), own, |t| !label(t), &mut data, &mut count);
        cut(doc.fills(), own, |_| true, &mut data, &mut count);
        cut(doc.regions(), own, |_| true, &mut data, &mut count);
        cut(doc.bodies(), own, |_| true, &mut data, &mut count);
        // The texts' strings, as `ENCODEDTEXTn` lists of UTF-16 code units.
        let wide: Vec<(String, String)> = doc
            .texts()
            .iter()
            .filter(|t| t.component() == own && !label(t))
            .filter_map(|t| t.wide_index().map(|n| (format!("ENCODEDTEXT{n}"), doc.text_string(t).encode_utf16().map(|u| u.to_string()).collect::<Vec<_>>().join(","))))
            .collect();
        let height = f.bodies.iter().map(|b| b.standoff + b.height).max().unwrap_or(0);
        let params = PropRecord::from_pairs(&[
            ("PATTERN", f.name.clone()),
            ("HEIGHT", super::super::fmt_mil(coppercraft_altium::pcb::nm_to_units(height))),
            ("DESCRIPTION", f.description.clone()),
            ("ITEMGUID", String::new()),
            ("REVISIONGUID", String::new()),
        ]);
        let storage = storage_name(&f.name, &mut taken);
        if storage != f.name {
            keys.push((f.name.clone(), storage.clone()));
        }
        c.storages.push(format!("/{storage}"));
        c.streams.push(stream(format!("/{storage}/Header"), count.to_le_bytes().to_vec()));
        c.streams.push(stream(format!("/{storage}/Data"), data));
        c.streams.push(stream(format!("/{storage}/Parameters"), params.raw().to_vec()));
        c.streams.push(stream(format!("/{storage}/WideStrings"), PropRecord::from_pairs(&wide).raw().to_vec()));
        names.push(f.name.clone());
    }
    // FileHeader: u32 27, the Pascal string, the version as an f64 and an eight letter id.
    let mut fh = 27u32.to_le_bytes().to_vec();
    fh.push(27);
    fh.extend(b"PCB 6.0 Binary Library File");
    fh.extend(5.01f64.to_le_bytes());
    fh.extend(8u32.to_le_bytes());
    fh.push(8);
    fh.extend(super::letters(file, 0).as_bytes());
    let mut head = vec![stream("/FileHeader".into(), fh)];
    if !keys.is_empty() {
        let mut k = (keys.len() as u32).to_le_bytes().to_vec();
        for (name, storage) in &keys {
            string_block(&mut k, name);
            string_block(&mut k, storage);
        }
        head.push(stream("/SectionKeys".into(), k));
    }
    head.push(stream("/Library/Header".into(), 1u32.to_le_bytes().to_vec()));
    head.push(stream("/Library/Data".into(), library_data(&doc, file, &names)));
    if !shared.is_empty() {
        c.storages.insert(0, "/Library/Models".into());
        head.extend(shared);
    }
    c.storages.insert(0, "/Library".into());
    c.streams.splice(0..0, head);
    c.to_bytes().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_names_are_cut_cleaned_and_kept_apart() {
        let mut t = BTreeSet::from(["FILEHEADER".to_string()]);
        assert_eq!(storage_name("SOIC-8/EP", &mut t), "SOIC-8_EP");
        assert_eq!(storage_name("FileHeader", &mut t), "FileHeader1");
        let long = "A".repeat(40);
        assert_eq!(storage_name(&long, &mut t).len(), 31);
        assert_eq!(storage_name(&long, &mut t), format!("{}1", "A".repeat(30)));
    }

    fn pads(f: &coppercraft_model::pcb::Footprint) -> Vec<(String, Point, Point)> {
        let mut v: Vec<_> = f.items.iter().filter_map(|i| if let coppercraft_model::pcb::Kind::Pad(d) = &i.kind { Some((d.name.clone(), d.at, d.size)) } else { None }).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    fn pins(s: &coppercraft_model::sch::Symbol) -> Vec<(String, String, Point, i64, coppercraft_model::sch::PinType)> {
        let mut v: Vec<_> = s.pins.iter().map(|p| (p.number.clone(), p.name.clone(), p.at, p.length, p.electrical)).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    /// Altium's own pins hold three strings after the number, and it reads all of them.
    #[test]
    fn a_pin_ends_where_altium_ends_it() {
        let p = coppercraft_parts::generate::chip("R", "0603").unwrap();
        let lib = Compound::from_bytes(&render_library(&[p.clone()], &Models::new(), "L").unwrap().0[0].1).unwrap();
        let records = RecordStream::decode(lib.stream(&format!("/{}/Data", p.id)).unwrap()).records;
        let pins: Vec<&[u8]> = records.iter().filter(|r| r.binary_record_id() == Some(2)).map(|r| r.payload()).collect();
        assert_eq!(pins.len(), 2);
        for d in pins {
            // Past the description, the types, the place and the colour come the strings.
            let mut at = 13 + usize::from(d[12]) + 13;
            let strings = std::iter::from_fn(|| d.get(at).map(|&n| at += 1 + usize::from(n))).count();
            assert_eq!((strings, at), (5, d.len()));
        }
    }

    #[test]
    fn a_library_comes_back_through_the_importer_with_the_same_pins_and_pads() {
        use coppercraft_parts::{generate, multi};
        let mut r = generate::chip("R", "0603").unwrap();
        r.mpn = "TEST-R".into();
        r.manufacturer = "Test Maker".into();
        r.datasheet = "https://example.com/r.pdf".into();
        let parts = vec![r, generate::pin_header(1, 4), multi::dual_opamp()];
        let dir = std::env::temp_dir().join(format!("cc-libexport-{}", std::process::id()));
        let report = export_library(&parts, &Models::new(), "Test Lib", &dir).unwrap();
        assert_eq!(report.files, ["Test Lib.SchLib", "Test Lib.PcbLib"]);
        let h = crate::library::harvest(&[dir.join("Test Lib.SchLib"), dir.join("Test Lib.PcbLib")], &[]).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert!(h.skipped.is_empty(), "{:?}", h.skipped);
        assert_eq!(h.parts.len(), parts.len());
        for p in &parts {
            let q = h.parts.iter().find(|q| q.id == p.id).unwrap_or_else(|| panic!("{} came back", p.id));
            assert_eq!((&q.mpn, &q.manufacturer, &q.datasheet, &q.description), (&p.mpn, &p.manufacturer, &p.datasheet, &p.description), "{}", p.id);
            assert_eq!(q.unit_count(), p.unit_count(), "{}", p.id);
            for u in 1..=p.unit_count() {
                assert_eq!(pins(&q.unit(u)), pins(&p.unit(u)), "{} unit {u}", p.id);
            }
            assert_eq!(q.footprint.name, p.footprint.name);
            let (a, b) = (pads(&q.footprint), pads(&p.footprint));
            assert_eq!(a.len(), b.len(), "{}", p.id);
            for (x, y) in a.iter().zip(&b) {
                let near = |m: Point, n: Point| (m.x - n.x).abs() <= 1000 && (m.y - n.y).abs() <= 1000;
                assert!(x.0 == y.0 && near(x.1, y.1) && near(x.2, y.2), "{} pad {}", p.id, x.0);
            }
        }
    }

    /// What every library that Altium saved holds in `/Library/Data`: the settings of a board with
    /// its layer table, then as many names as it counts, and a primitive count that is right.
    fn check_layout(c: &Compound) {
        use coppercraft_altium::pcb::{Prim, record::Records};
        let data = c.stream("/Library/Data").unwrap();
        let long = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        let mut at = 4 + long(0);
        let settings = Records::<PropRecord>::decode(&data[..at]).items.remove(0);
        assert_eq!((settings.get("KIND").as_deref(), settings.get("VERSION").as_deref()), (Some("Protel_Advanced_PCB_Library"), Some("3.00")));
        assert!(settings.get("FILENAME").is_some() && settings.get("RECORD").as_deref() == Some("Board"));
        for id in 1..=82 {
            for key in ["NAME", "PREV", "NEXT", "MECHENABLED", "COPTHICK", "DIELTYPE", "DIELCONST", "DIELHEIGHT", "DIELMATERIAL"] {
                assert!(settings.get(&format!("LAYER{id}{key}")).is_some(), "LAYER{id}{key}");
            }
        }
        let count = long(at);
        at += 4;
        for _ in 0..count {
            let n = long(at);
            assert_eq!(usize::from(data[at + 4]) + 1, n);
            at += 4 + n;
        }
        assert_eq!(at, data.len());
        let prints: Vec<_> = c.streams.iter().filter_map(|s| s.path.strip_suffix("/Parameters")).collect();
        assert_eq!(prints.len(), count);
        for p in prints {
            let d = c.stream(&format!("{p}/Data")).unwrap();
            let head = 4 + u32::from_le_bytes(d[..4].try_into().unwrap()) as usize;
            let there = Records::<Prim>::decode(&d[head..]).items.len() as u32;
            assert_eq!(c.stream(&format!("{p}/Header")).unwrap(), there.to_le_bytes());
        }
    }

    #[test]
    fn a_pcblib_holds_the_board_settings_that_altiums_own_do() {
        let (files, _) = render_library(&[coppercraft_parts::generate::chip("R", "0603").unwrap(), coppercraft_parts::multi::dual_opamp()], &Models::new(), "L").unwrap();
        check_layout(&Compound::from_bytes(&files[1].1).unwrap());
        let corpus = coppercraft_altium::corpus_files(&["PcbLib"]);
        if corpus.is_empty() {
            coppercraft_skips::skip("a_pcblib_holds_the_board_settings_that_altiums_own_do", "COPPERCRAFT_CORPUS");
        }
        for f in corpus {
            if std::fs::metadata(&f).unwrap().len() > 0 {
                check_layout(&Compound::read(&f).unwrap());
            }
        }
    }

    /// An assembly drawing's designator is a text of the footprint like any other, beside the one
    /// each placed part gets.
    #[test]
    fn a_designator_on_a_mechanical_layer_stays_beside_the_one_on_the_overlay() {
        use coppercraft_model::pcb::{Item, Kind, Layer, Text};
        let mut part = coppercraft_parts::generate::chip("R", "0603").unwrap();
        let text = Text { layer: Layer::Mechanical(15), at: Point::ZERO, text: ".designator".into(), height: 1_000_000, width: None, stroke: 100_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None };
        part.footprint.items.insert(0, Item { id: Id(0), origin: None, net: None, kind: Kind::Text(text) });
        let dir = std::env::temp_dir().join(format!("cc-libexport-labels-{}", std::process::id()));
        export_library(&[part], &Models::new(), "L", &dir).unwrap();
        let h = crate::library::harvest(&[dir.join("L.SchLib"), dir.join("L.PcbLib")], &[]).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        let mut texts: Vec<_> = h.parts[0].footprint.items.iter().filter_map(|i| if let Kind::Text(t) = &i.kind { Some((t.text.as_str(), t.layer)) } else { None }).collect();
        texts.sort();
        assert_eq!(texts, [(".Designator", Layer::TopOverlay), (".designator", Layer::Mechanical(15))]);
    }

    #[test]
    fn an_export_that_cannot_be_written_whole_is_refused_and_touches_nothing() {
        use coppercraft_parts::generate;
        let dir = std::env::temp_dir().join(format!("cc-libexport-refuse-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("L.PcbLib")).unwrap();
        std::fs::write(dir.join("L.SchLib"), b"keep me").unwrap();
        let e = export_library(&[generate::chip("R", "0603").unwrap()], &Models::new(), "L", &dir).unwrap_err().to_string();
        assert!(e.contains("folder is in the way"), "{e}");
        assert_eq!(std::fs::read(dir.join("L.SchLib")).unwrap(), b"keep me");
        std::fs::remove_dir_all(&dir).ok();

        // Two parts that share a footprint name but not its pads, and a pin the binary record cannot hold.
        let a = generate::chip("R", "0603").unwrap();
        let mut b = generate::chip("C", "0603").unwrap();
        b.footprint.name = a.footprint.name.clone();
        b.footprint.items.clear();
        let e = render_library(&[a.clone(), b], &Models::new(), "L").unwrap_err().to_string();
        assert!(e.contains("draw it differently"), "{e}");
        let mut c = a;
        c.symbol.pins[0].name = "ÉN".into();
        let e = render_library(&[c], &Models::new(), "L").unwrap_err().to_string();
        assert!(e.contains("ASCII only"), "{e}");

        // A symbol with no footprint links none and adds none; a pin text size the record cannot hold is reported.
        let mut only = generate::chip("R", "0603").unwrap();
        only.id = "SYMBOL-ONLY".into();
        only.footprint = Default::default();
        only.symbol.pins[0].name_size = 2_540_000;
        let (files, report) = render_library(&[only], &Models::new(), "L").unwrap();
        assert!(report.warnings.iter().any(|w| w.contains("1 pins lose the text size")), "{:?}", report.warnings);
        assert_eq!(coppercraft_altium::pcb::PcbLib::from_compound(Compound::from_bytes(&files[1].1).unwrap()).footprints().len(), 0);
    }
}
