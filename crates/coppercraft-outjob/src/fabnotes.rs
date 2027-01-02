//! The fab readme: what to build, in words a fab's order form asks for, with the drill table
//! and what each file is.

use coppercraft_geom::{Coord, Rect, to_mm};
use coppercraft_model::impedance;
use coppercraft_model::pcb::{Board, Edge, Kind, Layer, StackKind, ViaProtection};
use coppercraft_model::rules::{Length, ObjectKind, Rule, RuleKind, RuleValues};
use coppercraft_model::copper as board_copper;
use coppercraft_shapes::{Copper, Info, Nets};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

fn mm(c: Coord) -> String {
    let s = format!("{:.3}", to_mm(c));
    format!("{} mm", s.trim_end_matches('0').trim_end_matches('.'))
}

/// One profile on one layer it is used on, as the fab notes print it.
pub(crate) struct ImpedanceUse {
    pub profile: String,
    pub target: f64,
    pub differential: bool,
    pub layer: String,
    pub refs: Vec<String>,
    pub width: Option<Coord>,
    pub gap: Option<Coord>,
}

impl ImpedanceUse {
    /// The profile, target, kind, layer, width, gap and references, in plain words.
    pub(crate) fn summary(&self) -> String {
        let kind = if self.differential { "differential pair" } else { "single ended" };
        let mut s = format!("{}: {} ohm {kind} on {}", self.profile, self.target, self.layer);
        if let Some(w) = self.width {
            let _ = write!(s, ", width {}", mm(w));
        }
        if let Some(g) = self.gap {
            let _ = write!(s, ", gap {}", mm(g));
        }
        if !self.refs.is_empty() {
            let _ = write!(s, ", reference{} {}", if self.refs.len() == 1 { "" } else { "s" }, self.refs.join(" and "));
        }
        s
    }
}

/// What covers stack row `l` in the notes: the name the stack shows, or the layer's usual name.
fn layer_name(board: &Board, l: Layer) -> String {
    board
        .stack
        .layers
        .iter()
        .find(|x| x.layer == Some(l))
        .map_or_else(|| board_copper::name(&board_copper::layers(board), l, false).unwrap_or_else(|| l.word()), |x| x.shown().to_string())
}

/// Layer names in rule keys compare without case, spaces or punctuation.
fn layer_key(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect()
}

fn on_layer<'a, T>(list: &'a [(String, T)], key: Option<&str>) -> Option<&'a T> {
    let key = key?;
    list.iter().find(|(l, _)| layer_key(l) == layer_key(key)).map(|(_, v)| v)
}

/// A rule's own width (and gap, for a pair) on `layer`, for where its sizes are not the profile's.
fn own_sizes(rule: &Rule, copper: &Copper, rule_layers: &[Option<String>], layer: Layer) -> (Option<Coord>, Option<Coord>) {
    let key = copper.pos(layer).and_then(|p| rule_layers.get(p)).and_then(|k| k.as_deref());
    match rule.values() {
        RuleValues::Width(w) => {
            let own = on_layer(&w.layers, key).cloned().unwrap_or_default();
            let pick = |own, all| own.or(all).map(|l: Length| l.0);
            let width = pick(own.preferred, w.limits.preferred).or_else(|| pick(own.min, w.limits.min)).or_else(|| pick(own.max, w.limits.max));
            (width, None)
        }
        RuleValues::DiffPairsRouting(d) => {
            let own = on_layer(&d.layers, key).cloned().unwrap_or_default();
            let width = [own.preferred, own.min, own.max].into_iter().flatten().map(|l| l.0).next();
            let gap = [d.gaps.preferred_gap, d.gaps.min_gap, d.gaps.max_gap].into_iter().flatten().map(|l| l.0).next();
            (width, gap)
        }
        _ => (None, None),
    }
}

/// The rule that decides the profile `p` of `info`: the highest priority enabled profile rule of
/// each kind whose scope matches, with profiles of the kind they name.
fn winning_rule<'a>(board: &'a Board, info: &Info, p: &impedance::ImpedanceProfile) -> Option<&'a Rule> {
    let named = |r: &Rule| r.get("IMPEDANCEPROFILE").is_some_and(|n| !n.trim().is_empty());
    let of_kind = |kind: RuleKind| -> Option<&'a Rule> {
        let rules: Vec<&Rule> = board.rules.iter().filter(|r| r.enabled() && r.kind() == kind && named(r)).filter(|r| r.applies(info, None)).collect();
        let min = rules.iter().map(|r| r.priority()).min()?;
        rules.into_iter().filter(|r| r.priority() == min).find(|r| r.get("IMPEDANCEPROFILE").is_some_and(|n| n.eq_ignore_ascii_case(&p.name)))
    };
    let pair = of_kind(RuleKind::DiffPairsRouting);
    let width = of_kind(RuleKind::Width);
    if p.differential { pair.or(width) } else { width.or(pair) }
}

/// The impedance profiles that copper tracks or arcs on `board` use through enabled Width and
/// DiffPairsRouting rules, on each layer they use them. A profile no rule uses is left out.
pub(crate) fn impedance_uses(board: &Board) -> Vec<ImpedanceUse> {
    if board.impedance.is_empty() {
        return vec![];
    }
    let nets = Nets::of(board);
    let copper = Copper::of(board);
    let rule_layers = board_copper::rule_layers(board);
    let mut tracks: Vec<(Layer, Info)> = vec![];
    {
        let mut add = |item: &coppercraft_model::pcb::Item, comp: Option<&coppercraft_model::pcb::Component>| {
            let raw = match &item.kind {
                Kind::Track { layer, .. } | Kind::Arc { layer, .. } => *layer,
                _ => return,
            };
            if !matches!(raw, Layer::Copper(_)) {
                return;
            }
            let mirror = comp.is_some_and(|c| c.bottom());
            let Some(layer) = copper.targets(raw, mirror).into_iter().next().map(|p| copper.0[p]) else { return };
            tracks.push((layer, Info::item(board, &nets, &copper, item, comp)));
        };
        for item in &board.items {
            add(&**item, None);
        }
        for c in &board.components {
            for item in &c.footprint.items {
                add(item, Some(&**c));
            }
        }
    }
    let mut out = vec![];
    for p in &board.impedance {
        let mut used: BTreeMap<Layer, &Rule> = BTreeMap::new();
        if tracks.is_empty() {
            for l in copper.0.iter().copied() {
                let info = Info { layer: copper.name(l, false), ..Info::new(ObjectKind::Track) };
                if let Some(r) = winning_rule(board, &info, p) {
                    used.entry(l).or_insert(r);
                }
            }
        } else {
            for (l, info) in &tracks {
                if let Some(r) = winning_rule(board, info, p) {
                    used.entry(*l).or_insert(r);
                }
            }
        }
        if used.is_empty() {
            continue;
        }
        let mut added = BTreeSet::new();
        for solved in impedance::solve(&board.stack, p).into_iter().flatten() {
            let Some(&rule) = used.get(&solved.layer) else { continue };
            added.insert(solved.layer);
            let asked = impedance::asked(rule, &board.stack, &board.impedance).into_iter().find(|s| s.layer == solved.layer);
            let (width, gap) = match asked {
                Some(s) => (s.width, s.gap),
                None => {
                    let (own_w, own_g) = own_sizes(rule, &copper, &rule_layers, solved.layer);
                    (own_w.unwrap_or(solved.width), own_g.or(solved.gap))
                }
            };
            let refs: Vec<String> = [solved.top_ref, solved.bottom_ref].into_iter().flatten().map(|l| layer_name(board, l)).collect();
            out.push(ImpedanceUse {
                profile: p.name.clone(),
                target: p.target,
                differential: p.differential,
                layer: layer_name(board, solved.layer),
                refs,
                width: Some(width),
                gap,
            });
        }
        // A used layer the stack cannot solve yet is still named, without a made-up width.
        for (&l, &rule) in &used {
            if added.contains(&l) {
                continue;
            }
            let set = p.layers.iter().find(|x| x.layer == l);
            if set.is_some_and(|x| x.off) {
                continue;
            }
            let (own_w, own_g) = own_sizes(rule, &copper, &rule_layers, l);
            let refs: Vec<String> = set.into_iter().flat_map(|x| [x.top_ref, x.bottom_ref]).flatten().map(|l| layer_name(board, l)).collect();
            out.push(ImpedanceUse {
                profile: p.name.clone(),
                target: p.target,
                differential: p.differential,
                layer: layer_name(board, l),
                refs,
                width: own_w,
                gap: own_g.or(p.differential.then_some(p.gap).flatten()),
            });
        }
    }
    out
}

fn oz(t: Coord) -> String {
    let oz = t as f64 / 35_000.0;
    if (oz * 2.0 - (oz * 2.0).round()).abs() < 0.02 { format!("{} oz ({:.0} um)", (oz * 2.0).round() / 2.0, t as f64 / 1000.0) } else { format!("{:.0} um", t as f64 / 1000.0) }
}

/// "L1-L2" of a blind or buried span's drill file, `<stem>-L1-L2.drl`.
fn span_of(name: &str) -> Option<&str> {
    let base = name.strip_suffix(".drl")?;
    let at = base.rmatch_indices("-L").nth(1)?.0;
    let span = &base[at + 1..];
    let layer = |s: &str| s.strip_prefix('L').is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()));
    span.split_once('-').is_some_and(|(a, b)| layer(a) && layer(b)).then_some(span)
}

/// What a file in the fab zip is, from its name.
fn describe(name: &str) -> &'static str {
    if span_of(name).is_some() {
        return "blind or buried via drill, between those layers only (Excellon, mm)";
    }
    let suffix = crate::layer_of(name);
    match suffix {
        "F_Cu" => "top copper",
        "B_Cu" => "bottom copper",
        s if s.starts_with("In") && s.ends_with("_Cu") => "inner copper",
        "F_Mask" => "top solder mask (openings)",
        "B_Mask" => "bottom solder mask (openings)",
        "F_Paste" => "top paste stencil",
        "B_Paste" => "bottom paste stencil",
        "F_Silkscreen" => "top silkscreen (legend)",
        "B_Silkscreen" => "bottom silkscreen (legend)",
        "Edge_Cuts" => "board outline (profile)",
        "PTH" => "plated drill (Excellon, mm)",
        "NPTH" => "non-plated drill (Excellon, mm)",
        "job" => "Gerber job file (stackup and file list)",
        _ => "",
    }
}

/// The dielectrics of the board's layer stack, top to bottom, each named once. A dielectric with no
/// material is not guessed at.
pub(crate) fn material(board: &Board) -> String {
    let mut names: Vec<&str> = vec![];
    for l in board.stack.layers.iter().filter(|l| l.kind == StackKind::Dielectric) {
        let name = match l.material.trim() {
            "" => "unspecified",
            m => m,
        };
        if !names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            names.push(name);
        }
    }
    match names.as_slice() {
        [] | ["unspecified"] => "not set in the layer stack (tell the fab which to use)".into(),
        _ => names.join(", "),
    }
}

/// The readme text for `board`, given the names of the files that go with it. Its drill table is
/// the one the fabrication drawing shows, from the board's holes.
pub(crate) fn readme(board: &Board, files: &[String]) -> String {
    let fab = board.fab.clone().unwrap_or_default();
    let mut bbox = Rect::EMPTY;
    for e in &board.outline {
        match e {
            Edge::Line { a, b } => {
                bbox.add(*a);
                bbox.add(*b);
            }
            Edge::Arc { arc } => bbox = bbox.union(arc.bbox()),
        }
    }
    let cu: Vec<Coord> = board.stack.layers.iter().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).map(|l| l.thickness).collect();
    let mut o = String::new();
    let _ = writeln!(o, "FABRICATION NOTES: {}", board.name);
    let _ = writeln!(o, "Generated by CopperCraft. Units are millimetres.\n");
    if !bbox.is_empty() {
        let _ = writeln!(o, "Board size        {:.2} x {:.2} mm", to_mm(bbox.width()), to_mm(bbox.height()));
    }
    let _ = writeln!(o, "Layers            {} copper", cu.len());
    let _ = writeln!(o, "Thickness         {} finished", mm(board.thickness()));
    if let Some(t) = cu.first() {
        let _ = writeln!(o, "Outer copper      {}", oz(*t));
    }
    if cu.len() > 2 {
        let _ = writeln!(o, "Inner copper      {}", oz(cu[1]));
    }
    let _ = writeln!(o, "Material          {}", material(board));
    let _ = writeln!(o, "Surface finish    {}", fab.finish);
    let _ = writeln!(o, "Solder mask       {}, both sides", fab.mask);
    let _ = writeln!(o, "Silkscreen        {}", fab.silk);

    // As designed: the thinnest track, the smallest hole, and the clearance rule.
    let width = board
        .items
        .iter()
        .filter_map(|i| match &i.kind {
            Kind::Track { layer, width, .. } | Kind::Arc { layer, width, .. } if layer.is_copper() => Some(*width),
            _ => None,
        })
        .min();
    let gap = board.rules.iter().filter(|r| r.enabled() && r.kind() == RuleKind::Clearance).filter_map(|r| r.length("GAP")).map(|l| l.0).min();
    if let Some(w) = width {
        let _ = writeln!(o, "Min track         {}", mm(w));
    }
    if let Some(g) = gap {
        let _ = writeln!(o, "Min spacing       {} (design rule)", mm(g));
    }
    let drills = coppercraft_gerber::drills(board);
    if let Some(min) = drills.iter().map(|d| d.dia).min() {
        let _ = writeln!(o, "Min hole          {}", mm(min));
    }
    let rows = coppercraft_gerber::table::drill_rows(&drills);
    let _ = writeln!(o, "\nDRILL TABLE");
    let widths: Vec<usize> = (0..rows.first().map_or(0, |r| r.len())).map(|c| rows.iter().filter_map(|r| r.get(c)).map(|s| s.chars().count()).max().unwrap_or(0)).collect();
    for r in &rows {
        let line: Vec<String> = r.iter().enumerate().map(|(c, s)| format!("{s:<width$}", width = widths[c])).collect();
        let _ = writeln!(o, "{}", line.join("  ").trim_end());
    }
    let protections: Vec<(ViaProtection, usize)> = ViaProtection::ALL
        .into_iter()
        .filter_map(|p| {
            let n = board.items.iter().filter(|i| matches!(&i.kind, Kind::Via(v) if v.mask.protection == Some(p))).count();
            (n > 0).then_some((p, n))
        })
        .collect();
    if !protections.is_empty() {
        let _ = writeln!(o, "\nVia protection (IPC-4761)");
        for (p, n) in protections {
            let _ = writeln!(o, "Type {}, {}: {n} {}", p.code(), p.words().to_ascii_lowercase(), if n == 1 { "via" } else { "vias" });
        }
    }
    let uses = impedance_uses(board);
    if !uses.is_empty() {
        let _ = writeln!(o, "\nCONTROLLED IMPEDANCE");
        for u in &uses {
            let _ = writeln!(o, "{}", u.summary());
        }
    }
    let _ = writeln!(o, "\nFILES");
    for name in files {
        let _ = writeln!(o, "{name:<40} {}", describe(name));
    }
    let _ = writeln!(o, "readme.txt{:<30} these notes", "");
    o
}

#[cfg(test)]
mod material_tests {
    use super::*;
    use coppercraft_model::pcb::StackLayer;

    #[test]
    fn the_readme_and_fab_drawing_name_the_stacks_material() {
        let diel = |material: &str| StackLayer { layer: None, name: "D".into(), kind: StackKind::Dielectric, thickness: 500_000, material: material.into(), dielectric_constant: None, ply: None, altium: None };
        for (stack, want) in [
            (vec!["Rogers 4350B"], "Rogers 4350B"),
            (vec!["7628 prepreg", "FR-4 core", "7628 prepreg"], "7628 prepreg, FR-4 core"),
            (vec!["Polyimide", ""], "Polyimide, unspecified"),
            (vec![""], "not set in the layer stack (tell the fab which to use)"),
        ] {
            let mut board = Board::default();
            board.stack.layers = stack.into_iter().map(diel).collect();
            assert!(readme(&board, &[]).contains(&format!("Material          {want}\n")), "{want}");
            assert!(crate::pdfs::notes(&board)[0].starts_with(&format!("Material {want}, ")), "{want}");
        }
    }
}
