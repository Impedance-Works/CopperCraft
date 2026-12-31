//! Object-level differences between two projects, matched by stable [`Id`]: what was added,
//! removed or changed, with a one-line summary a person can read ("R1 moved 2.0 mm") and the
//! ids the GUI needs to colour the objects on the canvas. Imported-file origins are ignored.

use coppercraft_model::geom::{Coord, Placement, Point};
use coppercraft_model::pcb::{self, Board, Layer};
use coppercraft_model::sch::{self, Sheet};
use coppercraft_model::{Id, Param, Project};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Removed,
    Changed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Change {
    pub change: ChangeKind,
    /// `component`, `track`, `via`, `wire`, `net_label`, `pour`, `net`, `sheet`, `board`...
    pub object: &'static str,
    /// Where it lives: `sheet`, `board` or `project`.
    pub on: &'static str,
    /// The sheet's or board's id (as in the newer project, or the older one if removed).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc: Option<Id>,
    /// The object's own id, for objects that have one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<Id>,
    pub summary: String,
    /// The object as a list names it: `R1`, `GND track on Top Layer`.
    pub name: String,
    /// What differs, with what it was and what it is now.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<Detail>,
}

/// One thing that differs in an object. An added object has only `to`, a removed one only `from`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Detail {
    /// `footprint`, `position`, `net`; empty when it is the object itself, or `to` says it all.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub what: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub from: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub to: String,
}

/// What differs in an object, as phrases for its summary and as [`Detail`]s.
#[derive(Default)]
struct Parts {
    say: Vec<String>,
    details: Vec<Detail>,
}

impl Parts {
    /// Something with nothing to show for before and after.
    fn push(&mut self, text: String) {
        self.tell(text.clone(), "", String::new(), text);
    }

    /// `text`, for `what` having gone `from` one thing `to` another.
    fn tell(&mut self, text: String, what: &str, from: String, to: String) {
        self.say.push(text);
        self.details.push(Detail { what: what.into(), from, to });
    }

    /// "net GND to VCC".
    fn turn(&mut self, what: &str, from: impl Into<String>, to: impl Into<String>) {
        let (from, to) = (from.into(), to.into());
        self.tell(format!("{what} {from} to {to}"), what, from, to);
    }

    fn params(&mut self, a: &[Param], b: &[Param], before: &str) {
        for (name, from, to) in params(a, b) {
            let text = match (&from, &to) {
                (Some(x), None) => format!("{name} removed (was {x})"),
                (None, Some(y)) => format!("{name} set to {y}"),
                (x, y) => format!("{name} {} to {}", x.as_deref().unwrap_or_default(), y.as_deref().unwrap_or_default()),
            };
            self.tell(format!("{before}{text}"), &name, from.unwrap_or_default(), to.unwrap_or_default());
        }
    }
}

impl Change {
    /// An added or removed object, and what it is.
    fn whole(change: ChangeKind, object: &'static str, name: impl Into<String>, is: String, summary: String) -> Change {
        let detail = match change {
            ChangeKind::Removed => Detail { from: is, ..Detail::default() },
            _ => Detail { to: is, ..Detail::default() },
        };
        let details = if detail == Detail::default() { vec![] } else { vec![detail] };
        Change { change, object, on: "project", doc: None, id: None, summary, name: name.into(), details }
    }

    /// An object that differs in `parts`. `label` starts the summary.
    fn edited(object: &'static str, name: impl Into<String>, label: &str, parts: Parts) -> Change {
        let summary = if parts.say.is_empty() { format!("{label} edited") } else { format!("{label} {}", parts.say.join(", ")) };
        Change { change: ChangeKind::Changed, object, on: "project", doc: None, id: None, summary, name: name.into(), details: parts.details }
    }

    fn renamed(object: &'static str, a: &str, b: &str) -> Change {
        let mut parts = Parts::default();
        parts.tell(format!("renamed from {a} to {b}"), "name", a.into(), b.into());
        Change::edited(object, b, object, parts)
    }

    fn at(self, on: &'static str, doc: Id, id: Option<Id>) -> Change {
        Change { on, doc: Some(doc), id, ..self }
    }
}

/// Everything that differs from `a` (older) to `b` (newer).
pub fn diff(a: &Project, b: &Project) -> Vec<Change> {
    use ChangeKind::*;
    let mut out = vec![];
    if a.name != b.name {
        out.push(Change::renamed("project", &a.name, &b.name));
    }
    for (name, from, to) in params(&a.params, &b.params) {
        let mut parts = Parts::default();
        parts.params(&one(&name, from), &one(&name, to), "");
        out.push(Change::edited("parameter", "project parameter", "project parameter", parts));
    }
    let named = |name: String, c, what| Change::whole(c, what, format!("{what} {name}"), String::new(), format!("{what} {name} {}", verb(c)));
    out.extend(by_name(&a.variants, &b.variants, |v| v.name.clone()).into_iter().map(|(name, c)| named(name, c, "variant")));
    out.extend(by_name(&a.libraries, &b.libraries, |l| l.name.clone()).into_iter().map(|(name, c)| named(name, c, "library")));
    for (id, (x, y)) in pair(&a.models, &b.models, |m| m.id) {
        let (m, c) = match (x, y) {
            (Some(m), None) => (m, Removed),
            (None, Some(m)) => (m, Added),
            (Some(x), Some(y)) if x.step != y.step || x.name != y.name => (y, Changed),
            _ => continue,
        };
        let name = format!("3D model {}", m.name);
        out.push(Change { id: Some(id), ..Change::whole(c, "model", &name, String::new(), format!("{name} {}", verb(c))) });
    }
    for (id, (x, y)) in pair(&a.sheets, &b.sheets, |s| s.id) {
        match (x, y) {
            (Some(s), None) => out.push(Change::whole(Removed, "sheet", &s.name, String::new(), format!("sheet {} removed", s.name)).at("sheet", id, None)),
            (None, Some(s)) => out.push(Change::whole(Added, "sheet", &s.name, String::new(), format!("sheet {} added", s.name)).at("sheet", id, None)),
            (Some(x), Some(y)) => sheet(x, y, &mut out),
            _ => {}
        }
    }
    for (id, (x, y)) in pair(&a.boards, &b.boards, |b| b.id) {
        match (x, y) {
            (Some(s), None) => out.push(Change::whole(Removed, "board", &s.name, String::new(), format!("board {} removed", s.name)).at("board", id, None)),
            (None, Some(s)) => out.push(Change::whole(Added, "board", &s.name, String::new(), format!("board {} added", s.name)).at("board", id, None)),
            (Some(x), Some(y)) => board(x, y, &mut out),
            _ => {}
        }
    }
    out
}

/// The parameter `name`, if it has a value.
fn one(name: &str, value: Option<String>) -> Vec<Param> {
    value.map(|v| Param { name: name.into(), value: v }).into_iter().collect()
}

fn verb(c: ChangeKind) -> &'static str {
    match c {
        ChangeKind::Added => "added",
        ChangeKind::Removed => "removed",
        ChangeKind::Changed => "changed",
    }
}

/// Match two lists by key, in key order.
fn pair<'a, T, K: Ord>(a: &'a [T], b: &'a [T], key: impl Fn(&T) -> K) -> BTreeMap<K, (Option<&'a T>, Option<&'a T>)> {
    let mut m: BTreeMap<K, (Option<&T>, Option<&T>)> = BTreeMap::new();
    for x in a {
        m.entry(key(x)).or_default().0 = Some(x);
    }
    for y in b {
        m.entry(key(y)).or_default().1 = Some(y);
    }
    m
}

/// Named things that were added, removed or changed.
fn by_name<'a, T: PartialEq>(a: &'a [T], b: &'a [T], name: impl Fn(&T) -> String) -> Vec<(String, ChangeKind)> {
    pair(a, b, name)
        .into_iter()
        .filter_map(|(n, (x, y))| match (x, y) {
            (Some(_), None) => Some((n, ChangeKind::Removed)),
            (None, Some(_)) => Some((n, ChangeKind::Added)),
            (Some(x), Some(y)) if x != y => Some((n, ChangeKind::Changed)),
            _ => None,
        })
        .collect()
}

/// Millimetres from nanometres, shortest form with at least one decimal: `2.0`, `0.25`.
pub(crate) fn mm(nm: f64) -> String {
    let s = format!("{:.4}", nm / 1e6);
    let s = s.trim_end_matches('0');
    if s.ends_with('.') { format!("{s}0") } else { s.to_string() }
}

fn dist(a: Point, b: Point) -> f64 {
    ((b.x - a.x) as f64).hypot((b.y - a.y) as f64)
}

/// A place in words: `(20.1, 14.0) mm`.
pub fn at(p: Point) -> String {
    format!("({}, {}) mm", mm(p.x as f64), mm(p.y as f64))
}

fn deg(a: f64) -> String {
    let s = format!("{a:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string() + "\u{b0}"
}

/// Each parameter that differs: its name, what it was and what it is.
fn params(a: &[Param], b: &[Param]) -> Vec<(String, Option<String>, Option<String>)> {
    let value = |p: Option<&Param>| p.map(|p| p.value.clone());
    pair(a, b, |p| p.name.clone()).into_iter().map(|(n, (x, y))| (n, value(x), value(y))).filter(|(_, x, y)| x != y).collect()
}

/// A board placement's numbers as shown (Altium's rotation on either side).
fn numbers(p: coppercraft_model::geom::BoardPlacement) -> Placement {
    Placement { at: p.at, rotation: p.rotation, mirror: p.mirror }
}

fn placement(a: &Placement, b: &Placement, flip: (&str, &str), parts: &mut Parts) {
    if a.at != b.at {
        parts.tell(format!("moved {} mm", mm(dist(a.at, b.at))), "position", at(a.at), at(b.at));
    }
    if a.rotation != b.rotation {
        let (from, to) = (deg(a.rotation), deg(b.rotation));
        parts.tell(format!("rotated {from} to {to}"), "rotation", from, to);
    }
    if a.mirror != b.mirror {
        parts.push((if b.mirror { flip.0 } else { flip.1 }).to_string());
    }
}

/// How a run of points changed: all moved by one offset, or reshaped.
fn points(a: &[Point], b: &[Point], parts: &mut Parts) {
    if a == b {
        return;
    }
    let d = a.first().zip(b.first()).map(|(p, q)| (q.x - p.x, q.y - p.y));
    match d {
        Some((dx, dy)) if a.len() == b.len() && a.iter().zip(b).all(|(p, q)| q.x - p.x == dx && q.y - p.y == dy) => {
            parts.tell(format!("moved {} mm", mm((dx as f64).hypot(dy as f64))), "position", at(a[0]), at(b[0]))
        }
        _ => parts.push("reshaped".into()),
    }
}

// ---------------------------------------------------------------- schematic

fn sheet(a: &Sheet, b: &Sheet, out: &mut Vec<Change>) {
    let mut parts = Parts::default();
    if a.name != b.name {
        parts.tell(format!("renamed from {} to {}", a.name, b.name), "name", a.name.clone(), b.name.clone());
    }
    if a.size != b.size {
        parts.push("resized".into());
    }
    parts.params(&a.params, &b.params, "parameter ");
    if !parts.say.is_empty() {
        out.push(Change::edited("sheet", &b.name, &format!("sheet {}", b.name), parts).at("sheet", b.id, None));
    }
    for (id, (x, y)) in pair(&a.items, &b.items, |i| i.id) {
        let whole = |c, it: &sch::Item, how: &str| Change::whole(c, sch_object(&it.kind), sch_label(&it.kind), sch_is(&it.kind), format!("{} {how} {}", sch_label(&it.kind), b.name));
        let change = match (x, y) {
            (Some(x), None) => whole(ChangeKind::Removed, x, "removed from"),
            (None, Some(y)) => whole(ChangeKind::Added, y, "added on"),
            (Some(x), Some(y)) if x.kind != y.kind => sch_changed(&x.kind, &y.kind),
            _ => continue,
        };
        out.push(change.at("sheet", b.id, Some(id)));
    }
}

/// What a schematic object is, for the ones that have more to say than their name.
fn sch_is(k: &sch::Kind) -> String {
    match k {
        sch::Kind::Component(c) => {
            is(&c.params, c.footprints.first().map_or("", String::as_str))
        }
        _ => String::new(),
    }
}

/// "100n, C_0402_1005Metric".
fn is(params: &[Param], footprint: &str) -> String {
    let value = ["Comment", "Value"].iter().find_map(|n| coppercraft_model::param(params, n).filter(|v| !v.is_empty())).unwrap_or_default();
    [value, footprint].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
}

/// What a schematic object is called in a [`Change`].
pub fn sch_object(k: &sch::Kind) -> &'static str {
    use sch::Kind::*;
    match k {
        Component(_) => "component",
        Wire { .. } => "wire",
        Bus { .. } => "bus",
        BusEntry { .. } => "bus_entry",
        Junction { .. } => "junction",
        NetLabel(_) => "net_label",
        PowerPort(_) => "power_port",
        Port(_) => "port",
        SheetSymbol(_) => "sheet_symbol",
        NoErc { .. } => "no_erc",
        Text(_) => "text",
        Shape(_) => "shape",
        HarnessConnector(_) => "harness_connector",
        SignalHarness { .. } => "signal_harness",
        TextFrame(f) if f.note => "note",
        TextFrame(_) => "text_frame",
        ParameterSet(_) => "parameter_set",
        Image(_) => "image",
        CompileMask { .. } => "compile_mask",
        Blanket(_) => "blanket",
    }
}

fn sch_label(k: &sch::Kind) -> String {
    use sch::Kind::*;
    match k {
        Component(c) => c.designator.clone(),
        Wire { points, .. } | Bus { points, .. } => format!("{} from {}", sch_object(k), points.first().map(|p| at(*p)).unwrap_or_default()),
        BusEntry { a, .. } => format!("bus entry at {}", at(*a)),
        Junction { at: p } => format!("junction at {}", at(*p)),
        NetLabel(l) => format!("net label {}", l.text),
        PowerPort(p) => format!("power port {}", p.net),
        Port(p) => format!("port {}", p.name),
        SheetSymbol(s) => format!("sheet symbol {}", s.name),
        NoErc { at: p, violation: None } => format!("no-ERC marker at {}", at(*p)),
        NoErc { at: p, violation: Some(rule) } => format!("no-ERC marker for {rule} at {}", at(*p)),
        Text(t) => format!("text \"{}\"", t.text),
        Shape(_) => "shape".into(),
        TextFrame(f) => format!("{} \"{}\"", if f.note { "note" } else { "text frame" }, f.text.lines().next().unwrap_or_default()),
        ParameterSet(p) => format!("parameter set {} at {}", p.name, at(p.at)),
        CompileMask { a, .. } => format!("compile mask at {}", at(*a)),
        Blanket(b) => format!("blanket {}", b.name),
        Image(m) => format!("image at {}", at(m.a)),
        HarnessConnector(c) => format!("harness connector {}", c.type_name),
        SignalHarness { name, points, .. } => if name.is_empty() { format!("signal harness from {}", points.first().map(|p| at(*p)).unwrap_or_default()) } else { format!("signal harness {name}") },
    }
}

fn sch_changed(a: &sch::Kind, b: &sch::Kind) -> Change {
    use sch::Kind::*;
    let object = sch_object(b);
    let mut parts = Parts::default();
    match (a, b) {
        (Component(x), Component(y)) => {
            if x.designator != y.designator {
                parts.tell(format!("renamed from {}", x.designator), "designator", x.designator.clone(), y.designator.clone());
            }
            placement(&x.placement, &y.placement, ("mirrored", "unmirrored"), &mut parts);
            if x.lib_ref != y.lib_ref {
                parts.turn("part", &x.lib_ref, &y.lib_ref);
            }
            if x.part != y.part {
                parts.turn("unit", x.part.to_string(), y.part.to_string());
            }
            if x.footprints != y.footprints {
                parts.turn("footprint", x.footprints.join("/"), y.footprints.join("/"));
            }
            if x.description != y.description {
                parts.tell("description changed".into(), "description", x.description.clone(), y.description.clone());
            }
            if x.symbol != y.symbol {
                parts.push("symbol changed".into());
            }
            parts.params(&x.params, &y.params, "");
            return Change::edited(object, &y.designator, &y.designator, parts);
        }
        (Wire { points: p, .. }, Wire { points: q, .. }) | (Bus { points: p, .. }, Bus { points: q, .. }) => points(p, q, &mut parts),
        (NetLabel(x), NetLabel(y)) => {
            if x.text != y.text {
                parts.tell(format!("renamed to {}", y.text), "name", x.text.clone(), y.text.clone());
                return Change::edited(object, sch_label(a), &sch_label(a), parts);
            }
            if x.justify != y.justify {
                parts.push("justification changed".into());
            }
            points(&[x.at], &[y.at], &mut parts);
        }
        (PowerPort(x), PowerPort(y)) => {
            if x.net != y.net {
                parts.turn("net", &x.net, &y.net);
            }
            points(&[x.at], &[y.at], &mut parts);
        }
        (Port(x), Port(y)) => {
            if x.name != y.name {
                parts.tell(format!("renamed to {}", y.name), "name", x.name.clone(), y.name.clone());
            }
            if x.text_color != y.text_color {
                parts.push("text colour changed".into());
            }
            points(&[x.at], &[y.at], &mut parts);
        }
        (Text(x), Text(y)) => {
            if x.text != y.text {
                parts.tell(format!("now \"{}\"", y.text), "text", x.text.clone(), y.text.clone());
            }
            points(&[x.at], &[y.at], &mut parts);
        }
        (Junction { at: p }, Junction { at: q }) => points(&[*p], &[*q], &mut parts),
        (NoErc { at: p, violation: old }, NoErc { at: q, violation: new }) => {
            points(&[*p], &[*q], &mut parts);
            if old != new {
                parts.push(format!("now waives {}", new.as_deref().unwrap_or("unconnected pins and single-pin nets")));
            }
        }
        _ => {}
    }
    Change::edited(object, sch_label(b), &sch_label(a), parts)
}

// ---------------------------------------------------------------- board

fn layer_name(board: &Board, l: Layer) -> String {
    if let Some(s) = board.stack.layers.iter().find(|s| s.layer == Some(l)) {
        return s.shown().to_string();
    }
    let n = board.stack.copper_count().max(2);
    match l {
        Layer::Copper(0) => "Top Layer".into(),
        Layer::Copper(k) if k as usize + 1 == n => "Bottom Layer".into(),
        Layer::Copper(k) => format!("Mid-Layer {k}"),
        Layer::Plane(k) => format!("Internal Plane {}", k + 1),
        Layer::Mechanical(k) => format!("Mechanical {k}"),
        Layer::TopOverlay | Layer::BottomOverlay => l.word(),
        other => {
            let s = format!("{other:?}");
            let mut out = String::new();
            for (i, c) in s.chars().enumerate() {
                if i > 0 && c.is_uppercase() {
                    out.push(' ');
                }
                out.push(c);
            }
            out
        }
    }
}

fn net(board: &Board, n: Option<pcb::NetId>) -> String {
    n.and_then(|n| board.net_name(n)).unwrap_or("no net").to_string()
}

/// Whether an object moved to another net. The same net renamed is not a move: the rename
/// is reported once, on the net.
fn net_moved(ba: &Board, a: Option<pcb::NetId>, bb: &Board, b: Option<pcb::NetId>) -> bool {
    a != b && net(ba, a) != net(bb, b)
}

/// `a` with its nets numbered as in `b`, those `b` does not have at the end, and the nets that `b`
/// has under another name (old to new). A net is known by its place in the list, which moves when
/// one before it is added or removed.
pub fn same_nets(a: &Board, b: &Board) -> (Board, BTreeMap<String, String>) {
    let mut renamed = super::nets::renames(a, b);
    // Copper that all left a net for a new one did not rename it when the net is still there.
    renamed.retain(|old, _| b.net(old).is_none());
    // One with nothing on it keeps its place when it is only renamed.
    if a.nets.len() == b.nets.len() {
        for (x, y) in a.nets.iter().zip(&b.nets).filter(|(x, y)| b.net(&x.name).is_none() && a.net(&y.name).is_none()) {
            if !renamed.contains_key(&x.name) && !renamed.values().any(|n| *n == y.name) {
                renamed.insert(x.name.clone(), y.name.clone());
            }
        }
    }
    let mut out = a.clone();
    out.nets.clone_from(&b.nets);
    let to: Vec<pcb::NetId> = a.nets.iter().map(|n| b.net(renamed.get(&n.name).unwrap_or(&n.name)).unwrap_or_else(|| {
        out.nets.push(n.clone());
        pcb::NetId(out.nets.len() as u32 - 1)
    })).collect();
    out.each_net(|n| *n = n.map(|n| to.get(n.0 as usize).copied().unwrap_or(n)));
    // What was on a renamed net is told of by the name it had.
    for (n, to) in a.nets.iter().zip(&to) {
        out.nets[to.0 as usize].name.clone_from(&n.name);
    }
    (out, renamed)
}

fn board(a: &Board, b: &Board, out: &mut Vec<Change>) {
    use ChangeKind::*;
    let mut push = |c: Change, id: Option<Id>| out.push(c.at("board", b.id, id));
    let named = |c, object, name: String| Change::whole(c, object, &name, String::new(), format!("{name} {}", verb(c)));
    if a.name != b.name {
        push(Change::renamed("board", &a.name, &b.name), None);
    }
    if a.stack != b.stack {
        push(named(Changed, "stack", format!("layer stack of {}", b.name)), None);
    }
    if a.outline != b.outline {
        push(named(Changed, "outline", format!("board outline of {}", b.name)), None);
    }
    if a.cutouts != b.cutouts {
        push(named(Changed, "cutout", format!("board cutouts of {}", b.name)), None);
    }
    let shared;
    let a = if a.nets.iter().map(|n| &n.name).eq(b.nets.iter().map(|n| &n.name)) { a } else {
        let (same, renamed) = same_nets(a, b);
        for (x, y) in &renamed {
            let mut parts = Parts::default();
            parts.tell(format!("renamed to {y}"), "name", x.clone(), y.clone());
            push(Change::edited("net", format!("net {y}"), &format!("net {x}"), parts), None);
        }
        for x in same.nets.iter().skip(b.nets.len()) {
            push(named(Removed, "net", format!("net {}", x.name)), None);
        }
        for y in b.nets.iter().filter(|y| a.net(&y.name).is_none() && !renamed.values().any(|n| *n == y.name)) {
            push(named(Added, "net", format!("net {}", y.name)), None);
        }
        shared = same;
        &shared
    };
    let classes = [
        ("net", by_name(&a.classes, &b.classes, |c| c.name.clone())),
        ("component", by_name(&a.component_classes, &b.component_classes, |c| c.name.clone())),
        ("differential pair", by_name(&a.pair_classes, &b.pair_classes, |c| c.name.clone())),
        ("pad", by_name(&a.pad_classes, &b.pad_classes, |c| c.name.clone())),
        ("polygon", by_name(&a.polygon_classes, &b.polygon_classes, |c| c.name.clone())),
    ];
    for (kind, changed) in classes {
        for (name, c) in changed {
            push(named(c, "class", format!("{kind} class {name}")), None);
        }
    }
    for (name, c) in by_name(&a.rules, &b.rules, |r| r.name().to_string()) {
        push(named(c, "rule", format!("rule {name}")), None);
    }
    for (id, (x, y)) in pair(&a.components, &b.components, |c| c.id) {
        match (x, y) {
            (Some(x), None) => push(Change::whole(Removed, "component", &x.designator, is(&x.params, &x.footprint.name), format!("{} removed from the board", x.designator)), Some(id)),
            (None, Some(y)) => push(Change::whole(Added, "component", &y.designator, is(&y.params, &y.footprint.name), format!("{} added to the board at {}", y.designator, at(y.placement.at))), Some(id)),
            (Some(x), Some(y)) => {
                if let Some(c) = component(a, x, b, y) {
                    push(c, Some(id));
                }
            }
            _ => {}
        }
    }
    for (id, (x, y)) in pair(&a.items, &b.items, |i| i.id) {
        match (x, y) {
            (Some(x), None) => push(named(Removed, pcb_object(&x.kind), pcb_label(a, x)), Some(id)),
            (None, Some(y)) => push(named(Added, pcb_object(&y.kind), pcb_label(b, y)), Some(id)),
            (Some(x), Some(y)) if x.kind != y.kind || net_moved(a, x.net, b, y.net) => {
                push(pcb_changed(a, x, b, y), Some(id))
            }
            _ => {}
        }
    }
}

/// What differs in a component that both boards have.
fn component(a: &Board, x: &pcb::Component, b: &Board, y: &pcb::Component) -> Option<Change> {
    let mut parts = Parts::default();
    if x.designator != y.designator {
        parts.tell(format!("renamed from {}", x.designator), "designator", x.designator.clone(), y.designator.clone());
    }
    placement(&numbers(x.placement), &numbers(y.placement), ("flipped to the bottom", "flipped to the top"), &mut parts);
    if x.footprint.name != y.footprint.name {
        parts.turn("footprint", &x.footprint.name, &y.footprint.name);
    } else if x.footprint != y.footprint {
        let (fx, fy) = (&x.footprint.items, &y.footprint.items);
        let nets: Vec<Detail> = if fx.len() == fy.len() { fx.iter().zip(fy).filter(|(p, q)| net_moved(a, p.net, b, q.net)).map(|(p, q)| pad_net(net(a, p.net), net(b, q.net), &q.kind)).collect() } else { vec![] };
        let same = fx.len() == fy.len() && fx.iter().zip(fy).all(|(p, q)| p.kind == q.kind || alike(&p.kind, &q.kind)) && x.footprint.bodies == y.footprint.bodies && x.footprint.description == y.footprint.description;
        if !nets.is_empty() {
            parts.say.push("pad nets changed".into());
            parts.details.extend(nets);
        }
        if !same {
            parts.push("footprint edited".into());
        }
    }
    if x.locked != y.locked {
        parts.push((if y.locked { "locked" } else { "unlocked" }).into());
    }
    parts.params(&x.params, &y.params, "");
    (!parts.say.is_empty() || x.unique_id != y.unique_id).then(|| Change::edited("component", &y.designator, &y.designator, parts))
}

/// A pad on another net: `pad 1 net`.
fn pad_net(from: String, to: String, k: &pcb::Kind) -> Detail {
    let pad = if let pcb::Kind::Pad(p) = k { p.name.as_str() } else { "copper" };
    Detail { what: format!("pad {pad} net"), from, to }
}

/// What a board object is called in a [`Change`].
pub fn pcb_object(k: &pcb::Kind) -> &'static str {
    use pcb::Kind::*;
    match k {
        Track { .. } => "track",
        Arc { .. } => "arc",
        Via(_) => "via",
        Pad(_) => "pad",
        Fill { .. } => "fill",
        Region { .. } => "region",
        Text(_) => "text",
        Pour(_) => "pour",
        Dimension(_) => "dimension",
    }
}

/// The same but for places a nanometre or two apart, which is no edit: Altium counts in 2.54 nm, so
/// a part that only moved there comes back with its pads rounded another way.
pub fn alike(a: &pcb::Kind, b: &pcb::Kind) -> bool {
    use serde_json::Value;
    fn near(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| match (k.as_str(), v.as_i64(), w.as_i64()) {
                ("x" | "y", Some(v), Some(w)) => v.abs_diff(w) <= 2,
                _ => near(v, w),
            })),
            (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(v, w)| near(v, w)),
            _ => a == b,
        }
    }
    matches!((serde_json::to_value(a), serde_json::to_value(b)), (Ok(a), Ok(b)) if near(&a, &b))
}

fn pcb_label(board: &Board, it: &pcb::Item) -> String {
    use pcb::Kind::*;
    let n = if it.net.is_some() { format!("{} ", net(board, it.net)) } else { String::new() };
    match &it.kind {
        Track { layer, .. } => format!("{n}track on {}", layer_name(board, *layer)),
        Arc { layer, .. } => format!("{n}arc on {}", layer_name(board, *layer)),
        Via(v) => format!("{n}via at {}", at(v.at)),
        Pad(p) => format!("pad {} at {}", p.name, at(p.at)),
        Fill { layer, .. } => format!("fill on {}", layer_name(board, *layer)),
        Region { layer, .. } => format!("region on {}", layer_name(board, *layer)),
        Text(t) => format!("text \"{}\" on {}", t.text, layer_name(board, t.layer)),
        Pour(p) => format!("pour {} on {}", if p.name.is_empty() { net(board, p.net.or(it.net)) } else { p.name.clone() }, layer_name(board, p.layer)),
        Dimension(_) => format!("{n}dimension"),
    }
}

fn width(a: Coord, b: Coord, parts: &mut Parts) {
    if a != b {
        let (from, to) = (mm(a as f64), mm(b as f64));
        parts.tell(format!("width {from} to {to} mm"), "width", format!("{from} mm"), format!("{to} mm"));
    }
}

fn layer(ba: &Board, a: Layer, bb: &Board, b: Layer, parts: &mut Parts) {
    if a != b {
        let (from, to) = (layer_name(ba, a), layer_name(bb, b));
        parts.tell(format!("moved to {to} from {from}"), "layer", from, to);
    }
}

fn pcb_changed(ba: &Board, x: &pcb::Item, bb: &Board, y: &pcb::Item) -> Change {
    use pcb::Kind::*;
    let mut parts = Parts::default();
    let (na, nb) = (net(ba, x.net), net(bb, y.net));
    if net_moved(ba, x.net, bb, y.net) {
        parts.turn("net", na, nb);
    }
    match (&x.kind, &y.kind) {
        (Track { layer: la, a: a1, b: b1, width: wa }, Track { layer: lb, a: a2, b: b2, width: wb }) => {
            layer(ba, *la, bb, *lb, &mut parts);
            width(*wa, *wb, &mut parts);
            points(&[*a1, *b1], &[*a2, *b2], &mut parts);
        }
        (Arc { layer: la, arc: aa, width: wa }, Arc { layer: lb, arc: ab, width: wb }) => {
            layer(ba, *la, bb, *lb, &mut parts);
            width(*wa, *wb, &mut parts);
            if aa != ab {
                parts.push("reshaped".into());
            }
        }
        (Via(p), Via(q)) => {
            points(&[p.at], &[q.at], &mut parts);
            if p.diameter != q.diameter || p.hole != q.hole {
                let size = |v: &pcb::Via| format!("{}/{}", mm(v.diameter as f64), mm(v.hole as f64));
                let (from, to) = (size(p), size(q));
                parts.tell(format!("size {from} to {to} mm"), "size", format!("{from} mm"), format!("{to} mm"));
            }
            if (p.from, p.to) != (q.from, q.to) {
                let span = |b: &Board, v: &pcb::Via| format!("{} to {}", layer_name(b, v.from), layer_name(b, v.to));
                parts.tell(format!("now spans {}", span(bb, q)), "layers", span(ba, p), span(bb, q));
            }
        }
        (Pad(p), Pad(q)) => {
            points(&[p.at], &[q.at], &mut parts);
            if p.size != q.size || p.shape != q.shape {
                parts.push("resized".into());
            }
        }
        (Pour(p), Pour(q)) => {
            layer(ba, p.layer, bb, q.layer, &mut parts);
            let (pn, qn) = (net(ba, p.net), net(bb, q.net));
            if net_moved(ba, p.net, bb, q.net) && !net_moved(ba, x.net, bb, y.net) {
                parts.turn("net", pn, qn);
            }
            if p.outline != q.outline {
                parts.push("outline changed".into());
            }
            if p.order != q.order {
                parts.turn("pour order", p.order.to_string(), q.order.to_string());
            }
            if p.settings != q.settings || p.remove_islands != q.remove_islands {
                parts.push("settings changed".into());
            }
            if parts.say.is_empty() && p.fill != q.fill {
                parts.push("repoured".into());
            }
        }
        (Text(p), Text(q)) => {
            if p.text != q.text {
                parts.tell(format!("now \"{}\"", q.text), "text", p.text.clone(), q.text.clone());
            }
            points(&[p.at], &[q.at], &mut parts);
        }
        (Fill { a: a1, b: b1, angle: r1, .. }, Fill { a: a2, b: b2, angle: r2, .. }) => {
            points(&[*a1, *b1], &[*a2, *b2], &mut parts);
            if r1 != r2 {
                let (from, to) = (deg(*r1), deg(*r2));
                parts.tell(format!("rotated {from} to {to}"), "rotation", from, to);
            }
        }
        _ => {}
    }
    Change::edited(pcb_object(&y.kind), pcb_label(bb, y), &pcb_label(ba, x), parts)
}
