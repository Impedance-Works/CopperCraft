//! Changing a node of a KiCad file only where what we would write for it changed: `was` is what we
//! write for the object as it was read, `new` for the object as it is now.

use crate::sexpr::{Edits, Node, Ref, fmt_num, node};
use crate::util::mm;

/// The lists that are put in as a whole.
const WHOLE: [&str; 3] = ["pts", "layers", "tenting"];

fn parts(n: &Node) -> (Vec<&Node>, Vec<&Node>) {
    match n {
        Node::List(v) => v.iter().skip(1).partition(|c| !matches!(c, Node::List(_))),
        _ => (vec![], vec![]),
    }
}

/// `n` without its children called `names`, which are then written as they are now.
pub(super) fn without(n: Node, names: &[&str]) -> Node {
    match n {
        Node::List(v) => Node::List(v.into_iter().filter(|c| !c.head().is_some_and(|h| names.contains(&h))).collect()),
        n => n,
    }
}

/// `n` with `child` in the place of the ones of its name.
pub(super) fn with(n: Node, child: Node) -> Node {
    let name = child.head().unwrap_or("").to_string();
    without(n, &[&name]).child(child)
}

pub(super) fn length(nm: i64) -> Node {
    Node::Atom(fmt_num(mm(nm)))
}

/// Make `old` say what `new` says where that differs from `was`.
pub(super) fn merge<'a>(e: &mut Edits<'a>, old: Ref<'a>, was: &Node, new: &Node) {
    if was == new {
        return;
    }
    let ((was_words, was_lists), (words, lists)) = (parts(was), parts(new));
    let here: Vec<Ref> = old.children().skip(1).filter(|c| !c.is_list()).collect();
    let mut heads: Vec<&str> = lists.iter().chain(&was_lists).filter_map(|n| n.head()).filter(|h| *h != "uuid").collect();
    let mut seen = std::collections::HashSet::new();
    heads.retain(|h| seen.insert(*h));
    let all = |of: &[&Node], h: &str| of.iter().filter(|n| n.head() == Some(h)).map(|n| (*n).clone()).collect::<Vec<Node>>();
    if was_words.len() != words.len() && was_words != words {
        // Another number of words: the list is written anew, with what else it held.
        let kept = old.lists().map(Ref::to_node).filter(|n| !n.head().is_some_and(|h| all(&was_lists, h) != all(&lists, h)));
        let changed = heads.iter().filter(|h| all(&was_lists, h) != all(&lists, h)).flat_map(|h| all(&lists, h));
        let list = std::iter::once(Node::Atom(old.head().into())).chain(words.into_iter().cloned()).chain(kept).chain(changed);
        e.replace(old, &Node::List(list.collect()));
        return;
    }
    for ((was, new), at) in was_words.iter().zip(&words).zip(&here) {
        if was != new {
            e.replace(*at, new);
        }
    }
    for h in heads {
        let (was, new): (Vec<Node>, Vec<Node>) = (all(&was_lists, h), all(&lists, h));
        if was == new {
            continue;
        }
        let there: Vec<Ref> = old.find_all(h).collect();
        match (&was[..], &new[..], &there[..]) {
            ([was], [new], [at]) if h == "at" => nudge(e, *at, was, new),
            ([was], [new], [at]) if !WHOLE.contains(&h) => merge(e, *at, was, new),
            _ => {
                for i in 0..new.len().max(there.len()) {
                    match (new.get(i), there.get(i)) {
                        (Some(n), Some(at)) => e.replace(*at, n),
                        (Some(n), None) => e.append(old, n),
                        (None, Some(at)) => e.remove(*at),
                        (None, None) => {}
                    }
                }
            }
        }
    }
}

/// Move an `(at x y angle)` by as much as `new` is from `was`.
fn nudge<'a>(e: &mut Edits<'a>, at: Ref<'a>, was: &Node, new: &Node) {
    let of = |n: &Node, i: usize| n.arg(i).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    let by = |i: usize| of(new, i) - of(was, i);
    let nm = |i: usize| at.nm(i).unwrap_or(0) + (by(i) * 1e6).round() as i64;
    let angle = at.num(2).unwrap_or(0.0);
    let turned = if by(2) == 0.0 { angle } else { crate::util::norm_angle(angle + by(2)) };
    place(e, at, (nm(0), nm(1)), turned);
}

/// Write a point and angle over an `(at ..)`, which only has an angle where it is needed.
pub(super) fn place<'a>(e: &mut Edits<'a>, at: Ref<'a>, (x, y): (i64, i64), angle: f64) {
    let words: Vec<Ref> = at.children().skip(1).collect();
    let new = [length(x), length(y), Node::Atom(fmt_num(angle))];
    if let [a, b, rest @ ..] = &words[..]
        && (angle == 0.0 || !rest.is_empty())
    {
        let same = |r: &Ref, i: usize| if i == 2 { r.raw().parse::<f64>().ok() == Some(angle) } else { at.nm(i) == Some([x, y][i]) };
        for (i, r) in [a, b].into_iter().chain(rest.first()).enumerate() {
            if !same(r, i) {
                e.replace(*r, &new[i]);
            }
        }
    } else {
        e.replace(at, &node("at").children(new));
    }
}

/// Make the point `old` the one `new` is.
pub(super) fn set_point<'a>(e: &mut Edits<'a>, old: Ref<'a>, new: &Node) {
    let v = |i: usize| new.arg(i).and_then(crate::sexpr::nanometres).unwrap_or(0);
    point(e, old, &|_| (v(0), v(1)));
}

/// Whether the list `head` is a point.
pub(super) fn is_point(head: &str) -> bool {
    matches!(head, "at" | "start" | "mid" | "end" | "center" | "xy")
}

/// Give the points in `n` other places.
pub(super) fn points<'a>(e: &mut Edits<'a>, n: Ref<'a>, to: &dyn Fn((i64, i64)) -> (i64, i64)) {
    points_but(e, n, "", to);
}

/// The same, but for the points in its lists called `but`.
pub(super) fn points_but<'a>(e: &mut Edits<'a>, n: Ref<'a>, but: &str, to: &dyn Fn((i64, i64)) -> (i64, i64)) {
    for c in n.lists().filter(|c| c.head() != but) {
        if is_point(c.head()) {
            point(e, c, to);
        } else {
            points(e, c, to);
        }
    }
}

/// The same for one point.
pub(super) fn point<'a>(e: &mut Edits<'a>, c: Ref<'a>, to: &dyn Fn((i64, i64)) -> (i64, i64)) {
    let (Some(x), Some(y), Some(ax), Some(ay)) = (c.nm(0), c.nm(1), c.arg(0), c.arg(1)) else { return };
    let new = to((x, y));
    if new.0 != x {
        e.replace(ax, &length(new.0));
    }
    if new.1 != y {
        e.replace(ay, &length(new.1));
    }
}

/// A node of our KiCad 9 writer as KiCad 10 writes it: nets by KiCad's names for them (`names`, by our
/// number less one), and none for net 0. A net whose KiCad name is not known keeps the name it has
/// (or its number), never silently loses its net.
pub(crate) fn ten(n: Node, names: &[String]) -> Option<Node> {
    let Node::List(v) = n else { return Some(n) };
    let net_name = v.first().is_some_and(|c| c.head() == Some("net_name"));
    if net_name {
        return None;
    }
    let is_net = v.first().and_then(Node::text) == Some("net");
    if is_net {
        return ten_net(Node::List(v), names, None);
    }
    let old = v.iter().find_map(|c| (c.head() == Some("net_name")).then(|| c.arg(0)).flatten()).map(String::from);
    let mut out = Vec::with_capacity(v.len());
    for c in v {
        if c.head() == Some("net_name") {
            continue;
        }
        let converted = if c.head() == Some("net") { ten_net(c, names, old.as_deref()) } else { ten(c, names) };
        if let Some(c) = converted {
            out.push(c);
        }
    }
    Some(Node::List(out))
}

/// One `net` list as KiCad 10 writes it, from its number or its old name, with `old` its zone's
/// `net_name` when it has one.
fn ten_net(n: Node, names: &[String], old: Option<&str>) -> Option<Node> {
    let Node::List(v) = n else { return Some(n) };
    if let Some(Node::Str(name)) = v.get(1) {
        return Some(node("net").str(name));
    }
    let parsed = v.get(1).and_then(Node::text).and_then(|t| t.parse::<usize>().ok());
    let Some(number) = parsed else { return Some(Node::List(v)) };
    if number == 0 {
        return None;
    }
    let own = v.get(2).and_then(Node::text).or(old);
    Some(match names.get(number - 1) {
        Some(name) => node("net").str(name),
        None => match own {
            Some(name) => node("net").str(name),
            None => Node::List(v),
        },
    })
}

/// `n`, with the KiCad id `uuid`.
pub(super) fn identified(n: Node, uuid: &str) -> Node {
    let Node::List(mut v) = n else { return n };
    let new = node("uuid").str(uuid);
    match v.iter_mut().find(|c| c.head() == Some("uuid")) {
        Some(c) => *c = new,
        None => v.push(new),
    }
    Node::List(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sexpr::{Doc, parse};

    fn merged(old: &str, was: &str, new: &str) -> String {
        let doc = Doc::parse(old).unwrap();
        let mut e = Edits::new(&doc);
        merge(&mut e, doc.root(), &parse(was).unwrap(), &parse(new).unwrap());
        e.apply().unwrap()
    }

    #[test]
    fn only_what_changed_is_written() {
        let old = "(pad \"1\" smd rect (at 1 2 90) (size 1.0 1)\n\t(mystery 5) (net \"A\") (uuid \"u\"))";
        let was = "(pad \"1\" smd rect (at 0 0 0) (size 1 1) (net \"A\") (uuid \"x\"))";
        assert_eq!(merged(old, was, was), old);
        assert_eq!(merged(old, was, &was.replace("\"A\"", "\"B\"")), old.replace("\"A\"", "\"B\""));
        assert_eq!(merged(old, was, &was.replace("0 0 0", "0.5 0 270")), old.replace("1 2 90", "1.5 2 0"));
        assert_eq!(merged(old, was, &was.replace("(net \"A\") ", "")), old.replace(" (net \"A\")", ""));
        assert_eq!(merged("(via (at 1 1) (odd))", "(via (at 1 1))", "(via blind (at 1 1))"), "(via blind\n\t(at 1 1)\n\t(odd)\n)");
    }

    #[test]
    fn nets_are_named_and_none_is_left_out() {
        let names = ["/A{slash}B".to_string()];
        let of = |t: &str| ten(parse(t).unwrap(), &names).unwrap();
        assert_eq!(of("(zone (net 1) (net_name \"/A/B\") (layer \"F.Cu\"))"), parse("(zone (net \"/A{slash}B\") (layer \"F.Cu\"))").unwrap());
        assert_eq!(of("(segment (net 0) (width 1))"), parse("(segment (width 1))").unwrap());
    }

    #[test]
    fn a_net_without_a_known_name_is_not_dropped() {
        let names = ["GND".to_string()];
        let of = |t: &str| ten(parse(t).unwrap(), &names).unwrap();
        assert_eq!(of("(segment (net 2 \"AUX\") (width 1))"), parse("(segment (net \"AUX\") (width 1))").unwrap());
        assert_eq!(of("(zone (net 2) (net_name \"AUX\") (layer \"F.Cu\"))"), parse("(zone (net \"AUX\") (layer \"F.Cu\"))").unwrap());
        assert_eq!(of("(segment (net 2) (width 1))"), parse("(segment (net 2) (width 1))").unwrap());
        assert_eq!(of("(segment (net \"AUX\") (width 1))"), parse("(segment (net \"AUX\") (width 1))").unwrap());
    }
}
