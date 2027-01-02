//! The designator and comment of a part among the texts of its footprint. Altium keeps one text of
//! each for a part and takes its name and comment from them. All others, such as a `.Designator`
//! on an assembly layer, are texts like any other.

use super::{copper::Known, param};
use coppercraft_model::geom::pt;
use coppercraft_model::pcb::{Component, Item, Kind, Layer, Text};
use coppercraft_model::Id;

/// The comment of `c`: its Comment when not blank, else its Value.
pub(super) fn comment(c: &Component) -> Option<&str> {
    param(c, "Comment").filter(|v| !v.is_empty()).or_else(|| param(c, "Value").filter(|v| !v.is_empty()))
}

/// The item of `c` that is its designator (`true`) or comment: the one on the overlay before
/// others, and one with the words themselves, as the import reads them, before a special string.
fn chosen(c: &Component, designator: bool, known: &Known) -> Option<usize> {
    let (special, words) = if designator { (".Designator", c.designator.as_str()) } else { (".Comment", comment(c).unwrap_or_default()) };
    // One text cannot be both, where the comment is the part's name.
    let taken = if designator { None } else { chosen(c, true, known) };
    let fits = |it: &Item| {
        let Kind::Text(t) = &it.kind else { return None };
        let overlay = matches!(t.layer, Layer::TopOverlay | Layer::BottomOverlay);
        // A special string read from an Altium board was not the part's own text there.
        let theirs = it.origin.as_ref().is_some_and(|o| o.stream == "Texts6") || known.texts.contains(&it.id);
        let literal = !words.is_empty() && t.text == words;
        (literal || overlay && !theirs && t.text.eq_ignore_ascii_case(special)).then_some((!overlay, !literal))
    };
    c.footprint.items.iter().enumerate().filter(|(k, _)| Some(*k) != taken).filter_map(|(k, it)| Some((fits(it)?, k))).min().map(|(_, k)| k)
}

/// Whether the footprint has a text that shows the designator (`true`) or comment of `c`.
pub(super) fn shows(c: &Component, designator: bool, known: &Known) -> bool {
    chosen(c, designator, known).is_some()
}

/// The string of a new text `t`, the item `it` of part `c` or one of its [`hidden`] ones, and
/// whether it is the part's designator (`Some(true)`) or comment (`Some(false)`).
pub(super) fn role(it: &Item, t: &Text, c: Option<&Component>, known: &Known) -> (String, Option<bool>) {
    let words = |c: &Component, designator| if designator { c.designator.clone() } else { comment(c).unwrap_or_default().to_string() };
    let own = c.and_then(|c| {
        let (designator, in_fp) = match c.footprint.items.iter().position(|x| std::ptr::eq(x, it)) {
            Some(k) => ([true, false].into_iter().find(|&d| chosen(c, d, known) == Some(k))?, true),
            None => (t.text == ".Designator", false),
        };
        // A footprint's own special string, such as .Designator, stays as it was typed.
        let text = if in_fp && (t.text.starts_with('.') || t.text.starts_with("'.")) { t.text.clone() } else { words(c, designator) };
        Some((text, Some(designator)))
    });
    own.unwrap_or_else(|| (t.text.clone(), None))
}

/// The designator and comment texts of `c` that its footprint does not show. Altium keeps them
/// hidden in the part.
pub(super) fn hidden<'a>(c: &'a Component, known: &'a Known) -> impl Iterator<Item = Item> + 'a {
    let has_comment = comment(c).is_some();
    [(true, true, ".Designator"), (false, has_comment, ".Comment")].into_iter().filter(move |&(d, has, _)| has && !shows(c, d, known)).map(|(_, _, text)| {
        let text = Text { layer: Layer::TopOverlay, at: pt(0, 0), text: text.into(), height: 1_524_000, width: None, stroke: 254_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
        Item { id: Id(0), origin: None, net: None, kind: Kind::Text(text) }
    })
}
