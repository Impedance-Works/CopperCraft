//! The `.kicad_pro` JSON and the library tables.

use crate::util::mm;
use coppercraft_model::Project;
use coppercraft_model::pcb::{Board, Kind, Rule, RuleKind};
use serde_json::{Value, json};
use std::collections::HashMap;

/// A library table that lists our library. `existing` is the table already in the folder: its
/// other libraries are kept, and an entry of ours from an earlier export is replaced. The second
/// value says what of `existing` could not be kept.
pub fn lib_table(kind: &str, nick: &str, uri: &str, existing: Option<&str>) -> (String, Option<String>) {
    use crate::sexpr::{Node, node, parse};
    let uri = format!("${{KIPRJMOD}}/{uri}");
    let fresh = format!("({kind}\n\t(version 7)\n\t(lib (name \"{nick}\")(type \"KiCad\")(uri \"{uri}\")(options \"\")(descr \"CopperCraft export\"))\n)\n");
    let Some(text) = existing.filter(|t| !t.trim().is_empty()) else { return (fresh, None) };
    match parse(text) {
        Ok(Node::List(mut v)) if v.first().and_then(Node::text) == Some(kind) => {
            let arg = |c: &Node, k: &str| c.find(k).and_then(|n| n.arg(0)).unwrap_or("").to_string();
            let ours = |c: &Node| c.head() == Some("lib") && arg(c, "name") == nick;
            let other = v.iter().filter(|c| ours(c)).map(|c| arg(c, "uri")).find(|u| *u != uri);
            v.retain(|c| !ours(c));
            let lib = |k: &str, val: &str| node(k).str(val);
            v.push(node("lib").child(lib("name", nick)).child(lib("type", "KiCad")).child(lib("uri", &uri)).child(lib("options", "")).child(lib("descr", "CopperCraft export")));
            (Node::List(v).to_text(), other.map(|u| format!("listed a library {nick} at {u}, which this export replaced with its own: add that library again under another name")))
        }
        _ => (fresh, Some("could not be read as a KiCad library table and was replaced: add its libraries again".into())),
    }
}

#[derive(Debug, Clone, Copy)]
struct Defaults {
    clearance: f64,
    track: f64,
    pair_width: f64,
    pair_gap: f64,
    via: f64,
    drill: f64,
    min_clearance: f64,
    min_track: f64,
    min_via: f64,
    min_drill: f64,
}

fn defaults(b: Option<&Board>) -> Defaults {
    let mut d = Defaults { clearance: 0.2, track: 0.25, pair_width: 0.2, pair_gap: 0.25, via: 0.8, drill: 0.4, min_clearance: 0.0, min_track: 0.0, min_via: 0.0, min_drill: 0.0 };
    let Some(b) = b else { return d };
    use coppercraft_model::rules::board_wide;
    let mm_of = |r: Option<&coppercraft_model::pcb::Rule>, key: &str| r.and_then(|r| r.length(key)).map(|l| mm(l.0));
    let c = board_wide(&b.rules, &RuleKind::Clearance);
    if let Some(v) = mm_of(c, "GAP") {
        d.clearance = v;
        d.min_clearance = v;
    }
    let w = board_wide(&b.rules, &RuleKind::Width);
    if let (Some(pref), Some(min)) = (mm_of(w, "PREFEREDWIDTH"), mm_of(w, "MINLIMIT")) {
        d.track = pref;
        d.min_track = min;
    }
    let p = board_wide(&b.rules, &RuleKind::DiffPairsRouting);
    if let Some(v) = mm_of(p, "TOPLAYER_PREFWIDTH") {
        d.pair_width = v;
    }
    if let Some(v) = mm_of(p, "MOSTFREQGAP") {
        d.pair_gap = v;
    }
    let v = board_wide(&b.rules, &RuleKind::RoutingVias);
    if let (Some(dia), Some(hole)) = (mm_of(v, "WIDTH"), mm_of(v, "HOLEWIDTH")) {
        d.via = dia;
        d.drill = hole;
        d.min_via = mm_of(v, "MINWIDTH").unwrap_or(dia);
        d.min_drill = mm_of(v, "MINHOLEWIDTH").unwrap_or(hole);
    }
    d
}

fn class(name: &str, d: &Defaults, clearance: f64, track: f64, pair_width: f64, pair_gap: f64) -> Value {
    json!({
        "name": name,
        "bus_width": 12,
        "clearance": clearance,
        "diff_pair_gap": pair_gap,
        "diff_pair_via_gap": 0.25,
        "diff_pair_width": pair_width,
        "line_style": 0,
        "microvia_diameter": 0.3,
        "microvia_drill": 0.1,
        "pcb_color": "rgba(0, 0, 0, 0.000)",
        "schematic_color": "rgba(0, 0, 0, 0.000)",
        "track_width": track,
        "via_diameter": d.via,
        "via_drill": d.drill,
        "wire_width": 6
    })
}

/// Whether a clearance rule holds these classes apart from everything. A class's clearance in KiCad
/// does, so a rule with a narrower other side or a further condition would be asked of too much.
fn against_all(a: &str, b: &str) -> bool {
    let all = |s: &str| s.trim().is_empty() || s.trim().eq_ignore_ascii_case("all");
    let classes = |s: &str| s.to_lowercase().replace(['(', ' '], "").split("')").all(|p| p.is_empty() || p.trim_start_matches("or").starts_with("innetclass'"));
    (all(a) && classes(b)) || (all(b) && classes(a))
}

/// A scoped rule's value for a net class, when its scope names the class. A clearance that holds
/// the class apart from some things only is the custom rules' to say; where they cannot, the class
/// takes it if it is more than `least`, so that KiCad asks no less than we do.
fn class_rule(b: &Board, class: &str, kind: RuleKind, key: &str, names_of: &HashMap<String, String>, least: f64) -> Option<f64> {
    let clean = |s: &str| s.to_lowercase().replace(' ', "");
    let name = format!("('{}')", clean(class));
    let funcs: &[&str] = if kind == RuleKind::DiffPairsRouting { &["innetclass", "indifferentialpairclass"] } else { &["innetclass"] };
    let names = |s: &str| {
        let s = clean(s);
        funcs.iter().any(|f| s.contains(&format!("{f}{name}")))
    };
    let naming: Vec<&Rule> = coppercraft_model::rules::of_kind(&b.rules, &kind).into_iter().filter(|r| names(r.scope1()) || names(r.scope2())).collect();
    let value = |r: &&Rule| r.length(key).map(|l| mm(l.0));
    if kind != RuleKind::Clearance {
        return naming.iter().find_map(value);
    }
    let whole = naming.iter().filter(|r| against_all(r.scope1(), r.scope2())).find_map(value);
    let lost = naming.iter().filter(|r| r.enabled() && !against_all(r.scope1(), r.scope2()) && !crate::dru::writes(r, b, names_of)).filter_map(value).reduce(f64::max);
    lost.map_or(whole, |v| Some(v.max(whole.unwrap_or(least))))
}

/// KiCad's own limits, where a board says nothing of them.
const HOLE_CLEARANCE_MM: f64 = 0.25;
const ANNULAR_NM: i64 = 100_000;

/// The least ring to ask of KiCad for a limit of `limit` nm: a via or pad a nanometre or two under
/// it is at the limit, its sizes and the limit having been rounded from another unit each by itself.
pub(crate) fn ring_limit(b: &Board, limit: i64) -> i64 {
    let items = b.items.iter().map(|i| &i.kind).chain(b.components.iter().flat_map(|c| c.footprint.items.iter().map(|i| &i.kind)));
    let rings = items.filter_map(|k| match k {
        Kind::Via(v) => Some((v.diameter - v.hole) / 2),
        Kind::Pad(p) => p.hole.as_ref().filter(|h| h.plated).map(|h| (p.size.x.min(p.size.y) - h.diameter) / 2),
        _ => None,
    });
    rings.filter(|r| (limit - 2..limit).contains(r)).min().unwrap_or(limit)
}

/// The design rules of KiCad's that the board has no rule for, or has in another form. Left at
/// KiCad's own values, its check holds the board to limits it was never drawn to.
fn unruled(b: &Board, clearance: f64, rules: &mut Value) {
    let enabled = |kind: RuleKind| b.rules.iter().filter(move |r| r.enabled() && r.kind() == kind);
    // Holes are kept from copper as far as copper is: the least gap any rule asks for.
    let gap = enabled(RuleKind::Clearance).filter_map(|r| r.length("GAP").map(|l| mm(l.0))).fold(f64::INFINITY, f64::min);
    rules["min_hole_clearance"] = json!(gap.min(clearance).min(HOLE_CLEARANCE_MM));
    let ring = coppercraft_model::rules::board_wide(&b.rules, &RuleKind::MinimumAnnularRing).and_then(|r| r.length("MINIMUMRING")).map(|l| l.0);
    let asked = ring.unwrap_or(ANNULAR_NM);
    let limit = ring_limit(b, asked);
    if ring.is_some() || limit != asked {
        rules["min_via_annular_width"] = json!(mm(limit));
    }
    // There is no rule for the size of silkscreen text here, or for the spokes of a thermal unless
    // the polygon connect rule gives them: one holds a pad.
    rules["min_text_height"] = json!(0.0);
    rules["min_text_thickness"] = json!(0.0);
    let spokes = coppercraft_model::rules::board_wide(&b.rules, &RuleKind::PolygonConnect).and_then(|r: &Rule| r.get("MINIMUMENTRIES")?.parse::<i64>().ok());
    rules["min_resolved_spokes"] = json!(spokes.unwrap_or(1));
}

/// The project file for board `bi`: KiCad keeps a board's net classes and minimums in its project.
pub fn project_json(project: &Project, bi: usize, filename: &str, names: &HashMap<String, String>) -> Value {
    let b = project.boards.get(bi).map(|b| &**b);
    let d = defaults(b);
    let mut classes = vec![class("Default", &d, d.clearance, d.track, d.pair_width, d.pair_gap)];
    let mut patterns = vec![];
    if let Some(b) = b {
        for c in b.classes.iter().filter(|c| !matches!(c.name.as_str(), "Default" | "All Nets")) {
            let cl = class_rule(b, &c.name, RuleKind::Clearance, "GAP", names, d.clearance).unwrap_or(d.clearance);
            let tw = class_rule(b, &c.name, RuleKind::Width, "PREFEREDWIDTH", names, 0.0).unwrap_or(d.track);
            let pw = class_rule(b, &c.name, RuleKind::DiffPairsRouting, "TOPLAYER_PREFWIDTH", names, 0.0).unwrap_or(d.pair_width);
            let pg = class_rule(b, &c.name, RuleKind::DiffPairsRouting, "MOSTFREQGAP", names, 0.0).unwrap_or(d.pair_gap);
            classes.push(class(&c.name, &d, cl, tw, pw, pg));
            for n in &c.nets {
                let pattern = names.get(n).cloned().unwrap_or_else(|| n.clone());
                patterns.push(json!({"netclass": c.name, "pattern": pattern}));
            }
        }
    }
    let mut rules = json!({
        "min_clearance": d.min_clearance,
        "min_track_width": d.min_track,
        "min_via_diameter": d.min_via,
        "min_through_hole_diameter": d.min_drill,
        // coppercraft-drc's default board edge check; an outline clearance rule replaces it.
        "min_copper_edge_clearance": 0.3
    });
    if let Some(b) = b {
        use coppercraft_model::rules::board_wide;
        let mut set = |k: &str, kind: RuleKind, key: &str| {
            if let Some(l) = board_wide(&b.rules, &kind).and_then(|r| r.length(key)) {
                rules[k] = json!(mm(l.0));
            }
        };
        set("min_copper_edge_clearance", RuleKind::BoardOutlineClearance, "GAP");
        set("min_hole_to_hole", RuleKind::HoleToHoleClearance, "GAP");
        set("min_through_hole_diameter", RuleKind::HoleSize, "MINLIMIT");
        set("min_silk_clearance", RuleKind::SilkToSilkClearance, "SILKTOSILKCLEARANCE");
        unruled(b, d.clearance, &mut rules);
    }
    json!({
        "board": {"design_settings": {"rules": rules}},
        "meta": {"filename": filename, "version": 3},
        "net_settings": {
            "classes": classes,
            "meta": {"version": 4},
            "net_colors": null,
            "netclass_assignments": null,
            "netclass_patterns": patterns
        },
        "sheets": [],
        "text_variables": {}
    })
}
