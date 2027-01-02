//! More real parts: a dual op-amp with units, an HC-49 SMD crystal and the JST SH connectors.
//! Dimensions come from the manufacturers' drawings as far as the footprint generators know them,
//! and were compared with KiCad's stock footprints; none of these parts is marked verified.

use super::generate::{Items, label, line, part, pin1_marker};
use super::{LINE, Part, mms, smd, two_pin_symbol};
use coppercraft_model::Param;
use coppercraft_model::sch::{Shape, Symbol};

/// LM358 (TI, SOIC-8): the generic dual op-amp units from [`crate::multi`] with the LM358 pinout.
pub fn lm358() -> Part {
    let mut p = crate::multi::dual_opamp();
    p.id = "LM358DR".into();
    p.description = "LM358 dual operational amplifier, 3 to 32 V single supply, SOIC-8. Units: A (1, 2, 3 and supply 8, 4), B (5, 6, 7)".into();
    p.mpn = "LM358DR".into();
    p.manufacturer = "Texas Instruments".into();
    p.params.push(Param { name: "Value".into(), value: "LM358".into() });
    p
}

fn crystal2_symbol() -> Symbol {
    let shapes = vec![
        Shape::Line { a: super::mils(-40.0, 60.0), b: super::mils(-40.0, -60.0), width: LINE * 2 },
        Shape::Line { a: super::mils(40.0, 60.0), b: super::mils(40.0, -60.0), width: LINE * 2 },
        Shape::Rect { a: super::mils(-20.0, 50.0), b: super::mils(20.0, -50.0), width: LINE, filled: false },
        line((-100.0, 0.0), (-40.0, 0.0)),
        line((40.0, 0.0), (100.0, 0.0)),
    ];
    let mut s = two_pin_symbol(shapes, ["1", "2"], ["1", "2"], 100.0);
    label(&mut s, 80.0);
    s
}

/// HC-49/SMD (HC-49/US surface mount) crystal, two pads 4.5 x 2.0 mm centred 8.5 mm apart.
pub fn hc49_smd() -> Part {
    let mut it = Items::default();
    for (n, x) in [("1", -4.25), ("2", 4.25)] {
        it.add(smd(n, mms(x, 0.0), mms(4.5, 2.0)));
    }
    it.line((-5.96, 2.61), (5.96, 2.61));
    it.line((-5.96, -2.61), (5.96, -2.61));
    pin1_marker(&mut it, (-5.7, -2.35, 5.7, 2.35));
    part("XTAL-HC49-SMD", "Y", "Crystal, HC-49/SMD, 2 pads", "16M", crystal2_symbol(), it.finish("Crystal_SMD_HC49-SD", ""))
}

/// JST SH 1.0 mm connector, side entry, surface mount (SM02B-SRSS-TB to SM06B-SRSS-TB), with the two mounting tabs as pin M1 (named MP).
pub fn jst_sh(pins: usize) -> Option<Part> {
    if !(2..=6).contains(&pins) {
        return None;
    }
    let mut it = Items::default();
    let half = (pins as f64 - 1.0) / 2.0;
    for i in 0..pins {
        it.add(smd(&(i + 1).to_string(), mms(i as f64 - half, 2.0), mms(0.6, 1.55)));
    }
    for s in [-1.0, 1.0] {
        it.add(smd("M1", mms(s * (half + 1.3), -1.875), mms(1.2, 1.8)));
    }
    it.line((-(half + 2.1), -3.2), (half + 2.1, -3.2));
    let mut p = part(
        &format!("JST-SH-{pins}-SIDE"),
        "J",
        &format!("JST SH, {pins} pins, 1.0 mm pitch, SMD side entry, SM{pins:02}B-SRSS-TB (M1 are the mounting tabs)"),
        "",
        crate::connectors::wire_header(pins, true),
        it.finish(&format!("JST_SH_SM{pins:02}B-SRSS-TB_1x{pins:02}-1MP_P1.00mm_Horizontal"), ""),
    );
    p.mpn = format!("SM{pins:02}B-SRSS-TB");
    p.manufacturer = "JST".into();
    p.params.push(Param { name: "Value".into(), value: format!("SH {pins}P") });
    Some(p)
}

/// LM75AD (NXP, SO8): I2C temperature sensor. Pin table from the LM75A datasheet rev. 04 (10 July 2007),
/// table 3. NXP gives the SOT96-1 package outline but no land pattern, so the pads are the standard
/// SOIC-8 ones (IPC-7351B, as in KiCad); the outline's lead pitch and tip span fit them.
pub fn lm75ad() -> Part {
    use super::generate::{Side, typed_symbol};
    use coppercraft_model::sch::PinType::{Input, Io, OpenCollector, Power};
    let sym = typed_symbol(&[
        ("SDA", "1", Side::Left, Io),
        ("SCL", "2", Side::Left, Input),
        ("OS", "3", Side::Left, OpenCollector),
        ("GND", "4", Side::Bottom, Power),
        ("A2", "5", Side::Right, Input),
        ("A1", "6", Side::Right, Input),
        ("A0", "7", Side::Right, Input),
        ("VCC", "8", Side::Top, Power),
    ]);
    let mut p = part("LM75AD", "U", "LM75A digital temperature sensor and thermal watchdog, I2C, 2.8 to 5.5 V, SO8", "LM75A", sym, crate::generate::soic(8, 1.27));
    p.mpn = "LM75AD".into();
    p.manufacturer = "NXP".into();
    p.datasheet = "https://www.nxp.com/docs/en/data-sheet/LM75A.pdf".into();
    p.datasheet_rev = "Rev. 04, 10 July 2007".into();
    p.footprint_source = Some(serde_json::json!({
        "kind": "datasheet_package_outline", "document": p.datasheet, "revision": "Rev. 04, fig 13 SOT96-1 (SO8), page 17",
        "dims": "e 1.27, HE 5.8 to 6.2, E 3.8 to 4.0, Lp 0.4 to 1.0, bp 0.36 to 0.49",
        "note": "no land pattern in the datasheet; pads follow IPC-7351B SOIC-8 (KiCad Package_SO SOIC-8_3.9x4.9mm_P1.27mm)",
    }));
    p
}

pub fn all() -> Vec<Part> {
    let mut v = vec![lm358(), hc49_smd(), lm75ad()];
    v.extend((2..=6).filter_map(jst_sh));
    v.extend(super::more::all());
    v.extend(super::sockets::all());
    v
}
