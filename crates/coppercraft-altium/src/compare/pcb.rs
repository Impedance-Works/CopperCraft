//! A PcbDoc as comparable records.

use super::fields::{self, Field, HEADER};
use super::files::{Side, contents};
use super::record::{COUNTED, Name, PLAIN, Rec, Value};
use crate::ole::Compound;
use crate::pcb::prim::{Prim, kind};
use crate::pcb::record::{Records, rd_u32};
use crate::pcb::regions::OutlineView;
use crate::pcb::units::parse_length;
use crate::pcb::{PropRec, WideString, zlib_decompress};
use std::collections::{HashMap, HashSet};

/// Record streams with a name here pair in this order, owners first; the rest follow.
const ORDER: &[&str] = &["Nets6", "Components6", "Polygons6", "Classes6", "Rules6", "Board6"];

/// The table of the counts in `Header` streams.
pub(super) const COUNTS: &str = "record counts";

/// Streams of binary primitives, and whether their outlines are shape based.
const PRIMITIVES: &[(&str, bool)] = &[
    ("Tracks6", false),
    ("Arcs6", false),
    ("Vias6", false),
    ("Pads6", false),
    ("Fills6", false),
    ("Texts6", false),
    ("Texts", false),
    ("Regions6", false),
    ("ShapeBasedRegions6", true),
    ("BoardRegions", false),
    ("ComponentBodies6", false),
    ("ShapeBasedComponentBodies6", true),
];

pub(super) fn read(c: &Compound) -> Side {
    let mut side = Side::default();
    let wide = c.stream("/WideStrings6/Data").map(Records::<WideString>::decode).unwrap_or_default();
    let mut texts: HashMap<u32, String> = wide.items.iter().map(|w| (w.index(), w.text())).collect();
    let mut headers = vec![];
    for s in &c.streams {
        let parts: Vec<&str> = s.path.trim_start_matches('/').split('/').collect();
        let count = match parts[..] {
            [storage, "Header"] if s.data.len() == 4 => {
                headers.push((storage.to_string(), rd_u32(&s.data, 0) as usize));
                continue;
            }
            // Its contents belong to the record of `Models/Data` with that number.
            ["Models", n] if n.parse::<usize>().is_ok() => continue,
            ["WideStrings6", "Data"] if wide.tail.is_empty() => continue,
            [storage, "Data"] => match PRIMITIVES.iter().find(|p| p.0 == storage) {
                Some(&(table, shaped)) => {
                    let r = Records::<Prim>::decode(&s.data);
                    side.tables.push((table, r.items.iter().map(|p| primitive(p, shaped, &mut texts)).collect()));
                    if !r.tail.is_empty() {
                        side.raw.push((format!("{} (after the last record)", s.path), r.tail));
                    }
                    continue;
                }
                None => properties(storage, &s.data),
            },
            _ => properties(&s.path, &s.data),
        };
        match count {
            Some(recs) => side.tables.push((intern(parts[0]), recs)),
            None => side.raw.push((s.path.clone(), s.data.clone())),
        }
    }
    // Texts no record uses are still in the file.
    let mut left: Vec<_> = wide.items.iter().filter(|w| texts.contains_key(&w.index())).collect();
    left.sort_by_key(|w| w.index());
    side.tables.push(("WideStrings6", left.into_iter().map(|w| Rec { kind: "Text no object uses".into(), name: w.text(), ..Rec::default() }).collect()));
    counts(&mut side, headers, wide.items.len());
    attach_models(&mut side, c);
    attach(&mut side, "UniqueIDPrimitiveInformation", |target, info| {
        target.uid = info.text("UNIQUEID").map(str::to_string);
    });
    attach(&mut side, "ExtendedPrimitiveInformation", |_, _| {});
    side.tables.sort_by_key(|t| ORDER.iter().position(|n| *n == t.0).unwrap_or(ORDER.len()));
    side
}

/// Stream names come from the file; the few there are live as long as the program.
fn intern(name: &str) -> &'static str {
    use std::sync::{LazyLock, Mutex, PoisonError};
    static NAMES: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Mutex::default);
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(n) = names.get(name) {
        return n;
    }
    let n: &'static str = Box::leak(name.to_string().into_boxed_str());
    names.insert(n);
    n
}

/// The count each `Header` stream gives, and whether it is right.
fn counts(side: &mut Side, headers: Vec<(String, usize)>, wide: usize) {
    let recs = headers
        .into_iter()
        .map(|(storage, n)| {
            let mut r = Rec { kind: "Record count".into(), name: storage.clone(), ..Rec::default() };
            let there = if storage == "WideStrings6" { wide } else { side.table(&storage).len() };
            r.put("count", if n == there { Value::Named(n as i64, COUNTED.into()) } else { Value::Int(n as i64) });
            r
        })
        .collect();
    side.tables.push((COUNTS, recs));
}

fn attach_models(side: &mut Side, c: &Compound) {
    let Some(models) = side.tables.iter_mut().find(|t| t.0 == "Models") else { return };
    for (i, m) in models.1.iter_mut().enumerate() {
        m.kind = "3D model".into();
        if let Some(packed) = c.stream(&format!("/Models/{i}")) {
            contents(m, packed, zlib_decompress(packed).as_deref());
        }
    }
}

/// Give the records of `table`, which name an object by kind and number, to that object. One
/// that names no object stays a record.
fn attach(side: &mut Side, table: &'static str, also: impl Fn(&mut Rec, &Rec)) {
    let Some(at) = side.tables.iter().position(|t| t.0 == table) else { return };
    let mut rest = vec![];
    for mut info in std::mem::take(&mut side.tables[at].1) {
        let stream = match info.text("PRIMITIVEOBJECTID") {
            Some("Pad") => "Pads6",
            Some("Via") => "Vias6",
            Some("Track") => "Tracks6",
            Some("Arc") => "Arcs6",
            Some("Fill") => "Fills6",
            Some("Text") => "Texts6",
            Some("Region") => "ShapeBasedRegions6",
            Some("Polygon") => "Polygons6",
            Some("ComponentBody") => "ShapeBasedComponentBodies6",
            _ => "",
        };
        let index = info.text("PRIMITIVEINDEX").and_then(|n| n.trim().parse::<usize>().ok());
        let target = side.tables.iter_mut().find(|t| t.0 == stream).and_then(|t| t.1.get_mut(index?));
        let Some(target) = target else {
            rest.push(info);
            continue;
        };
        also(target, &info);
        for (k, v) in info.attrs.drain(..).filter(|(k, _)| k != "PRIMITIVEINDEX" && k != "PRIMITIVEOBJECTID") {
            target.put(format!("{table}.{k}"), v);
        }
    }
    side.tables[at].1 = rest;
}

/// A stream of property records, with or without two bytes before each. `None` if it is neither.
fn properties(name: &str, data: &[u8]) -> Option<Vec<Rec>> {
    let plain = Records::<PropRec<0>>::decode(data);
    let keyed = |r: &[u8]| r.contains(&b'=');
    if plain.tail.is_empty() && plain.items.iter().all(|r| keyed(r.body())) {
        return Some(owned_lists(name, plain.items.iter().map(|r| property_record(name, r)).collect()));
    }
    let kinded = Records::<PropRec<2>>::decode(data);
    (kinded.tail.is_empty() && kinded.items.iter().all(|r| keyed(r.body()))).then(|| kinded.items.iter().map(|r| property_record(name, r)).collect())
}

/// Pairs as attributes. A key that comes twice keeps both values.
fn pairs<const P: usize>(r: &PropRec<P>, rec: &mut Rec) {
    let all = r.pairs();
    let unicode: HashSet<String> = all.iter().filter_map(|(k, _)| k.strip_prefix("%UTF8%")).map(str::to_string).collect();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (k, v) in all {
        let key = match k.strip_prefix("%UTF8%") {
            Some(k) => k.to_string(),
            None if unicode.contains(&k) => format!("{k}{PLAIN}"),
            None => k,
        };
        let n = seen.entry(key.clone()).or_default();
        *n += 1;
        rec.put(if *n > 1 { format!("{key} (again, {n})") } else { key }, Value::Text(v));
    }
}

fn property_record<const P: usize>(name: &str, r: &PropRec<P>) -> Rec {
    let mut rec = Rec { kind: label(name), ..Rec::default() };
    if P > 0 {
        rec.put("rule kind", Value::Int(crate::pcb::record::rd_u16(r.prefix(), 0).into()));
    }
    pairs(r, &mut rec);
    let get = |k: &str| rec.text(k).filter(|s| !s.is_empty()).map(str::to_string);
    let length = |k: &str| get(k).as_deref().and_then(parse_length).map(i64::from);
    let uid = get("UNIQUEID").or_else(|| get("ID").filter(|i| i.starts_with('{')));
    let (naming, place): (&[&str], &[&str]) = match name {
        "Components6" => (&["SOURCEDESIGNATOR", "PATTERN"], &["X", "Y"]),
        "Polygons6" => (&["LAYER", "NAME"], &["VX0", "VY0", "VX1", "VY1"]),
        _ => (&["NAME", "KIND", "RULEKIND", "PRIMITIVEOBJECTID", "PRIMITIVEINDEX"], &["X", "Y", "X1", "Y1", "X2", "Y2"]),
    };
    let known = |keys: &[&str]| keys.iter().filter_map(|k| get(k)).collect::<Vec<_>>().join("\u{1}");
    let named = known(naming);
    let at: Vec<i64> = place.iter().filter_map(|k| length(k)).collect();
    rec.uid = uid;
    // Board6 is one record of settings on newer files, and several on older ones.
    (rec.name, rec.at) = if name == "Board6" { Default::default() } else { (named, at) };
    if name == "Polygons6" {
        for (k, v) in rec.attrs.iter_mut().filter(|(k, _)| k == "NET") {
            if let (_, Value::Text(t)) = (k, &*v)
                && let Ok(n) = t.trim().parse::<usize>()
            {
                *v = Value::Ref("Nets6", (n != 0xFFFF).then_some(n));
            }
        }
    }
    rec
}

/// PrimitiveParameters holds lists: a record with a `COUNT`, then that many parameters of it.
fn owned_lists(name: &str, mut recs: Vec<Rec>) -> Vec<Rec> {
    if name != "PrimitiveParameters" {
        return recs;
    }
    let mut i = 0;
    while i < recs.len() {
        let n = recs[i].text("COUNT").and_then(|n| n.trim().parse::<usize>().ok()).unwrap_or(0);
        recs[i].uid = recs[i].text("PRIMITIVEID").map(str::to_string);
        recs[i].kind = "Parameter list of a footprint".into();
        for r in recs.iter_mut().skip(i + 1).take(n) {
            r.owner = Some(("PrimitiveParameters", i));
            r.class = 1;
            r.kind = "Footprint/Parameter".into();
        }
        i = (i + 1).saturating_add(n);
    }
    recs
}

/// What a stream of property records holds, in words.
fn label(name: &str) -> String {
    let known = [
        ("Nets6", "Net"),
        ("Components6", "Footprint"),
        ("Polygons6", "Polygon"),
        ("Classes6", "Class"),
        ("Rules6", "Design rule"),
        ("Board6", "Board settings"),
        ("Models", "3D model"),
        ("DifferentialPairs6", "Differential pair"),
        ("Dimensions6", "Dimension"),
    ];
    known.iter().find(|k| k.0 == name).map_or_else(|| format!("Record of {name}"), |k| k.1.into())
}

fn primitive(p: &Prim, shaped: bool, texts: &mut HashMap<u32, String>) -> Rec {
    let mut rec = Rec { class: p.kind().into(), ..Rec::default() };
    let short = |b: &[u8]| -> Option<Vec<u8>> { b.split_first().filter(|(n, s)| usize::from(**n) == s.len()).map(|(_, s)| s.to_vec()) };
    let latin = |b: Vec<u8>| -> String { b.into_iter().map(char::from).collect() };
    let (kind, main, own): (&str, usize, &[Field]) = match p.kind() {
        kind::TRACK => ("Track", 0, fields::TRACK),
        kind::ARC => ("Arc", 0, fields::ARC),
        kind::VIA => ("Via", 0, fields::VIA),
        kind::PAD => ("Pad", 4, fields::PAD),
        kind::FILL => ("Fill", 0, fields::FILL),
        kind::TEXT => ("Text", 0, fields::TEXT),
        kind::REGION => ("Region", 0, &[]),
        kind::BODY => ("3D body", 0, &[]),
        _ => ("Primitive of an unknown kind", 0, &[]),
    };
    let outline = matches!(p.kind(), kind::REGION | kind::BODY);
    let b = p.sub(main);
    if outline {
        self::outline(&mut rec, b, shaped);
    } else {
        fields::read(&mut rec, "", b, &[HEADER, own]);
    }
    match p.kind() {
        kind::PAD => {
            match short(p.sub(0)) {
                Some(s) => rec.put("name", Value::Text(latin(s))),
                None => fields::read(&mut rec, "part 0", p.sub(0), &[]),
            }
            for (i, part) in [(1, "part 1"), (2, "part 2"), (3, "part 3")] {
                fields::read(&mut rec, part, p.sub(i), &[]);
            }
            fields::read(&mut rec, "part 5", p.sub(5), &[fields::PAD_LAYERS]);
        }
        kind::TEXT => {
            let narrow = short(p.sub(1)).map(latin);
            text(&mut rec, b, narrow, texts);
        }
        _ => {}
    }
    identify(&mut rec, p.kind());
    let of = match rec.owner {
        Some(("Polygons6", _)) => " (pour copper)",
        Some(_) => " (in a footprint)",
        None => "",
    };
    rec.kind = format!("{kind}{of}{}", if outline && shaped { ", with arcs" } else { "" });
    rec
}

/// A board text: its own short string and, in newer files, the full one of WideStrings6.
fn text(rec: &mut Rec, b: &[u8], narrow: Option<String>, texts: &mut HashMap<u32, String>) {
    // The number is among the bytes with no field; it is compared by the text it stands for.
    let narrow = narrow.unwrap_or_default();
    if b.len() < 119 {
        return rec.put("text", Value::Text(narrow));
    }
    let n = rd_u32(b, 115);
    rec.attrs.retain(|(k, _)| k != "@115");
    match texts.remove(&n) {
        Some(t) => {
            rec.put("number of the text", Value::Named(n.into(), t.clone()));
            rec.put("text", Value::Text(t));
            rec.put(format!("text{PLAIN}"), Value::Text(narrow));
        }
        None => {
            rec.put("number of the text", Value::Int(n.into()));
            rec.put("text", Value::Text(narrow));
        }
    }
}

/// Header, properties and outline of a region or body.
fn outline(rec: &mut Rec, b: &[u8], shaped: bool) {
    fields::read(rec, "", b.get(..18).unwrap_or(b), &[HEADER]);
    let view = OutlineView(b);
    pairs(&view.props(), rec);
    if shaped {
        let v = view.shape_vertices();
        rec.put("outline", Value::Points(v.iter().map(|v| (v.x.into(), v.y.into())).collect()));
        rec.put("outline arc centres", Value::Points(v.iter().map(|v| (v.cx.into(), v.cy.into())).collect()));
        rec.put("outline arc radii", Value::List(v.iter().map(|v| v.radius.into()).collect()));
        rec.put("outline arcs on or off", Value::Text(v.iter().map(|v| if v.is_round { '1' } else { '0' }).collect()));
        rec.put("outline arc angles", Value::List(v.iter().flat_map(|v| [v.start_angle, v.end_angle]).map(|a| (a * 1e6).round() as i64).collect()));
    } else {
        rec.put("outline", Value::Points(view.vertices(false).iter().map(|v| (v.x, v.y)).collect()));
    }
    match view.holes(shaped) {
        Some(h) => {
            rec.put("holes", Value::Int(h.len() as i64));
            for (i, h) in h.iter().enumerate() {
                rec.put(format!("hole {}", i + 1), Value::Points(h.iter().map(|v| (v.x, v.y)).collect()));
            }
        }
        // Not the layout we know: every byte counts.
        None => fields::read(rec, "whole record", b, &[]),
    }
}

/// Owner, name and position, from the attributes just read.
fn identify(rec: &mut Rec, kind: u8) {
    let find = |k: &str| rec.attrs.iter().find(|a| a.0 == k).map(|a| &a.1);
    let length = |k: &str| match find(k) {
        Some(Value::Length(v)) => Some(*v),
        _ => None,
    };
    let owner = |k: &str, t: &'static str| match find(k) {
        Some(Value::Ref(_, Some(i))) => Some((t, *i)),
        _ => None,
    };
    let layer = match find("layer") {
        Some(Value::Int(n)) => n.to_string(),
        _ => String::new(),
    };
    let name: Option<Name> = match kind {
        kind::PAD => rec.text("name"),
        kind::TEXT => rec.text("text"),
        _ => None,
    }
    .map(|s| s.to_string().into());
    let xy = |keys: &[&str]| keys.iter().filter_map(|k| length(k)).collect::<Vec<i64>>();
    let at = match kind {
        // Either end may come first.
        kind::TRACK => {
            let mut ends = [xy(&["x1", "y1"]), xy(&["x2", "y2"])];
            ends.sort();
            ends.concat()
        }
        kind::ARC => {
            let mut at = xy(&["centre x", "centre y", "radius"]);
            at.extend(["start angle", "end angle"].iter().filter_map(|k| find(k)).filter_map(|v| if let Value::Real(a) = v { Some((a * 1000.0).round() as i64) } else { None }));
            at
        }
        kind::FILL => xy(&["x1", "y1", "x2", "y2"]),
        kind::REGION | kind::BODY => match find("outline") {
            Some(Value::Points(p)) if !p.is_empty() => {
                let edge = |f: fn(&(f64, f64)) -> f64, pick: fn(f64, f64) -> f64| p.iter().map(f).reduce(pick).unwrap_or(0.0).round() as i64;
                vec![edge(|p| p.0, f64::min), edge(|p| p.1, f64::min), edge(|p| p.0, f64::max), edge(|p| p.1, f64::max)]
            }
            _ => vec![],
        },
        _ => xy(&["x", "y"]),
    };
    let owned = owner("polygon", "Polygons6").or_else(|| owner("component", "Components6"));
    rec.name = format!("layer {layer}\u{1}{}", name.unwrap_or_default());
    (rec.at, rec.owner) = (at, owned);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_huge_parameter_count_stops_at_the_last_record() {
        let mut head = Rec::default();
        head.put("COUNT", Value::Text(usize::MAX.to_string()));
        let mut param = Rec::default();
        param.put("NAME", Value::Text("value".into()));
        let recs = owned_lists("PrimitiveParameters", vec![head, param]);
        assert_eq!(recs.len(), 2);
        assert_eq!((recs[0].kind.as_str(), recs[1].owner, recs[1].class), ("Parameter list of a footprint", Some(("PrimitiveParameters", 0)), 1));
    }
}
