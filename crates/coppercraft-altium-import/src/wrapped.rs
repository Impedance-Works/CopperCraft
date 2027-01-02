//! Board texts in a box whose justification or outline font has not been measured against Altium.

use coppercraft_model::pcb::{Board, Kind, Layer, Text};
use coppercraft_model::{Project, part_text::special_boxed};
use std::collections::BTreeMap;

/// Whether `t`, with its values filled in, is a boxed text whose case was not measured: a
/// justification other than 2, 3 or 5, or an outline font. The measured ones draw at Altium's
/// line spacing and box line-up; the rest may still differ.
fn unmeasured(t: &Text) -> bool {
    let Some(b) = t.text_box.filter(|b| b.width > 0) else { return false };
    !matches!(b.justify, 2 | 3 | 5) || !t.font.is_stroke()
}

fn layer_name(b: &Board, l: Layer) -> String {
    match l {
        Layer::TopOverlay | Layer::BottomOverlay | Layer::Mechanical(_) => l.title(2),
        l => coppercraft_model::copper::name(&coppercraft_model::copper::layers(b), l, false).unwrap_or_else(|| "another layer".into()),
    }
}

/// The warning for board `bi`, naming the first few such texts and their layers, silkscreen first:
/// their justification or outline font was not measured, so they may differ from Altium.
pub(crate) fn warning(project: &Project, bi: usize) -> Option<String> {
    let own = coppercraft_model::panel::own_text(project, bi);
    let b: &Board = own.as_ref().unwrap_or(&project.boards[bi]);
    let mut found = BTreeMap::<(bool, String, String), usize>::new();
    let mut check = |t: Text, l: Layer| if unmeasured(&t) {
        *found.entry((!matches!(l, Layer::TopOverlay | Layer::BottomOverlay), layer_name(b, l), t.text.split_whitespace().collect::<Vec<_>>().join(" "))).or_default() += 1;
    };
    b.items.iter().for_each(|i| if let Kind::Text(t) = &i.kind { check(t.clone(), t.layer) });
    let flip = b.flip();
    for c in &b.components {
        c.footprint.items.iter().for_each(|i| if let Kind::Text(t) = &i.kind {
            check(Text { text: special_boxed(c, &t.text, t.text_box.is_some()), ..t.clone() }, if c.placement.mirror { t.layer.other_side(flip) } else { t.layer });
        });
    }
    let n: usize = found.values().sum();
    let list: Vec<String> = found.iter().take(5).map(|((_, layer, words), n)| {
        let short: String = words.chars().take(40).collect();
        format!("\"{short}{}\" on {layer}{}", if short.len() < words.len() { "..." } else { "" }, if *n > 1 { format!(" ({n} times)") } else { String::new() })
    }).collect();
    let more = if found.len() > 5 { format!(" and {} more", found.len() - 5) } else { String::new() };
    let (texts, have, them) = if n == 1 { ("text", "has", "it") } else { ("texts", "have", "them") };
    (n > 0).then(|| format!("{}: {n} {texts} in a box {have} a justification or an outline font not measured against Altium, so the lines or where they sit may differ from Altium: {}{more}. Check {them} before making Gerbers", b.file, list.join(", ")))
}
