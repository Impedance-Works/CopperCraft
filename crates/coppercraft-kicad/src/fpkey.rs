//! Which board footprints are one KiCad library footprint.

use coppercraft_model::pcb::{Footprint, Kind, Layer, Pad};

/// Footprints with one key are written once. A part's footprint is turned back from where it sits
/// on the board, which leaves it a nanometre or so out, so numbers are compared coarsely and a
/// line is the same from either end.
pub(crate) fn fp_key(fp: &Footprint, removed: &dyn Fn(&Pad) -> Vec<Layer>) -> String {
    let items: Vec<Kind> = fp
        .items
        .iter()
        .map(|i| {
            let mut k = i.kind.clone();
            match &mut k {
                Kind::Pad(p) => p.net = None,
                Kind::Track { a, b, .. } if coarse_xy(a.x, a.y) > coarse_xy(b.x, b.y) => std::mem::swap(a, b),
                _ => {}
            }
            k
        })
        .collect();
    let models: Vec<_> = fp.bodies.iter().filter(|b| b.has_model()).map(|b| (b.model, &b.file, b.model_place())).collect();
    let bare: Vec<bool> = fp.items.iter().map(|i| matches!(&i.kind, Kind::Pad(p) if !removed(p).is_empty())).collect();
    format!("{}|{}|{}|{bare:?}", fp.name, fp.description, coarse(&format!("{items:?}{models:?}")))
}

fn coarse_xy(x: i64, y: i64) -> (i64, i64) {
    ((x + 5).div_euclid(10), (y + 5).div_euclid(10))
}

/// `debug` with each coordinate to 10 nm and each fraction to four places.
fn coarse(debug: &str) -> String {
    let mut out = String::with_capacity(debug.len());
    let mut rest = debug;
    while let Some(at) = rest.find(|c: char| c.is_ascii_digit()) {
        let start = if rest[..at].ends_with('-') { at - 1 } else { at };
        let end = at + rest[at..].find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(rest.len() - at);
        let (before, number) = (&rest[..start], &rest[start..end]);
        out.push_str(before);
        let point = before.ends_with("x: ") || before.ends_with("y: ");
        match number.parse::<f64>() {
            Ok(n) if point => out.push_str(&((n / 10.0).round() as i64).to_string()),
            Ok(n) if number.contains('.') => out.push_str(&((n * 1e4).round() as i64).to_string()),
            _ => out.push_str(number),
        }
        rest = &rest[end..];
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nanometre_is_no_new_footprint() {
        assert_eq!(coarse("Point { x: -299999, y: 0 }"), coarse("Point { x: -300000, y: -1 }"));
        assert_eq!(coarse("rotation: 90.000000001"), coarse("rotation: 90.0"));
        assert_ne!(coarse("Point { x: 300000, y: 0 }"), coarse("Point { x: 300100, y: 0 }"));
        assert_ne!(coarse("Layer(1)"), coarse("Layer(2)"));
    }
}
