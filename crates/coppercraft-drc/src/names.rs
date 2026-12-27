//! Violation text names objects the way Altium does ("Track (30mm,30mm)-(35mm,30mm) on Top Layer,
//! net VIN", "Pad U1-3") instead of by internal id, so a person can find them.

use super::{ItemRef, Violation, mm_str};
use coppercraft_geom::Point;
use coppercraft_model::pcb::{self, Board, Layer};

fn layer(board: &Board, l: Layer) -> String {
    match l {
        Layer::Copper(n) => {
            let last = board.stack.copper_count().max(2) - 1;
            match n as usize {
                0 => "Top Layer".into(),
                n if n == last => "Bottom Layer".into(),
                n => format!("Mid-Layer {n}"),
            }
        }
        Layer::Plane(n) => format!("Internal Plane {}", n + 1),
        Layer::TopOverlay => "Top Overlay".into(),
        Layer::BottomOverlay => "Bottom Overlay".into(),
        Layer::TopPaste => "Top Paste".into(),
        Layer::BottomPaste => "Bottom Paste".into(),
        Layer::TopSolder => "Top Solder".into(),
        Layer::BottomSolder => "Bottom Solder".into(),
        Layer::Mechanical(n) => format!("Mechanical {n}"),
        Layer::KeepOut => "Keep-Out Layer".into(),
        Layer::DrillGuide => "Drill Guide".into(),
        Layer::DrillDrawing => "Drill Drawing".into(),
        Layer::MultiLayer => "Multi-Layer".into(),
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
    let layer = |b: &Board, l: Layer| layer(b, if owner.is_some_and(|c| c.bottom()) { l.other_side(board.flip()) } else { l });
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

/// An object in words.
pub fn describe(board: &Board, r: &ItemRef) -> String {
    match r {
        ItemRef::Item(id) => board.items.iter().find(|i| i.id == *id).map(|i| item(board, i, None)).unwrap_or_else(|| r.to_string()),
        ItemRef::Pad { designator, pad } => if pad.is_empty() { format!("A pad of {designator} that has no number") } else { format!("Pad {designator}-{pad}") },
        ItemRef::Part { designator, id } => board.components.iter().find(|c| &c.designator == designator).and_then(|c| c.footprint.items.iter().find(|i| i.id == *id).map(|i| item(board, i, Some(c)))).unwrap_or_else(|| designator.clone()),
    }
}

/// Replace each object's id text in the messages with its description.
pub(crate) fn rewrite(board: &Board, out: &mut [Violation]) {
    for v in out {
        let mut msg = v.message.clone();
        let mut refs: Vec<&ItemRef> = v.items.iter().collect();
        // Longer texts first so "item 95" is never cut short by "item 9".
        refs.sort_by_key(|r| std::cmp::Reverse(r.to_string().len()));
        refs.dedup();
        for r in refs {
            let (from, to) = (r.to_string(), describe(board, r));
            msg = replace_word(&msg, &from, &to);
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

    #[test]
    fn pad_with_a_number_is_named_by_number() {
        let board = Board::default();
        assert_eq!(describe(&board, &ItemRef::Pad { designator: "J1".into(), pad: "2".into() }), "Pad J1-2");
    }

    #[test]
    fn pad_with_no_number_says_so() {
        let board = Board::default();
        assert_eq!(describe(&board, &ItemRef::Pad { designator: "J1".into(), pad: String::new() }), "A pad of J1 that has no number");
    }
}
