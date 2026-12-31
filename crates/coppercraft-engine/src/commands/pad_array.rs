//! Place > Pad Array on a board: a row, grid or circle of free pads (test points, a connector
//! made of loose pads, mounting pads round a hole), each one as pcb.place.pad would place it.

use super::{Len, P};
use crate::{Command, Error, params};
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::pcb;
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PLACE_PAD_ARRAY]
}

/// The most pads one array may place.
const MOST: usize = 1000;

#[derive(Deserialize)]
struct A {
    #[serde(default)]
    board: usize,
    /// The first pad of a row or grid, or the centre of a circle.
    at: P,
    count: usize,
    pitch: Option<P>,
    #[serde(default = "one")]
    rows: usize,
    row_pitch: Option<P>,
    radius: Option<Len>,
    #[serde(default)]
    from: f64,
    step: Option<f64>,
    #[serde(default = "yes")]
    turn: bool,
    #[serde(default)]
    prefix: String,
    first: Option<u64>,
    #[serde(default)]
    angle: f64,
    /// What every pad shares, as pcb.place.pad takes it.
    size: Option<Value>,
    hole: Option<Value>,
    shape: Option<Value>,
    layer: Option<Value>,
    net: Option<Value>,
}

fn one() -> usize {
    1
}

fn yes() -> bool {
    true
}

/// Where each pad goes and how far it turns, in placing order.
fn spots(a: &A) -> Result<Vec<(Point, f64)>, Error> {
    if a.count == 0 || a.rows == 0 || a.count.saturating_mul(a.rows) > MOST {
        return Err(Error::Refused(format!("give `count` (and `rows`) for 1 to {MOST} pads in all")));
    }
    let at = a.at.pt();
    if let Some(r) = &a.radius {
        if a.pitch.is_some() || a.rows > 1 {
            return Err(Error::Refused("a pad array is a circle (`radius`) or rows (`pitch`), not both".into()));
        }
        if r.0 <= 0 {
            return Err(Error::Refused("a circle of pads needs a `radius` above zero, e.g. \"radius\": \"5mm\"".into()));
        }
        let step = a.step.unwrap_or(360.0 / a.count as f64);
        if step == 0.0 && a.count > 1 {
            return Err(Error::Refused("a circle of pads needs a non-zero `step` between pads, or leave it out to space them evenly".into()));
        }
        return Ok((0..a.count)
            .map(|i| {
                let t = a.from + step * i as f64;
                let p = pt(at.x + (r.0 as f64 * t.to_radians().cos()).round() as i64, at.y + (r.0 as f64 * t.to_radians().sin()).round() as i64);
                (p, if a.turn { (a.angle + t).rem_euclid(360.0) } else { a.angle })
            })
            .collect());
    }
    let step = match (a.pitch, a.count) {
        (Some(p), _) => p.pt(),
        (None, 1) => pt(0, 0),
        (None, _) => return Err(Error::Refused("a row of pads needs a `pitch` [dx, dy] from one pad to the next, e.g. [\"2.54mm\", \"0mm\"], or a `radius` for a circle".into())),
    };
    if step == pt(0, 0) && a.count > 1 {
        return Err(Error::Refused("a row of pads needs a non-zero `pitch` [dx, dy] from one pad to the next".into()));
    }
    let row = match (a.row_pitch, a.rows) {
        (Some(p), _) => p.pt(),
        (None, 1) => pt(0, 0),
        (None, _) => return Err(Error::Refused("several `rows` need a `row_pitch` [dx, dy] from one row to the next".into())),
    };
    if row == pt(0, 0) && a.rows > 1 {
        return Err(Error::Refused("several `rows` need a non-zero `row_pitch` [dx, dy] from one row to the next".into()));
    }
    Ok((0..a.rows).flat_map(|r| (0..a.count).map(move |i| (at + step * i as i64 + row * r as i64, a.angle))).collect())
}

/// Where the pads of a pcb.place.pad_array call would go and how far each turns, without placing
/// them (the app's preview under the cursor).
pub fn layout(v: &Value) -> crate::Result<Vec<(Point, f64)>> {
    spots(&params("pcb.place.pad_array", v.clone())?)
}

/// The next number after the free pads already called `prefix` and a number.
pub fn next_number(b: &pcb::Board, prefix: &str) -> u64 {
    b.items
        .iter()
        .filter_map(|i| match &i.kind {
            pcb::Kind::Pad(p) => p.name.strip_prefix(prefix).and_then(|n| n.parse::<u64>().ok()),
            _ => None,
        })
        .max()
        .map_or(1, |n| n.saturating_add(1))
}

cmd!(PLACE_PAD_ARRAY, "pcb.place.pad_array", "Pad Array", "Place a row, grid or circle of free pads in one step: test points, a connector of loose pads, mounting pads round a hole. Rows: `count` pads from `at`, each `pitch` [dx, dy] on from the last, and with `rows` and `row_pitch` the row repeats. Circle: `count` pads on `radius` round the centre `at`, from angle `from` every `step` degrees (default evenly all round), turned with the circle unless `turn` is false. Pads are named `prefix` plus a number from `first` (default the next free one). A `pitch`, `row_pitch` or `step` of zero is refused when it repeats pads, and `first` must leave room for every pad. Size, hole, shape, layer, net and angle are as pcb.place.pad. Returns the pad `ids` and `names`.", edits: true,
    example: json!({"board": 0, "at": ["5mm", "5mm"], "count": 4, "pitch": ["2.54mm", "0mm"], "size": ["1.7mm", "1.7mm"], "hole": "1mm", "prefix": "TP", "net": "GND"}),
    run: |s, v| {
        let a: A = params("pcb.place.pad_array", v)?;
        let spots = spots(&a)?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {} (the project has {})", a.board, s.project.boards.len())))?;
        let first = a.first.unwrap_or_else(|| next_number(b, &a.prefix));
        if spots.len() > 1 && first.checked_add(spots.len() as u64 - 1).is_none() {
            return Err(Error::Refused(format!("`first` {first} is too large for {} pads: use a smaller number", spots.len())));
        }
        let place = s.command("pcb.place.pad").ok_or_else(|| Error::Refused("pcb.place.pad is missing".into()))?;
        let mut one = json!({"board": a.board});
        for (k, x) in [("size", &a.size), ("hole", &a.hole), ("shape", &a.shape), ("layer", &a.layer), ("net", &a.net)] {
            if let Some(x) = x {
                one[k] = x.clone();
            }
        }
        let (mut ids, mut names) = (vec![], vec![]);
        for (i, (at, angle)) in spots.into_iter().enumerate() {
            let name = format!("{}{}", a.prefix, first + i as u64);
            let mut p = one.clone();
            p["at"] = json!([at.x, at.y]);
            p["angle"] = json!(angle);
            p["name"] = json!(name);
            let r = (place.run)(s, p).map_err(|e| Error::Refused(format!("pad {name}: {e}")))?;
            ids.push(r["id"].clone());
            names.push(name);
        }
        let message = match names.as_slice() {
            [one] => format!("Placed pad {one}"),
            [first, .., last] => format!("Placed {} pads, {first} to {last}", names.len()),
            [] => String::new(),
        };
        Ok(json!({"ids": ids, "names": names, "message": message}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::pcb::{Kind, Layer};
    use serde_json::json;

    fn board() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s
    }

    fn pads(s: &Session) -> Vec<(String, i64, i64, f64)> {
        s.project.boards[0].items.iter().filter_map(|i| match &i.kind {
            Kind::Pad(p) => Some((p.name.clone(), p.at.x, p.at.y, p.angle)),
            _ => None,
        }).collect()
    }

    #[test]
    fn a_grid_of_test_points_numbers_on_from_the_last() {
        let mut s = board();
        s.run("pcb.place.pad", json!({"at": ["1mm", "1mm"], "name": "TP1"})).unwrap();
        let r = s.run("pcb.place.pad_array", json!({"at": ["5mm", "5mm"], "count": 3, "pitch": ["2.54mm", "0mm"], "rows": 2, "row_pitch": ["0mm", "2.54mm"], "size": ["1.7mm", "1.7mm"], "hole": "1mm", "prefix": "TP", "net": "GND"})).unwrap();
        assert_eq!(r["names"], json!(["TP2", "TP3", "TP4", "TP5", "TP6", "TP7"]));
        let p = pads(&s);
        assert_eq!(p.len(), 7);
        assert_eq!((p[3].1, p[3].2), (10_080_000, 5_000_000), "the third pad of the first row");
        assert_eq!((p[4].1, p[4].2), (5_000_000, 7_540_000), "the second row starts over the first");
        let b = &s.project.boards[0];
        let gnd = b.nets.iter().position(|n| n.name == "GND").unwrap();
        for i in &b.items[1..] {
            let Kind::Pad(pad) = &i.kind else { panic!() };
            assert_eq!((i.net.map(|n| n.0 as usize), pad.layer, pad.hole.as_ref().map(|h| h.diameter)), (Some(gnd), Layer::MultiLayer, Some(1_000_000)));
        }
    }

    #[test]
    fn a_circle_of_pads_turns_with_the_circle() {
        let mut s = board();
        s.run("pcb.place.pad_array", json!({"at": ["20mm", "15mm"], "count": 4, "radius": "5mm", "from": 90, "size": ["1mm", "2mm"]})).unwrap();
        let p = pads(&s);
        assert_eq!(p.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["1", "2", "3", "4"]);
        assert_eq!((p[0].1, p[0].2, p[0].3), (20_000_000, 20_000_000, 90.0));
        assert_eq!((p[1].1, p[1].2, p[1].3), (15_000_000, 15_000_000, 180.0));
        s.run("pcb.place.pad_array", json!({"at": ["20mm", "15mm"], "count": 2, "radius": "3mm", "step": 45, "turn": false, "angle": 10, "prefix": "M"})).unwrap();
        let p = pads(&s);
        assert_eq!((p[5].0.as_str(), p[5].3), ("M2", 10.0));
    }

    #[test]
    fn a_bad_array_says_what_to_give_and_places_nothing() {
        let mut s = board();
        for (v, want) in [
            (json!({"at": [0, 0], "count": 3}), "pitch"),
            (json!({"at": [0, 0], "count": 3, "pitch": ["1mm", 0], "rows": 2}), "row_pitch"),
            (json!({"at": [0, 0], "count": 0, "pitch": ["1mm", 0]}), "count"),
            (json!({"at": [0, 0], "count": 3, "radius": "2mm", "pitch": ["1mm", 0]}), "not both"),
            (json!({"at": [0, 0], "count": 3, "pitch": ["1mm", 0], "size": ["1mm", "1mm"], "hole": "2mm"}), "pad 1"),
        ] {
            let e = s.run("pcb.place.pad_array", v).unwrap_err().to_string();
            assert!(e.contains(want), "{e}");
        }
        assert!(pads(&s).is_empty());
    }
}
