//! Altium's Dimensions6 records as dimensions. A record is read only when its kind and layout are
//! ones real files show; the rest are named in a warning, and stay in the Altium file.

use super::{Ctx, len, num};
use coppercraft_altium::pcb::{self as ap, Layer as AL, PcbDoc, RuleRecord};
use coppercraft_model::dimension::{DimFormat, DimKind, DimUnit, Dimension};
use coppercraft_model::geom::{Coord, Point, pt};
use std::collections::BTreeMap;

/// The dimensions of `d`, each with the number of its record, and what to say about the rest.
pub(super) fn read(cx: &Ctx, d: &PcbDoc, warnings: &mut Vec<String>) -> Vec<(usize, Dimension)> {
    let Some(ap::Data::Rules(all)) = d.streams.get("Dimensions6") else { return vec![] };
    let mut out = vec![];
    let mut not = BTreeMap::<String, usize>::new();
    let (mut placed, mut symbols) = (0, 0);
    for (i, r) in all.items.iter().enumerate() {
        match dimension(cx, d, r) {
            Ok(dim) => {
                placed += usize::from(matches!(dim.kind, DimKind::Linear) && r.get("TEXTPOSITION").is_some_and(|p| p.eq_ignore_ascii_case("Manual")));
                symbols += usize::from(!format!("{}{}{}", dim.prefix, dim.suffix, dim.text).is_ascii());
                out.push((i, dim));
            }
            Err(why) => {
                let layer = r.get("LAYER").and_then(|l| AL::from_v7_name(&l)).map_or("an unknown layer".into(), AL::name);
                *not.entry(format!("{why}, on {layer}")).or_default() += 1;
            }
        }
    }
    let file = cx.file;
    let count = |n: usize| if n == 1 { "1 dimension".into() } else { format!("{n} dimensions") };
    if !not.is_empty() {
        let n: usize = not.values().sum();
        let said: Vec<String> = not.iter().map(|(why, n)| format!("{n} {why}")).collect();
        let (were, them) = if n == 1 { ("was", "it") } else { ("were", "them") };
        warnings.push(format!("{file}: {} {were} not imported ({}), so Gerbers and drawings made here lack {them}: draw {them} again here if you need {them}. An Altium export that starts from the Altium originals, into another folder, keeps {them}", count(n), said.join("; ")));
    }
    if placed > 0 {
        warnings.push(format!("{file}: the text of {} was placed by hand in Altium and is centred on the dimension line here: check it before making drawings or Gerbers", count(placed)));
    }
    if symbols > 0 {
        warnings.push(format!("{file}: the text of {} has characters other than plain letters and digits, which may look different here than in Altium: check it before making drawings or Gerbers", count(symbols)));
    }
    out
}

/// Altium's name of a DIMENSIONKIND.
fn kind_name(kind: i64) -> String {
    match kind {
        1 => "linear".into(),
        2 => "angular".into(),
        3 => "radial".into(),
        4 => "leader".into(),
        5 => "datum".into(),
        6 => "baseline".into(),
        7 => "center".into(),
        9 => "linear diameter".into(),
        10 => "radial diameter".into(),
        k => format!("kind {k}"),
    }
}

/// One record, or what keeps it from being read.
fn dimension(cx: &Ctx, d: &PcbDoc, r: &RuleRecord) -> Result<Dimension, String> {
    let code = r.get_i64("DIMENSIONKIND").unwrap_or(0);
    let name = kind_name(code);
    if !matches!(code, 1 | 3 | 4 | 10) {
        return Err(name);
    }
    let odd = |what: &str| format!("{name} with {what}");
    let layer = r.get("LAYER").and_then(|l| AL::from_v7_name(&l)).ok_or_else(|| odd("no layer that is known"))?;
    let point = |x: &str, y: &str| Some(pt(len(r.get(x))?, len(r.get(y))?));
    let ends: Vec<Point> = (0..).map_while(|n| point(&format!("REFERENCE{n}POINTX"), &format!("REFERENCE{n}POINTY"))).collect();
    let text = |key: &str| r.get(key).unwrap_or_default().replace('\u{ff}', " ");
    let mut dim = Dimension::new(DimKind::Linear, cx.layer(layer), vec![]);
    dim.offset = 0;
    dim.format = DimFormat::Plain;
    dim.text_height = len(r.get("TEXTHEIGHT")).filter(|h| *h > 0).ok_or_else(|| odd("no text height"))?;
    dim.line_width = len(r.get("LINEWIDTH")).filter(|w| *w > 0).ok_or_else(|| odd("no line width"))?;
    if code == 4 {
        if r.get("SHAPE").is_some_and(|s| !s.eq_ignore_ascii_case("NONE")) || r.get_bool("DOT") == Some(true) {
            return Err(odd("a shape around its text or a dot"));
        }
        dim.kind = DimKind::Leader;
        dim.text = text("TEXTFORMAT");
        dim.prefix = String::new();
        dim.points = ends;
    } else {
        if r.get("TEXTFORMAT").as_deref() != Some("10") {
            return Err(odd("a value format that is not known"));
        }
        dim.unit = match r.get("TEXTDIMENSIONUNIT").as_deref() {
            Some("Millimeters") => DimUnit::Mm,
            Some("Mils") => DimUnit::Mil,
            Some("Centimeters") => DimUnit::Cm,
            other => return Err(odd(&format!("a unit that is not read ({})", other.unwrap_or("none")))),
        };
        dim.precision = r.get_i64("TEXTPRECISION").and_then(|p| u8::try_from(p).ok()).filter(|p| *p <= 6).ok_or_else(|| odd("no precision"))?;
        dim.prefix = text("TEXTPREFIX");
        dim.suffix = text("TEXTSUFFIX");
        let [from, to] = ends[..] else { return Err(odd("other than two points")) };
        if code == 1 {
            // Altium's dimension line starts at X1,Y1, square to the first point.
            let angle = num(r.get("ANGLE")).rem_euclid(360.0);
            let (sin, cos) = angle.to_radians().sin_cos();
            let out = point("X1", "Y1").ok_or_else(|| odd("no dimension line"))? - from;
            let (x, y) = (out.x as f64, out.y as f64);
            if (x * cos + y * sin).abs() > 5_000.0 {
                return Err(odd("a layout that is not known"));
            }
            dim.angle = angle;
            dim.offset = (y * cos - x * sin).round() as Coord;
            dim.points = ends;
        } else {
            // The first point is the centre of the arc, the second where the leader ends.
            let arc = r.get("REFERENCE0OBJECTSTRING").filter(|o| o == "Arc").and_then(|_| d.arcs().get(usize::try_from(r.get_i64("REFERENCE0PRIM")?).ok()?));
            let arc = arc.ok_or_else(|| odd("no arc it measures"))?;
            let (dx, dy) = ((to.x - from.x) as f64, (to.y - from.y) as f64);
            let far = dx.hypot(dy);
            if far < 1_000.0 || super::p(arc.cx(), arc.cy()).distance(from) > 5_000.0 {
                return Err(odd("a layout that is not known"));
            }
            let k = super::nm(arc.radius()) as f64 / far;
            dim.kind = if code == 3 { DimKind::Radial } else { DimKind::Diameter };
            dim.points = vec![from, from + pt((dx * k).round() as Coord, (dy * k).round() as Coord)];
            dim.label_at = Some(to);
        }
    }
    match dim.problem() {
        Some(_) => Err(odd("points that cannot be drawn")),
        None => Ok(dim),
    }
}
