//! Violation text names objects the way Altium does ("Track (30mm,30mm)-(35mm,30mm) on Top Layer,
//! net VIN", "Pad U1-3") instead of by internal id, so a person can find them.

use super::{ItemRef, Violation, mm_str};
use coppercraft_geom::Point;
use coppercraft_model::pcb::{self, Board, Layer};

/// Whether `l` is numbered past the bottom of the board.
fn beyond(board: &Board, l: Layer) -> bool {
    matches!(l, Layer::Copper(n) if usize::from(n) >= board.stack.copper_count().max(2))
}

pub(crate) fn layer(board: &Board, l: Layer) -> String {
    match l {
        Layer::Copper(n) if beyond(board, l) => format!("Mid-Layer {n}"),
        l => l.title(board.stack.copper_count().max(2)),
    }
}

fn xy(p: Point) -> String {
    format!("({},{})", mm_str(p.x), mm_str(p.y))
}

fn net(board: &Board, n: Option<pcb::NetId>) -> String {
    n.and_then(|n| board.net_name(n)).map(|n| format!(", net {n}")).unwrap_or_default()
}

/// One primitive in words; `owner` is the part when it sits in a footprint, whose layers are the
/// other side's when the part is on the bottom.
fn item(board: &Board, i: &pcb::Item, owner: Option<&pcb::Component>) -> String {
    let layer = |b: &Board, l: Layer| layer(b, if owner.is_some_and(|c| c.bottom()) && !beyond(b, l) { l.other_side(board.flip()) } else { l });
    let owner = owner.map(|c| c.designator.as_str());
    let at = |p: Point| if owner.is_some() { String::new() } else { format!(" {}", xy(p)) };
    let who = owner.map(|d| format!("{d} ")).unwrap_or_default();
    let n = net(board, i.net);
    match &i.kind {
        pcb::Kind::Track { layer: l, a, b, .. } => if owner.is_some() { format!("{who}Track on {}", layer(board, *l)) } else { format!("Track {}-{} on {}{n}", xy(*a), xy(*b), layer(board, *l)) },
        pcb::Kind::Arc { layer: l, arc, .. } => format!("{who}Arc{} on {}{n}", at(arc.centre), layer(board, *l)),
        pcb::Kind::Via(v) => format!("Via{} {} to {}{n}", at(v.at), layer(board, v.from), layer(board, v.to)),
        pcb::Kind::Pad(p) => format!("{who}Pad{}{n}", if owner.is_some() { format!(" {}", p.name) } else { at(p.at) }),
        pcb::Kind::Fill { layer: l, a, .. } => format!("{who}Fill{} on {}{n}", at(*a), layer(board, *l)),
        pcb::Kind::Region { layer: l, polygon, .. } => format!("{who}Region{} on {}{n}", at(polygon.outline.first().copied().unwrap_or(Point { x: 0, y: 0 })), layer(board, *l)),
        pcb::Kind::Text(t) => format!("{who}Text \"{}\" on {}", t.text, layer(board, t.layer)),
        pcb::Kind::Pour(p) => format!("Polygon \"{}\" on {}{n}", p.name, layer(board, p.layer)),
        pcb::Kind::Dimension(d) => format!("{who}{} \"{}\" on {}", d.kind.title(), d.label(), layer(board, d.layer)),
    }
}

/// A pad in words: "Pad J1-2", or "A pad of J1 that has no number" when it has no name.
pub fn pad_name(designator: &str, pad: &str) -> String {
    if pad.is_empty() { format!("A pad of {designator} that has no number") } else { format!("Pad {designator}-{pad}") }
}

/// An object in words.
pub fn describe(board: &Board, r: &ItemRef) -> String {
    match r {
        ItemRef::Item(id) => board.items.iter().find(|i| i.id == *id).map(|i| item(board, i, None)).unwrap_or_else(|| r.to_string()),
        ItemRef::Pad { designator, pad } => pad_name(designator, pad),
        ItemRef::Part { designator, id } => board.components.iter().find(|c| &c.designator == designator).and_then(|c| c.footprint.items.iter().find(|i| i.id == *id).map(|i| item(board, i, Some(c)))).unwrap_or_else(|| designator.clone()),
    }
}

/// An object in a few words, for a status line: "a track on USB_D-", "Pad U1-3 (GND)". It has no
/// position: the object is the one in front of the pointer.
pub fn brief(board: &Board, r: &ItemRef) -> String {
    let what = |i: &pcb::Item| match &i.kind {
        pcb::Kind::Region { kind: pcb::RegionKind::BoardCutout, .. } => "a board cutout",
        pcb::Kind::Region { kind: pcb::RegionKind::KeepOut, .. } => "a keepout",
        pcb::Kind::Track { layer: Layer::KeepOut, .. } | pcb::Kind::Arc { layer: Layer::KeepOut, .. } | pcb::Kind::Fill { layer: Layer::KeepOut, .. } | pcb::Kind::Region { layer: Layer::KeepOut, .. } => "a keepout",
        pcb::Kind::Track { .. } | pcb::Kind::Arc { .. } => "a track",
        pcb::Kind::Via(_) => "a via",
        pcb::Kind::Pad(_) => "a pad",
        pcb::Kind::Fill { .. } | pcb::Kind::Region { .. } => "a copper area",
        pcb::Kind::Pour(_) => "a pour",
        pcb::Kind::Text(_) | pcb::Kind::Dimension(_) => "text",
    };
    let on = |n: Option<pcb::NetId>| n.and_then(|n| board.net_name(n)).map(|n| format!(" on {n}")).unwrap_or_default();
    match r {
        ItemRef::Item(id) => board.items.iter().find(|i| i.id == *id).map_or_else(|| "copper".into(), |i| format!("{}{}", what(i), on(i.net))),
        ItemRef::Pad { designator, pad } => pad_name(designator, pad),
        ItemRef::Part { designator, id } => {
            let of = board.components.iter().find(|c| &c.designator == designator).and_then(|c| c.footprint.items.iter().find(|i| i.id == *id));
            format!("{} of {designator}", of.map_or("copper", |i| what(i)))
        }
    }
}

/// Whether `msg` already names `net`, as "net <name>" or "(<name>)".
fn names_net(msg: &str, net: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
    let says = |needle: &str| msg.match_indices(needle).any(|(i, _)| {
        let before = msg[..i].chars().next_back();
        let after = msg[i + needle.len()..].chars().next();
        before.is_none_or(|c| !word(c)) && after.is_none_or(|c| !word(c))
    });
    says(&format!("net {net}")) || says(&format!("({net})"))
}

/// `desc` without its trailing ", net X" when the message already names that net.
fn without_said_net<'a>(desc: &'a str, said: &str) -> &'a str {
    match desc.rsplit_once(", net ") {
        Some((head, net)) if names_net(said, net) => head,
        _ => desc,
    }
}

/// Replace each object's id text in the messages with its description.
pub(crate) fn rewrite(board: &Board, out: &mut [Violation]) {
    for v in out {
        let mut msg = v.message.clone();
        let said = msg.clone();
        let mut refs: Vec<&ItemRef> = v.items.iter().collect();
        // Longer texts first so "item 95" is never cut short by "item 9".
        refs.sort_by_key(|r| std::cmp::Reverse(r.to_string().len()));
        refs.dedup();
        for r in refs {
            let from = r.to_string();
            let to = describe(board, r);
            msg = replace_word(&msg, &from, without_said_net(&to, &said));
        }
        v.message = msg;
    }
}

/// `text` with whole-word occurrences of `from` replaced (not inside a longer name or number).
fn replace_word(text: &str, from: &str, to: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find(from) {
        let before = rest[..i].chars().next_back().or_else(|| out.chars().next_back());
        let after = rest[i + from.len()..].chars().next();
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let ok = before.is_none_or(|c| !word(c) && c != '-') && after.is_none_or(|c| !c.is_ascii_digit() && !c.is_alphabetic() && c != '_');
        out.push_str(&rest[..i]);
        out.push_str(if ok { to } else { from });
        rest = &rest[i + from.len()..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_geom::{mm, pt};
    use coppercraft_model::Id;

    #[test]
    fn pad_with_a_number_is_named_by_number() {
        let board = Board::default();
        assert_eq!(describe(&board, &ItemRef::Pad { designator: "J1".into(), pad: "2".into() }), "Pad J1-2");
    }

    #[test]
    fn pad_with_no_number_says_so() {
        let board = Board::default();
        assert_eq!(describe(&board, &ItemRef::Pad { designator: "J1".into(), pad: String::new() }), "A pad of J1 that has no number");
        assert_eq!(pad_name("J1", ""), "A pad of J1 that has no number");
        assert_eq!(pad_name("J1", "2"), "Pad J1-2");
    }

    #[test]
    fn a_message_that_names_the_net_does_not_name_it_again() {
        let mut board = Board::default();
        board.nets = vec![pcb::Net { name: "GND".into() }];
        let pad = |id: u64, x: f64| pcb::Item {
            id: Id(id), origin: None, net: Some(pcb::NetId(0)),
            kind: pcb::Kind::Pad(pcb::Pad { name: "1".into(), at: pt(mm(x), 0), angle: 0.0, layer: Layer::Copper(0), shape: pcb::PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(pcb::NetId(0)) }),
        };
        board.items = vec![pad(1, 0.0).into(), pad(2, 5.0).into()];
        let items = || vec![ItemRef::Item(Id(1)), ItemRef::Item(Id(2))];
        for said in ["net GND: item 1 is not connected to item 2", "item 1 on net GND joins pour \"P\"", "item 1 is on net GND but nothing reaches it", "item 1 (GND) overlaps item 2"] {
            let mut v = vec![Violation { kind: crate::Kind::Unrouted, message: said.into(), at: Point::ZERO, items: items() }];
            rewrite(&board, &mut v);
            assert_eq!(v[0].message.matches("GND").count(), 1, "{}", v[0].message);
            assert!(!v[0].message.contains(", net GND"), "{}", v[0].message);
        }
        // A message that does not name the net keeps it with the object.
        let mut v = vec![Violation { kind: crate::Kind::Clearance, message: "item 1 is too close to item 2".into(), at: Point::ZERO, items: items() }];
        rewrite(&board, &mut v);
        assert!(v[0].message.contains(", net GND"), "{}", v[0].message);
    }

    #[test]
    fn a_short_name_says_what_it_is_and_its_net_without_a_number() {
        let mut board = Board::default();
        board.nets = vec![pcb::Net { name: "USB_D-".into() }];
        let line = |id: u64, layer, net| pcb::Item { id: Id(id), origin: None, net, kind: pcb::Kind::Track { layer, a: Point::ZERO, b: pt(mm(5.0), 0), width: mm(0.2) } };
        board.items = vec![line(1, Layer::Copper(0), Some(pcb::NetId(0))).into(), line(2, Layer::Copper(0), None).into(), line(3, Layer::KeepOut, None).into()];
        let said = |r: ItemRef| brief(&board, &r);
        assert_eq!(said(ItemRef::Item(Id(1))), "a track on USB_D-");
        assert_eq!(said(ItemRef::Item(Id(2))), "a track");
        assert_eq!(said(ItemRef::Item(Id(3))), "a keepout");
        assert_eq!(said(ItemRef::Item(Id(9))), "copper", "an object that is gone has no number in its name either");
        assert_eq!(said(ItemRef::Pad { designator: "U1".into(), pad: "3".into() }), "Pad U1-3");
    }
}
