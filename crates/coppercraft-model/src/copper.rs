//! A board's copper layers by position, top to bottom, and the names rule scopes know them by.

use crate::pcb::{Board, Item, Layer, LayerStack, StackKind, Via};

/// The copper layers, top to bottom, never none: a board with no stack has two.
pub fn layers(board: &Board) -> Vec<Layer> {
    let layers: Vec<Layer> = board.stack.layers.iter().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).filter_map(|l| l.layer).collect();
    if layers.is_empty() { vec![Layer::Copper(0), Layer::Copper(1)] } else { layers }
}

/// The position of `l`: where the stack lists it, else by its number (a stack that lists an
/// internal plane as `Plane` still has copper layer `i` in position `i`).
pub fn position(layers: &[Layer], l: Layer) -> Option<usize> {
    layers.iter().position(|x| *x == l).or(match l {
        Layer::Copper(i) if (i as usize) < layers.len() => Some(i as usize),
        _ => None,
    })
}

/// Copper layer `l` as the stack names it: a layer number may stand for an internal plane, which an
/// imported stack lists as `Plane`.
pub fn named(layers: &[Layer], l: Layer) -> Layer {
    position(layers, l).map_or(l, |p| layers[p])
}

/// The name of copper layer `l` if it is an internal plane, whether the stack lists it as a `Plane`
/// or as a numbered copper layer of kind plane. Planes are negative and take no tracks.
pub fn plane(board: &Board, l: Layer) -> Option<&str> {
    let copper: Vec<_> = board.stack.layers.iter().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane) && l.layer.is_some()).collect();
    let p = position(&layers(board), l).filter(|p| (1..copper.len().saturating_sub(1)).contains(p))?;
    (copper[p].kind == StackKind::Plane).then_some(&copper[p].name)
}

/// Altium's number for the first internal plane; the others follow it.
pub const FIRST_PLANE: u8 = 39;

/// Make copper layer `p` from the top an internal plane or a signal layer, with all that is on it.
/// An imported plane has a number of its own ([`Layer::Plane`]), which nothing can be routed on: as
/// a signal layer it is numbered with the rest of the copper, and it gets its number back when it is
/// made a plane again.
pub fn set_plane(b: &mut Board, p: usize, plane: bool) {
    let Some(l) = b.stack.layers.iter_mut().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).nth(p) else { return };
    l.kind = if plane { StackKind::Plane } else { StackKind::Signal };
    let Some(old) = l.layer else { return };
    let own = l.altium.and_then(|id| id.checked_sub(FIRST_PLANE)).map(Layer::Plane);
    let new = match old {
        Layer::Plane(_) if !plane => Layer::Copper(p as u8),
        Layer::Copper(_) if plane => own.unwrap_or(old),
        _ => old,
    };
    if new == old {
        return;
    }
    l.layer = Some(new);
    let to = |l: &mut Layer| {
        if *l == old {
            *l = new;
        }
    };
    // Items and parts are shared: copy only those on the layer.
    let on = |it: &Item| it.kind.layers().contains(&Some(old));
    for it in b.items.iter_mut().chain(&mut b.shelved).filter(|it| on(it)) {
        it.kind.layers_mut().into_iter().for_each(to);
    }
    for c in b.components.iter_mut().filter(|c| c.footprint.items.iter().any(on)) {
        c.footprint.items.iter_mut().for_each(|it| it.kind.layers_mut().into_iter().for_each(to));
    }
    for x in b.impedance.iter_mut().flat_map(|p| &mut p.layers) {
        to(&mut x.layer);
        x.top_ref.iter_mut().chain(&mut x.bottom_ref).for_each(to);
    }
    b.stripped.iter_mut().flat_map(|s| &mut s.layers).for_each(to);
    b.options.iter_mut().flat_map(|o| &mut o.hidden_layers).for_each(to);
}

/// The copper layers of `stack`, top to bottom, each with its name. A board with no stack has two.
fn rows(stack: &LayerStack) -> Vec<(Layer, &str)> {
    let mut out: Vec<(Layer, &str)> = stack.layers.iter().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).enumerate().map(|(i, l)| (l.layer.unwrap_or(Layer::Copper(i as u8)), l.name.as_str())).collect();
    (out.len()..2).for_each(|i| out.push((Layer::Copper(i as u8), "")));
    out
}

/// What each copper layer of `from` is called in `to`: the outer layers stay outside, and an inner
/// one goes where its name is, or else stays in its place.
fn moved(from: &LayerStack, to: &LayerStack) -> Vec<(Layer, Layer)> {
    let (old, new) = (rows(from), rows(to));
    let (n, m) = (old.len(), new.len());
    let place = |p: usize, name: &str| {
        if p == 0 {
            return Some(0);
        }
        if p + 1 == n {
            return Some(m - 1);
        }
        (1..m - 1).find(|&q| !name.is_empty() && new[q].1.eq_ignore_ascii_case(name)).or(Some(p).filter(|&p| p + 1 < m))
    };
    old.iter().enumerate().filter_map(|(p, &(l, name))| Some((l, new[place(p, name)?].0))).collect()
}

/// The copper layers of `to` that are one of `from`'s.
pub fn kept(from: &LayerStack, to: &LayerStack) -> Vec<Layer> {
    moved(from, to).into_iter().map(|m| m.1).collect()
}

/// The layers `hidden` on a board with stack `from`, as the stack `to` numbers them. A layer `to`
/// does not have stays listed, so it is still hidden if it comes back.
pub fn carry_hidden(hidden: &[Layer], from: &LayerStack, to: &LayerStack) -> Vec<Layer> {
    let (moved, old, new) = (moved(from, to), rows(from), rows(to));
    let mut out = vec![];
    for &l in hidden {
        let now = match moved.iter().find(|m| m.0 == l) {
            Some(m) => Some(m.1),
            // Gone, and its number is another layer's now.
            None => Some(l).filter(|l| !old.iter().any(|r| r.0 == *l) || !new.iter().any(|r| r.0 == *l)),
        };
        out.extend(now.filter(|l| !out.contains(l)));
    }
    out
}

/// Whether a via goes right through the board, from the first copper layer to the last. One that
/// names a layer the stack does not have counts as going through.
pub fn through(layers: &[Layer], v: &Via) -> bool {
    let (Some(a), Some(b)) = (position(layers, v.from), position(layers, v.to)) else { return true };
    a.min(b) == 0 && a.max(b) + 1 == layers.len()
}

/// What the per-layer values of a rule call each copper layer, top to bottom, in capitals without
/// spaces: `MIDLAYER2` for `MIDLAYER2_MINWIDTH` and `MID LAYER 2_V5`. On a board from Altium that
/// is Altium's own number for the layer, which skips planes and need not follow the stack. None
/// for a plane, and for a layer whose number is not known (one added since, or an inner one of a
/// board imported before the numbers were kept): no per-layer value is known to be for it.
pub fn rule_layers(board: &Board) -> Vec<Option<String>> {
    let n = layers(board).len();
    let copper = || board.stack.layers.iter().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane) && l.layer.is_some());
    if copper().any(|l| l.altium.is_some()) {
        return copper()
            .map(|l| match l.altium? {
                1 => Some("TOPLAYER".into()),
                id @ 2..=31 => Some(format!("MIDLAYER{}", id - 1)),
                32 => Some("BOTTOMLAYER".into()),
                _ => None,
            })
            .collect();
    }
    (0..n)
        .map(|p| match p {
            0 => Some("TOPLAYER".into()),
            p if p + 1 == n => Some("BOTTOMLAYER".into()),
            p => (board.imported == 0).then(|| format!("MIDLAYER{p}")),
        })
        .collect()
}

/// The name rule scopes know layer `l` by (`OnLayer('Top Layer')`), for an object on a
/// bottom-side part when `mirror`: none when `l` is not copper.
pub fn name(layers: &[Layer], l: Layer, mirror: bool) -> Option<String> {
    match l {
        Layer::MultiLayer => Some("MultiLayer".into()),
        Layer::Copper(_) => {
            let (p, last) = (position(layers, l)?, layers.len() - 1);
            Some(match if mirror { last - p } else { p } {
                0 => "Top Layer".into(),
                p if p == last => "Bottom Layer".into(),
                p => format!("Mid-Layer {p}"),
            })
        }
        Layer::Plane(i) => Some(format!("Internal Plane {}", i + 1)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pcb::{LayerStack, StackLayer};

    fn stack(ids: &[Option<u8>]) -> LayerStack {
        let layer = |(i, &altium): (usize, &Option<u8>)| {
            let plane = altium.is_some_and(|id| id > 38);
            let (layer, kind) = if plane { (Layer::Plane(i as u8), StackKind::Plane) } else { (Layer::Copper(i as u8), StackKind::Signal) };
            StackLayer { layer: Some(layer), name: format!("L{i}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium }
        };
        LayerStack { layers: ids.iter().enumerate().map(layer).collect() }
    }

    fn names(b: &Board) -> Vec<String> {
        rule_layers(b).into_iter().map(|n| n.unwrap_or("-".into())).collect()
    }

    #[test]
    fn internal_planes_use_their_shown_number_in_scopes() {
        assert_eq!(name(&[], Layer::Plane(0), false).as_deref(), Some("Internal Plane 1"));
        assert_eq!(name(&[], Layer::Plane(1), false).as_deref(), Some("Internal Plane 2"));
        assert_eq!(name(&[], Layer::Plane(0), false), Some(Layer::Plane(0).title(4)));
    }

    #[test]
    fn a_rules_layers_are_altiums_numbers_where_the_board_has_them() {
        // As a public Altium board has it: planes between, and the numbers out of order.
        let mut b = Board { stack: stack(&[Some(1), Some(39), Some(2), Some(6), Some(40), Some(4), Some(32)]), imported: 9, ..Default::default() };
        assert_eq!(names(&b), ["TOPLAYER", "-", "MIDLAYER1", "MIDLAYER5", "-", "MIDLAYER3", "BOTTOMLAYER"]);
        // Two layers fewer: the ones in place keep their numbers, and the bottom is still the bottom.
        let old = std::mem::replace(&mut b.stack, stack(&[None; 5]));
        b.stack.keep_altium(&old);
        assert_eq!(names(&b), ["TOPLAYER", "-", "MIDLAYER1", "MIDLAYER5", "BOTTOMLAYER"]);
        // Two more: the new ones have no number, so no value is for them.
        let old = std::mem::replace(&mut b.stack, stack(&[None; 7]));
        b.stack.keep_altium(&old);
        assert_eq!(names(&b), ["TOPLAYER", "-", "MIDLAYER1", "MIDLAYER5", "-", "-", "BOTTOMLAYER"]);
        // No numbers: by place on a board made here, unknown inside on one imported before.
        b.stack = stack(&[None; 4]);
        assert_eq!(names(&b), ["TOPLAYER", "-", "-", "BOTTOMLAYER"]);
        b.imported = 0;
        assert_eq!(names(&b), ["TOPLAYER", "MIDLAYER1", "MIDLAYER2", "BOTTOMLAYER"]);
        assert_eq!(names(&Board::default()), ["TOPLAYER", "BOTTOMLAYER"]);
    }
}
