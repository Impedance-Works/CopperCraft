//! The layer stack of a new board in Altium's `V8` keys. A current Altium reads the net of an
//! internal plane (`PLANEnNETNAME`) only when the file has them or the V9 ones; with the older
//! `LAYERn*` keys alone the plane has no net. All of it but the names of the dielectrics comes from
//! those older keys, already in the record, so the two can not disagree.

use coppercraft_altium::pcb::{Layer as AL, PropRecord, nm_to_units};
use coppercraft_model::impedance::{profile_guid, ps_per_mm, solve};
use coppercraft_model::pcb::{Board, Layer, StackKind};
use std::collections::BTreeSet;

/// The rows as public Altium files have them: the stack from top to bottom, then the layers that
/// are not in it.
struct Rows<'a> {
    rec: &'a mut PropRecord,
    sub: String,
    count: usize,
    gaps: u32,
    /// What the board calls the dielectric below each copper layer.
    names: Vec<Option<String>>,
}

impl Rows<'_> {
    fn old(&self, key: &str) -> Option<String> {
        self.rec.get(key).map(|v| v.trim().to_string())
    }

    fn row(&mut self, id: u32, name: &str, stacked: bool, more: &[(&str, Option<String>)]) {
        let k = format!("LAYER_V8_{}", self.count);
        self.count += 1;
        if stacked {
            self.rec.set(&format!("{k}_{}CONTEXT", self.sub), "0");
            self.rec.set(&format!("{k}_{}USEDBYPRIMS", self.sub), "FALSE");
        }
        self.rec.set(&format!("{k}ID"), &profile_guid(&format!("layer {id}")));
        self.rec.set(&format!("{k}NAME"), name);
        self.rec.set(&format!("{k}LAYERID"), &id.to_string());
        self.rec.set(&format!("{k}USEDBYPRIMS"), if id >> 16 == 0x0104 { "FALSE" } else { "TRUE" });
        for (key, v) in more {
            if let Some(v) = v {
                self.rec.set(&format!("{k}{key}"), v);
            }
        }
    }

    /// A layer by its one byte id, under the name the older keys give it.
    fn layer(&mut self, id: u8, stacked: bool, more: &[(&str, Option<String>)]) {
        let layer = AL::from_id(id);
        if let Some(v7) = layer.v7_id() {
            let name = self.old(&format!("LAYER{id}NAME")).unwrap_or_else(|| layer.name());
            self.row(v7, &name, stacked, more);
        }
    }

    /// What the older keys starting with `p` say of a dielectric or a solder mask.
    fn dielectric(&self, p: &str) -> [(&'static str, Option<String>); 4] {
        [("DIELTYPE", "TYPE"), ("DIELCONST", "CONST"), ("DIELHEIGHT", "HEIGHT"), ("DIELMATERIAL", "MATERIAL")].map(|(new, old)| (new, self.old(&format!("{p}{old}"))))
    }

    fn mask(&mut self, id: u8, p: &str) {
        let mut more = self.dielectric(p).to_vec();
        more.push(("COVERLAY_EXPANSION", Some("0mil".into())));
        self.layer(id, true, &more);
    }

    fn copper(&mut self, id: u8, last: bool) {
        let place = if let AL::Plane(k) = AL::from_id(id) {
            let at = (1..=16).find(|i| self.old(&format!("PLANE{i}PULLBACK.LAYER")) == Some(format!("PLANE{k}")));
            ("PULLBACKDISTANCE", at.and_then(|i| self.old(&format!("PLANE{i}PULLBACK"))).or(Some("20mil".into())))
        } else {
            ("COMPONENTPLACEMENT", Some(match id { 1 => "1", 32 => "2", _ => "0" }.into()))
        };
        let thick = self.old(&format!("LAYER{id}COPTHICK"));
        self.layer(id, true, &[("COPTHICK", thick), place]);
        if !last {
            self.gaps += 1;
            let more = self.dielectric(&format!("LAYER{id}DIEL"));
            let name = self.names.get(self.gaps as usize - 1).cloned().flatten().unwrap_or_else(|| format!("Dielectric {}", self.gaps));
            self.row(0x0104_0000 + self.gaps, &name, true, &more);
        }
    }
}

/// The name of the dielectric below each copper layer of `b`: of several plies the first, whose
/// material they are written with.
fn dielectric_names(b: &Board) -> Vec<Option<String>> {
    let ls = &b.stack.layers;
    let copper = ls.iter().enumerate().filter(|(_, l)| matches!(l.kind, StackKind::Signal | StackKind::Plane));
    copper.map(|(i, _)| ls.get(i + 1).filter(|l| l.kind == StackKind::Dielectric && !l.name.is_empty()).map(|l| l.name.clone())).collect()
}

/// The mechanical layers of `b` that something is on, or that are half of a pair. The others are
/// off in the file, as Altium has them, and what is on a layer that is off can not be seen there.
fn mechanical(b: &Board) -> BTreeSet<u8> {
    let flip = b.flip();
    let free = b.items.iter().flat_map(|i| i.kind.layers()).flatten();
    let parts = b.components.iter().flat_map(|c| {
        let own = c.footprint.items.iter().flat_map(|i| i.kind.layers()).flatten().chain(c.footprint.bodies.iter().map(|b| b.layer));
        own.map(|l| if c.placement.mirror { flip.paired(l) } else { l }).collect::<Vec<_>>()
    });
    let used = free.chain(parts).filter_map(|l| if let Layer::Mechanical(n) = l { Some(n) } else { None });
    used.chain(b.layer_pairs.iter().flat_map(|p| [p.0, p.1])).collect()
}

/// Add them to the Board6 record of the new file of `b`, once its other keys are there.
pub(super) fn write(rec: &mut PropRecord, b: &Board) {
    let used = mechanical(b);
    for n in used.iter().filter(|n| (1..=16).contains(*n)) {
        rec.set(&format!("LAYER{}MECHENABLED", 56 + n), "TRUE");
    }
    let copper: Vec<u8> = coppercraft_altium::pcb::stack::Stack::older_copper(rec).into_iter().filter_map(AL::id).collect();
    let Some(&last) = copper.last() else { return };
    let flag = |b: bool| if b { "TRUE" } else { "FALSE" };
    // Altium's style goes by the outermost gap: 0 for layer pairs, a core there, and 1 for
    // internal layer pairs, a prepreg.
    let style = if rec.get("LAYER1DIELTYPE").as_deref() == Some("2") { "1" } else { "0" };
    let (top, bottom) = (flag(rec.contains("TOPHEIGHT")), flag(rec.contains("BOTTOMHEIGHT")));
    let sub = profile_guid("board layer stack");
    for (k, v) in [("STYLE", style), ("ID", &profile_guid("master layer stack")), ("NAME", "Master layer stack"), ("SHOWTOPDIELECTRIC", top), ("SHOWBOTTOMDIELECTRIC", bottom), ("ISFLEX", "FALSE")] {
        rec.set(&format!("LAYERMASTERSTACK_V8{k}"), v);
    }
    let own = [("ID", sub.as_str()), ("NAME", "Board Layer Stack"), ("SHOWTOPDIELECTRIC", top), ("SHOWBOTTOMDIELECTRIC", bottom), ("ISFLEX", "FALSE"), ("SERVICE", "FALSE"), ("USEDBYPRIMS", "FALSE"), ("TYPE", "1")];
    for (k, v) in own {
        rec.set(&format!("LAYERSUBSTACK_V8_0{k}"), v);
    }
    let mut rows = Rows { rec, sub, count: 0, gaps: 0, names: dielectric_names(b) };
    // Paste, overlay and solder mask, from the outside in.
    rows.layer(35, true, &[]);
    rows.layer(33, true, &[]);
    rows.mask(37, "TOP");
    for &id in &copper {
        rows.copper(id, id == last);
    }
    rows.mask(38, "BOTTOM");
    rows.layer(34, true, &[]);
    rows.layer(36, true, &[]);
    // Drill guide, keep-out, the mechanical layers, drill drawing and multi-layer.
    for id in 55..=74 {
        let on = rows.old(&format!("LAYER{id}MECHENABLED")).filter(|_| (57..=72).contains(&id));
        rows.layer(id, false, &[("MECHENABLED", on)]);
    }
    // Those above 16 have no older keys.
    let above: BTreeSet<u8> = used.iter().copied().chain(b.mechanical_names.keys().copied()).filter(|n| (17..=32).contains(n)).collect();
    for n in above {
        let layer = AL::Mechanical(n);
        if let Some(id) = layer.v7_id() {
            let name = b.mechanical_names.get(&n).cloned().unwrap_or_else(|| layer.name());
            let on = if used.contains(&n) { "TRUE" } else { "FALSE" };
            rows.row(id, &name, false, &[("MECHENABLED", Some(on.into()))]);
        }
    }
}

/// Altium's number for no reference layer.
const NO_LAYER: u32 = 0x0103_0000;

/// The impedance profiles of `b`, whose own keys are in `rec`. Altium drops a profile that has no
/// sizes for the layers of the newest stack, `V9`, so both are written: that stack is a copy of
/// the `V8` rows under other names, and each profile gets one row per copper layer.
pub(super) fn impedance(rec: &mut PropRecord, b: &Board) {
    if b.impedance.is_empty() {
        return;
    }
    let old: Vec<String> = rec.pairs().into_iter().map(|p| p.0).filter(|k| k.starts_with("LAYER")).collect();
    let stacked = old.iter().filter(|k| k.starts_with("LAYER_V8_") && k.ends_with("}CONTEXT")).count();
    let (mut keys, mut cache) = (vec![], vec![]);
    for k in &old {
        if let Some(rest) = k.strip_prefix("LAYERMASTERSTACK_V8") {
            keys.push((k, format!("V9_MASTERSTACK_{rest}")));
        } else if let Some(rest) = k.strip_prefix("LAYERSUBSTACK_V8_0") {
            keys.push((k, format!("V9_SUBSTACK0_{rest}")));
        } else if let Some(row) = k.strip_prefix("LAYER_V8_") {
            let (n, rest) = row.split_at(row.find(|c: char| !c.is_ascii_digit()).unwrap_or(row.len()));
            let rest = rest.trim_start_matches('_');
            if n.parse().is_ok_and(|n: usize| n < stacked) {
                keys.push((k, format!("V9_STACK_LAYER{n}_{rest}")));
            }
            cache.push((k, format!("V9_CACHE_LAYER{n}_{rest}")));
        }
    }
    for (from, to) in keys.into_iter().chain(cache) {
        let v = rec.get(from).unwrap_or_default();
        rec.set(&to, &v);
    }
    traces(rec, b);
}

/// What each profile needs on each copper layer, as solved here. A layer it is not for is off.
fn traces(rec: &mut PropRecord, b: &Board) {
    let ids: Vec<u32> = coppercraft_altium::pcb::stack::Stack::older_copper(rec).into_iter().filter_map(AL::v7_id).collect();
    let copper = b.stack.layers.iter().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).map(|l| l.layer);
    let layers: Vec<(Option<Layer>, u32)> = copper.zip(ids).collect();
    let id = |l: Option<Layer>| layers.iter().find(|x| l.is_some() && x.0 == l).map_or(NO_LAYER, |x| x.1);
    let mil = |nm: i64| super::fields::fmt_mil(nm_to_units(nm));
    let flag = |b: bool| if b { "TRUE" } else { "FALSE" }.to_string();
    let mut n = 0;
    for p in &b.impedance {
        let solved: Vec<_> = solve(&b.stack, p).into_iter().flatten().collect();
        for &(layer, v7) in &layers {
            let s = solved.iter().find(|s| Some(s.layer) == layer);
            let (z, width) = s.map_or((0.0, 0), |s| (s.z, s.width));
            // Altium has a gap in every row, 5 mil where none is used.
            let gap = mil(s.and_then(|s| s.gap).unwrap_or(127_000));
            let speed = s.and_then(|s| ps_per_mm(&b.stack, s.layer, s.width).ok()).map_or(0.0, |t| 1.0 / t);
            let width = mil(width);
            let row = [
                ("PROFILE_ID", profile_guid(&p.name)),
                ("SUBSTACK_ID", rec.get("V9_SUBSTACK0_ID").unwrap_or_default()),
                ("LAYER_V7ID", v7.to_string()),
                ("REF_TOP_V7ID", id(s.and_then(|s| s.top_ref)).to_string()),
                ("REF_BOT_V7ID", id(s.and_then(|s| s.bottom_ref)).to_string()),
                ("ENABLED", flag(s.is_some())),
                ("TRACEWIDTH_LOCKED", flag(false)),
                ("TRACEGAP_LOCKED", flag(false)),
                ("CALC_IMPEDANCE", format!("{z:.6}")),
                ("IMPEDANCE_ERR", format!("{:.6}", s.map_or(0.0, |s| (s.z - p.target).abs() / p.target * 100.0))),
                ("TRACE_WIDTH", width.clone()),
                ("TRACE_MINWIDTH", width.clone()),
                ("TRACE_MAXWIDTH", width),
                ("ETCH_FACTOR", "0.000000".into()),
                ("DIFF_PAIR_GAP", gap.clone()),
                ("DIFF_PAIR_MINGAP", gap.clone()),
                ("DIFF_PAIR_MAXGAP", gap),
                ("PROPAGATION_SPEED", format!("{speed:.6}")),
            ];
            for (k, v) in row {
                rec.set(&format!("V9_TRACEIMPEDANCE{n}_{k}"), &v);
            }
            n += 1;
        }
    }
}
