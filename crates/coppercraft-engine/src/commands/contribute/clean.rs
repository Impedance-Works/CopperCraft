//! What of a part may leave this computer. A sent part is built here, field by field, from the
//! fields on the list; nothing is copied whole and then tidied. Every struct is written out in
//! full, so a field added to one does not compile here until someone decides about it.

use super::{step, words};
use coppercraft_model::sch::{self, Symbol};
use coppercraft_model::{Id, Param, pcb};
use coppercraft_parts::{Part, cclib};
use serde_json::Value;

/// The parameters that describe the part itself. Every other one stays here: supplier and order
/// numbers, prices, comments and whatever a company adds of its own.
const PARAMS: &[&str] = &[
    "Value", "Tolerance", "Package", "Case", "Power", "Power Rating", "Voltage", "Voltage Rating", "Current", "Current Rating", "Dielectric", "Resistance", "Capacitance", "Inductance", "Impedance",
    "Frequency", "Frequency Tolerance", "Frequency Stability", "Load", "Load Capacitance", "ESR", "DCR", "DC Resistance", "Saturation Current", "Forward Voltage", "Reverse Voltage", "Wavelength", "Color", "Colour",
    "Temperature", "Temperature Range", "Operating Temperature", "Temperature Coefficient", "Pitch", "Positions", "Rows", "Mounting",
];

/// The cleaned 3D models of the parts being looked at. Equal files have one place, so two parts
/// with the same model are equal whatever their model files are called.
#[derive(Default)]
pub struct Pool(pub Vec<Vec<u8>>);

const POOLED: &str = "model:";

impl Pool {
    fn add(&mut self, bytes: Vec<u8>) -> String {
        let at = self.0.iter().position(|b| *b == bytes).unwrap_or_else(|| {
            self.0.push(bytes);
            self.0.len() - 1
        });
        format!("{POOLED}{at}")
    }

    /// The model a cleaned part's model path stands for; None for a path into KiCad's own library.
    pub fn of(&self, path: &str) -> Option<&Vec<u8>> {
        self.0.get(path.strip_prefix(POOLED)?.parse::<usize>().ok()?)
    }
}

/// A part as it may be sent.
pub struct Clean {
    /// Its model paths are places in the [`Pool`], or paths into KiCad's own library.
    pub part: Part,
    /// What it has that stays here, by name.
    pub left_out: Vec<String>,
    /// 3D models that could not be read, each with why.
    pub models: Vec<String>,
    /// What of it goes out changed, or not at all, that its user should know.
    pub warnings: Vec<String>,
}

/// Where the bytes of a model come from: a path as the part has it, or one embedded in the project.
pub enum Source<'a> {
    File(&'a str),
    Embedded(Id),
}

type Load<'a> = &'a dyn Fn(Source) -> Result<Vec<u8>, String>;

/// `p` with only what may be sent.
pub fn clean(p: &Part, pool: &mut Pool, load: Load) -> Clean {
    let mut out = Clean { part: Part::default(), left_out: vec![], models: vec![], warnings: vec![] };
    let Part { id, mpn, manufacturer, description, prefix, params, symbol, footprint, datasheet, datasheet_rev, verified, checked_against, model3d, source, units, footprint_source, key: _ } = p;
    let (sent, kept): (Vec<&Param>, Vec<&Param>) = params.iter().partition(|p| PARAMS.iter().any(|a| a.eq_ignore_ascii_case(p.name.trim())));
    out.left_out.extend(kept.iter().map(|p| format!("the parameter {}", p.name)));
    for (what, value) in [("the reference it was compared with", checked_against), ("where it was imported from", source)] {
        if !value.is_empty() { out.left_out.push(what.into()) }
    }
    if footprint_source.is_some() { out.left_out.push("the numbers its footprint was drawn from".into()) }
    let (had, link) = (datasheet.trim(), words::datasheet(datasheet));
    if link.is_empty() && !had.is_empty() {
        out.left_out.push("the datasheet, which is not a public web link".into());
        out.warnings.push("no datasheet link is sent, because the one it has is not a public web address; part.set {datasheet} gives it another".into());
    } else if link.is_empty() {
        out.warnings.push("no datasheet link is sent; part.set {datasheet} adds one".into());
    } else if link != had {
        out.warnings.push(format!("the datasheet link is sent as {link}, without the sign-in or query it had; check that it still opens"));
    }
    // A check is only a check with the name of who made it, and names stay here.
    if verified.is_some() { out.left_out.push("its datasheet check, which names who made it: the part is sent as not verified".into()) }
    let _ = datasheet_rev; // part of the check
    let mut model = |path: Source, out: &mut Clean| -> String {
        if let Source::File(p) = path {
            if p.is_empty() { return String::new() }
            if stock_model(p) { return p.to_string() }
        }
        match load(path).and_then(|b| step::clean(&b)) {
            Ok(bytes) => pool.add(bytes),
            Err(e) => {
                out.models.push(e);
                String::new()
            }
        }
    };
    let own = model(Source::File(model3d), &mut out);
    let fp = clean_footprint(footprint, &mut out, &mut model);
    out.part = Part {
        id: id.clone(),
        mpn: mpn.clone(),
        manufacturer: manufacturer.clone(),
        description: description.clone(),
        prefix: prefix.clone(),
        params: sent.iter().map(|p| Param { name: p.name.trim().to_string(), value: p.value.clone() }).collect(),
        symbol: clean_symbol(symbol),
        footprint: fp,
        datasheet: link,
        datasheet_rev: String::new(),
        verified: None,
        checked_against: String::new(),
        model3d: own,
        source: String::new(),
        units: units.iter().map(clean_symbol).collect(),
        footprint_source: None,
        key: Default::default(),
    };
    out
}

fn clean_symbol(s: &Symbol) -> Symbol {
    // The pins of display modes that are not shown stay behind: nobody saw them in what was checked.
    let Symbol { pins, shapes, styles, modes: _ } = s;
    let pin = |p: &sch::Pin| {
        let sch::Pin { number, name, at, length, angle, electrical, hidden, hide_number, hide_name, part, number_size, name_size, number_font, name_font, hidden_net, no_connect, own_name } = p;
        sch::Pin {
            number: number.clone(), name: name.clone(), at: *at, length: *length, angle: *angle, electrical: *electrical, hidden: *hidden, hide_number: *hide_number, hide_name: *hide_name,
            part: *part, number_size: *number_size, name_size: *name_size, number_font: number_font.clone(), name_font: name_font.clone(), hidden_net: hidden_net.clone(), no_connect: *no_connect, own_name: own_name.clone(),
        }
    };
    let shape = |s: &sch::Shape| {
        use sch::Shape as S;
        match s {
            S::Line { a, b, width } => S::Line { a: *a, b: *b, width: *width },
            S::Polyline { points, width } => S::Polyline { points: points.clone(), width: *width },
            S::ArrowLine { points, width, start_arrow, end_arrow, head_size } => S::ArrowLine { points: points.clone(), width: *width, start_arrow: *start_arrow, end_arrow: *end_arrow, head_size: *head_size },
            S::Polygon { points, width, filled } => S::Polygon { points: points.clone(), width: *width, filled: *filled },
            S::Rect { a, b, width, filled } => S::Rect { a: *a, b: *b, width: *width, filled: *filled },
            S::RoundRect { a, b, radius, width, filled } => S::RoundRect { a: *a, b: *b, radius: *radius, width: *width, filled: *filled },
            S::Arc { arc, width } => S::Arc { arc: *arc, width: *width },
            S::Ellipse { centre, radius, width, filled } => S::Ellipse { centre: *centre, radius: *radius, width: *width, filled: *filled },
            S::Bezier { points, width } => S::Bezier { points: points.clone(), width: *width },
            S::Text(sch::Text { at, text, size, angle, justify, font }) => S::Text(sch::Text { at: *at, text: text.clone(), size: *size, angle: *angle, justify: *justify, font: clean_font(font) }),
        }
    };
    let style = |s: &sch::Style| {
        let sch::Style { color, fill, dash, hollow } = *s;
        sch::Style { color, fill, dash, hollow }
    };
    Symbol { pins: pins.iter().map(pin).collect(), shapes: shapes.iter().map(shape).collect(), styles: styles.iter().map(style).collect(), modes: None }
}

fn clean_footprint(f: &pcb::Footprint, out: &mut Clean, model: &mut dyn FnMut(Source, &mut Clean) -> String) -> pcb::Footprint {
    let pcb::Footprint { name, description, items, bodies } = f;
    let drawn: Vec<pcb::Kind> = items.iter().filter_map(|i| clean_kind(&i.kind)).collect();
    if drawn.len() < items.len() { out.left_out.push("pours and dimensions drawn on its footprint".into()) }
    let bodies = bodies.iter().map(|b| {
        let pcb::Body { model: embedded, layer, outline, standoff, height, params, placement, file, origin: _ } = b;
        if !params.is_empty() { out.left_out.push("the parameters of its 3D bodies".into()) }
        let from = embedded.map_or(Source::File(file), Source::Embedded);
        let placement = placement.map(|m| {
            let pcb::ModelPlacement { offset, angle, rotation, dz, scale } = m;
            pcb::ModelPlacement { offset, angle, rotation, dz, scale }
        });
        pcb::Body { model: None, layer: *layer, outline: outline.clone(), standoff: *standoff, height: *height, params: vec![], placement, file: model(from, out), origin: None }
    }).collect();
    let items = (1..).zip(drawn).map(|(id, kind)| pcb::Item { id: Id(id), origin: None, net: None, kind }).collect();
    out.left_out.dedup();
    pcb::Footprint { name: name.clone(), description: description.clone(), items, bodies }
}

fn clean_kind(k: &pcb::Kind) -> Option<pcb::Kind> {
    use pcb::Kind as K;
    Some(match k {
        K::Track { layer, a, b, width } => K::Track { layer: *layer, a: *a, b: *b, width: *width },
        K::Arc { layer, arc, width } => K::Arc { layer: *layer, arc: *arc, width: *width },
        K::Via(pcb::Via { at, diameter, hole, from, to, mask }) => K::Via(pcb::Via { at: *at, diameter: *diameter, hole: *hole, from: *from, to: *to, mask: *mask }),
        K::Pad(p) => {
            let pcb::Pad { name, at, angle, layer, shape, size, bottom, mid, expansion, hole, net: _ } = p;
            let hole = hole.as_ref().map(|pcb::Hole { diameter, slot, plated }| pcb::Hole { diameter: *diameter, slot: *slot, plated: *plated });
            K::Pad(pcb::Pad { name: name.clone(), at: *at, angle: *angle, layer: *layer, shape: *shape, size: *size, bottom: *bottom, mid: *mid, expansion: *expansion, hole, net: None })
        }
        K::Fill { layer, a, b, angle } => K::Fill { layer: *layer, a: *a, b: *b, angle: *angle },
        K::Region { layer, polygon, kind } => K::Region { layer: *layer, polygon: polygon.clone(), kind: *kind },
        K::Text(pcb::Text { layer, at, text, height, width, stroke, angle, mirror, font, text_box, on_baseline }) => {
            K::Text(pcb::Text { layer: *layer, at: *at, text: text.clone(), height: *height, width: *width, stroke: *stroke, angle: *angle, mirror: *mirror, font: clean_font(font), text_box: *text_box, on_baseline: *on_baseline })
        }
        // They belong to a board: a pour has a net and a fill, a dimension a text of its own.
        K::Pour(_) | K::Dimension(_) => return None,
    })
}

fn clean_font(f: &pcb::TextFont) -> pcb::TextFont {
    use pcb::TextFont as F;
    match f {
        F::Stroke => F::Stroke,
        F::StrokeAltium => F::StrokeAltium,
        F::TrueType { family, bold, italic } => F::TrueType { family: family.clone(), bold: *bold, italic: *italic },
    }
}

/// A path into the 3D model library KiCad installs, which is the same on every computer.
pub fn stock_model(path: &str) -> bool {
    let Some((var, rest)) = path.strip_prefix("${KICAD").and_then(|p| p.split_once("_3DMODEL_DIR}/")) else { return false };
    let plain = |s: &str| !s.is_empty() && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-+,()".contains(c));
    let ext = rest.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    var.chars().all(|c| c.is_ascii_digit()) && rest.split_once('/').is_some_and(|(folder, file)| folder.ends_with(".3dshapes") && plain(folder) && plain(file)) && ext.is_some_and(|e| ["step", "stp", "wrl"].contains(&e.as_str()))
}

/// The lines a library file gets for `p` alone, its model paths being places in the [`Pool`].
pub fn lines(p: &Part) -> Vec<String> {
    cclib::add_to_text("", std::slice::from_ref(p)).map(|(_, l)| l).unwrap_or_default()
}

/// Where a text in a library line is (the kind of line, the last names on the way to it) and what
/// to call it, in the order they are shown.
const LABELS: &[(&str, &str, &str)] = &[
    ("part", "id", "part name"), ("part", "mpn", "MPN"), ("part", "manufacturer", "manufacturer"), ("part", "description", "description"), ("part", "prefix", "designator letters"), ("part", "params.value", "parameter"),
    ("part", "datasheet", "datasheet link"), ("part", "symbol", "symbol"), ("part", "units", "symbol"), ("part", "footprint", "footprint"), ("part", "model3d", "3D model file"),
    ("symbol", "id", "symbol"), ("symbol", "shapes.text", "text on its symbol"), ("symbol", "font.family", "font on its symbol"),
    ("footprint", "id", "footprint"), ("footprint", "footprint.name", "footprint"), ("footprint", "footprint.description", "footprint description"), ("footprint", "kind.text", "text on its footprint"), ("footprint", "font.family", "font on its footprint"), ("footprint", "bodies.file", "3D model file"),
    ("symbol", "pins.number", "number of a pin"), ("symbol", "pins.name", "name of a pin"), ("symbol", "pins.hidden_net", "net of a hidden pin"), ("footprint", "kind.name", "name of a pad"),
];

/// The names whose values are the format's own words, never typed by anyone.
const FORMAT: &[&str] = &["type", "electrical", "shape", "layer", "kind", "justify", "from", "to", "dash", "bottom", "mid", "corners", "outline"];

/// Every text in lines of a library file, with what holds it: made from the lines themselves, so
/// that one nobody thought of is on the list too, under its name in the file.
pub fn texts(lines: &[String]) -> Vec<(String, String)> {
    fn walk(v: &Value, at: &mut Vec<String>, out: &mut Vec<(usize, String, String)>) {
        match v {
            Value::String(text) if !text.trim().is_empty() => {
                let (kind, key) = (at[0].clone(), at.last().cloned().unwrap_or_default());
                if FORMAT.contains(&key.as_str()) && text.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_') { return }
                let path = at[1..].join(".");
                let of = |name: &str| if name.contains('.') { path.ends_with(name) } else { path == name };
                match LABELS.iter().position(|(k, name, _)| *k == kind && of(name)) {
                    Some(n) => out.push((n, LABELS[n].2.into(), text.clone())),
                    None => out.push((LABELS.len(), format!("{kind} {}", path.replace('.', " ")), text.clone())),
                }
            }
            Value::Array(a) => a.iter().for_each(|v| walk(v, at, out)),
            Value::Object(o) if at.last().is_some_and(|k| k == "params") && o.len() == 2 && o["name"].is_string() && o["value"].is_string() => {
                let n = LABELS.iter().position(|l| l.1 == "params.value").unwrap_or(0);
                out.push((n, format!("parameter {}", o["name"].as_str().unwrap_or("")), o["value"].as_str().unwrap_or("").into()));
            }
            Value::Object(o) => for (k, v) in o {
                at.push(k.clone());
                walk(v, at, out);
                at.pop();
            },
            _ => {}
        }
    }
    let mut out = vec![];
    for l in lines { walk(&serde_json::from_str(l).unwrap_or_default(), &mut vec![], &mut out) }
    out.sort_by_key(|x| x.0);
    let mut seen = std::collections::HashSet::new();
    // The part's symbol is called what the part is.
    let id = out.iter().find(|x| x.1 == "part name").map(|x| x.2.clone());
    out.into_iter().map(|(_, l, t)| (l, t)).filter(|x| !(x.0 == "symbol" && Some(&x.1) == id.as_ref()) && seen.insert(x.clone())).collect()
}

/// Why this text of a cleaned part may not be sent.
pub fn problem(label: &str, text: &str) -> Option<&'static str> {
    let model = label == "3D model file" && (stock_model(text) || text.strip_prefix(POOLED).is_some_and(|n| n.bytes().all(|c| c.is_ascii_digit())));
    if model {
        None
    } else if text.contains(['\n', '\r']) && !label.contains("description") && !label.starts_with("text on") {
        Some("has a line break in it")
    } else {
        words::private(text)
    }
}

/// Whether the text only stands for a model that has no name yet.
pub fn stand_in(label: &str, text: &str) -> bool {
    label == "3D model file" && text.starts_with(POOLED)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_kicads_own_models_keep_their_path() {
        assert!(stock_model("${KICAD10_3DMODEL_DIR}/Package_SO.3dshapes/SOIC-8_3.9x4.9mm_P1.27mm.step"));
        for no in ["${KICAD10_3DMODEL_DIR}/../../Users/sam/a.step", "${KICAD10_3DMODEL_DIR}/sam/a.step", "${KIPRJMOD}/a.step", "${KICAD_ACME_3DMODEL_DIR}/a.3dshapes/a.step", "/a.3dshapes/a.step"] {
            assert!(!stock_model(no), "{no}");
        }
    }

    /// Every text of the parts that come with CopperCraft has a name people know, and none of
    /// them is refused.
    #[test]
    fn the_parts_that_come_with_coppercraft_can_be_sent() {
        for p in coppercraft_parts::starter() {
            let c = clean(p, &mut Pool::default(), &|_| Err("no file".into()));
            let found = texts(&lines(&c.part));
            assert!(!found.is_empty(), "{}: no texts", p.id);
            for (label, text) in found {
                assert!(LABELS.iter().any(|l| label == l.2) || label.starts_with("parameter "), "{}: {label}: {text}", p.id);
                assert_eq!(problem(&label, &text), None, "{}: {label}: {text}", p.id);
            }
        }
    }
}
