//! Board texts that Altium sets on several lines in their box, whose wrapping here may differ from Altium.

use coppercraft_model::pcb::{Board, Kind, Layer, Text, TextFont};
use coppercraft_model::{Project, part_text::special, sch::wrap_by};
use coppercraft_shapes::ttf::advance_styled;
use std::collections::BTreeMap;

/// Whether `t`, with its values filled in, has several lines in its box: from a line break, or as its
/// words are wider than the box. Altium fits a box to its text but measures it a little narrower, so
/// words up to a tenth wider count as one line: in its Gerbers of a public board all those that are
/// 2% wider do, and the next, 40% wider and more, wrap. A single word has no place to break.
fn wraps(t: &Text) -> bool {
    let measure = |s: &str| match &t.font {
        TextFont::TrueType { family, bold, italic } => advance_styled(s, family, *bold, *italic, t.height),
        font => coppercraft_model::stroke_font::width_spaced(s, t.height, font.altium_spacing()),
    };
    t.text_box.is_some_and(|b| b.width > 0 && wrap_by(t.text.trim(), b.width * 11 / 10, measure).len() > 1)
}

fn layer_name(b: &Board, l: Layer) -> String {
    match l {
        Layer::TopOverlay | Layer::BottomOverlay | Layer::Mechanical(_) => l.title(2),
        l => coppercraft_model::copper::name(&coppercraft_model::copper::layers(b), l, false).unwrap_or_else(|| "another layer".into()),
    }
}

/// The warning for board `bi`, naming the first few such texts and their layers, silkscreen first:
/// the line spacing is a guess and the box's height and line-up are ignored, so they may differ from Altium.
pub(crate) fn warning(project: &Project, bi: usize) -> Option<String> {
    let own = coppercraft_model::panel::own_text(project, bi);
    let b: &Board = own.as_ref().unwrap_or(&project.boards[bi]);
    let mut found = BTreeMap::<(bool, String, String), usize>::new();
    let mut check = |t: Text, l: Layer| if wraps(&t) {
        *found.entry((!matches!(l, Layer::TopOverlay | Layer::BottomOverlay), layer_name(b, l), t.text.split_whitespace().collect::<Vec<_>>().join(" "))).or_default() += 1;
    };
    b.items.iter().for_each(|i| if let Kind::Text(t) = &i.kind { check(t.clone(), t.layer) });
    let flip = b.flip();
    for c in &b.components {
        c.footprint.items.iter().for_each(|i| if let Kind::Text(t) = &i.kind {
            check(Text { text: special(c, &t.text), ..t.clone() }, if c.placement.mirror { t.layer.other_side(flip) } else { t.layer });
        });
    }
    let n: usize = found.values().sum();
    let list: Vec<String> = found.iter().take(5).map(|((_, layer, words), n)| {
        let short: String = words.chars().take(40).collect();
        format!("\"{short}{}\" on {layer}{}", if short.len() < words.len() { "..." } else { "" }, if *n > 1 { format!(" ({n} times)") } else { String::new() })
    }).collect();
    let more = if found.len() > 5 { format!(" and {} more", found.len() - 5) } else { String::new() };
    let (texts, are, them) = if n == 1 { ("text", "is", "it") } else { ("texts", "are", "them") };
    (n > 0).then(|| format!("{}: {n} {texts} that Altium sets on several lines in a box {are} drawn wrapped here, but the gap between lines is a guess and the box's height and how its lines line up are ignored, so the lines and where they sit may differ from Altium: {}{more}. Check {them} before making Gerbers", b.file, list.join(", ")))
}
