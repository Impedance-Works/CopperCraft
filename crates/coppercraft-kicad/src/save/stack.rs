//! The layer stack, the finish and the setup numbers of a board, written into its KiCad file: only
//! what differs of the lists `general`, `layers` and `setup`.

use super::compare::Report;
use super::told;
use super::merge::{length, without};
use crate::sexpr::{Doc, Edits, Node, Ref, node};
use coppercraft_model::geom::Coord;
use coppercraft_model::pcb::{Board, DEFAULT_MASK, FabSpec, Layer, LayerStack, Ply, StackKind, StackLayer};
use std::collections::BTreeSet;

/// The numbers of the setup that our rules have.
const SETUP: [&str; 3] = ["pad_to_mask_clearance", "solder_mask_min_width", "pad_to_paste_clearance"];
/// KiCad's own colours for solder mask and silkscreen.
const COLOURS: [&str; 7] = ["Green", "Red", "Blue", "Purple", "Black", "White", "Yellow"];
const PLY: &str = "addsublayer";

/// The numbers of the setup in a board's text.
pub(super) fn setup(root: Ref) -> [f64; 3] {
    SETUP.map(|k| root.find("setup").and_then(|s| s.find(k)).and_then(|n| n.num(0)).unwrap_or(0.0))
}

fn is_copper(l: &StackLayer) -> bool {
    matches!(l.kind, StackKind::Signal | StackKind::Plane)
}

/// A stack as its copper layers, and the dielectrics below each of them but the last.
struct Rows<'a> {
    copper: Vec<&'a StackLayer>,
    gaps: Vec<Vec<&'a StackLayer>>,
    /// The solder mask on the top and the bottom.
    mask: [Option<&'a StackLayer>; 2],
}

fn rows(s: &LayerStack) -> Rows<'_> {
    let copper: Vec<usize> = (0..s.layers.len()).filter(|i| is_copper(&s.layers[*i])).collect();
    let gaps = copper.windows(2).map(|w| s.layers[w[0]..w[1]].iter().filter(|l| l.kind == StackKind::Dielectric).collect()).collect();
    let mask = [Layer::TopSolder, Layer::BottomSolder].map(|m| s.layers.iter().find(|l| l.layer == Some(m)));
    Rows { copper: copper.into_iter().map(|i| &s.layers[i]).collect(), gaps, mask }
}

/// KiCad's name of copper layer `i` of `n`.
fn called(i: usize, n: usize) -> String {
    match i {
        0 => "F.Cu".into(),
        i if i + 1 == n => "B.Cu".into(),
        i => format!("In{i}.Cu"),
    }
}

/// A name that KiCad gives an inner layer for its place, which is no name of its own.
fn canonical(name: &str) -> bool {
    name.strip_prefix("In").and_then(|n| n.strip_suffix(".Cu")).is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
}

/// The inner copper layers of `was` that have another place in `now`, or none: by their places from
/// the top. A layer is known by its name, and by its place when no layer was added or taken out.
pub(super) fn moves(was: &Board, now: &Board) -> Vec<(usize, Option<usize>)> {
    let (a, b) = (rows(&was.stack).copper, rows(&now.stack).copper);
    let (n, m) = (a.len(), b.len());
    (1..n.saturating_sub(1)).filter_map(|i| {
        let named = b.iter().position(|l| !a[i].name.is_empty() && l.name == a[i].name);
        let to = named.or_else(|| (n == m).then_some(i));
        (to.is_none_or(|j| called(j, m) != called(i, n))).then_some((i, to))
    }).collect()
}

/// KiCad's names of the layers in `moves`, each with the name it has in `now`.
pub(super) fn moved_names(was: &Board, now: &Board) -> Vec<(String, Option<String>)> {
    let (n, m) = (rows(&was.stack).copper.len(), rows(&now.stack).copper.len());
    moves(was, now).into_iter().map(|(i, j)| (called(i, n), j.map(|j| called(j, m)))).collect()
}

/// The board `now` with its rules that were not changed here naming the layers that `was` meant,
/// where those are now.
pub(super) fn followed(was: &Board, now: &Board) -> Board {
    let mut out = now.clone();
    let moves: Vec<(usize, usize)> = moves(was, now).into_iter().filter_map(|(i, j)| Some((i, j?))).collect();
    let shift = |scope: &str| {
        let marked = moves.iter().fold(scope.to_string(), |s, (i, j)| s.replace(&format!("'Mid-Layer {i}'"), &format!("'\u{1}{j}'")));
        marked.replace("'\u{1}", "'Mid-Layer ")
    };
    for r in &mut out.rules {
        if was.rules.iter().any(|w| w.kind() == r.kind() && w.name() == r.name() && w.scope1() == r.scope1() && w.scope2() == r.scope2()) {
            let (one, two) = (shift(r.scope1()), shift(r.scope2()));
            if one != r.scope1() {
                r.set_scope1(&one);
            }
            if two != r.scope2() {
                r.set_scope2(&two);
            }
        }
    }
    out
}

/// The finish and colours, none as KiCad has it.
fn looks(f: Option<&FabSpec>) -> [String; 3] {
    f.map_or_else(Default::default, |f| [&f.finish, &f.mask, &f.silk].map(|t| if t.eq_ignore_ascii_case("none") { String::new() } else { t.trim().to_string() }))
}

fn same_looks(a: &[String; 3], b: &[String; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.eq_ignore_ascii_case(b))
}

fn colour(c: &str) -> Option<&'static str> {
    COLOURS.into_iter().find(|k| k.eq_ignore_ascii_case(c))
}

/// Whether what the stackup says is the same in both, but for names.
fn alike(a: &LayerStack, b: &LayerStack) -> bool {
    let (a, b) = (rows(a), rows(b));
    let copper = |v: &[&StackLayer]| v.iter().map(|l| l.thickness).collect::<Vec<_>>();
    let mask = |m: [Option<&StackLayer>; 2]| m.map(|m| m.map_or((DEFAULT_MASK, String::new(), None), |m| (m.thickness, m.material.clone(), m.dielectric_constant)));
    copper(&a.copper) == copper(&b.copper) && a.gaps.len() == b.gaps.len() && a.gaps.iter().zip(&b.gaps).all(|(a, b)| same_gap(a, b)) && mask(a.mask) == mask(b.mask)
}

fn same_gap(a: &[&StackLayer], b: &[&StackLayer]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| unlike_ply(a, b).is_empty())
}

/// What of a dielectric differs.
fn unlike_ply(a: &StackLayer, b: &StackLayer) -> Vec<&'static str> {
    let same = |a: Option<f64>, b: Option<f64>| (a.unwrap_or(0.0) - b.unwrap_or(0.0)).abs() < 1e-6;
    [("thickness", (a.thickness - b.thickness).abs() > 5), ("material", a.material != b.material), ("dielectric constant", !same(a.dielectric_constant, b.dielectric_constant)), ("core or prepreg", a.ply != b.ply)]
        .into_iter().filter(|d| d.1).map(|d| d.0).collect()
}

fn thick(nm: Coord) -> Node {
    node("thickness").child(length(nm))
}

/// The words of one ply.
fn ply(l: &StackLayer) -> Vec<Node> {
    let mut out = vec![thick(l.thickness)];
    if !l.material.is_empty() {
        out.push(node("material").str(&l.material));
    }
    out.extend(l.dielectric_constant.map(|k| node("epsilon_r").num(k)));
    out
}

/// What the file says of a row that is made anew and that has no place in the stack here.
struct Spare {
    copper: bool,
    thickness: Coord,
    material: String,
    constant: Option<f64>,
    colour: Option<String>,
    locked: bool,
}

impl Spare {
    fn of(row: Ref) -> Vec<Spare> {
        let copper = row.find("type").is_some_and(|t| t.word(0) == "copper");
        plies(row).into_iter().filter_map(|p| {
            let find = |name: &str| p.iter().find(|l| l.head() == name).copied();
            let thickness = find("thickness");
            let colour = find("color").map(|c| c.word(0).into_owned());
            let locked = thickness.is_some_and(|t| t.children().any(|w| w.raw() == "locked"));
            (colour.is_some() || locked).then(|| Spare {
                copper,
                thickness: thickness.and_then(|t| t.nm(0)).unwrap_or(0),
                material: find("material").map(|m| m.word(0).into_owned()).unwrap_or_default(),
                constant: find("epsilon_r").and_then(|k| k.num(0)),
                colour,
                locked,
            })
        }).collect()
    }

    /// The words of a ply `l`, with what one like it had.
    fn give(spare: &mut Vec<Spare>, copper: bool, l: &StackLayer, words: Vec<Node>) -> Vec<Node> {
        let like = |s: &Spare| s.copper == copper && (s.thickness - l.thickness).abs() <= 5 && (copper || s.material == l.material && (s.constant.unwrap_or(0.0) - l.dielectric_constant.unwrap_or(0.0)).abs() < 1e-6);
        let Some(at) = spare.iter().position(like) else { return words };
        let had = spare.remove(at);
        let locked = |w: Node| if had.locked && w.head() == Some("thickness") { w.atom("locked") } else { w };
        had.colour.iter().map(|c| node("color").str(c)).chain(words.into_iter().map(locked)).collect()
    }
}

/// The row of the dielectric between copper `n` and the next.
fn dielectric(n: usize, plies: &[&StackLayer], spare: &mut Vec<Spare>) -> Node {
    let kind = if plies.first().and_then(|l| l.ply) == Some(Ply::Prepreg) { "prepreg" } else { "core" };
    let mut row = node("layer").str(&format!("dielectric {n}")).child(node("type").str(kind));
    for (i, l) in plies.iter().enumerate() {
        if i > 0 {
            row = row.atom(PLY);
        }
        row = row.children(Spare::give(spare, false, l, ply(l)));
    }
    row
}

fn metal(name: &str, l: &StackLayer, spare: &mut Vec<Spare>) -> Node {
    node("layer").str(name).child(node("type").str("copper")).children(Spare::give(spare, true, l, vec![thick(l.thickness)]))
}

/// The rows from below the top copper to above the bottom one.
fn between(r: &Rows, spare: &mut Vec<Spare>) -> Vec<Node> {
    let n = r.copper.len();
    let mut out = vec![];
    for (i, g) in r.gaps.iter().enumerate() {
        out.push(dielectric(i + 1, g, spare));
        if i + 2 < n {
            out.push(metal(&called(i + 1, n), r.copper[i + 1], spare));
        }
    }
    out
}

/// A whole stackup, for a file that has none.
fn whole(now: &Board) -> Node {
    let r = rows(&now.stack);
    let [finish, mask, silk] = looks(now.fab.as_ref());
    let side = |s: &str| if s == "F" { "Top" } else { "Bottom" };
    let tinted = |n: Node, c: &str| match colour(c) { Some(c) => n.child(node("color").str(c)), None => n };
    let printed = |s: &str| tinted(node("layer").str(&format!("{s}.SilkS")).child(node("type").str(&format!("{} Silk Screen", side(s)))), &silk);
    let paste = |s: &str| node("layer").str(&format!("{s}.Paste")).child(node("type").str(&format!("{} Solder Paste", side(s))));
    let masked = |s: &str, l: Option<&StackLayer>| {
        let n = tinted(node("layer").str(&format!("{s}.Mask")).child(node("type").str(&format!("{} Solder Mask", side(s)))), &mask);
        match l {
            Some(l) => n.children(ply(l)),
            None => n.child(thick(DEFAULT_MASK)),
        }
    };
    let mut out = node("stackup").children([printed("F"), paste("F"), masked("F", r.mask[0])]);
    if let [top, .., bottom] = &r.copper[..] {
        let none = &mut vec![];
        out = out.child(metal("F.Cu", top, none)).children(between(&r, none)).child(metal("B.Cu", bottom, none));
    }
    let finish = if finish.is_empty() { "None" } else { &finish };
    out.children([masked("B", r.mask[1]), paste("B"), printed("B"), node("copper_finish").str(finish), node("dielectric_constraints").atom("no")])
}

/// The lists of a stackup's row, those of each ply together.
fn plies<'a>(row: Ref<'a>) -> Vec<Vec<Ref<'a>>> {
    let mut out = vec![vec![]];
    for c in row.children().skip(1) {
        if c.is_list() {
            out.last_mut().expect("never empty").push(c);
        } else if c.raw() == PLY {
            out.push(vec![]);
        }
    }
    out
}

/// Makes the lists called `names` among those `of` one ply say what `new` has of them.
fn put<'a>(e: &mut Edits<'a>, row: Ref<'a>, of: &[Ref<'a>], names: &[&str], new: &[Node]) {
    for name in names {
        let old = of.iter().find(|r| r.head() == *name);
        match (old, new.iter().find(|n| n.head() == Some(*name))) {
            // Words after the value stay, as a thickness can be locked.
            (Some(old), Some(new)) => e.replace(*old, &new.clone().children(old.children().skip(2).map(|w| w.to_node()))),
            (Some(old), None) => e.remove(*old),
            (None, Some(new)) => match of.last() {
                Some(last) => e.insert_after(*last, new),
                None => e.append(row, new),
            },
            (None, None) => {}
        }
    }
}

/// The names of what differs in two plies, as KiCad calls them.
fn other(a: &StackLayer, b: &StackLayer) -> Vec<&'static str> {
    [("thickness", a.thickness != b.thickness), ("material", a.material != b.material), ("epsilon_r", a.dielectric_constant != b.dielectric_constant)].into_iter().filter(|d| d.1).map(|d| d.0).collect()
}

/// Changes the stackup `old` in its place.
fn stackup<'a>(e: &mut Edits<'a>, old: Ref<'a>, was: &Board, now: &Board, warnings: &mut Vec<String>) {
    let given: Vec<Ref> = old.find_all("layer").collect();
    let find = |name: &str| given.iter().position(|r| r.word(0) == name);
    let (a, b) = (rows(&was.stack), rows(&now.stack));
    let (n, m) = (a.copper.len(), b.copper.len());
    for (name, x, y) in [("F.Mask", a.mask[0], b.mask[0]), ("B.Mask", a.mask[1], b.mask[1])] {
        if let (Some(x), Some(y), Some(row)) = (x, y, find(name).map(|i| given[i])) {
            put(e, row, &row.lists().collect::<Vec<_>>(), &other(x, y), &ply(y));
        }
    }
    let ends = (find("F.Cu"), find("B.Cu"));
    let outer = [("F.Cu", a.copper.first(), b.copper.first()), ("B.Cu", a.copper.last(), b.copper.last())];
    let inner = (1..n.saturating_sub(1)).filter(|_| n == m).map(|i| (called(i, n), Some(&a.copper[i]), Some(&b.copper[i])));
    for (name, x, y) in outer.map(|(k, x, y)| (k.to_string(), x, y)).into_iter().chain(inner) {
        if let (Some(x), Some(y), Some(i)) = (x, y, find(&name)) && x.thickness != y.thickness {
            put(e, given[i], &given[i].lists().collect::<Vec<_>>(), &["thickness"], &[thick(y.thickness)]);
        }
    }
    let mut lossy = false;
    let mut left = vec![];
    let mut anew = |e: &mut Edits<'a>, after: usize, before: usize, new: &dyn Fn(&mut Vec<Spare>) -> Vec<Node>| {
        let mut spare = vec![];
        for r in &given[after + 1..before] {
            lossy |= r.find("loss_tangent").is_some();
            spare.extend(Spare::of(*r));
            e.remove(*r);
        }
        new(&mut spare).iter().for_each(|n| e.insert_after(given[after], n));
        left.extend(spare);
    };
    if n != m {
        if let (Some(top), Some(bottom)) = ends && top < bottom {
            anew(e, top, bottom, &|s| between(&b, s));
        }
    } else {
        for (i, (x, y)) in a.gaps.iter().zip(&b.gaps).enumerate().filter(|(_, (x, y))| !same_gap(x, y)) {
            let (Some(above), Some(below)) = (find(&called(i, n)), find(&called(i + 1, n))) else { continue };
            if above >= below {
                continue;
            }
            // Where each ply is in the file.
            let there: Vec<(Ref, Vec<Ref>)> = given[above + 1..below].iter().flat_map(|r| plies(*r).into_iter().map(|p| (*r, p))).collect();
            let kinds = |r: Ref| y.iter().zip(&there).filter(|(_, t)| t.0.range() == r.range()).map(|(l, _)| l.ply).collect::<Vec<_>>();
            if there.len() != y.len() || there.iter().any(|(r, _)| { let k = kinds(*r); k.iter().any(|p| *p != k[0]) }) {
                anew(e, above, below, &|s| vec![dielectric(i + 1, y, s)]);
                continue;
            }
            for ((x, y), (row, lists)) in x.iter().zip(y).zip(&there) {
                put(e, *row, lists, &other(x, y), &ply(y));
                if let (Some(ply), true, Some(at)) = (y.ply, x.ply != y.ply, lists.iter().find(|l| l.head() == "type")) {
                    e.replace(*at, &node("type").str(if ply == Ply::Prepreg { "prepreg" } else { "core" }));
                }
            }
        }
    }
    let lost: BTreeSet<String> = left.iter().flat_map(|s| {
        let of = if s.copper { "a copper layer" } else { "a dielectric" };
        s.colour.iter().map(move |c| format!("the colour {c} of {of}")).chain(s.locked.then(|| format!("the locked thickness of {of}")))
    }).collect();
    if !lost.is_empty() {
        warnings.push(format!("rows of the KiCad stackup are new, and this of the old ones could not be kept: {}: set it again there (Board Setup > Physical Stackup)", lost.into_iter().collect::<Vec<_>>().join(", ")));
    }
    if lossy {
        warnings.push("the dielectrics between some copper layers are new in the KiCad stackup, which had a loss tangent for the old ones: set it again there (Board Setup > Physical Stackup)".into());
    }
    let (x, y) = (looks(was.fab.as_ref()), looks(now.fab.as_ref()));
    if !x[0].eq_ignore_ascii_case(&y[0]) {
        let new = node("copper_finish").str(if y[0].is_empty() { "None" } else { &y[0] });
        match old.find("copper_finish") {
            Some(at) => e.replace(at, &new),
            None => e.append(old, &new),
        }
    }
    for (i, names) in [(1, ["F.Mask", "B.Mask"]), (2, ["F.SilkS", "B.SilkS"])] {
        let new: Vec<Node> = colour(&y[i]).map(|c| node("color").str(c)).into_iter().collect();
        if x[i].eq_ignore_ascii_case(&y[i]) || new.is_empty() && !y[i].is_empty() {
            continue;
        }
        for row in names.iter().filter_map(|n| find(n)).map(|i| given[i]) {
            put(e, row, &row.lists().collect::<Vec<_>>(), &["color"], &new);
        }
    }
}

/// The board's list of layers with the copper of `now`: its names, and which of it is a plane.
fn table<'a>(e: &mut Edits<'a>, table: Ref<'a>, was: &Board, now: &Board) {
    let (a, b) = (rows(&was.stack).copper, rows(&now.stack).copper);
    let (n, m) = (a.len(), b.len());
    let row = |name: &str| table.lists().find(|l| l.children().nth(1).and_then(Ref::text).is_some_and(|t| t == name));
    let given = |name: &str, l: &StackLayer| Some(l.name.clone()).filter(|t| !t.is_empty() && t != name && !canonical(t) && !matches!((name, &**t), ("F.Cu", "Top Layer") | ("B.Cu", "Bottom Layer")));
    let mut above = row("F.Cu");
    for (i, l) in b.iter().enumerate() {
        let name = called(i, m);
        let kind = |l: &StackLayer| if l.kind == StackKind::Plane { "power" } else { "signal" };
        let Some(old) = row(&name) else {
            let mut new = vec![Node::Atom((2 + 2 * i).to_string()), Node::Str(name.clone()), Node::Atom(kind(l).into())];
            new.extend(given(&name, l).map(Node::Str));
            if let Some(above) = above {
                e.insert_after(above, &Node::List(new));
            }
            continue;
        };
        if name != "B.Cu" {
            above = Some(old);
        }
        let Some(before) = (0..n).find(|k| called(*k, n) == name).map(|k| a[k]) else { continue };
        let words: Vec<Ref> = old.children().collect();
        if kind(before) != kind(l) && let Some(at) = words.get(2) {
            e.replace(*at, &Node::Atom(kind(l).into()));
        }
        if before.name != l.name {
            match (words.get(3), given(&name, l)) {
                (Some(at), Some(new)) => e.replace(*at, &Node::Str(new)),
                (Some(at), None) => e.remove(*at),
                (None, Some(new)) => {
                    let all: Vec<Node> = words.iter().map(|w| w.to_node()).chain([Node::Str(new)]).collect();
                    e.replace(old, &Node::List(all));
                }
                (None, None) => {}
            }
        }
    }
    for old in (m.saturating_sub(1)..n.saturating_sub(1)).filter(|i| *i > 0).filter_map(|i| row(&called(i, n))) {
        e.remove(old);
    }
}

/// The text of a board with the stack, the finish and the `setup` numbers it has now.
pub(super) fn save(text: &str, was: &Board, now: &Board, setup: [f64; 3], warnings: &mut Vec<String>) -> Result<String, String> {
    let doc = Doc::parse(text)?;
    let root = doc.root();
    let numbers = self::setup(root);
    let layers = was.stack != now.stack;
    let looks = !same_looks(&looks(was.fab.as_ref()), &looks(now.fab.as_ref()));
    let silk = was.silk_over_mask != now.silk_over_mask;
    if !layers && !looks && !silk && setup == numbers {
        return Ok(text.into());
    }
    let n = rows(&now.stack).copper.len();
    if n % 2 == 1 || n < 2 {
        return Err(format!("nothing was written: the board has {n} copper layers here, and KiCad boards have an even number of them; add or take out one (Design > Layer Stack Manager), and save again"));
    }
    let mut e = Edits::new(&doc);
    let mut fresh = node("setup");
    let old = root.find("setup");
    let rebuilt = !alike(&was.stack, &now.stack);
    if rebuilt || looks {
        match old.and_then(|s| s.find("stackup")) {
            Some(s) => stackup(&mut e, s, was, now, warnings),
            None => match old {
                Some(s) => e.append(s, &whole(now)),
                None => fresh = fresh.child(whole(now)),
            },
        }
    }
    for (name, (_, now)) in SETUP.into_iter().zip(numbers.into_iter().zip(setup)).filter(|(_, (a, b))| a != b) {
        let new = node(name).num(now);
        match (old, old.and_then(|s| s.find(name))) {
            (_, Some(at)) => e.replace(at, &new),
            (Some(s), None) => e.append(s, &new),
            (None, None) => fresh = fresh.child(new),
        }
    }
    if silk {
        let setting = node("subtractmaskfromsilk").atom(if now.silk_over_mask { "no" } else { "yes" });
        match old.and_then(|s| s.find("pcbplotparams")) {
            Some(plot) => match plot.find("subtractmaskfromsilk") {
                Some(at) => e.replace(at, &setting),
                None => e.append(plot, &setting),
            },
            None => {
                let plot = node("pcbplotparams").child(setting);
                match old {
                    Some(s) => e.append(s, &plot),
                    None => fresh = fresh.child(plot),
                }
            }
        }
    }
    let list = root.find("layers");
    if old.is_none() && fresh != node("setup") {
        match list {
            Some(l) => e.insert_after(l, &fresh),
            None => e.append(root, &fresh),
        }
    }
    if let Some(l) = list.filter(|_| layers) {
        table(&mut e, l, was, now);
    }
    let total = now.stack.thickness();
    if total != was.stack.thickness() {
        match (root.find("general").and_then(|g| g.find("thickness")), root.find("general")) {
            (Some(at), _) => e.replace(at, &thick(total)),
            (None, Some(general)) => e.append(general, &thick(total)),
            (None, None) => {}
        }
    }
    e.apply()
}

/// The copper layers that objects of the board are on and that it has not: KiCad would not open it.
pub(super) fn astray(text: &str) -> Result<(), String> {
    let doc = Doc::parse(text)?;
    let root = doc.root();
    let listed: BTreeSet<String> = root.find("layers").into_iter().flat_map(|l| l.lists()).filter_map(|l| Some(l.children().nth(1)?.text()?.into_owned())).collect();
    let mut out = BTreeSet::new();
    let own = |l: Ref, out: &mut BTreeSet<String>| {
        out.extend(l.find_all("layer").chain(l.find_all("layers")).flat_map(|l| l.children().skip(1)).filter_map(|w| w.text()).filter(|w| w.starts_with("In") && w.ends_with(".Cu") && !listed.contains(&**w)).map(|w| w.into_owned()));
    };
    let mut open: Vec<Ref> = root.lists().filter(|l| !matches!(l.head(), "layers" | "setup")).collect();
    while let Some(l) = open.pop() {
        own(l, &mut out);
        open.extend(l.lists());
    }
    match &out.into_iter().collect::<Vec<_>>()[..] {
        [] => Ok(()),
        all => Err(format!("nothing was written: the KiCad board still has things on {}, which is no layer of the board here; take them off it in KiCad, or keep the layer (Design > Layer Stack Manager)", all.join(", "))),
    }
}

/// Name what of the stack and the finish of `now` the file, which was read `again`, does not say.
pub(super) fn compare(now: &Board, again: &Board, r: &mut Report) {
    let (a, b) = (rows(&now.stack), rows(&again.stack));
    if a.copper.len() != b.copper.len() {
        r.say(told::STACK, "layer stack", format!("it has {} copper layers here and {} in the KiCad file", a.copper.len(), b.copper.len()));
        return;
    }
    let off = |a: Coord, b: Coord| (a - b).abs() > 5;
    let mut differs = |of: String, what: Vec<&str>| if !what.is_empty() { r.say(told::STACK, of, format!("the KiCad file has another {}", what.join(", "))) };
    for (x, y) in a.copper.iter().zip(&b.copper) {
        let what = [("name", !x.name.is_empty() && !canonical(&x.name) && x.name != y.name), ("thickness", off(x.thickness, y.thickness))];
        differs(format!("layer {}", x.name), what.into_iter().filter(|d| d.1).map(|d| d.0).collect());
    }
    for (i, (x, y)) in a.gaps.iter().zip(&b.gaps).enumerate() {
        if x.len() != y.len() {
            differs(format!("dielectric {}", i + 1), vec!["number of plies"]);
            continue;
        }
        for (x, y) in x.iter().zip(y) {
            let mut what = unlike_ply(x, y);
            what.retain(|w| *w != "core or prepreg" || x.ply.is_some());
            let usual = ["dielectric", "core", "prepreg"].iter().any(|u| x.name.to_lowercase().strip_prefix(u).is_some_and(|n| n.chars().all(|c| c == ' ' || c == '.' || c.is_ascii_digit())));
            // KiCad's dielectrics have numbers only.
            if x.name != y.name && !usual && !x.name.is_empty() {
                what.push("name");
            }
            differs(format!("layer {}", if x.name.is_empty() { &y.name } else { &x.name }), what);
        }
    }
    for (x, y) in a.mask.into_iter().zip(b.mask).filter_map(|(x, y)| Some((x?, y?))) {
        let mut what = unlike_ply(x, y);
        what.retain(|w| *w != "core or prepreg");
        differs(format!("layer {}", x.name), what);
    }
    // The other layers of the stack have names here, and none in KiCad.
    let printed = |l: &&StackLayer| !is_copper(l) && l.kind != StackKind::Dielectric && l.layer.is_some() && !l.name.is_empty();
    for x in now.stack.layers.iter().filter(printed) {
        if again.stack.layers.iter().any(|y| y.layer == x.layer && y.name != x.name) {
            differs(format!("layer {}", x.name), vec!["name"]);
        }
    }
    let (x, y) = (looks(now.fab.as_ref()), looks(again.fab.as_ref()));
    for (what, (x, y)) in ["surface finish", "solder mask colour", "silkscreen colour"].into_iter().zip(x.iter().zip(&y)) {
        if !x.eq_ignore_ascii_case(y) {
            let say = |t: &str| if t.is_empty() { "none".to_string() } else { t.to_string() };
            r.say(told::STACK, what, format!("it is {} here and {} in the KiCad file{}", say(x), say(y), if what.ends_with("colour") && colour(x).is_none() && !x.is_empty() { format!(", which has {} only", COLOURS.join(", ")) } else { String::new() }));
        }
    }
    let rules = |b: &Board| b.fab.as_ref().and_then(|f| f.rules.clone());
    if rules(now) != rules(again) {
        r.say(told::NO_PLACE, "fab rules", "the name and the silkscreen limits of the fab's rules have no place in KiCad's files; the design rules made from them are looked at one by one");
    }
    if now.stackup != again.stackup {
        r.say(told::NO_PLACE, "layer stack", "the name of the stackup that was picked here has no place in KiCad's files; its layers are looked at one by one");
    }
    for x in a.copper.iter().filter(|l| l.kind == StackKind::Plane) {
        r.say(told::PLANE, format!("layer {}", x.name), "it is a plane here, and in KiCad a layer with no copper until a zone is drawn on it: draw one (Place > Polygon Pour) on its net and make it a signal layer");
    }
}

/// Name what of the text besides the stack, the finish and the setup numbers is not in `new` as it was in `old`.
pub(super) fn kept(old: &str, new: &str, was: &Board, now: &Board, r: &mut Report) -> Result<(), String> {
    let Some((old, new)) = super::kept::apart(old, new)? else { return Ok(()) };
    let (a, b) = (old.root(), new.root());
    let silk = was.silk_over_mask != now.silk_over_mask;
    let list = |root: Ref, name: &str, skip: &[&str]| {
        let n = without(root.find(name)?.to_node(), skip);
        if !silk || name != "setup" {
            return Some(n);
        }
        match n {
            Node::List(v) => Some(Node::List(v.into_iter().filter_map(|c| match c {
                Node::List(mut p) if p.first().and_then(Node::text) == Some("pcbplotparams") => {
                    p.retain(|x| x.head() != Some("subtractmaskfromsilk"));
                    (p.len() > 1).then_some(Node::List(p))
                }
                c => Some(c),
            }).collect())),
            n => Some(n),
        }
    };
    let mut lost: Vec<String> = vec![];
    let skip = [&SETUP[..], &["stackup"]].concat();
    for (name, skip) in [("general", &["thickness"][..]), ("setup", &skip)] {
        if list(a, name, skip).unwrap_or(node(name)) != list(b, name, skip).unwrap_or(node(name)) {
            lost.push(name.into());
        }
    }
    // Rows that are not of copper stay, and those of copper but for their names, and their kinds when these changed here.
    let kinds = |b: &Board| b.stack.layers.iter().filter(|l| is_copper(l)).map(|l| l.kind).collect::<Vec<_>>();
    let words = if kinds(was) == kinds(now) { 3 } else { 2 };
    let rows = |root: Ref| root.find("layers").into_iter().flat_map(|l| l.lists()).map(|l| l.to_node()).map(|n| match n {
        Node::List(v) if v.get(1).and_then(Node::text).is_some_and(|t| t.ends_with(".Cu")) => Node::List(v.into_iter().take(words).collect()),
        n => n,
    }).filter(|n| words == 3 || !matches!(n, Node::List(v) if v.get(1).and_then(Node::text).is_some_and(|t| t.starts_with("In")))).collect::<Vec<_>>();
    if rows(a) != rows(b) {
        lost.push("layers".into());
    }
    // The rows between the outer copper are new ones when there are more or fewer of them.
    let made = |b: &Board| self::rows(&b.stack).gaps.iter().map(|g| g.iter().map(|l| l.ply).collect::<Vec<_>>()).collect::<Vec<_>>();
    let steady = made(was) == made(now);
    let outside = |root: Ref| {
        let s = root.find("setup").and_then(|s| s.find("stackup"))?;
        let ours = ["thickness", "material", "epsilon_r", "color"];
        let rows = s.find_all("layer").filter(|l| steady || !l.word(0).starts_with("In") && !l.word(0).starts_with("dielectric")).map(|l| without(l.to_node(), &ours)).collect::<Vec<_>>();
        Some((rows, without(s.to_node(), &["layer", "copper_finish"])))
    };
    let before = outside(a);
    if before.is_some() && before != outside(b) {
        lost.push("stackup".into());
    }
    let rest = |root: Ref| root.lists().filter(|l| !matches!(l.head(), "general" | "setup" | "layers")).map(|l| l.raw().to_string()).collect::<Vec<_>>();
    if rest(a) != rest(b) {
        lost.push("objects".into());
    }
    let total = |root: Ref| root.find("general").and_then(|g| g.find("thickness")).and_then(|t| t.nm(0));
    let due = if now.stack.thickness() == was.stack.thickness() { total(a) } else { Some(now.stack.thickness()) };
    if total(b) != due && total(b).is_some() {
        lost.push("thickness".into());
    }
    if !lost.is_empty() {
        r.say(told::DAMAGED, "board settings", format!("what it says in the KiCad file was changed by the save and not by you ({}): check it in KiCad, and please report this", lost.join(", ")));
    }
    Ok(())
}
