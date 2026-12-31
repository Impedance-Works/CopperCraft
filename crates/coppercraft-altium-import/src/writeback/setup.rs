//! The board's setup over the original file: design rules (Rules6) and the layer stack (Board6).
//! Only values that differ from what the import reads out of the file are written, each to every
//! key the file keeps it under; what has no place in the file is reported.

use super::{Report, letters};
use crate::pcb::{STACK_REV, Ctx, checked_kinds, stack_rev1, stack_rows};
use coppercraft_altium::pcb::stack::{CORE, PREPREG};
use coppercraft_altium::pcb::{PcbDoc, PropRec, Record, RuleRecord, build::mil, nm_to_units, units};
use coppercraft_model::impedance::{self, ImpedanceProfile};
use coppercraft_model::pcb::{Board, Layer, Ply, StackKind, StackLayer};
use coppercraft_model::rules::{Rule, RuleKind, query::nets_named};
use std::collections::BTreeSet;

fn ascii(v: &str) -> bool {
    v.bytes().all(|b| (b' '..=b'~').contains(&b))
}

/// Set `key`, and its `%UTF8%` twin where there is one or the text needs it. A line break Altium
/// left behind the old value stays. False, with nothing set, for text no property can hold.
pub(super) fn set_text<const P: usize>(rec: &mut PropRec<P>, key: &str, value: &str) -> bool {
    if value.contains('|') || value.chars().any(char::is_control) {
        return false;
    }
    let utf = format!("%UTF8%{key}");
    let pairs = rec.pairs();
    let old = |k: &str| pairs.iter().find(|p| p.0 == k).map(|p| if p.1.ends_with('\r') { "\r" } else { "" });
    let plain: String = value.chars().map(|c| if (' '..='~').contains(&c) { c } else { '?' }).collect();
    rec.set(key, &format!("{plain}{}", old(key).unwrap_or("")));
    if old(&utf).is_some() || !ascii(value) {
        rec.set(&utf, &format!("{value}{}", old(&utf).unwrap_or("")));
    }
    true
}

/// A Clearance rule's gaps by object type. Altium always writes the key, empty when there are none
/// (39 rules in nine public boards).
const TABLE: &str = "OBJECTCLEARANCES";

/// Give a Clearance rule without the key an empty table, where Altium's file `has` one: a rule made
/// here has none, nor has one changed before `Rule::set_gap` emptied it instead of removing it.
fn with_table(r: &mut Rule, has: bool) {
    if has && r.kind() == RuleKind::Clearance && r.get(TABLE).is_none() {
        r.set(TABLE, "");
    }
}

/// Make Altium's second copy of a Clearance rule's gap the same as `GAP`, which is the one we check.
fn one_gap(r: &mut Rule) {
    if r.kind() == RuleKind::Clearance
        && let Some(gap) = r.get("GAP").map(str::to_string)
        && r.length("GAP") != r.length("GENERICCLEARANCE")
    {
        r.set("GENERICCLEARANCE", gap);
    }
}

/// A Rules6 record of kind number `code` holding `r`'s properties, without those of ours.
pub(super) fn rule_record(code: u16, r: &Rule) -> RuleRecord {
    let mut r = r.clone().with_scopes();
    OURS.iter().for_each(|k| r.remove(k));
    one_gap(&mut r);
    with_table(&mut r, true);
    let mut raw = RuleRecord::from_pairs(r.props()).raw().to_vec();
    raw[..2].copy_from_slice(&code.to_le_bytes());
    RuleRecord::from_raw(raw)
}

// ---------------------------------------------------------------------------------------------
// Rules

/// Properties of ours on a rule: whether Altium's batch check covers its kind, the impedance
/// profile by name (Altium's own keys point at it by id) and what its sizes are for, [`BOUNDARY`], and
/// what a KiCad board's check does otherwise.
const OURS: [&str; 7] = ["DRCCHECK", "IMPEDANCEPROFILE", impedance::BASIS, BOUNDARY, "MINIMUMENTRIES", "OVERPOUR", "CHECKBODIES"];

/// Whether a rule's property `k` is one of ours, whatever a record in UTF-8 calls it.
fn ours(k: &str) -> bool {
    OURS.iter().any(|o| o.eq_ignore_ascii_case(k.strip_prefix("%UTF8%").unwrap_or(k)))
}

/// Whether our batch check leaves the rule out.
pub(super) fn unchecked(r: &Rule) -> bool {
    r.get("DRCCHECK").is_some_and(|v| v.eq_ignore_ascii_case("FALSE"))
}

/// What is lost of such a rule.
pub(super) const UNCHECKED: &str = "that the batch check leaves it out (Altium sets that per kind, under Tools > Design Rule Check)";

/// What to say of a rule from Altium whose sizes in the file are not those it now asks for. They
/// are not written: Altium takes them from its own solution of the profile.
pub(super) fn stale_sizes(r: &Rule, b: &Board) -> Option<String> {
    let on: Vec<&str> = impedance::sources(r, &b.stack, &b.impedance).into_iter().filter(|(_, s)| *s != impedance::Source::Altium)
        .filter_map(|(l, _)| b.stack.layers.iter().find(|x| x.layer == Some(l)).map(|x| x.name.as_str())).collect();
    (!on.is_empty()).then(|| format!("its impedance sizes on {}: the file keeps those Altium worked out for an earlier stack or profile (have Altium work them out again under Design > Layer Stack Manager > Impedance)", on.join(", ")))
}

/// Component Clearance's "Check clearance by component boundary". No Altium file seen so far shows
/// a key for it (66 such rules in 42 public boards), so it is reported, not written.
pub(super) const BOUNDARY: &str = "CC_BOUNDARYCHECK";
pub(super) const BOUNDARY_LOST: &str = "\"Check clearance by component boundary\" (set it in Altium under Design > Rules)";

pub(super) fn by_boundary(r: &Rule) -> bool {
    r.get(BOUNDARY).and_then(coppercraft_model::rules::rule::parse_bool) == Some(true)
}

/// Whether `r` is still the disabled rule the import `added` for a kind the Altium design has none of.
pub(super) fn filler(r: &Rule, added: &[Rule]) -> bool {
    let same = |a: &Rule| {
        let of = |r: &Rule| r.props().iter().filter(|p| !["UNIQUEID", "PRIORITY", "DRCCHECK"].contains(&p.0.as_str())).cloned().collect::<BTreeSet<_>>();
        of(a) == of(r)
    };
    r.name().ends_with("_NotInAltium") && !r.enabled() && added.iter().any(same)
}

/// A test that pairs a rule of ours with one of the file's.
type RuleTest<'a> = dyn Fn(&Rule, &Rule) -> bool + 'a;

/// Which of `file`'s rules each of `now` is: the same unique id and name, else the id, else the
/// name; always of the same kind.
fn pair_rules(now: &[Rule], file: &[Rule]) -> Vec<Option<usize>> {
    let mut out = vec![None; now.len()];
    let mut used = vec![false; file.len()];
    let same_id = |a: &Rule, b: &Rule| !a.unique_id().is_empty() && a.unique_id() == b.unique_id();
    let tests: [&RuleTest<'_>; 3] = [&|a, b| same_id(a, b) && a.name() == b.name(), &same_id, &|a, b| a.name() == b.name()];
    for same in tests {
        for (i, r) in now.iter().enumerate() {
            if out[i].is_none()
                && let Some(k) = (0..file.len()).find(|&k| !used[k] && file[k].kind() == r.kind() && same(r, &file[k]))
            {
                (out[i], used[k]) = (Some(k), true);
            }
        }
    }
    out
}

/// The priority the new rule `r` gets in the file. Altium wants no number past the last of its kind,
/// and one the import had added is numbered over all kinds: past the rules the file keeps, which
/// can have gaps where others were deleted, the new ones follow one by one in the order they have.
fn new_priority(r: &Rule, rules: &[Rule], pairs: &[Option<usize>], fillers: &[Rule]) -> i64 {
    let of_kind = |new: bool| rules.iter().zip(pairs).filter(move |(o, k)| k.is_none() == new && o.kind() == r.kind()).map(|(o, _)| o);
    let last = of_kind(false).map(Rule::priority).max().unwrap_or(0);
    let before: BTreeSet<i64> = of_kind(true).filter(|o| !filler(o, fillers)).map(Rule::priority).filter(|p| *p > last && *p <= r.priority()).collect();
    if r.priority() > last { last + before.len() as i64 } else { r.priority() }
}

/// Keep the file's scopes where ours only emptied them or still name a net under its old name.
fn restore_scopes(rules: &mut [Rule], pairs: &[Option<usize>], was: &[Rule], board: &Board, renamed: &impl Fn(&str) -> String) {
    for (r, old) in rules.iter_mut().zip(pairs).filter_map(|(r, k)| Some((r, &was[(*k)?]))) {
        for (key, now, then) in [("SCOPE1EXPRESSION", r.scope1().to_string(), old.scope1()), ("SCOPE2EXPRESSION", r.scope2().to_string(), old.scope2())] {
            // Empty where the file says `All`, as in a rule made here, or still under the old name of
            // a net that is gone: not an edit, so what the file has stays.
            let empty = now.trim().is_empty() && then.trim().eq_ignore_ascii_case("All");
            if empty || now != then && nets_named(&now).iter().any(|n| !has_net(board, n)) && renamed(&now) == then {
                for key in [key.to_string(), format!("%UTF8%{key}")] {
                    old.get(&key).into_iter().for_each(|v| r.set(&key, v));
                }
            }
        }
    }
}

/// Altium's keys for the profile rule `r` follows.
fn follow_profile(r: &mut Rule, profiles: &[(String, ImpedanceProfile)], unwritten: &mut Vec<(String, String)>) {
    match r.get("IMPEDANCEPROFILE").map(str::to_string) {
        Some(name) => match profiles.iter().find(|(_, p)| p.name.eq_ignore_ascii_case(&name)) {
            Some((id, p)) => {
                r.set("IMPEDANCEPROFILEDRIVEN", "TRUE");
                r.set("IMPEDANCEPROFILEID", id.clone());
                r.set("IMPEDANCEPROFILEVALUE", format!("{:.6}", p.target));
            }
            None => unwritten.push((r.name().into(), format!("follows impedance profile {name}, which the file does not have"))),
        },
        None if r.get("IMPEDANCEPROFILEDRIVEN").is_some() => r.set("IMPEDANCEPROFILEDRIVEN", "FALSE"),
        None => {}
    }
}

struct Existing<'a> {
    rules: &'a [Rule],
    pairs: &'a [Option<usize>],
    was: &'a [Rule],
    board: &'a Board,
    reference: &'a Board,
    profiles: &'a [(String, ImpedanceProfile)],
    first_import: bool,
}

fn update_existing(doc: &mut PcbDoc, existing: &Existing, unwritten: &mut Vec<(String, String)>) -> usize {
    let mut changed = 0;
    for (r, k) in existing.rules.iter().zip(existing.pairs).filter_map(|(r, k)| Some((r, (*k)?))) {
        let old = &existing.was[k];
        if let Some(what) = stale_sizes(r, existing.board).filter(|w| stale_sizes(old, existing.reference).as_ref() != Some(w)) {
            unwritten.push((r.name().into(), what));
        }
        if r == old {
            continue;
        }
        let mut now = r.clone();
        let differs = |key: &str| r.get(key) != old.get(key) && !(existing.first_import && r.get(key).is_none());
        if differs("GAP") {
            one_gap(&mut now);
            with_table(&mut now, old.get(TABLE).is_some());
        }
        if differs("DRCCHECK") {
            unwritten.push((r.name().into(), "whether the batch check covers it (Altium sets that per kind, under Tools > Design Rule Check)".into()));
        }
        if by_boundary(r) != by_boundary(old) {
            unwritten.push((r.name().into(), BOUNDARY_LOST.into()));
        }
        if differs("IMPEDANCEPROFILE") {
            follow_profile(&mut now, existing.profiles, unwritten);
        }
        let rec = &mut doc.rules_mut()[k];
        let before = rec.clone();
        let value = |r: &Rule, key: &str| r.props().iter().find(|p| p.0 == key).map(|p| p.1.clone());
        let text = |r: &Rule, key: &str| value(r, &format!("%UTF8%{key}")).or_else(|| value(r, key));
        for (key, _) in old.props().iter().filter(|p| !ours(&p.0) && value(&now, &p.0).is_none()) {
            rec.remove(key);
        }
        for key in now.props().iter().map(|p| p.0.strip_prefix("%UTF8%").unwrap_or(&p.0)).filter(|k| !ours(k)) {
            let Some(v) = text(&now, key).filter(|v| text(old, key).as_ref() != Some(v)) else { continue };
            if !set_text(rec, key, &v) {
                unwritten.push((r.name().into(), format!("{key} holds a | or a line break, which Altium's file cannot")));
            }
        }
        changed += usize::from(*rec != before);
    }
    changed
}

struct Adding<'a> {
    rules: &'a [Rule],
    pairs: &'a [Option<usize>],
    fillers: &'a [Rule],
    checked: &'a Option<Vec<u16>>,
    profiles: &'a [(String, ImpedanceProfile)],
    file: &'a str,
}

fn add_rules(doc: &mut PcbDoc, adding: &Adding, unwritten: &mut Vec<(String, String)>) -> usize {
    let mut ids: BTreeSet<String> = doc.rules().iter().filter_map(|r| r.get("UNIQUEID")).collect();
    let mut added = 0;
    for (i, r) in adding.rules.iter().enumerate().filter(|(i, r)| adding.pairs[*i].is_none() && !filler(r, adding.fillers)) {
        let Some(code) = r.kind().rules6_code() else {
            unwritten.push((r.name().into(), format!("the new rule: its kind {} has no Altium rule number", r.kind().name())));
            continue;
        };
        let mut r = r.clone();
        if r.props().iter().any(|(_, v)| v.contains('|') || v.chars().any(char::is_control)) {
            unwritten.push((r.name().into(), "the new rule: a value holds a | or a line break, which Altium's file cannot".into()));
            continue;
        }
        // Our batch check leaves the rule out, and Altium's its whole kind.
        let off = unchecked(&r);
        if off != adding.checked.as_ref().is_some_and(|c| !c.contains(&code)) {
            unwritten.push((r.name().into(), if off { UNCHECKED.into() } else { "that the batch check covers it: the file leaves its kind out (Altium sets that per kind, under Tools > Design Rule Check)".into() }));
        }
        if by_boundary(&r) {
            unwritten.push((r.name().into(), BOUNDARY_LOST.into()));
        }
        if r.get("IMPEDANCEPROFILE").is_some() {
            follow_profile(&mut r, adding.profiles, unwritten);
        }
        r.set_priority(new_priority(&r, adding.rules, adding.pairs, adding.fillers));
        if r.unique_id().is_empty() || ids.contains(r.unique_id()) {
            let id = (0..).map(|k| letters(&format!("{}/rule/{i}/{}", adding.file, r.name()), k)).find(|id| !ids.contains(id)).unwrap_or_default();
            r.set_unique_id(&id);
        }
        ids.insert(r.unique_id().to_string());
        let mut rec = rule_record(code, &r);
        for (k, v) in r.props().iter().filter(|(k, v)| !ours(k) && !ascii(v) && !k.starts_with("%UTF8%")) {
            set_text(&mut rec, k, v);
        }
        doc.rules_mut().push(rec);
        added += 1;
    }
    added
}

/// `reference` is the file with its nets already renamed, `renamed` what that does to a scope.
pub(super) fn write_rules(board: &Board, reference: &Board, renamed: impl Fn(&str) -> String, doc: &mut PcbDoc, file: &str, report: &mut Report) {
    // The reference has the file's rules first, in order.
    let n = doc.rules().len();
    let (was, fillers) = reference.rules.split_at(n.min(reference.rules.len()));
    let profiles = doc.board().map(crate::impedance::read_profiles).unwrap_or_default();
    let checked = checked_kinds(doc);
    // Imports before revision 2 may lack a property of ours; that is not an edit.
    let first_import = board.imported < STACK_REV;
    let mut unwritten: Vec<(String, String)> = vec![];
    let pairs = pair_rules(&board.rules, was);
    let mut rules = board.rules.clone();
    restore_scopes(&mut rules, &pairs, was, board, &renamed);
    let existing = Existing { rules: &rules, pairs: &pairs, was, board, reference, profiles: &profiles, first_import };
    let changed = update_existing(doc, &existing, &mut unwritten);
    let kept: BTreeSet<usize> = pairs.iter().flatten().copied().collect();
    let removed: BTreeSet<usize> = (0..was.len()).filter(|k| !kept.contains(k)).collect();
    let gone = removed.len();
    if gone > 0 {
        super::remove_at(doc.rules_mut(), &removed);
        super::close_up(doc, "Rule", &removed);
    }
    let adding = Adding { rules: &rules, pairs: &pairs, fillers, checked: &checked, profiles: &profiles, file };
    let added = add_rules(doc, &adding, &mut unwritten);
    for (map, n) in [(&mut report.changed, changed), (&mut report.added, added), (&mut report.deleted, gone)] {
        if n > 0 {
            *map.entry("Rules6".into()).or_default() += n;
        }
    }
    report.lost(file, "the design rules", unwritten);
    waivers(board, file, report);
    missing_nets(doc, board, reference, file, report);
}

/// Warn that the violations accepted here stay here: Altium ties a waiver to objects by their
/// place in its file and to a portal account, which ours do not have.
pub(super) fn waivers(board: &Board, file: &str, report: &mut Report) {
    let n = board.options.as_ref().map_or(0, |o| o.waivers.len());
    if n > 0 {
        report.warnings.push(format!("{file}: {n} waived design rule violation(s) are not written: Altium's check lists them again, so waive them there"));
    }
}

fn has_net(b: &Board, net: &str) -> bool {
    b.nets.iter().any(|n| n.name.trim().eq_ignore_ascii_case(net))
}

/// Warn of each rule whose scope, as written to `doc`, names a net the board does not have: in a
/// scope that is new or edited, or a net the original had. What was already astray in the
/// original (`reference`) is no news.
pub(super) fn missing_nets(doc: &PcbDoc, board: &Board, reference: &Board, file: &str, report: &mut Report) {
    let was: BTreeSet<(&str, &str)> = reference.rules.iter().flat_map(|r| [(r.unique_id(), r.scope1()), (r.unique_id(), r.scope2())]).collect();
    for r in doc.rules() {
        let get = |k: &str| r.get(&format!("%UTF8%{k}")).or_else(|| r.get(k)).unwrap_or_default();
        let id = get("UNIQUEID");
        let mut nets = BTreeSet::new();
        for scope in [get("SCOPE1EXPRESSION"), get("SCOPE2EXPRESSION")] {
            let same = was.contains(&(id.as_str(), scope.trim_end_matches('\r')));
            nets.extend(nets_named(&scope).into_iter().filter(|n| !n.is_empty() && !has_net(board, n) && (!same || has_net(reference, n))));
        }
        for net in nets {
            report.warnings.push(format!("{file}: rule {} is for net {net}, which is not on the board: edit the rule's scope (Design > Rules)", get("NAME")));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Layer stack

/// Where a stack's layers are: copper in order, the plies in each gap below it, and the rest.
struct Layout {
    copper: Vec<usize>,
    gaps: Vec<Vec<usize>>,
    sides: Vec<usize>,
}

fn layout(ls: &[StackLayer]) -> Layout {
    let mut out = Layout { copper: vec![], gaps: vec![], sides: vec![] };
    for (i, l) in ls.iter().enumerate() {
        match l.kind {
            StackKind::Signal | StackKind::Plane => {
                out.copper.push(i);
                out.gaps.push(vec![]);
            }
            StackKind::Dielectric => match out.gaps.last_mut() {
                Some(g) => g.push(i),
                None => out.sides.push(i),
            },
            _ => out.sides.push(i),
        }
    }
    out
}

/// A Dk as Altium writes it, with more digits when three do not hold it.
pub(super) fn fmt_dk(v: f64) -> String {
    let s = format!("{v:.3}");
    if s.parse() == Ok(v) { s } else { v.to_string() }
}

pub(super) fn ply_code(p: Ply) -> u8 {
    match p {
        Ply::Core => CORE,
        Ply::Prepreg => PREPREG,
    }
}

pub(super) fn write_stack(board: &Board, doc: &mut PcbDoc, file: &str, report: &mut Report) {
    let cx = Ctx::new(file, doc, &board.layer_pairs);
    let read = stack_rows(doc, &cx);
    let (now, was) = (&board.stack.layers, &read.stack.layers);
    // A project from an older import has the stack as that import read it.
    let old = (board.imported < STACK_REV).then(|| stack_rev1(doc, &cx).layers);
    if now == was || old.as_ref() == Some(now) {
        return;
    }
    let (n, w, o) = (layout(now), layout(was), old.as_deref().map(layout));
    let mut lost: Vec<(String, String)> = vec![];
    // Now, as the file has it, and as the older import had it.
    let mut pairs: Vec<(&StackLayer, usize, Option<&StackLayer>)> = vec![];
    let older = |pick: &dyn Fn(&Layout) -> Option<usize>| o.as_ref().and_then(pick).and_then(|i| old.as_ref()?.get(i));
    for (k, (&a, &b)) in n.copper.iter().zip(&w.copper).enumerate() {
        pairs.push((&now[a], b, older(&|o| o.copper.get(k).copied())));
    }
    for (g, (a, b)) in n.gaps.iter().zip(&w.gaps).enumerate() {
        let one = older(&|o| o.gaps.get(g)?.first().copied());
        if a.len() == b.len() {
            pairs.extend(a.iter().zip(b).map(|(&a, &b)| (&now[a], b, one.filter(|_| w.gaps[g].len() == 1))));
        } else if !(a.len() == 1 && one == Some(&now[a[0]])) {
            lost.push((now[n.copper[g]].name.clone(), format!("{} dielectrics below it, where the file has {}", a.len(), b.len())));
        }
    }
    for &a in &n.sides {
        match w.sides.iter().find(|&&b| was[b].layer == now[a].layer) {
            Some(&b) => pairs.push((&now[a], b, older(&|o| o.sides.iter().copied().find(|&i| old.as_ref().is_some_and(|l| l[i].layer == now[a].layer))))),
            None => lost.push((now[a].name.clone(), "the added layer".into())),
        }
    }
    lost.extend(w.sides.iter().filter(|&&b| !n.sides.iter().any(|&a| now[a].layer == was[b].layer)).map(|&b| (was[b].name.clone(), "that it was removed".to_string())));

    let Some(rec) = doc.board().cloned() else { return };
    let mut out = rec.clone();
    for (l, b, old) in pairs {
        let was = &was[b];
        let row = read.rows[b].map(|r| &read.file.rows[r]);
        let copper = matches!(was.kind, StackKind::Signal | StackKind::Plane);
        let coated = was.kind == StackKind::SolderMask || was.kind == StackKind::Dielectric;
        // The keys a value goes to, none when the file has no place for it.
        let mut put = |what: &str, edited: bool, keys: Option<(&[String], &[String])>, value: Option<String>| {
            if !edited {
                return;
            }
            let ok = match (keys.filter(|k| !k.0.is_empty()), value) {
                (Some((keys, _)), Some(v)) => keys.iter().all(|k| set_text(&mut out, k, &v)),
                _ => false,
            };
            if !ok {
                lost.push((l.name.clone(), what.into()));
            } else if let Some((_, stale)) = keys.filter(|k| !k.1.is_empty()) {
                lost.push((l.name.clone(), format!("{what} in {}, which already differed from the rest of the file", stale.join(", "))));
            }
        };
        let units = nm_to_units(l.thickness);
        put("name", l.name != was.name && old.is_none_or(|o| o.name != l.name), row.filter(|_| copper || was.kind == StackKind::Dielectric).map(|r| r.name.places()), Some(l.name.clone()));
        put("thickness", units != nm_to_units(was.thickness) && old.is_none_or(|o| o.thickness != l.thickness), row.filter(|_| copper || coated).map(|r| r.thickness.places()), Some(mil(units)));
        put("material", l.material != was.material && old.is_none_or(|o| o.material != l.material), row.filter(|_| coated).map(|r| r.material.places()), Some(l.material.clone()));
        put("Dk", l.dielectric_constant != was.dielectric_constant && old.is_none_or(|o| o.dielectric_constant != l.dielectric_constant), row.filter(|_| coated).map(|r| r.constant.places()), l.dielectric_constant.map(fmt_dk));
        put("type (core or prepreg)", l.ply != was.ply && old.is_none_or(|o| o.ply != l.ply), row.filter(|_| was.kind == StackKind::Dielectric).map(|r| r.ply.places()), l.ply.map(|p| ply_code(p).to_string()));
        put("kind (signal or plane)", l.kind != was.kind, None, None);
    }
    // Several plies share one older height: it follows them where it was their total.
    let total = |l: &[StackLayer], g: &[usize]| g.iter().map(|&i| l[i].thickness).sum::<i64>();
    for (g, id) in cx.copper.iter().enumerate() {
        let (Some(a), Some(b)) = (n.gaps.get(g), w.gaps.get(g)) else { continue };
        let key = format!("LAYER{id}DIELHEIGHT");
        if a.len() == b.len() && b.len() > 1 && total(now, a) != total(was, b) && out.get(&key).and_then(|v| units::parse_length(&v)).is_some_and(|v| (v - nm_to_units(total(was, b))).abs() <= b.len() as i32) {
            set_text(&mut out, &key, &mil(nm_to_units(total(now, a))));
        }
    }
    if out != rec {
        doc.board_records_mut()[0] = out;
        *report.changed.entry("Board6".into()).or_default() += 1;
    }
    report.lost(file, "the layer stack (change these in Altium under Design > Layer Stack Manager)", lost);
}

/// Impedance profiles live with the Altium stack and are solved there.
pub(super) fn check_profiles(board: &Board, reference: &Board, file: &str, report: &mut Report) {
    let list = |b: &Board| b.impedance.iter().map(|p| (p.name.clone(), p.differential, p.target.to_bits())).collect::<Vec<_>>();
    if list(board) != list(reference) && !(board.imported < STACK_REV && board.impedance.is_empty()) {
        report.lost(file, "the impedance profiles (change these in Altium under Design > Layer Stack Manager > Impedance)", vec![("Impedance profiles".into(), "the changes to them".into())]);
    }
}

/// A new board record's solder mask keys, where the stack gives the mask.
pub(super) fn mask_keys(board: &Board, rec: &mut coppercraft_altium::pcb::PropRecord) {
    for (layer, p) in [(Layer::TopSolder, "TOP"), (Layer::BottomSolder, "BOTTOM")] {
        let Some(l) = board.stack.layers.iter().find(|l| l.layer == Some(layer) && l.kind == StackKind::SolderMask) else { continue };
        rec.set(&format!("{p}TYPE"), "3");
        if let Some(dk) = l.dielectric_constant {
            rec.set(&format!("{p}CONST"), &fmt_dk(dk));
        }
        rec.set(&format!("{p}HEIGHT"), &mil(nm_to_units(l.thickness)));
        set_text(rec, &format!("{p}MATERIAL"), &l.material);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::pcb::Net;

    #[test]
    fn a_net_gone_from_the_board_is_told_unless_the_original_lacked_it_too() {
        let mut rules: Vec<Rule> = ["Was", "Never", "Here"].iter().map(|n| Rule::new(RuleKind::Clearance, n, 1)).collect();
        for (i, r) in rules.iter_mut().enumerate() {
            r.set_unique_id(&format!("AAAAAAA{i}"));
            r.set_scope1(&format!("InNet('{}')", r.name().to_uppercase()));
        }
        let mut doc = PcbDoc::from_compound(Default::default());
        rules.iter().for_each(|r| doc.rules_mut().push(rule_record(0, r)));
        let board = |nets: &[&str]| Board { nets: nets.iter().map(|n| Net { name: n.to_string() }).collect(), rules: rules.clone(), ..Default::default() };
        let mut report = Report::default();
        missing_nets(&doc, &board(&["Here"]), &board(&["Was", "Here"]), "B.PcbDoc", &mut report);
        assert!(report.warnings.len() == 1 && report.warnings[0].contains("rule Was is for net WAS"), "{:?}", report.warnings);
    }
}
