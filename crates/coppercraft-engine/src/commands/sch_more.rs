//! More schematic placement: off sheet connectors, elliptical arcs and the differential pair
//! directive (a parameter set that marks two nets as a pair for the PCB).

use super::{Len, P, push_sch};
use crate::{Command, Error, params};
use coppercraft_model::geom::{Point, mil, pt};
use coppercraft_model::{Param, pcb, sch};
use serde::Deserialize;
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&OFF_SHEET_CONNECTOR, &ELLIPTICAL_ARC, &DIFF_PAIR_DIRECTIVE]
}

cmd!(OFF_SHEET_CONNECTOR, "sch.place.off_sheet_connector", "Off Sheet Connector", "Place an off sheet connector named `name`. Every connector with the same name, on any sheet, is the same net, even in a hierarchical design where plain ports only join through sheet symbols. A horizontal one connects at its left end `at` (`width` defaults to fit the name, at least 600mil); `vertical` stands it up.", edits: true,
    example: json!({"sheet": 0, "at": ["500mil", "1000mil"], "name": "SIG"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, at: P, name: String, width: Option<Len>, #[serde(default)] vertical: bool }
        let a: A = params("sch.place.off_sheet_connector", v)?;
        if a.name.trim().is_empty() {
            return Err(Error::Refused("an off sheet connector needs a `name`; connectors with the same name join".into()));
        }
        if a.width.is_some_and(|l| l.0 <= 0) {
            return Err(Error::Refused("the connector's `width` must be more than 0, such as \"600mil\"".into()));
        }
        let width = a.width.map_or_else(|| sch::Port::fit_width(&a.name).max(mil(600.0)), |l| l.0);
        push_sch(s, a.sheet, sch::Kind::Port(sch::Port { at: a.at.pt(), name: a.name, io: sch::PortIo::OffSheet, width, height: mil(100.0), vertical: a.vertical, ..Default::default() }))
    });

cmd!(ELLIPTICAL_ARC, "sch.place.drawing_tools.elliptical_arc", "Elliptical Arc", "Draw part of an ellipse: `centre`, `radius` as [rx, ry], from angle `start` to angle `end` in degrees counter-clockwise (defaults 0 to 90). It is only drawing, drawn as Bezier curves. `width` defaults to 10mil.", edits: true,
    example: json!({"sheet": 0, "centre": ["2000mil", "2000mil"], "radius": ["800mil", "400mil"], "start": 0, "end": 180}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, centre: P, radius: P, #[serde(default)] start: f64, end: Option<f64>, width: Option<Len> }
        let a: A = params("sch.place.drawing_tools.elliptical_arc", v)?;
        let (rx, ry) = (a.radius.0.0, a.radius.1.0);
        if rx <= 0 || ry <= 0 {
            return Err(Error::Refused("`radius` is [rx, ry], both above zero".into()));
        }
        let width = a.width.map_or(mil(10.0), |l| l.0);
        if width <= 0 {
            return Err(Error::Refused("the arc's `width` must be more than 0, such as \"10mil\"".into()));
        }
        let start = a.start.rem_euclid(360.0);
        let sweep = match a.end {
            None => 90.0,
            Some(end) => {
                let s = (end.rem_euclid(360.0) - start).rem_euclid(360.0);
                if s <= 1e-6 || 360.0 - s <= 1e-6 { 360.0 } else { s }
            }
        };
        let points = ellipse_bezier(a.centre.pt(), rx, ry, start, sweep);
        push_sch(s, a.sheet, sch::Kind::Shape(sch::Shape::Bezier { points, width }))
    });

/// An elliptical arc as cubic Bezier points (start, two controls, end, two controls, end...), at
/// most 90 degrees per piece.
fn ellipse_bezier(c: Point, rx: i64, ry: i64, start: f64, sweep: f64) -> Vec<Point> {
    let n = (sweep / 90.0).ceil().max(1.0) as usize;
    let dt = (sweep / n as f64).to_radians();
    let k = 4.0 / 3.0 * (dt / 4.0).tan();
    let at = |t: f64| (rx as f64 * t.cos(), ry as f64 * t.sin());
    let tan = |t: f64| (-(rx as f64) * t.sin(), ry as f64 * t.cos());
    let p = |(x, y): (f64, f64)| pt(c.x + x.round() as i64, c.y + y.round() as i64);
    let mut out = vec![];
    for i in 0..n {
        let t0 = start.to_radians() + dt * i as f64;
        let t1 = t0 + dt;
        let (a, b) = (at(t0), at(t1));
        let (da, db) = (tan(t0), tan(t1));
        if i == 0 { out.push(p(a)) }
        out.push(p((a.0 + k * da.0, a.1 + k * da.1)));
        out.push(p((b.0 - k * db.0, b.1 - k * db.1)));
        out.push(p(b));
    }
    out
}

cmd!(DIFF_PAIR_DIRECTIVE, "sch.place.directives.differential_pair", "Differential Pair", "Mark a net as one side of a differential pair: place the directive with its tip `at` a point on a wire of the net. `name` is the pair (both nets use the same name), `polarity` is positive or negative. Updating the PCB then creates the pair, so it routes as two coupled tracks. Returns `net` when the tip touches one. On a blanket edge, it pairs the enclosed _P/_N nets instead.", edits: true,
    example: json!({"sheet": 0, "at": ["1000mil", "1000mil"], "name": "USB", "polarity": "positive"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, at: P, name: String, polarity: String }
        let a: A = params("sch.place.directives.differential_pair", v)?;
        let at = a.at.pt();
        let pol = match a.polarity.to_ascii_lowercase().as_str() {
            "positive" | "+" | "p" => "Positive",
            "negative" | "-" | "n" => "Negative",
            _ => return Err(Error::Refused("`polarity` is positive or negative".into())),
        };
        if super::blanket::on_blanket_edge(&s.project, a.sheet, at) {
            return push_sch(s, a.sheet, sch::Kind::ParameterSet(sch::ParameterSet {
                at,
                angle: 0.0,
                name: "Differential Pair".into(),
                params: vec![Param { name: "DifferentialPairs".into(), value: "True".into() }],
                ..Default::default()
            }));
        }
        if a.name.trim().is_empty() {
            return Err(Error::Refused("give the pair a `name`; its positive and negative nets share it".into()));
        }
        let ps = vec![Param { name: "DifferentialPair".into(), value: a.name }, Param { name: "Polarity".into(), value: pol.into() }];
        let mut out = push_sch(s, a.sheet, sch::Kind::ParameterSet(sch::ParameterSet { at, angle: 0.0, name: String::new(), params: ps, ..Default::default() }))?;
        let netlist = coppercraft_connect::netlist(&s.project);
        let id = coppercraft_model::Id(out["id"].as_u64().unwrap_or(0));
        match super::drawing::touching_net(s, a.sheet, id, &netlist) {
            Some(n) => out["net"] = json!(n),
            None => out["warning"] = json!("its tip touches no net yet; move it (edit.move) so the tip sits on a wire"),
        }
        Ok(out)
    });

/// The pair a net's `DifferentialPair` parameter puts it in, and whether it is the positive side.
pub(super) fn pair_of(net: &str, ps: &[Param]) -> Option<(String, bool)> {
    let name = coppercraft_model::param(ps, "DifferentialPair").filter(|n| !n.is_empty())?;
    // Altium's directive says only `True`: the net's name (_P / _N) says which pair and side.
    match name.to_ascii_lowercase().as_str() {
        "false" => None,
        "true" => super::blanket::pair_side(net),
        _ => Some((name.to_string(), !coppercraft_model::param(ps, "Polarity").is_some_and(|p| p.eq_ignore_ascii_case("negative")))),
    }
}

/// Differential pairs named by `DifferentialPair` and `Polarity` parameters on nets. A pair needs
/// both sides; returns the names of pairs that were added.
pub fn pairs_from_netlist(b: &mut pcb::Board, netlist: &coppercraft_connect::Netlist) -> Vec<String> {
    let mut sides: std::collections::BTreeMap<String, (Option<String>, Option<String>)> = Default::default();
    for (net, ps) in &netlist.params {
        let Some((name, positive)) = pair_of(net, ps) else { continue };
        let e = sides.entry(name).or_default();
        if positive { e.0 = Some(net.clone()) } else { e.1 = Some(net.clone()) }
    }
    let mut added = vec![];
    for (name, (positive, negative)) in sides {
        let (Some(positive), Some(negative)) = (positive, negative) else { continue };
        if b.pairs.iter().any(|p| p.name == name) { continue }
        b.pairs.push(pcb::DiffPair { name: name.clone(), positive, negative });
        added.push(name);
    }
    added
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    fn session() -> Session {
        let mut s = crate::session();
        s.run("project.new", json!({"name": "T"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        s
    }

    #[test]
    fn off_sheet_connectors_join_nets_across_sheets() {
        let mut s = session();
        s.run("sch.sheet.add", json!({"name": "Other"})).unwrap();
        // A hierarchical project needs a sheet symbol; plain same-named ports would stay apart.
        s.run("sch.sheet.add", json!({"name": "Child"})).unwrap();
        s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["3000mil", "3000mil"], "child_sheet": "Child"})).unwrap();
        for (sheet, des) in [(0, "R1"), (1, "R2")] {
            s.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": des})).unwrap();
            s.run("sch.place.wire", json!({"sheet": sheet, "points": [["800mil", "1000mil"], ["600mil", "1000mil"]]})).unwrap();
            let r = s.run("sch.place.off_sheet_connector", json!({"sheet": sheet, "at": ["600mil", "1000mil"], "name": "FAR"})).unwrap();
            assert!(r["id"].as_u64().is_some());
        }
        let n = coppercraft_connect::netlist(&s.project);
        assert_eq!(n.net_of("R1", "1"), Some("FAR"), "{n:#?}");
        assert_eq!(n.net_of("R2", "1"), Some("FAR"));
        assert!(s.run("sch.place.off_sheet_connector", json!({"sheet": 0, "at": [0, 0], "name": " "})).is_err());
    }

    #[test]
    fn an_elliptical_arc_starts_and_ends_on_the_ellipse() {
        let mut s = session();
        s.run("sch.place.drawing_tools.elliptical_arc", json!({"sheet": 0, "centre": ["2000mil", "2000mil"], "radius": ["800mil", "400mil"], "start": 0, "end": 180})).unwrap();
        let coppercraft_model::sch::Kind::Shape(coppercraft_model::sch::Shape::Bezier { points, .. }) = &s.project.sheets[0].items[0].kind else { panic!("not a bezier") };
        assert_eq!(points.len(), 7, "two quarter pieces");
        let (c, mil) = (2000.0 * 25_400.0, 25_400.0);
        let first = points[0];
        let last = points[6];
        assert!((first.x as f64 - (c + 800.0 * mil)).abs() < 2.0 && (first.y as f64 - c).abs() < 2.0);
        assert!((last.x as f64 - (c - 800.0 * mil)).abs() < 2.0 && (last.y as f64 - c).abs() < 2.0);
        // The middle of the arc is the top of the ellipse.
        let mid = points[3];
        assert!((mid.x as f64 - c).abs() < 2.0 && (mid.y as f64 - (c + 400.0 * mil)).abs() < 2.0);
        assert!(s.run("sch.place.drawing_tools.elliptical_arc", json!({"sheet": 0, "centre": [0, 0], "radius": [0, "1mm"]})).is_err());
    }

    #[test]
    fn differential_pair_directives_make_a_pair_on_the_board() {
        let mut s = session();
        for (i, (des, net, pol)) in [("R1", "DP", "positive"), ("R2", "DN", "negative")].into_iter().enumerate() {
            let y = format!("{}mil", 1000 + 1000 * i);
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", y], "designator": des})).unwrap();
            s.run("sch.place.wire", json!({"sheet": 0, "points": [["800mil", y], ["600mil", y]]})).unwrap();
            s.run("sch.place.net_label", json!({"sheet": 0, "at": ["600mil", y], "text": net})).unwrap();
            let r = s.run("sch.place.directives.differential_pair", json!({"sheet": 0, "at": ["700mil", y], "name": "USB", "polarity": pol})).unwrap();
            assert_eq!(r["net"], net, "{r}");
        }
        assert!(s.run("sch.place.directives.differential_pair", json!({"sheet": 0, "at": [0, 0], "name": "USB", "polarity": "up"})).is_err());
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        let pairs = &s.project.boards[0].pairs;
        assert_eq!(pairs.len(), 1, "{pairs:?}");
        assert_eq!((pairs[0].name.as_str(), pairs[0].positive.as_str(), pairs[0].negative.as_str()), ("USB", "DP", "DN"));
        s.project.sheets[0].items.retain(|i| !matches!(i.kind, coppercraft_model::sch::Kind::ParameterSet(_)));
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        assert!(s.project.boards[0].pairs.is_empty());
    }
}
