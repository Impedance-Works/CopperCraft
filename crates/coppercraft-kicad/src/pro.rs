//! The `.kicad_pro` JSON and the library tables.

use crate::util::mm;
use coppercraft_model::Project;
use coppercraft_model::pcb::{Board, RuleKind};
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

/// A scoped rule's value for a net class, when its scope names the class.
fn class_rule(b: &Board, class: &str, kind: RuleKind, key: &str) -> Option<f64> {
    let clean = |s: &str| s.to_lowercase().replace(' ', "");
    let name = format!("('{}')", clean(class));
    let funcs: &[&str] = if kind == RuleKind::DiffPairsRouting { &["innetclass", "indifferentialpairclass"] } else { &["innetclass"] };
    let names = |s: &str| {
        let s = clean(s);
        funcs.iter().any(|f| s.contains(&format!("{f}{name}")))
    };
    coppercraft_model::rules::of_kind(&b.rules, &kind).into_iter().filter(|r| names(r.scope1()) || names(r.scope2())).find_map(|r| r.length(key)).map(|l| mm(l.0))
}

/// The project file for board `bi`: KiCad keeps a board's net classes and minimums in its project.
pub fn project_json(project: &Project, bi: usize, filename: &str, names: &HashMap<String, String>) -> Value {
    let b = project.boards.get(bi).map(|b| &**b);
    let d = defaults(b);
    let mut classes = vec![class("Default", &d, d.clearance, d.track, d.pair_width, d.pair_gap)];
    let mut patterns = vec![];
    if let Some(b) = b {
        for c in b.classes.iter().filter(|c| !matches!(c.name.as_str(), "Default" | "All Nets")) {
            let cl = class_rule(b, &c.name, RuleKind::Clearance, "GAP").unwrap_or(d.clearance);
            let tw = class_rule(b, &c.name, RuleKind::Width, "PREFEREDWIDTH").unwrap_or(d.track);
            let pw = class_rule(b, &c.name, RuleKind::DiffPairsRouting, "TOPLAYER_PREFWIDTH").unwrap_or(d.pair_width);
            let pg = class_rule(b, &c.name, RuleKind::DiffPairsRouting, "MOSTFREQGAP").unwrap_or(d.pair_gap);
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
        set("min_via_annular_width", RuleKind::MinimumAnnularRing, "MINIMUMRING");
        set("min_hole_to_hole", RuleKind::HoleToHoleClearance, "GAP");
        set("min_through_hole_diameter", RuleKind::HoleSize, "MINLIMIT");
        set("min_silk_clearance", RuleKind::SilkToSilkClearance, "SILKTOSILKCLEARANCE");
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
