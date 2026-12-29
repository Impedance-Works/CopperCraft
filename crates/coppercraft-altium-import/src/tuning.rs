//! Altium's length tuning patterns: one text record each in SmartUnions, and the tracks and arcs
//! that carry the record's union index. A record lists the copper it made, so one that does not
//! fit the board's copper any more is seen, and its tracks are then plain tracks here.

use crate::{id, origin};
use coppercraft_altium::pcb::{PcbDoc, Primitive, PropRecord, units, units_to_nm};
use coppercraft_model::geom::{Coord, Point, pt};
use coppercraft_model::pcb::{Board, Kind};
use coppercraft_model::tuning::{Lane, Straight, TargetFrom, Tuning, TuningCorners, TuningSettings, TuningSize, TuningStyle, ends};
use coppercraft_model::{Id, Project};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The import revision ([`Board::imported`]) from which patterns are read.
pub const TUNING_REV: u32 = crate::OWN_REV + 1;
pub(crate) const STREAM: &str = "SmartUnions";
/// The keys of a record's copper: the net's own, and the other net's of a pair.
pub(crate) const LANES: [(&str, &str); 2] = [("LINE", "ACCLIST"), ("LINEOTHER", "ACCLISTOTHER")];

/// Ends this close join: the record and the board each round to 1/10000 mil.
const JOIN: f64 = 250.0;
/// A place or length in the record and on the board are the same.
const SAME: Coord = 13;

/// 500 mil.
const DEFAULT_TOLERANCE: Coord = 12_700_000;

/// How many nets a SmartUnions record tunes: one, the two of a pair, or none when it is another
/// kind of union.
pub(crate) fn lanes_of(r: &PropRecord) -> usize {
    match r.get_i64("UNIONTYPE") {
        Some(4) => 1,
        Some(8) => 2,
        _ => 0,
    }
}

pub(crate) fn union_of(r: &PropRecord) -> Option<u32> {
    r.get("UNIONINDEX")?.trim().parse().ok().filter(|&u| u > 0 && u != u32::MAX)
}

/// `ACCLIST0X1`, `ACCLIST0.X1`, ...: the number and the field after `list`, if `key` is one of its keys.
pub(crate) fn listed<'a>(key: &'a str, list: &str) -> Option<(usize, &'a str)> {
    let rest = key.strip_prefix(list)?;
    let n = rest.bytes().take_while(u8::is_ascii_digit).count();
    Some((rest[..n].parse().ok()?, rest[n..].trim_start_matches('.')))
}

/// The entries of one of a record's lists, each as its fields.
fn list(pairs: &[(String, String)], name: &str) -> Vec<HashMap<String, String>> {
    let mut out: BTreeMap<usize, HashMap<String, String>> = BTreeMap::new();
    for (k, v) in pairs {
        if let Some((n, field)) = listed(k, name) {
            out.entry(n).or_default().insert(field.into(), v.clone());
        }
    }
    out.into_values().collect()
}

fn len(v: Option<&String>) -> Option<Coord> {
    units::parse_length(v?).map(units_to_nm)
}

/// The settings of a tuning record, or what is wrong with it.
pub(crate) fn settings(r: &PropRecord) -> Result<TuningSettings, String> {
    let length = |k: &str| len(r.get(k).as_ref());
    let need = |k: &str| length(k).filter(|v| *v > 0).ok_or_else(|| format!("its {k} is not a length above 0"));
    let number = |k: &str| r.get_i64(k).unwrap_or(0);
    Ok(TuningSettings {
        style: match number("MODE") {
            0 => TuningStyle::Accordion,
            1 => TuningStyle::Trombone,
            2 => TuningStyle::Sawtooth,
            m => return Err(format!("it is of a style not known here (MODE {m})")),
        },
        corners: match number("STYLE") {
            0 => TuningCorners::MiteredLines,
            1 => TuningCorners::MiteredArcs,
            2 => TuningCorners::Rounded,
            m => return Err(format!("its corners are of a kind not known here (STYLE {m})")),
        },
        // Its copper stays as it was drawn.
        size: TuningSize::Manual,
        amplitude: need("AMPLITUDE")?,
        space: need("GAP")?,
        miter: (r.get_f64("MITTERRADIUSRATIO").unwrap_or(0.0) * 1e8).round() / 1e6,
        single_side: r.get_bool("SINGLESIDE") == Some(true),
        clip: r.get_bool("CLIPTOTARGETLENGTH") != Some(false),
        target: r.get_i64("TARGETLENGTH").and_then(|v| i32::try_from(v).ok()).filter(|&v| v > 0).map(units_to_nm),
        target_from: match number("TARGETLENGTHMODE") {
            1 => TargetFrom::Net,
            2 => TargetFrom::Rules,
            _ => TargetFrom::Manual,
        },
        // Altium gives every pattern 500 mil: that is nobody's choice to miss a target by.
        tolerance: length("TOLERANCE").filter(|v| *v != DEFAULT_TOLERANCE).unwrap_or(0),
        amplitude_step: length("AMPLITUDEINCREMENT").filter(|v| *v > 0).unwrap_or(25_400),
        space_step: length("GAPINCREMENT").filter(|v| *v > 0).unwrap_or(25_400),
    })
}

/// Put `pieces` (each its two ends) one after another from `start`: their numbers, and where the
/// last one stops. None when they do not make one line.
fn walk(pieces: &[(Point, Point)], start: Point) -> Option<(Vec<usize>, Point)> {
    let mut left: Vec<usize> = (0..pieces.len()).collect();
    let (mut out, mut at) = (vec![], start);
    while !left.is_empty() {
        let near = |k: usize| pieces[k].0.distance(at).min(pieces[k].1.distance(at));
        let n = (0..left.len()).min_by(|a, b| near(left[*a]).total_cmp(&near(left[*b])))?;
        let k = left.remove(n);
        if near(k) > JOIN {
            return None;
        }
        at = if pieces[k].0.distance(at) <= pieces[k].1.distance(at) { pieces[k].1 } else { pieces[k].0 };
        out.push(k);
    }
    Some((out, at))
}

/// The same from whichever end makes one line of them, with that end.
fn line_up(pieces: &[(Point, Point)]) -> Option<(Vec<usize>, Point, Point)> {
    pieces.iter().flat_map(|p| [p.0, p.1]).find_map(|start| walk(pieces, start).map(|(k, end)| (k, start, end)))
}

/// The straight run of one net, from one end to the other.
fn base(lines: &[HashMap<String, String>]) -> Option<Vec<Straight>> {
    let raw: Vec<Straight> = lines
        .iter()
        .map(|l| {
            let v = |k: &str| len(l.get(k));
            Some(Straight { a: pt(v("X1")?, v("Y1")?), b: pt(v("X2")?, v("Y2")?), width: v("WIDTH")? })
        })
        .collect::<Option<_>>()?;
    if raw.len() < 2 {
        return (!raw.is_empty()).then_some(raw);
    }
    let (order, mut at, _) = line_up(&raw.iter().map(|s| (s.a, s.b)).collect::<Vec<_>>())?;
    Some(order.into_iter().map(|k| {
        let mut s = raw[k];
        if s.b.distance(at) < s.a.distance(at) {
            (s.a, s.b) = (s.b, s.a);
        }
        at = s.b;
        s
    }).collect())
}

/// Whether the copper `k` is the record's piece `p`.
fn same(p: &HashMap<String, String>, k: &Kind) -> bool {
    let v = |f: &str| len(p.get(f));
    let near = |a: Option<Coord>, b: Coord| a.is_some_and(|a| (a - b).abs() <= SAME);
    let at = |x: &str, y: &str, q: Point| near(v(x), q.x) && near(v(y), q.y);
    match k {
        Kind::Track { a, b, width, .. } => near(v("WIDTH"), *width) && (at("X1", "Y1", *a) && at("X2", "Y2", *b) || at("X1", "Y1", *b) && at("X2", "Y2", *a)),
        Kind::Arc { arc, width, .. } => {
            let angle = |f: &str, to: f64| p.get(f).and_then(|a| a.trim().parse::<f64>().ok()).is_some_and(|a| {
                let d = (a - to).rem_euclid(360.0);
                d.min(360.0 - d) < 0.01
            });
            near(v("WIDTH"), *width) && near(v("R"), arc.radius) && at("X", "Y", arc.centre) && angle("A1", arc.start) && angle("A2", arc.start + arc.sweep)
        }
        _ => false,
    }
}

/// One net's part of a record, found among the `copper` of its union, which is taken from it.
fn lane(b: &Board, pairs: &[(String, String)], names: (&str, &str), copper: &mut Vec<usize>) -> Result<Lane, String> {
    let mut base = base(&list(pairs, names.0)).ok_or("it does not say what straight track it replaced")?;
    let mut found = vec![];
    for p in list(pairs, names.1) {
        let k = copper.iter().position(|&i| same(&p, &b.items[i].kind)).ok_or("its tracks were changed since")?;
        found.push(copper.swap_remove(k));
    }
    let on = |i: usize| match b.items[i].kind {
        Kind::Track { layer, .. } | Kind::Arc { layer, .. } => (b.items[i].net, layer),
        _ => (b.items[i].net, coppercraft_model::pcb::Layer::MultiLayer),
    };
    if found.windows(2).any(|w| on(w[0]) != on(w[1])) {
        return Err("its tracks are on more than one net or layer".into());
    }
    let shape: Vec<(Point, Point)> = found.iter().filter_map(|&i| ends(&b.items[i].kind)).collect();
    let (mut order, mut start, mut end) = line_up(&shape).ok_or("its tracks do not join end to end")?;
    let (a, z) = (base[0].a, base[base.len() - 1].b);
    if start.distance(a) + end.distance(z) > start.distance(z) + end.distance(a) {
        order.reverse();
        (start, end) = (end, start);
    }
    // The run it lists can reach past the copper it made: only where the copper is was replaced.
    let last = base.len() - 1;
    for (s, first, to) in [(0, true, start), (last, false, end)] {
        let line = base[s];
        let was = if first { line.a } else { line.b };
        let along = line.b - line.a;
        let off = ((to.x - was.x) as f64 * along.y as f64 - (to.y - was.y) as f64 * along.x as f64).abs() / line.a.distance(line.b).max(1.0);
        if off > JOIN {
            return Err("its tracks do not end on the straight track it replaced".into());
        }
        if to.distance(was) > JOIN {
            *(if first { &mut base[s].a } else { &mut base[s].b }) = to;
        }
    }
    Ok(Lane { base, members: order.into_iter().map(|k| b.items[found[k]].id).collect() })
}

/// Read the board's patterns, once its tracks are on it. Copper is not touched.
pub(crate) fn read(d: &PcbDoc, b: &mut Board, project: &mut Project, file: &str, warnings: &mut Vec<String>) {
    if !d.smart_unions().iter().any(|r| lanes_of(r) > 0) {
        return;
    }
    let mut copper: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, it) in b.items.iter().enumerate() {
        let Some(o) = &it.origin else { continue };
        let union = match o.stream.as_str() {
            "Tracks6" => d.tracks().get(o.index as usize).filter(|t| t.component().is_none()).and_then(|t| t.union()),
            "Arcs6" => d.arcs().get(o.index as usize).filter(|t| t.component().is_none()).and_then(|t| t.union()),
            _ => None,
        };
        // Pour cutouts made from a track share its record.
        if let Some(u) = union.filter(|&u| u > 0 && ends(&it.kind).is_some()) {
            copper.entry(u).or_default().push(i);
        }
    }
    let mut seen = HashSet::new();
    let mut plain = vec![];
    for (i, r) in d.smart_unions().iter().enumerate() {
        let n = lanes_of(r);
        if n == 0 {
            continue;
        }
        let union = union_of(r).filter(|&u| seen.insert(u));
        let made = union.and_then(|u| copper.get_mut(&u)).ok_or_else(|| "none of the board's tracks are in it".to_string()).and_then(|copper| {
            let pairs = r.pairs();
            let settings = settings(r)?;
            let lanes: Vec<Lane> = LANES[..n].iter().map(|names| lane(b, &pairs, *names, copper)).collect::<Result<_, _>>()?;
            if copper.is_empty() { Ok((settings, lanes)) } else { Err("tracks were added to it since".into()) }
        });
        match made {
            Ok((settings, lanes)) => {
                let id: Id = id(project);
                b.tunings.push(Tuning { id, origin: origin(file, STREAM, i), settings, lanes });
            }
            Err(why) => {
                let net = ["TUNEDOBJECT", "TUNEDOBJECTDIFFPAIR", "NETNAME"].iter().find_map(|k| r.get(k)).unwrap_or_default();
                plain.push(format!("{net} ({why})"));
            }
        }
    }
    if !plain.is_empty() {
        let more = if plain.len() > 8 { format!(" and {} more", plain.len() - 8) } else { String::new() };
        warnings.push(format!("{file}: {} length tuning pattern(s) do not match the board's tracks, which were read as plain tracks: {}{more}", plain.len(), plain[..plain.len().min(8)].join(", ")));
    }
}
