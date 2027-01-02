//! The one bill of materials row builder. Every BOM, pick and place file and assembly drawing
//! takes its parts from here: the board says which are placed, the schematic says what they are,
//! and what the two (or the variant) do not agree on is a [`Finding`].

use crate::{Error, Result};
use coppercraft_connect::channels::{self, Design};
use coppercraft_connect::variants::{Index, unkeyed};
use coppercraft_model::order::{fill_order, order_field};
use coppercraft_model::pcb::{self, Board};
use coppercraft_model::{ORDER_FIELDS, Param, Project, StoredVariant, Variant, designator_key, panel, param, params, sch};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// The parameters that leave a part out of the build.
const DNP: [&str; 2] = ["DNP", "Do Not Populate"];

fn yes(v: &str) -> bool {
    matches!(v.trim().to_ascii_lowercase().as_str(), "yes" | "true" | "1" | "dnp")
}

/// A DNP (do not populate) parameter set to yes, true or 1 leaves the part out of the build files.
pub fn is_dnp(params: &[Param]) -> bool {
    DNP.iter().any(|n| param(params, n).is_some_and(yes))
}

/// One part of the bill, with the variant's overrides applied.
pub struct Line {
    /// What the board calls it (the schematic, with no board).
    pub designator: String,
    /// What it is and how to order it: [`built_params`].
    pub params: Vec<Param>,
    pub footprint: String,
    pub description: String,
    /// False for a part the variant or a DNP parameter leaves off.
    pub fitted: bool,
    /// False for a part whose Type keeps it out of the BOM, such as Standard (No BOM).
    pub in_bom: bool,
    /// This part's place in `board.components`; None for a part only on the schematic (a Mechanical
    /// part that is not on the board). Designators can repeat.
    pub index: Option<usize>,
    /// The part as the base design has it, when the variant changes its parameters.
    pub base: Option<Box<Line>>,
}

/// Something about the bill that would build the wrong board. An error stops an export until it is
/// made right or the export is asked for anyway.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Finding {
    pub kind: &'static str,
    /// `error` or `warning`.
    pub severity: &'static str,
    pub title: String,
    /// The designators it is about.
    pub parts: Vec<String>,
    /// One line for each difference; none when the title says it all.
    pub details: Vec<String>,
    pub fix: String,
}

impl Finding {
    pub fn is_error(&self) -> bool {
        self.severity == "error"
    }

    /// The whole of it as one warning.
    pub fn text(&self) -> String {
        let (list, sep) = if self.details.is_empty() { (&self.parts, ", ") } else { (&self.details, "; ") };
        format!("{}: {}. {}", self.title, listed(list, sep), self.fix)
    }
}

/// Up to ten of `list` joined by `sep`, then how many more there are.
pub(crate) fn listed(list: &[String], sep: &str) -> String {
    let said = list.iter().take(10).cloned().collect::<Vec<_>>().join(sep);
    let more = list.len().saturating_sub(10);
    if more > 0 { format!("{said}; and {more} more") } else { said }
}

/// Collects one kind of finding, which is only one when it found something.
#[derive(Default)]
struct Found {
    parts: Vec<String>,
    details: Vec<String>,
}

impl Found {
    fn add(&mut self, designator: &str, detail: String) {
        if self.parts.last().is_none_or(|d| d != designator) {
            self.parts.push(designator.to_string());
        }
        self.details.push(detail);
    }

    fn done(self, kind: &'static str, severity: &'static str, title: &str, fix: &str) -> Option<Finding> {
        (!self.parts.is_empty()).then(|| Finding { kind, severity, title: title.into(), parts: self.parts, details: self.details, fix: fix.into() })
    }
}

/// With no Value, the Comment is the value, `=Name` followed; one that leads nowhere is none.
fn value_from_comment(params: &mut Vec<Param>, sch: Option<&sch::Component>) {
    if param(params, "Value").is_some_and(|v| !v.trim().is_empty()) {
        return;
    }
    if let Some(value) = shown_comment(params, sch) {
        match params.iter_mut().find(|p| p.name.eq_ignore_ascii_case("Value")) {
            Some(p) => p.value = value,
            None => params.push(Param { name: "Value".into(), value }),
        }
    }
}

/// The Comment with `=Name` followed, unless it is empty or leads nowhere.
fn shown_comment(all: &[Param], sch: Option<&sch::Component>) -> Option<String> {
    param(all, "Comment")?;
    let comment = match sch {
        Some(k) => params::comment_with_params(k, all),
        None => param(all, "Comment").and_then(|c| params::reference_name(c).map_or(Some(c), |n| param(all, n))).map(str::to_string),
    };
    comment.filter(|c| !c.trim().is_empty() && c != "*" && params::reference_name(c).is_none())
}

/// The parameters every build file gives a part: its schematic part's, those only the board has (`own`),
/// then what the variant changes, with the order fields read under the names libraries give them.
/// The board's value never stands beside the schematic's. With no Value after that, its Comment is the
/// value. An alternate always has a value by then, so it never takes the original's Comment.
pub fn built_params(designator: &str, own: &[Param], sch: Option<&sch::Component>, variant: Option<&Variant>) -> Vec<Param> {
    built_params_with(designator, own, sch, variant, false)
}

/// [`built_params`] for a board part that stands for a schematic part with others: the board's own
/// parameters win, and the schematic part's DNP stays with the part it marks, not this one.
fn stand_in_params(designator: &str, own: &[Param], sch: &sch::Component, variant: Option<&Variant>) -> Vec<Param> {
    built_params_with(designator, own, Some(sch), variant, true)
}

fn built_params_with(designator: &str, own: &[Param], sch: Option<&sch::Component>, variant: Option<&Variant>, own_wins: bool) -> Vec<Param> {
    let mut all = match sch {
        None => own.to_vec(),
        Some(k) if own_wins => k.params.iter().filter(|p| !DNP.iter().any(|n| n.eq_ignore_ascii_case(&p.name))).cloned().collect(),
        Some(k) => k.params.clone(),
    };
    fill_order(&mut all);
    if own_wins && sch.is_some() {
        let mut mine = own.to_vec();
        fill_order(&mut mine);
        for p in &mine {
            match all.iter_mut().find(|q| q.name.eq_ignore_ascii_case(&p.name)) {
                Some(q) => q.value.clone_from(&p.value),
                None => all.push(p.clone()),
            }
        }
        fill_order(&mut all);
    } else if sch.is_some() {
        let is_value = |n: &str| ["Value", "Comment"].iter().any(|v| v.eq_ignore_ascii_case(n));
        let valued = ["Value", "Comment"].iter().any(|n| param(&all, n).is_some_and(|v| !v.trim().is_empty()));
        let before = all.len();
        for p in own {
            if param(&all, &p.name).is_none() && !(valued && is_value(&p.name)) {
                all.push(p.clone());
            }
        }
        if all.len() > before {
            fill_order(&mut all);
        }
    }
    // After the schematic's, so a `=Name` comment finds a parameter only the schematic part has.
    if let Some(v) = variant {
        v.apply(designator, &mut all);
    }
    value_from_comment(&mut all, sch);
    if param(&all, "Comment").is_some_and(|c| c.trim() == "*" || params::reference_name(c).is_some()) {
        let shown = shown_comment(&all, sch).unwrap_or_default();
        all.iter_mut().filter(|p| p.name.eq_ignore_ascii_case("Comment")).for_each(|p| p.value.clone_from(&shown));
    }
    all
}

/// What Update PCB would change of a board part's value, order fields and DNP: the name, what the
/// board has and what the schematic has. A field the board lacks is not one: the BOM takes the
/// schematic's. Nor is DNP spelt another way, with the part fitted or left off as before.
pub fn behind(own: &[Param], sch: &sch::Component) -> Vec<(&'static str, String, String)> {
    // Only these few can differ in what is asked here, and a part can have dozens.
    let shown: Vec<&str> = [own, sch.params.as_slice()].into_iter().filter_map(|all| params::reference_name(param(all, "Comment")?)).collect();
    let asked = |p: &&Param| order_field(&p.name).is_some() || ["Value", "Comment"].iter().chain(&DNP).chain(&shown).any(|n| n.eq_ignore_ascii_case(&p.name));
    if sch.params.iter().all(|p| p.name.starts_with('_') || param(own, &p.name) == Some(p.value.as_str()) || !asked(&p)) {
        return vec![];
    }
    let mut now: Vec<Param> = own.iter().filter(asked).cloned().collect();
    let theirs: Vec<Param> = sch.params.iter().filter(asked).cloned().collect();
    let mut then = now.clone();
    params::follow(&theirs, &mut then);
    let mut out = vec![];
    if param(&now, "Value").is_some() || param(&then, "Value").is_none_or(|v| v.trim().is_empty()) {
        let value = |p: &[Param]| param(p, "Value").filter(|v| !v.trim().is_empty()).map(str::to_string).or_else(|| shown_comment(p, Some(sch))).unwrap_or_default();
        out.push(("Value", value(&now), value(&then)));
    } else if let (Some(a), Some(b)) = (shown_comment(&now, Some(sch)), shown_comment(&then, Some(sch))) {
        out.push(("Value", a, b));
    }
    fill_order(&mut now);
    fill_order(&mut then);
    let refit = is_dnp(&now) != is_dnp(&then);
    for name in ORDER_FIELDS.into_iter().chain(DNP.into_iter().filter(|_| refit)) {
        if let (Some(a), Some(b)) = (param(&now, name), param(&then, name)) && (ORDER_FIELDS.contains(&name) || yes(a) != yes(b)) {
            out.push((name, a.to_string(), b.to_string()));
        }
    }
    out.retain(|(_, a, b)| a != b);
    out
}

/// The order fields and DNP that `own`, the board's, says and the schematic part does not: deleted
/// there rather than emptied, or only ever on the board. The BOM uses them.
pub fn only_on_board(own: &[Param], sch: &sch::Component) -> Vec<(String, String)> {
    let mut out = vec![];
    for p in own {
        let field = ORDER_FIELDS.iter().find(|f| f.eq_ignore_ascii_case(&p.name));
        let dnp = DNP.iter().any(|n| n.eq_ignore_ascii_case(&p.name)) && yes(&p.value);
        if field.is_none() && !dnp || p.value.trim().is_empty() || param(&sch.params, &p.name).is_some() {
            continue;
        }
        // One the schematic part has under another name is not the BOM's.
        let theirs = || sch.params.iter().any(|q| order_field(&q.name).is_some_and(|(f, s)| field == Some(&f) && s != coppercraft_model::order::Source::Other) && !q.value.trim().is_empty());
        if dnp || !theirs() {
            out.push((p.name.clone(), p.value.clone()));
        }
    }
    out
}

/// What [`only_on_board`] fields are called and how they are cleared.
pub const ONLY_ON_BOARD: (&str, &str) = ("Only on the board, and this BOM uses it", "Set the parameter on the schematic part (sch.set_param, empty to clear it), then run Update PCB (pcb.update_from_schematic)");

/// The schematic parts, found by the board part that is each.
pub struct Parts<'a> {
    by_name: HashMap<&'a str, &'a sch::Component>,
    /// Parts that share a designator, which only their key tells apart.
    by_key: HashMap<String, &'a sch::Component>,
    /// Schematic parts that several board parts share one unique id for.
    shared_uid: HashMap<&'a str, &'a sch::Component>,
    index: &'a Index,
    /// The names of those a board part says it is by key.
    taken: HashSet<&'a str>,
    /// The parts, by name, that the board only has copies of (`R1_2` when it has `R1_2_1`).
    copied: HashSet<&'a str>,
}

impl<'a> Parts<'a> {
    /// `design` is [`channels::parts`] of the project, `index` its index.
    pub fn new(design: &'a Design, index: &'a Index, board: Option<&'a Board>) -> Parts<'a> {
        let mut by_name = HashMap::new();
        for (_, k) in design.project.sch_components() {
            by_name.entry(k.designator.as_str()).or_insert(k);
        }
        let mut by_key = HashMap::new();
        for (sheet, i) in design.project.sheets.iter().zip(&design.instances).filter(|_| index.any_shared()) {
            for item in &sheet.items {
                if let sch::Kind::Component(k) = &item.kind && index.is_shared(&k.designator) {
                    by_key.insert(i.key(item.id), k);
                }
            }
        }
        let mut uid_count: HashMap<&str, usize> = HashMap::new();
        for c in board.iter().flat_map(|b| &b.components).filter(|c| !c.unique_id.is_empty()) {
            *uid_count.entry(c.unique_id.as_str()).or_default() += 1;
        }
        let shared_uid = if uid_count.values().any(|n| *n > 1) {
            let mut found = HashMap::new();
            for (_, k) in design.project.sch_components() {
                if !k.unique_id.is_empty() && uid_count.get(k.unique_id.as_str()).copied().unwrap_or(0) > 1 {
                    found.entry(k.unique_id.as_str()).or_insert(k);
                }
            }
            found
        } else {
            HashMap::new()
        };
        let taken = board.iter().flat_map(|b| &b.components).filter_map(|c| index.name_of(&c.part)).collect();
        let on_board = || board.iter().flat_map(|b| &b.components).map(|c| c.designator.as_str());
        let mut copied: HashSet<&str> = on_board().filter_map(panel::base_designator).collect();
        // `R1_2` is on a panel as a copy of R1; beside R1 itself it is a part of that name.
        let names: HashSet<&str> = if copied.is_empty() { HashSet::new() } else { on_board().collect() };
        copied.retain(|d| panel::base_designator(d).is_some_and(|base| !names.contains(base)));
        Parts { by_name, by_key, shared_uid, index, taken, copied }
    }

    /// The schematic part of board part `c`: the one it says it is, whatever that is called now,
    /// else the one of its name. A panel copy (`R1_3`) takes the one of the board it came from.
    pub fn of(&self, c: &pcb::Component) -> Option<&'a sch::Component> {
        if let Some(k) = self.by_key.get(&c.part).or_else(|| self.index.name_of(&c.part).and_then(|d| self.by_name.get(d))).or_else(|| self.shared_uid.get(c.unique_id.as_str())) {
            return Some(k);
        }
        // One that was a part now gone is not another that took its name.
        let free = |d: &str| c.part.is_empty() || !self.taken.contains(d);
        let get = |d: &str| self.by_name.get(d).copied().filter(|_| free(d));
        let base = || get(panel::base_designator(&c.designator)?);
        // The part of its very name, unless that is on the panel as `R1_2_1` and this is R1's copy.
        if self.copied.contains(c.designator.as_str()) { base().or_else(|| get(&c.designator)) } else { get(&c.designator).or_else(base) }
    }
}

/// The variant called `name`; none is the base design. One that is gone is refused, never built as
/// the base design.
pub(crate) fn variant_named<'a>(project: &'a Project, name: Option<&str>) -> Result<Option<&'a StoredVariant>> {
    let Some(name) = name.filter(|n| !n.is_empty()) else { return Ok(None) };
    project.variants.iter().find(|v| v.name == name).map(Some).ok_or_else(|| Error::NoVariant(name.into(), if project.variants.is_empty() { "the project has no variants".into() } else { format!("the variants are {}", project.variants.iter().map(|v| v.name.as_str()).collect::<Vec<_>>().join(", ")) }))
}

/// The parts of a board, or of the schematic of a project without one, as one variant builds them.
pub struct Rows {
    /// Every part in designator order, the ones left off too.
    pub lines: Vec<Line>,
    /// What does not agree.
    pub findings: Vec<Finding>,
    /// The variant, by the designators of the board.
    pub variant: Option<Variant>,
    pub(crate) warnings: Vec<String>,
}

impl Rows {
    pub fn build(project: &Project, board: Option<&Board>, variant: Option<&str>) -> Result<Rows> {
        let def = variant_named(project, variant)?;
        // Every channel of a repeated sheet has its own parts.
        let design = channels::parts(project);
        let index = Index::new(&design);
        let mut warnings = vec![];
        if let (Some(def), Some(board)) = (def.filter(|d| !d.not_fitted.is_empty() || !d.overrides.is_empty()), board) {
            let unkeyed = unkeyed(&index, std::slice::from_ref(def), board);
            if !unkeyed.is_empty() {
                warnings.push(format!("variant {} applies to none of {}: the board does not say which schematic part it is, so run Update PCB", def.name, unkeyed.join(", ")));
            }
        }
        let variant = def.map(|d| index.view(&design.project, d, board));
        let parts = Parts::new(&design, &index, board);
        let mut rows = Rows { lines: vec![], findings: vec![], variant, warnings };
        match board {
            Some(board) => rows.of_board(&design.project, board, &parts, def),
            None => rows.of_sheets(&design.project),
        }
        rows.lines.sort_by_cached_key(|l| designator_key(&l.designator));
        Ok(rows)
    }

    /// Add the line `make` gives for the variant, with the base design's when the variant changes it.
    fn push(&mut self, designator: &str, make: &dyn Fn(Option<&Variant>) -> Line) {
        self.lines.push(Self::line_in(self.variant.as_ref(), designator, make));
    }

    /// The line `make` gives for `variant`, with the base design's when the variant changes it.
    fn line_in(variant: Option<&Variant>, designator: &str, make: &dyn Fn(Option<&Variant>) -> Line) -> Line {
        let mut line = make(variant);
        if variant.is_some_and(|v| v.overrides.iter().any(|(d, _)| d == designator)) {
            line.base = Some(Box::new(make(None)));
        }
        line
    }

    /// A line from the schematic part `k` alone, as a project without a board builds every part.
    fn sheet_line(k: &sch::Component, var: Option<&Variant>, off: &HashSet<&str>) -> Line {
        let mut params = built_params(&k.designator, &k.params, Some(k), var);
        if param(&params, "Value").is_none() {
            params.push(Param { name: "Value".into(), value: k.lib_ref.clone() });
        }
        Line {
            designator: k.designator.clone(),
            fitted: !off.contains(k.designator.as_str()) && !is_dnp(&params),
            params,
            footprint: k.footprints.first().cloned().unwrap_or_default(),
            description: var.map_or(k.description.as_str(), |v| v.description(&k.designator, &k.description)).to_string(),
            in_bom: k.attrs.kind.in_bom(),
            index: None,
            base: None,
        }
    }

    /// A project without a board takes its bill from the schematic, one line per part.
    fn of_sheets(&mut self, project: &Project) {
        let left_off = self.variant.as_ref().map(|v| v.not_fitted.clone()).unwrap_or_default();
        let off: HashSet<&str> = left_off.iter().map(String::as_str).collect();
        let mut seen = HashSet::new();
        for (_, k) in project.sch_components() {
            if !seen.insert(k.designator.as_str()) {
                continue;
            }
            self.push(&k.designator, &|var| Self::sheet_line(k, var, &off));
        }
    }

    /// A part bought but kept off the board (Mechanical) still has a line in the bill.
    fn off_board_lines(&mut self, project: &Project, parts: &Parts, def: Option<&StoredVariant>, placed: &HashSet<&str>) {
        let mut extra: Vec<(&str, &sch::Component)> = parts.by_name.iter()
            .filter(|(d, k)| !placed.contains(**d) && k.attrs.kind.in_bom() && !k.attrs.kind.on_board())
            .map(|(d, k)| (*d, *k)).collect();
        if extra.is_empty() {
            return;
        }
        let sheet_variant = def.map(|d| parts.index.view(project, d, None));
        let left_off = sheet_variant.as_ref().map(|v| v.not_fitted.clone()).unwrap_or_default();
        let off: HashSet<&str> = left_off.iter().map(String::as_str).collect();
        extra.sort_by_cached_key(|(d, _)| designator_key(d));
        for (d, k) in extra {
            self.lines.push(Self::line_in(sheet_variant.as_ref(), d, &|var| Self::sheet_line(k, var, &off)));
        }
    }

    fn of_board(&mut self, project: &Project, board: &Board, parts: &Parts, def: Option<&StoredVariant>) {
        let left_off = self.variant.as_ref().map(|v| v.not_fitted.clone()).unwrap_or_default();
        let off: HashSet<&str> = left_off.iter().map(String::as_str).collect();
        let sheet_variant = def.map(|d| parts.index.view(project, d, None));
        let (mut differs, mut gone, mut never, mut only) = (Found::default(), Found::default(), Found::default(), Found::default());
        // The schematic parts that are placed, on this board or another.
        let mut placed: HashSet<&str> = project.boards.iter().flat_map(|b| &b.components).flat_map(|c| [Some(c.designator.as_str()), panel::base_designator(&c.designator)]).flatten().collect();
        // Board parts that share a schematic part: several connectors for a module that is one part
        // on the sheet. Panel copies share one too, and keep to their own rules.
        let shapes: Vec<Option<&sch::Component>> = board.components.iter().map(|c| parts.of(c)).collect();
        let mut groups: HashMap<usize, (usize, bool, bool, &sch::Component)> = HashMap::new();
        for (c, shape) in board.components.iter().zip(&shapes) {
            if let Some(k) = *shape {
                let e = groups.entry(std::ptr::from_ref(k).addr()).or_insert((0, false, false, k));
                e.0 += 1;
                e.1 |= panel::base_designator(&c.designator).is_some();
                e.2 |= c.designator == k.designator;
            }
        }
        let mut order: Vec<usize> = (0..board.components.len()).collect();
        order.sort_by_cached_key(|i| designator_key(&board.components[*i].designator));
        for index in order {
            let c = &board.components[index];
            let d = c.designator.as_str();
            let sch = shapes[index];
            let group = sch.map(|k| groups[&std::ptr::from_ref(k).addr()]);
            let stand_in = group.is_some_and(|(n, copy, _, _)| n > 1 && !copy);
            let extra = stand_in && sch.is_some_and(|k| c.designator != k.designator);
            let parent_off = extra && sch.is_some_and(|k| sheet_variant.as_ref().is_some_and(|v| v.not_fitted.contains(&k.designator)));
            match sch {
                Some(k) => {
                    let name = if panel::base_designator(d) == Some(k.designator.as_str()) { d } else { k.designator.as_str() };
                    if name != d || extra {
                        placed.insert(&k.designator);
                        if !extra {
                            differs.add(d, format!("{d} is called {} in the schematic", k.designator));
                        }
                    }
                    if !extra && parts.index.is_another(c) {
                        differs.add(d, format!("{d} on the board is not the {d} in the schematic, but another part that had its name (their Altium unique ids differ)"));
                    }
                    if !extra {
                        for (field, a, b) in behind(&c.params, k) {
                            let show = |v: &str| if v.is_empty() { "empty".to_string() } else { format!("`{v}`") };
                            differs.add(d, format!("{d} {field} is {} on the board but {} in the schematic", show(&a), show(&b)));
                        }
                        for (n, v) in only_on_board(&c.params, k) {
                            only.add(d, format!("{d}: {n} {v}"));
                        }
                    }
                }
                None if parts.by_name.is_empty() => {}
                // Drawings and mounting holes are on the board alone on purpose.
                None if c.kind().is_some_and(|k| !k.on_board()) => {}
                None if c.part.is_empty() => never.add(d, d.to_string()),
                None => gone.add(d, d.to_string()),
            }
            self.push(d, &|var| {
                let params = match (extra, sch) {
                    (true, Some(k)) => stand_in_params(d, &c.params, k, var),
                    _ => built_params(d, &c.params, sch, var),
                };
                let left_off = off.contains(d) && !parent_off;
                let fallback = sch.map_or("", |k| &k.description);
                let own = if extra { param(&c.params, "Description").filter(|v| !v.trim().is_empty()).unwrap_or(fallback) } else { fallback };
                Line {
                    designator: d.to_string(),
                    fitted: !left_off && !is_dnp(&params),
                    params,
                    footprint: c.footprint.name.clone(),
                    description: var.map_or(own, |v| v.description(d, own)).to_string(),
                    in_bom: if extra { c.kind().or(sch.map(|k| k.attrs.kind)).is_none_or(sch::PartType::in_bom) } else { sch.map(|k| k.attrs.kind).or(c.kind()).is_none_or(sch::PartType::in_bom) },
                    index: Some(index),
                    base: None,
                }
            });
        }
        let mut parents: Vec<&sch::Component> = groups.values().filter(|(n, copy, has_parent, _)| *n > 1 && !*copy && !*has_parent).map(|(_, _, _, k)| *k).collect();
        if !parents.is_empty() {
            parents.sort_by_cached_key(|k| designator_key(&k.designator));
            let sheet_off: HashSet<&str> = sheet_variant.as_ref().map(|v| v.not_fitted.iter().map(String::as_str).collect()).unwrap_or_default();
            for k in parents {
                self.lines.push(Self::line_in(sheet_variant.as_ref(), &k.designator, &|var| Self::sheet_line(k, var, &sheet_off)));
            }
        }
        self.off_board_lines(project, parts, def, &placed);
        const UPDATE: &str = "run Update PCB (pcb.update_from_schematic)";
        self.findings.extend([
            gone.done("not_in_schematic", "error", "Deleted from the schematic but still on the board, so this BOM still buys it", &format!("To take it off the board {UPDATE}; to keep it, put the part back in the schematic")),
            differs.done("board_differs", "warning", "Board does not match the schematic, and this BOM uses the schematic", &format!("To bring the board up to date {UPDATE}")),
            never.done("not_in_schematic", "warning", "On the board but not in the schematic", "This BOM lists it as the board has it: add it to the schematic, or run Update PCB (pcb.update_from_schematic) to take it off the board"),
            only.done("only_on_board", "warning", ONLY_ON_BOARD.0, ONLY_ON_BOARD.1),
        ].into_iter().flatten());
        // Parts that would be bought and fitted but are on no board, so a bill taken from the board
        // leaves them out: a part with no footprint (a symbol-only library part) never reaches it.
        // Mechanical parts are not missed: they have a line of their own above.
        let mut missing: Vec<&str> = parts.by_name.iter()
            .filter(|(d, k)| !d.ends_with('?') && !placed.contains(**d) && k.attrs.kind.in_bom() && k.attrs.kind.on_board() && !is_dnp(&k.params))
            .map(|(d, _)| *d).collect();
        if let Some(def) = def.filter(|_| !missing.is_empty()) {
            // By the schematic's names: the board may not have those of a new channel yet.
            let off = parts.index.view(project, def, None).not_fitted;
            missing.retain(|d| !off.iter().any(|o| o == d));
        }
        missing.sort_by_cached_key(|d| designator_key(d));
        self.findings.extend(Found { parts: missing.into_iter().map(str::to_string).collect(), details: vec![] }.done("not_on_board", "warning", "not in this bill, because not on the board",
            "A part with no footprint stays off the board (sch.tools.component_rule_check names them; give it a footprint, then pcb.update_from_schematic); set DNP to yes on a part that is not to be bought"));
    }

    /// The designators the variant or a DNP parameter leaves off, in designator order.
    pub fn not_fitted(&self) -> Vec<String> {
        self.lines.iter().filter(|l| !l.fitted).map(|l| l.designator.clone()).collect()
    }

    /// The lines of parts on the board, by their place in `board.components`.
    pub(crate) fn by_index(&self) -> Vec<&Line> {
        let mut all: Vec<&Line> = self.lines.iter().filter(|l| l.index.is_some()).collect();
        all.sort_by_key(|l| l.index);
        all
    }

    /// What the findings and the variant say, for a list of the parts bought (`bom`) or placed.
    pub(crate) fn say(&self, bom: bool, warnings: &mut Vec<String>) {
        let about = self.findings.iter().filter(|f| bom || f.kind != "not_on_board").map(Finding::text);
        for w in self.warnings.iter().cloned().chain(about) {
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
    }
}
