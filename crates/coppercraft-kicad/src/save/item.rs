//! One KiCad object and the pieces it is here: what was done to them, written into its node.

use super::board::{KEEPOUT_PERMISSIONS, keepout_forbids};
use super::merge::{merge, place, points_but, set_point, with, without};
use super::shift::{alike, moved};
use crate::sexpr::{Doc, Edits, Node, Ref, node};
use crate::util::{pts, uuid};
use coppercraft_model::Id;
use coppercraft_model::geom::Point;
use coppercraft_model::pcb::{Item, KeptOut, Kind, Layer, RegionKind, Text, TextFont};
use std::collections::{HashMap, HashSet};

/// A piece of a KiCad object as it was read, and as it is now.
pub(super) type Piece<'a> = (&'a Item, Option<&'a Item>);

/// The items of a board or a part as KiCad's nodes, as they were read and as they are `now`.
pub(super) trait Writer {
    fn nodes(&self, now: bool, it: &Item) -> Vec<Node>;
    /// The net of an item, and the layers it has no pad on.
    fn links(&self, now: bool, it: &Item) -> (String, Vec<coppercraft_model::pcb::Layer>);
    /// The copper kinds a rule area keeps out, when it is one.
    fn kept(&self, _now: bool, _it: &Item) -> Option<Vec<KeptOut>> {
        None
    }
    /// Whether the item is locked on the board.
    fn locked(&self, _now: bool, _it: &Item) -> bool {
        false
    }
    /// A point as the file has it.
    fn point(&self, p: Point) -> (f64, f64);
    /// How far a move of `d` is in the file, in nanometres. The corners of zones are the board's own.
    fn delta(&self, d: Point, zone: bool) -> (i64, i64);

    fn same(&self, was: &Item, now: &Item) -> bool {
        alike(&was.kind, &now.kind)
            && self.links(false, was) == self.links(true, now)
            && keepout_state(self, false, was) == keepout_state(self, true, now)
            && self.locked(false, was) == self.locked(true, now)
    }

    fn node(&self, now: bool, it: &Item) -> Option<Node> {
        let mut nodes = self.nodes(now, it);
        nodes.pop().filter(|_| nodes.is_empty())
    }
}

/// A thing of ours: the part it is in, where it is in one, and its id. The items of a part from a
/// library keep the ids they have there, which other things on the board can have too.
pub(super) type Own = (Option<Id>, Id);

/// A change refused because more than one object has its KiCad id and shape.
pub(super) struct Refused {
    pub within: Option<Id>,
    pub id: String,
    pub object: String,
}

/// What a save did to a file, for the check that follows it.
#[derive(Default)]
pub(super) struct Log {
    /// The part whose items are being written.
    pub within: Option<Id>,
    /// The changes not written because more than one object has the same KiCad id and shape.
    pub refused: Vec<Refused>,
    /// The KiCad ids in the file.
    pub uuids: HashSet<String>,
    /// The KiCad ids that things of ours were given, where they are not those they came with.
    pub placed: HashMap<Own, Vec<String>>,
    /// The KiCad ids that were taken out.
    pub gone: HashSet<String>,
    /// The KiCad ids of the objects that were changed.
    pub changed: HashSet<String>,
    /// The parts that have another place now, by their KiCad ids.
    pub moved: HashSet<String>,
    /// The lists of a part, and the words of its `(attr ..)`, that were changed, with the part's KiCad id.
    pub edited: HashSet<(String, String)>,
    /// The texts of the objects without an id that were taken out.
    pub loose: HashSet<String>,
    pub warnings: Vec<String>,
}

impl Log {
    /// An id for the `n`th node of the new thing `id`.
    pub fn new_uuid(&mut self, id: Id, n: usize) -> String {
        let new = (0..).map(|k| uuid(&format!("coppercraft/{}/{n}/{k}", id.0))).find(|u| !self.uuids.contains(u)).unwrap_or_default();
        self.uuids.insert(new.clone());
        self.place(id, new.clone());
        new
    }

    /// The thing `id` is the KiCad object `uuid`.
    pub fn place(&mut self, id: Id, uuid: String) {
        self.placed.entry((self.within, id)).or_default().push(uuid);
    }

    /// `n` with a KiCad id of its own that nothing here has to know.
    pub fn anonymous(&mut self, n: Node) -> Node {
        let new = (self.uuids.len()..).map(|k| uuid(&format!("coppercraft/{k}"))).find(|u| !self.uuids.contains(u)).unwrap_or_default();
        self.uuids.insert(new.clone());
        super::merge::identified(n, &new)
    }

    /// `n` with a KiCad id of its own, as the node of the new thing `id`.
    pub fn named(&mut self, n: Node, id: Id) -> Node {
        let k = self.placed.get(&(self.within, id)).map_or(0, Vec::len);
        let new = self.new_uuid(id, k);
        super::merge::identified(n, &new)
    }

    /// Note that a change to the KiCad object `id` is not written, as another has its place and shape.
    pub fn refuse(&mut self, id: &str, object: String) {
        let within = self.within;
        if !self.is_refused(within, id) {
            self.refused.push(Refused { within, id: id.to_string(), object });
        }
    }

    /// Whether a change to `id` in `within` is not written.
    pub fn is_refused(&self, within: Option<Id>, id: &str) -> bool {
        self.refused.iter().any(|r| r.within == within && r.id == id)
    }
}

/// The four permissions a KiCad keepout writes, in field order: tracks, vias, pads, copperpour.
fn keepout_fields(kept: &[KeptOut]) -> [bool; 4] {
    [
        kept.contains(&KeptOut::Track),
        kept.contains(&KeptOut::Via),
        kept.contains(&KeptOut::SmdPad) || kept.contains(&KeptOut::ThroughPad),
        kept.contains(&KeptOut::Copper),
    ]
}

/// The copper kinds `kept` keeps out, so that lists that say the same compare alike.
fn keepout_kinds(kept: &[KeptOut]) -> [bool; 5] {
    [KeptOut::Via, KeptOut::Track, KeptOut::Copper, KeptOut::SmdPad, KeptOut::ThroughPad].map(|k| kept.contains(&k))
}

/// The permissions of `it` as the four fields, when it is a rule area.
fn keepout_state<W: Writer + ?Sized>(w: &W, now: bool, it: &Item) -> Option<[bool; 4]> {
    w.kept(now, it).as_deref().map(keepout_fields)
}

/// Whether a rule area's permissions are the same as they were.
fn same_keepout(w: &dyn Writer, was: &Item, now: &Item) -> bool {
    keepout_state(w, false, was) == keepout_state(w, true, now)
}

/// Whether KiCad can write the rule area's `kept` kinds so that they read back the same.
fn keepout_writable(it: &Item, kept: &[KeptOut]) -> bool {
    // KiCad has one setting for both sorts of pad.
    if kept.contains(&KeptOut::SmdPad) != kept.contains(&KeptOut::ThroughPad) {
        return false;
    }
    match &it.kind {
        Kind::Region { kind: RegionKind::KeepOut, .. } => !kept.is_empty() && (kept.len() != 1 || kept[0] != KeptOut::Copper),
        _ => true,
    }
}

/// The permission fields of the raw `keepout` that change from `was` to `now`, or None when the
/// change cannot be written safely.
fn keepout_updates(raw: &Node, was: &[KeptOut], now: &[KeptOut], it: &Item) -> Option<Vec<(&'static str, bool)>> {
    if !keepout_writable(it, now) {
        return None;
    }
    let (before, after) = (keepout_fields(was), keepout_fields(now));
    let mut out = Vec::new();
    for (i, kind) in KEEPOUT_PERMISSIONS.into_iter().enumerate() {
        if before[i] == after[i] {
            continue;
        }
        keepout_forbids(raw, kind)?;
        out.push((kind, after[i]));
    }
    Some(out)
}

/// Write the changed permissions into `old`, the raw keepout node, keeping unsupported fields such
/// as footprints and placement, omitted defaults and unrelated fields.
fn write_keepout<'a>(e: &mut Edits<'a>, old: Ref<'a>, was: &[KeptOut], now: &[KeptOut], it: &Item) -> bool {
    let Some(updates) = keepout_updates(&old.to_node(), was, now, it) else { return false };
    for (kind, forbid) in updates {
        let field = node(kind).atom(if forbid { "not_allowed" } else { "allowed" });
        let there: Vec<Ref> = old.find_all(kind).collect();
        if there.is_empty() {
            e.append(old, &field);
        } else {
            for at in there {
                e.replace(at, &field);
            }
        }
    }
    true
}

/// The raw keepout `raw` with its changed permissions written, or as it is when they cannot be.
fn keepout_written(raw: Node, was: &[KeptOut], now: &[KeptOut], it: &Item) -> Node {
    let Some(updates) = keepout_updates(&raw, was, now, it) else { return raw };
    let Node::List(mut v) = raw else { return raw };
    for (kind, forbid) in updates {
        let field = node(kind).atom(if forbid { "not_allowed" } else { "allowed" });
        let mut found = false;
        for c in v.iter_mut().filter(|c| c.head() == Some(kind)) {
            *c = field.clone();
            found = true;
        }
        if !found {
            v.push(field);
        }
    }
    Node::List(v)
}

/// The text `n` in the outline font of `t`, where it has one.
pub(super) fn faced(n: Node, t: &Text) -> Node {
    let TextFont::TrueType { family, bold, italic } = &t.font else { return n };
    let Some((effects, font)) = n.find("effects").and_then(|e| Some((e.clone(), e.find("font")?.clone()))) else { return n };
    let words = [("bold", *bold), ("italic", *italic)].into_iter().filter(|w| w.1).map(|w| node(w.0).atom("yes"));
    with(n, with(effects, font.child(node("face").str(family)).children(words)))
}

/// Write what was done to `pieces` into `old`, the object they are of.
pub(super) fn object<'a>(e: &mut Edits<'a>, w: &dyn Writer, old: Ref<'a>, pieces: &[Piece], log: &mut Log) {
    let same = |(was, now): &Piece| now.is_some_and(|n| w.same(was, n));
    if pieces.iter().all(same) {
        return;
    }
    log.changed.extend(old.value("uuid").map(|u| u.into_owned()));
    if pieces.iter().all(|(_, now)| now.is_none()) {
        return remove(e, old, log);
    }
    let linked = |(was, now): &Piece| now.is_some_and(|n| w.links(false, was) == w.links(true, n) && same_keepout(w, was, n) && w.locked(false, was) == w.locked(true, n));
    if let Some(d) = moved(pieces).filter(|_| pieces.iter().all(linked)) {
        let (dx, dy) = w.delta(d, old.head() == "zone");
        // The shape of a pad is in the pad's own frame, and goes along with it.
        let own = if old.head() == "pad" { "primitives" } else { "" };
        return points_but(e, old, own, &|(x, y)| (x + dx, y + dy));
    }
    let stale = |(was, now): &&Piece| matches!((&was.kind, now.map(|n| &n.kind)), (Kind::Pour(p), Some(Kind::Pour(q))) if p.outline != q.outline && p.fill == q.fill && !q.fill.is_empty());
    if let Some((_, Some(now))) = pieces.iter().find(stale) {
        log.warnings.push(format!("{} has another outline and still the copper of the old one: refill it here (Tools > Polygon Pours > Repour All) and save again, or fill all zones in KiCad", super::compare::describe(now)));
    }
    match (old.head(), pieces) {
        ("dimension", _) => {}
        (_, [(was, Some(now))]) => one(e, w, old, was, now, log),
        ("pad", [(was, Some(now)), rest @ ..]) if rest.iter().all(|r| same(r) || with_pad(w, now, r)) => {
            // Its drawn copper would go along with the pad, and is where it was: the pad stays too, and is
            // reported. KiCad works out the openings of a pad itself, so they do not hold it.
            let copper = |(was, _): &Piece| matches!(was.kind, Kind::Region { layer, .. } if layer.is_copper() || layer == Layer::MultiLayer);
            let mut here = Item::clone(now);
            if let (Kind::Pad(p), Kind::Pad(q)) = (&mut here.kind, &was.kind) && rest.iter().any(copper) {
                (p.at, p.angle) = (q.at, q.angle);
            }
            one(e, w, old, was, &here, log)
        }
        // The shape of such a pad is in more than one place: it stays, and is reported.
        ("pad" | "property", _) => {}
        ("zone", _) if every_layer(e, w, old, pieces) => {}
        ("gr_rect" | "fp_rect" | "gr_poly" | "fp_poly", _) if corners(e, w, old, pieces) => {}
        _ => apart(e, w, old, pieces, log),
    }
}

/// Whether a further piece of the pad `pad` is as it was, but for the net it has with the pad.
fn with_pad(w: &dyn Writer, pad: &Item, (was, now): &Piece) -> bool {
    now.is_some_and(|n| was.kind == n.kind && w.links(true, n).0 == w.links(true, pad).0)
}

/// Take the object out. A field of a part stays, hidden.
fn remove<'a>(e: &mut Edits<'a>, old: Ref<'a>, log: &mut Log) {
    if old.head() == "property" {
        match old.find("hide") {
            Some(h) => e.replace(h, &node("hide").atom("yes")),
            None => e.append(old, &node("hide").atom("yes")),
        }
        return;
    }
    if let Some(u) = old.value("uuid") {
        log.gone.insert(u.into_owned());
    }
    e.remove(old);
}

/// The name of a node's kind, the same for a track and a line drawn on copper.
fn family(head: &str) -> &str {
    match head {
        "segment" | "gr_line" | "fp_line" => "line",
        "arc" | "gr_arc" | "fp_arc" => "arc",
        "gr_text" | "fp_text" | "property" => "text",
        h => h.strip_prefix("gr_").or_else(|| h.strip_prefix("fp_")).unwrap_or(h),
    }
}

/// `n` with its locked flag as KiCad writes it.
fn lock_node(n: Node, want: bool) -> Node {
    if want { with(n, node("locked").atom("yes")) } else { without(n, &["locked"]) }
}

/// Set the locked flag of `old` as KiCad writes it.
fn set_lock<'a>(e: &mut Edits<'a>, old: Ref<'a>, want: bool) {
    let there: Vec<Ref> = old.find_all("locked").collect();
    if want {
        if there.len() == 1 && there[0].arg(0) == Some("yes") {
            return;
        }
        let n = node("locked").atom("yes");
        if let Some(at) = there.first() {
            e.replace(*at, &n);
            for at in there.iter().skip(1) {
                e.remove(*at);
            }
        } else {
            e.append(old, &n);
        }
    } else {
        for at in there {
            e.remove(at);
        }
    }
}

/// `n`, a track, written like the shape `head`.
fn like(n: Node, head: &str) -> Node {
    let Node::List(mut v) = n else { return n };
    let drawn = |h: &str| h.starts_with("gr_") || h.starts_with("fp_");
    if drawn(head) && v.first().and_then(Node::text).is_some_and(|h| !drawn(h)) {
        v.iter_mut().filter(|c| c.head() == Some("width")).for_each(|c| *c = node("stroke").child(c.clone()));
    } else if !drawn(head) {
        v.iter_mut().filter(|c| c.head() == Some("stroke")).for_each(|c| *c = c.find("width").cloned().unwrap_or(c.clone()));
        v.retain(|c| c.head() != Some("fill"));
    }
    v[0] = Node::Atom(head.into());
    Node::List(v)
}

/// The node that takes the place of `old`, with its id and lock.
fn instead(w: &dyn Writer, new: Node, old: Ref, was: &Item, now: &Item) -> Node {
    let new = match old.value("uuid") {
        Some(u) => super::merge::identified(new, &u),
        None => new,
    };
    let new = match old.find("keepout").filter(|_| new.find("keepout").is_some()) {
        Some(k) => {
            let raw = k.to_node();
            let merged = match (w.kept(false, was), w.kept(true, now)) {
                (Some(a), Some(b)) => keepout_written(raw, &a, &b, now),
                _ => raw,
            };
            with(new, merged)
        }
        None => new,
    };
    lock_node(new, w.locked(true, now))
}

/// An object that is one piece here.
fn one<'a>(e: &mut Edits<'a>, w: &dyn Writer, old: Ref<'a>, was: &Item, now: &Item, log: &mut Log) {
    let (Some(a), Some(b)) = (w.node(false, was), w.node(true, now)) else { return apart(e, w, old, &[(was, Some(now))], log) };
    let head = |n: &Node| family(n.head().unwrap_or("")).to_string();
    if head(&a) != family(old.head()) || head(&b) != head(&a) {
        return apart(e, w, old, &[(was, Some(now))], log);
    }
    match head(&a).as_str() {
        "text" => {
            // KiCad makes the shapes of its letters again.
            if let Some(letters) = old.find("render_cache").filter(|_| a != b) {
                e.remove(letters);
            }
            text(e, old, &a, &b);
        }
        "pad" => pad(e, old, &a, &b),
        "zone" => {
            let (a, b) = unsmoothed(old, without(a, &["priority"]), without(b, &["priority"]));
            if let Some(ok) = old.find("keepout").filter(|_| b.find("keepout").is_some()) {
                if let (Some(a_kept), Some(b_kept)) = (w.kept(false, was), w.kept(true, now)) {
                    write_keepout(e, ok, &a_kept, &b_kept, now);
                }
                merge(e, old, &without(a, &["keepout"]), &without(b, &["keepout"]));
            } else {
                merge(e, old, &a, &b);
            }
        }
        "via" => {
            if a.find("size") != b.find("size") {
                log.warnings.extend(other_sizes(old, now));
            }
            merge(e, old, &a, &b);
        }
        _ => drawn(e, old, like(a, old.head()), like(b, old.head())),
    }
    set_lock(e, old, w.locked(true, now));
}

/// The sizes of a via on layers of their own, which stay when its size is another one.
fn other_sizes(old: Ref, now: &Item) -> Option<String> {
    let of = |l: Ref| Some(format!("{} mm on {}", l.value("size")?, if l.word(0) == "Inner" { "the inner layers".into() } else { l.word(0) }));
    let sizes: Vec<String> = old.find("padstack")?.find_all("layer").filter_map(of).collect();
    (!sizes.is_empty()).then(|| format!("{} has a size for each layer in KiCad, and only the one of its top layer was changed: it is still {}; set those in KiCad (Properties of the via)", super::compare::describe(now), sizes.join(", ")))
}

/// A zone whose corners KiCad rounds or cuts itself, where the outline is another one now: ours has
/// that done already, so KiCad must not do it again.
fn unsmoothed(old: Ref, was: Node, new: Node) -> (Node, Node) {
    let smooth = old.find("fill").and_then(|f| f.find("smoothing")).filter(|s| s.word(0) != "none");
    let Some(smooth) = smooth.filter(|_| was.find("polygon") != new.find("polygon")) else { return (was, new) };
    let fill = |n: Node, how: Vec<Node>| {
        let f = without(n.find("fill").cloned().unwrap_or(node("fill")), &["smoothing", "radius"]);
        with(n, f.children(how))
    };
    let radius = old.find("fill").and_then(|f| f.find("radius")).map(Ref::to_node);
    (fill(was, std::iter::once(smooth.to_node()).chain(radius).collect()), fill(new, vec![node("smoothing").atom("none")]))
}

/// A line, arc, circle or polygon: all of its points are written when one of them changed, as KiCad
/// may have other points for the same shape.
fn drawn<'a>(e: &mut Edits<'a>, old: Ref<'a>, mut was: Node, mut new: Node) {
    const POINTS: [&str; 4] = ["start", "mid", "end", "center"];
    if POINTS.iter().any(|p| was.find(p) != new.find(p)) {
        for p in POINTS {
            match (old.find(p), new.find(p)) {
                (Some(at), Some(n)) => set_point(e, at, n),
                (None, Some(n)) => e.append(old, n),
                _ => {}
            }
        }
    }
    (was, new) = (without(was, &POINTS), without(new, &POINTS));
    if was.find("pts") != new.find("pts")
        && let (Some(at), Some(n)) = (old.find("stroke"), new.find("stroke"))
    {
        // The area here takes in the width of its line.
        e.replace(at, n);
        (was, new) = (without(was, &["stroke"]), without(new, &["stroke"]));
    }
    merge(e, old, &was, &new);
}

/// A text: moved, or else written with its own point and side, which may not be KiCad's.
fn text<'a>(e: &mut Edits<'a>, old: Ref<'a>, was: &Node, new: &Node) {
    let angle = |n: &Node| n.find("at").and_then(|a| a.arg(2)).map(String::from);
    let words = |n: &Node| (0..2).map(|i| n.arg(i).map(String::from)).collect::<Vec<_>>();
    let same = angle(was) == angle(new) && words(was) == words(new) && was.find("effects") == new.find("effects");
    if same {
        return merge(e, old, was, new);
    }
    set(e, old, new, &["unlocked"]);
    place_at(e, old, new);
    if let (Some(at), Some(n)) = (old.find("effects"), new.find("effects")) {
        set(e, at, n, &["justify"]);
    }
    let bare = |n: &Node| {
        let effects = n.find("effects").cloned().map(|f| without(f, &["justify"]));
        with(without(n.clone(), &["at", "unlocked"]), effects.unwrap_or(node("effects")))
    };
    // KiCad works out a stroke that the file does not give from the size, and here it is as it was.
    let font = |n: &Node| n.find("effects").and_then(|f| f.find("font")).cloned().unwrap_or(node("font"));
    let given = old.find("effects").and_then(|f| f.find("font")).is_none_or(|f| f.find("thickness").is_some());
    if !given && font(was).find("size") != font(new).find("size") {
        let effects = node("effects").child(without(font(was), &["thickness"]));
        return merge(e, old, &with(bare(was), effects), &bare(new));
    }
    merge(e, old, &bare(was), &bare(new));
}

/// Write the children `names` of `new` into `old`, and take out those that `new` has not.
fn set<'a>(e: &mut Edits<'a>, old: Ref<'a>, new: &Node, names: &[&str]) {
    for name in names {
        match (old.find(name), new.find(name)) {
            (Some(at), Some(n)) if at.to_node() != *n => e.replace(at, n),
            (None, Some(n)) => e.append(old, n),
            (Some(at), None) => e.remove(at),
            _ => {}
        }
    }
}

fn place_at<'a>(e: &mut Edits<'a>, old: Ref<'a>, new: &Node) {
    let Some(at) = new.find("at") else { return };
    let v = |i: usize| at.arg(i).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    match old.find("at") {
        Some(o) => place(e, o, ((v(0) * 1e6).round() as i64, (v(1) * 1e6).round() as i64), v(2)),
        None => e.append(old, at),
    }
}

fn pad<'a>(e: &mut Edits<'a>, old: Ref<'a>, was: &Node, new: &Node) {
    const FORM: [&str; 6] = ["size", "drill", "roundrect_rratio", "chamfer_ratio", "chamfer", "padstack"];
    let form = |n: &Node| (n.arg(2).map(String::from), FORM.map(|f| n.find(f).cloned()));
    if form(was) == form(new) {
        return merge(e, old, was, new);
    }
    let own = matches!(&*old.word(2), "custom" | "trapezoid") || old.find("chamfer").is_some() || old.find("drill").is_some_and(|d| d.find("offset").is_some());
    if !own {
        set(e, old, new, &FORM);
        place_at(e, old, new);
        if let (Some(word), Some(shape)) = (old.arg(2), new.arg(2)) {
            e.replace(word, &Node::Atom(shape.into()));
        }
    }
    let bare = |n: &Node| {
        let Node::List(mut v) = without(n.clone(), &FORM) else { return n.clone() };
        v[3] = Node::Atom(String::new());
        if own { Node::List(v) } else { without(Node::List(v), &["at"]) }
    };
    merge(e, old, &bare(was), &bare(new));
}

/// A zone on several layers of which every layer still has the same outline and settings.
fn every_layer<'a>(e: &mut Edits<'a>, w: &dyn Writer, old: Ref<'a>, pieces: &[Piece]) -> bool {
    let nodes: Option<Vec<(Node, Node)>> = pieces.iter().map(|(was, now)| Some((w.node(false, was)?, w.node(true, (*now)?)?))).collect();
    let Some(nodes) = nodes else { return false };
    let bare = |n: &Node| {
        let n = without(n.clone(), &["layer", "priority", "filled_polygon"]);
        match n.find("fill").cloned() {
            Some(Node::List(mut f)) => { f.retain(|c| c.text() != Some("yes") || c.head().is_some()); with(n, Node::List(f)) }
            _ => n,
        }
    };
    let keepout = old.find("keepout").is_some() && nodes.iter().all(|(a, b)| a.find("keepout").is_some() && b.find("keepout").is_some());
    let shape = |n: &Node| {
        let n = bare(n);
        if keepout { without(n, &["keepout"]) } else { n }
    };
    let (was, new) = (shape(&nodes[0].0), shape(&nodes[0].1));
    if !nodes.iter().all(|(a, b)| a.head() == Some("zone") && b.head() == Some("zone") && shape(a) == was && shape(b) == new && a.find("layer") == b.find("layer")) {
        return false;
    }
    let (was, mut new) = unsmoothed(old, was, new);
    if keepout {
        // KiCad has one keepout for all the layers of a zone: refuse the whole zone before changing
        // any of it unless every layer has the same permissions and KiCad can write them.
        let states: Option<Vec<([bool; 5], [bool; 5])>> = pieces.iter().map(|(was, now)| {
            let before = w.kept(false, was)?;
            let after = w.kept(true, (*now)?)?;
            Some((keepout_kinds(&before), keepout_kinds(&after)))
        }).collect();
        let Some(states) = states else { return true };
        let (first_was, first_now) = states[0];
        if states.iter().any(|(a, b)| *a != first_was || *b != first_now) {
            return true;
        }
        let Some((was_item, Some(now_item))) = pieces.first().copied() else { return true };
        let Some(ok) = old.find("keepout") else { return true };
        let (Some(a), Some(b)) = (w.kept(false, was_item), w.kept(true, now_item)) else { return true };
        if !write_keepout(e, ok, &a, &b, now_item) {
            return true;
        }
    }
    let filled = nodes.iter().any(|(_, b)| b.find("filled_polygon").is_some()) && old.find("fill").is_some_and(|f| f.arg(0).is_none_or(Ref::is_list));
    if filled && let Some(Node::List(mut f)) = new.find("fill").cloned() {
        f.insert(1, Node::Atom("yes".into()));
        new = with(new, Node::List(f));
    }
    merge(e, old, &was, &new);
    if let Some((_, Some(now))) = pieces.first().copied() {
        set_lock(e, old, w.locked(true, now));
    }
    let fills = |n: &Node| n.find_all("filled_polygon").cloned().collect::<Vec<_>>();
    for (a, b) in nodes.iter().filter(|(a, b)| fills(a) != fills(b)) {
        let layer = a.find("layer").and_then(|l| l.arg(0)).unwrap_or("");
        old.find_all("filled_polygon").filter(|f| f.value("layer").as_deref() == Some(layer)).for_each(|f| e.remove(f));
        fills(b).iter().for_each(|f| e.append(old, f));
    }
    true
}

/// The corners of a rectangle or polygon whose sides still make one.
fn corners<'a>(e: &mut Edits<'a>, w: &dyn Writer, old: Ref<'a>, pieces: &[Piece]) -> bool {
    let sides: Option<Vec<_>> = pieces.iter().map(|(_, now)| match &(*now)?.kind {
        Kind::Track { layer, a, b, width } => Some((*layer, *width, *a, *b)),
        _ => None,
    }).collect();
    let Some(sides) = sides.filter(|s| s.len() >= 3) else { return false };
    let next = |i: usize| (i + 1) % sides.len();
    if !(0..sides.len()).all(|i| sides[i].3 == sides[next(i)].2 && (sides[i].0, sides[i].1) == (sides[0].0, sides[0].1)) {
        return false;
    }
    let (Some(was), Some(new)) = (w.node(false, pieces[0].0), pieces[0].1.and_then(|n| w.node(true, n))) else { return false };
    let look = |n: Node| without(like(n, old.head()), &["start", "end"]);
    let at: Vec<Point> = sides.iter().map(|s| s.2).collect();
    let square = at.len() == 4 && (at[0].y == at[1].y && at[2].y == at[3].y && at[1].x == at[2].x && at[3].x == at[0].x);
    let list = pts(&at.iter().map(|p| w.point(*p)).collect::<Vec<_>>());
    let point = |name: &str, p: Point| { let (x, y) = w.point(p); node(name).num(x).num(y) };
    match (old.find("start"), old.find("end"), old.find("pts")) {
        (Some(a), Some(b), _) if square => {
            set_point(e, a, &point("start", at[0]));
            set_point(e, b, &point("end", at[2]));
        }
        (Some(_), Some(_), _) => {
            let head = old.head().replace("rect", "poly");
            let plain = without(old.to_node(), &["start", "end", "radius"]);
            let Node::List(mut v) = plain else { return false };
            v[0] = Node::Atom(head);
            v.insert(1, list);
            let Ok(text) = Doc::parse(Node::List(v).to_text()) else { return false };
            let mut inner = Edits::new(&text);
            merge(&mut inner, text.root(), &look(was), &look(new));
            let Some(n) = inner.apply().ok().and_then(|t| crate::sexpr::parse(&t).ok()) else { return false };
            e.replace(old, &n);
            return true;
        }
        (_, _, Some(p)) => e.replace(p, &list),
        _ => return false,
    }
    merge(e, old, &look(was), &look(new));
    true
}

/// Write each piece that is left as an object of its own, the first in the place of the old one.
fn apart<'a>(e: &mut Edits<'a>, w: &dyn Writer, old: Ref<'a>, pieces: &[Piece], log: &mut Log) {
    let mut first = true;
    for (was, now) in pieces.iter().filter_map(|(was, now)| Some((*was, (*now)?))) {
        for n in w.nodes(true, now) {
            if std::mem::take(&mut first) {
                log.place(now.id, old.value("uuid").unwrap_or_default().into_owned());
                e.replace(old, &instead(w, n, old, was, now));
            } else {
                let n = log.named(instead(w, n, old, was, now), now.id);
                e.insert_after(old, &n);
            }
        }
    }
    if first {
        return;
    }
    if pieces.len() > 1 {
        let what = match family(old.head()) {
            "rect" => "a rectangle",
            "poly" => "a polygon",
            "curve" => "a curve",
            "text" => "a text of several lines",
            "zone" => "a zone on several layers",
            _ => "a shape",
        };
        let at = pieces.iter().find_map(|(_, now)| *now).map_or_else(String::new, super::compare::describe);
        log.warnings.push(format!("{what} was changed in part, so it is separate objects in the KiCad file now: {at}"));
    }
}
