//! Parts drawn as several units, like a dual op-amp: each unit is placed on its own (U1A, U1B)
//! and they share one designator, one footprint and one BOM line.

use super::{LINE, Part, mils, pin};
use crate::generate::{label, line, part};
use coppercraft_model::geom::mil;
use coppercraft_model::sch::{PinType, Shape, Symbol};

/// One op-amp unit: a triangle with + and - inputs on the left and the output at the point. Unit A
/// also carries the supply pins, on the top and bottom edges.
fn opamp_unit(inp: &str, inm: &str, out: &str, supply: Option<(&str, &str)>) -> Symbol {
    let mut s = Symbol::default();
    let tri = [(-300.0, 300.0), (-300.0, -300.0), (300.0, 0.0)];
    s.shapes.push(Shape::Polygon { points: tri.iter().map(|p| mils(p.0, p.1)).collect(), width: LINE, filled: false });
    s.shapes.push(line((-260.0, 100.0), (-200.0, 100.0)));
    s.shapes.push(line((-230.0, 130.0), (-230.0, 70.0)));
    s.shapes.push(line((-260.0, -100.0), (-200.0, -100.0)));
    let mut add = |num: &str, name: &str, at: (f64, f64), angle: f64, t: PinType| {
        let mut p = pin(num, name, mils(at.0, at.1), angle, mil(200.0));
        p.electrical = t;
        // The + and - drawn in the body already name the inputs.
        p.hide_name = t == PinType::Input;
        s.pins.push(p);
    };
    add(inp, "IN+", (-300.0, 100.0), 180.0, PinType::Input);
    add(inm, "IN-", (-300.0, -100.0), 180.0, PinType::Input);
    add(out, "OUT", (300.0, 0.0), 0.0, PinType::Output);
    if let Some((vp, vn)) = supply {
        add(vp, "V+", (-100.0, 200.0), 90.0, PinType::Power);
        add(vn, "V-", (-100.0, -200.0), 270.0, PinType::Power);
    }
    label(&mut s, 330.0);
    s
}

/// A generic dual op-amp in SOIC-8 with the common pinout (LM358, TL072 and friends): unit A is
/// pins 1 to 3 plus the supply (8, 4), unit B is pins 5 to 7.
pub fn dual_opamp() -> Part {
    let a = opamp_unit("3", "2", "1", Some(("8", "4")));
    let b = opamp_unit("5", "6", "7", None);
    let mut p = part("OPAMP-DUAL-SOIC8", "U", "Generic dual op-amp, SOIC-8 (LM358 pinout): units A (1 OUT, 2 IN-, 3 IN+, 8 V+, 4 V-) and B (7 OUT, 6 IN-, 5 IN+)", "", a.clone(), crate::generate::soic(8, 1.27));
    p.units = vec![a, b];
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_opamp_marks_each_input_once_and_has_a_filled_body() {
        let units = dual_opamp().units;
        assert_eq!(units.len(), 2, "a dual op-amp has two units");
        for (i, unit) in units.iter().enumerate() {
            assert_eq!(unit.pins.len(), [5, 3][i], "unit {} pin count", i + 1);
            assert!(unit.shapes.iter().any(|s| matches!(s, Shape::Polygon { .. })), "a closed body is a polygon, so it fills");
            for p in &unit.pins {
                assert_eq!(p.hide_name, p.name.starts_with("IN"), "{}", p.name);
            }
        }
    }
}
