//! The standard library: a folder of `.cclib` files, one per family (`passives/resistors.cclib`,
//! `connectors/headers.cclib`...), generated from parameters so it can be rebuilt byte for byte
//! (`coppercraft-cli lib generate --out <dir>`). Footprints come from the IPC-7351B equations in
//! [`crate::ipc`] at nominal density where a JEDEC or typical outline is known, else from the
//! parametric generators in [`crate::generate`]; nothing is drawn by hand.
//!
//! Parts are MPN-first: a part whose orderable number is known ([`crate::mpn`] or a well-known
//! generic) is named by it, the rest carry the package and value and leave the MPN empty. No part
//! is verified: each records the numbers its footprint was made from (`footprint_source`) so a
//! reviewer can check them against the datasheet of the part they buy.

use crate::generate::{self, Items, Side, capacitor_symbol, ic_symbol, label, led_symbol, part, resistor_symbol};
use crate::{Error, Part, cclib, ipc, mms, mpn, tht};
use coppercraft_model::Param;
use coppercraft_model::geom::{mil, mm};
use coppercraft_model::pcb::{self, Footprint, Hole, Layer, Pad, PadShape};
use coppercraft_model::sch::Symbol;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;

mod cm5_footprint;
mod cm5_symbol;

/// The manifest's format line, and its file name in the library folder.
pub const MANIFEST_FORMAT: &str = "coppercraft-library 1";
pub const MANIFEST: &str = "library.json";

/// One library file: its path in the folder, a title and the parts it holds.
pub struct Family {
    pub path: &'static str,
    pub title: &'static str,
    pub parts: Vec<Part>,
}

// ---- helpers

fn ipc_fp(kind: &str, dims: &Value) -> (Footprint, Value) {
    ipc::generate(kind, dims).unwrap_or_else(|e| panic!("standard library: {kind} {dims}: {e}"))
}

/// A part with its parameters (`Value` first when given) and the record of how its footprint was made.
fn make(id: &str, prefix: &str, description: &str, params: &[(&str, &str)], symbol: Symbol, fp: (Footprint, Value)) -> Part {
    let mut p = part(id, prefix, description, "", symbol, fp.0);
    p.params = params.iter().filter(|(_, v)| !v.is_empty()).map(|(n, v)| Param { name: (*n).into(), value: (*v).into() }).collect();
    p.footprint_source = Some(fp.1);
    p
}

fn with_mpn(mut p: Part, mpn: &str, manufacturer: &str) -> Part {
    if !mpn.is_empty() {
        p.id = crate::make::id_from(mpn);
        p.mpn = mpn.into();
        if let Some(c) = crate::lcsc::lcsc_for(mpn) {
            p.params.push(Param { name: "LCSC".into(), value: c.into() });
        }
    }
    p.manufacturer = manufacturer.into();
    p
}

/// The record for a footprint from one of the parametric generators. `note` says where its
/// numbers came from.
fn generator(name: &str, params: &Value, note: &str) -> Value {
    json!({"generator": name, "params": params, "note": note})
}

fn trimmed(x: f64) -> String {
    let s = format!("{x:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn labelled(mut s: Symbol) -> Symbol {
    label(&mut s, 80.0);
    s
}

/// Imperial size, metric code, resistor power rating (thick film, as Yageo's RC series rates them).
const CHIPS: [(&str, &str, &str); 8] = [
    ("0402", "1005", "0.063"), ("0603", "1608", "0.1"), ("0805", "2012", "0.125"), ("1206", "3216", "0.25"),
    ("1210", "3225", "0.5"), ("1812", "4532", "0.75"), ("2010", "5025", "0.75"), ("2512", "6332", "1"),
];

/// The chip sizes capacitors and LEDs come in; resistors come in all of [`CHIPS`].
const CAP_SIZES: [&str; 6] = ["0402", "0603", "0805", "1206", "1210", "1812"];
const LED_SIZES: [&str; 4] = ["0402", "0603", "0805", "1206"];

fn chips(sizes: &[&str]) -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    CHIPS.into_iter().filter(move |c| sizes.contains(&c.0))
}

pub(crate) fn chip_fp(size: &str) -> (Footprint, Value) {
    ipc_fp("chip", &json!({"size": size}))
}

// ---- passives

pub(crate) const E24: [u64; 24] = [10, 11, 12, 13, 15, 16, 18, 20, 22, 24, 27, 30, 33, 36, 39, 43, 47, 51, 56, 62, 68, 75, 82, 91];

fn ohms_text(ohms: u64) -> String {
    match ohms {
        o if o < 1_000 => format!("{o}R"),
        o if o < 1_000_000 => format!("{}k", trimmed(o as f64 / 1e3)),
        o => format!("{}M", trimmed(o as f64 / 1e6)),
    }
}

/// Thick film chip resistors, 1 %, E24 from 10 R to 1 M in every chip size.
pub fn resistors() -> Vec<Part> {
    let mut values: Vec<u64> = (0..5).flat_map(|d| E24.iter().map(move |b| b * 10u64.pow(d))).collect();
    values.push(1_000_000);
    let mut v = vec![];
    for (size, metric, watts) in CHIPS {
        let fp = chip_fp(size);
        for &ohms in &values {
            let value = ohms_text(ohms);
            let desc = format!("Resistor, {value}, 1 %, {watts} W, {size} ({metric} metric), thick film");
            let p = make(&format!("RES-{size}-{value}"), "R", &desc, &[("Value", &value), ("Tolerance", "1%"), ("Power", &format!("{watts}W")), ("Package", size)], labelled(resistor_symbol()), fp.clone());
            v.push(match mpn::mpn_for(&format!("RES-{size}"), &value) {
                Some((m, n)) => with_mpn(p, &n, m),
                None => p,
            });
        }
    }
    v
}

/// Capacitor values in pF with their text.
const CAPS: [(u64, &str); 22] = [
    (10, "10p"), (18, "18p"), (22, "22p"), (33, "33p"), (47, "47p"), (100, "100p"), (220, "220p"), (470, "470p"),
    (1_000, "1n"), (2_200, "2.2n"), (4_700, "4.7n"), (10_000, "10n"), (22_000, "22n"), (47_000, "47n"), (100_000, "100n"),
    (220_000, "220n"), (470_000, "470n"), (1_000_000, "1u"), (2_200_000, "2.2u"), (4_700_000, "4.7u"), (10_000_000, "10u"), (22_000_000, "22u"),
];

/// The values each chip size covers, in pF (smallest, largest).
fn cap_range(size: &str) -> (u64, u64) {
    match size {
        "0402" => (10, 4_700_000),
        "0603" => (10, 10_000_000),
        _ => (100, 22_000_000),
    }
}

/// The dielectric and voltage rating a generic part asks for: C0G to 1 nF, X7R to 100 nF, X5R above.
fn cap_rating(size: &str, pf: u64) -> (&'static str, &'static str, &'static str) {
    if pf <= 1_000 {
        ("C0G", "50V", "5%")
    } else if pf <= 100_000 {
        ("X7R", if size == "0402" { "16V" } else { "50V" }, "10%")
    } else {
        let v = match size {
            "0402" => "6.3V",
            "0603" => "10V",
            _ if pf <= 10_000_000 => "25V",
            _ => "10V",
        };
        ("X5R", v, "10%")
    }
}

/// Dielectric, voltage and tolerance read from a Murata GRM number (GRM188R71H104KA93D: R7 X7R, 1H 50 V, K 10 %).
fn grm_rating(n: &str) -> Option<(&'static str, &'static str, &'static str)> {
    let b = n.as_bytes();
    if !n.starts_with("GRM") || b.len() < 14 {
        return None;
    }
    let diel = match &n[6..8] {
        "R7" => "X7R",
        "R6" => "X5R",
        "5C" => "C0G",
        _ => return None,
    };
    let volts = match &n[8..10] {
        "0J" => "6.3V",
        "1A" => "10V",
        "1C" => "16V",
        "1E" => "25V",
        "1H" => "50V",
        "2A" => "100V",
        _ => return None,
    };
    let tol = match b[13] {
        b'J' => "5%",
        b'K' => "10%",
        b'M' => "20%",
        _ => return None,
    };
    Some((diel, volts, tol))
}

/// Ceramic chip capacitors: common values per size, with dielectric and voltage rating as parameters.
pub fn capacitors() -> Vec<Part> {
    let mut v = vec![];
    for (size, metric, _) in chips(&CAP_SIZES) {
        let fp = chip_fp(size);
        let (lo, hi) = cap_range(size);
        for (pf, value) in CAPS.into_iter().filter(|(pf, _)| (lo..=hi).contains(pf)) {
            let known = mpn::mpn_for(&format!("CAP-{size}"), value).and_then(|(m, n)| grm_rating(&n).map(|r| (m, n, r)));
            let (diel, volts, tol) = known.as_ref().map(|k| k.2).unwrap_or_else(|| cap_rating(size, pf));
            let desc = format!("Capacitor, ceramic, {value}F, {volts}, {diel}, {tol}, {size} ({metric} metric)");
            let p = make(&format!("CAP-{size}-{value}-{diel}-{volts}"), "C", &desc, &[("Value", value), ("Voltage", volts), ("Dielectric", diel), ("Tolerance", tol), ("Package", size)], labelled(capacitor_symbol()), fp.clone());
            v.push(match known {
                Some((m, n, _)) => with_mpn(p, &n, m),
                None => p,
            });
        }
    }
    v
}

// ---- discretes

/// Add a cathode bar beside pad 1 (on the left) and redo the courtyard round pads and silk.
fn polarise(fp: &mut Footprint) {
    let Some(p1) = fp.items.iter().find_map(|i| match &i.kind {
        pcb::Kind::Pad(p) if p.name == "1" => Some(p.clone()),
        _ => None,
    }) else {
        return;
    };
    let x = p1.at.x - p1.size.x / 2 - mm(0.4);
    let h = p1.size.y / 2 + mm(0.1);
    let n = fp.items.iter().map(|i| i.id.0).max().unwrap_or(0) + 1;
    fp.items.push(crate::item(n, crate::silk(coppercraft_model::geom::pt(x, h), coppercraft_model::geom::pt(x, -h))));
    fp.items.retain(|i| !matches!(&i.kind, pcb::Kind::Track { layer, .. } if *layer == Layer::COURTYARD));
    crate::tidy::finish_footprint(fp);
    crate::label::centre_designator(fp);
}

/// Chip LEDs in every chip size and five colours.
pub fn leds() -> Vec<Part> {
    let mut v = vec![];
    for (size, metric, _) in chips(&LED_SIZES) {
        let (mut fp, mut src) = chip_fp(size);
        polarise(&mut fp);
        fp.name = fp.name.replacen("Chip_", "Chip_LED_", 1);
        fp.description = format!("{}, pad 1 cathode", fp.description);
        src["note"] = json!("chip land with a cathode bar beside pad 1; the courtyard is redone round pads and silk");
        for colour in ["Red", "Green", "Blue", "Yellow", "White"] {
            let desc = format!("LED, {colour}, {size} ({metric} metric): 1 cathode, 2 anode");
            let p = make(&format!("LED-{size}-{colour}"), "D", &desc, &[("Value", colour), ("Package", size)], labelled(led_symbol()), (fp.clone(), src.clone()));
            v.push(match mpn::mpn_for(&format!("LED-{size}"), colour) {
                Some((m, n)) => with_mpn(p, &n, m),
                None => p,
            });
        }
    }
    v
}

// ---- connectors

/// Pin headers 1xN and 2xN (1 to 40 per row) at 2.54 and 1.27 mm.
pub fn headers() -> Vec<Part> {
    let mut v = vec![];
    for pitch in ["2.54", "1.27"] {
        for rows in [1, 2] {
            for cols in 1..=40 {
                let fp = ipc_fp("header", &json!({"pitch": pitch.parse::<f64>().unwrap_or_default(), "rows": rows, "cols": cols}));
                let p = make(&format!("HDR-{rows}x{cols:02}-{pitch}"), "J", &format!("Pin header, {rows} x {cols}, {pitch} mm pitch, vertical, through hole"), &[("Package", &format!("{rows}x{cols:02} {pitch} mm"))], generate::pin_header(rows, cols).symbol, fp);
                v.push(match mpn::mpn_for(&format!("HDR-{rows}x{cols:02}-{pitch}"), "").filter(|_| pitch == "2.54") {
                    Some((m, n)) => with_mpn(p, &n, m),
                    None => p,
                });
            }
        }
    }
    v
}

/// A generic right angle through-hole USB-A receptacle: four contacts 2.5, 2.0 and 2.5 mm apart,
/// two shell tabs 13.14 mm apart, 2.71 mm in front of the contacts.
fn usb_a_fp() -> (Footprint, Value) {
    let mut it = Items::default();
    for (n, x) in [("1", -3.5), ("2", -1.0), ("3", 1.0), ("4", 3.5)] {
        it.add(tht(n, mms(x, 0.0), mm(1.5), mm(0.92), n == "1"));
    }
    for x in [-6.57, 6.57] {
        it.add(pcb::Kind::Pad(Pad { name: "S1".into(), at: mms(x, -2.71), angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Round, size: mms(3.0, 3.0), bottom: None, mid: None, expansion: Default::default(), hole: Some(Hole { diameter: mm(2.3), slot: None, plated: true }), net: None }));
    }
    it.rect(-6.6, 1.5, 6.6, -12.5);
    let fp = it.finish("USB_A_Receptacle_THT_RightAngle", "USB-A receptacle, right angle, through hole; opening at the low Y edge");
    (fp, json!({"generator": "usb_a", "params": {"contacts_x": [-3.5, -1.0, 1.0, 3.5], "contact_drill": 0.92, "shell_x": 6.57, "shell_y": -2.71, "shell_drill": 2.3}, "note": "generic outline; check against the chosen receptacle's drawing"}))
}

/// USB-C 2.0 receptacle (HRO TYPE-C-31-M-12) and a generic USB-A receptacle.
pub fn usb() -> Vec<Part> {
    let c = generate::usb_c_16p();
    let (m, maker) = (c.mpn.clone(), c.manufacturer.clone());
    let a = make(
        "USB-A-RECEPTACLE-THT",
        "J",
        "USB-A receptacle, USB 2.0, right angle, through hole: 1 VBUS, 2 D-, 3 D+, 4 GND, shell S1",
        &[("Package", "USB-A")],
        ic_symbol(&[("VBUS", "1", Side::Left), ("D-", "2", Side::Right), ("D+", "3", Side::Right), ("GND", "4", Side::Bottom), ("SHIELD", "S1", Side::Bottom)]),
        usb_a_fp(),
    );
    vec![with_mpn(c, &m, &maker), a]
}

/// A 24 MHz crystal in the 3.2 x 2.5 mm four-pad package (1 and 3 the crystal, 2 and 4 the lid).
pub fn crystals() -> Vec<Part> {
    let mut p = generate::crystal_3225();
    p.footprint_source = Some(generator("crystal_3225", &json!({}), "source not recorded, unverified; pads match KiCad's Crystal_SMD_3225-4Pin_3.2x2.5mm footprint"));
    p.footprint.name = "Crystal_SMD_3225_4Pad".into();
    p.description = "Crystal, 24 MHz, 18 pF load, 3.2 x 2.5 mm, 4 pad SMD: 1 and 3 crystal, 2 and 4 lid".into();
    p.params = vec![Param { name: "Value".into(), value: "24M".into() }, Param { name: "Load".into(), value: "18pF".into() }, Param { name: "Package".into(), value: "3225".into() }];
    p.id = "XTAL-3225-24M".into();
    vec![match mpn::mpn_for("XTAL-3225", "24M") {
        Some((m, n)) => with_mpn(p, &n, m),
        None => p,
    }]
}

// ---- modules

const CM5_DATASHEET: &str = "https://pip-assets.raspberrypi.com/categories/944-raspberry-pi-compute-module-5/documents/RP-008180-DS-9-cm5-datasheet.pdf";
const CM5_DATASHEET_REV: &str = "RP-008180-DS-9, 17 Dec 2026, sections 4.1-4.2";
const CM5IO_DOC: &str = "https://pip.raspberrypi.com/categories/1098-cm5";
const CM5IO_REV: &str = "RP-008099-DD-1, 6 Oct 2025 (CM5IO rev 2)";

/// Raspberry Pi Compute Module 5 (CM5): 200-pin symbol and carrier footprint, unverified.
pub fn raspberry_pi() -> Vec<Part> {
    let (fp, mut src) = cm5_footprint::footprint();
    src["docs"]["cm5io"]["url"] = json!(CM5IO_DOC);
    src["library"] = json!({
        "path": "modules/raspberry_pi.cclib",
        "part_id": "RASPBERRY-PI-CM5",
        "footprint": "RaspberryPi_CM5",
        "unverified": true,
        "generate": {
            "command": "library.generate.standard",
            "params": {"out": "coppercraft-library", "only": ["modules/"]},
            "shell": "coppercraft-cli lib generate --out coppercraft-library --only modules/"
        },
        "add": {
            "command": "library.add",
            "params": {"path": "coppercraft-library/modules/raspberry_pi.cclib"}
        },
        "search": {
            "command": "library.search",
            "params": {"query": "RASPBERRY-PI-CM5"}
        },
        "placement": [
            {"command": "sch.place.part", "params": {"sheet": 0, "part": "RASPBERRY-PI-CM5", "at": ["50mm", "50mm"], "designator": "U1"}},
            {"command": "pcb.update_from_schematic", "params": {"board": 0}},
            {"command": "pcb.component.place", "params": {"board": 0, "designator": "U1", "at": ["50mm", "50mm"]}}
        ]
    });
    src["symbol"] = json!({
        "kind": "datasheet_module_symbol",
        "document": CM5_DATASHEET,
        "revision": CM5_DATASHEET_REV,
        "pin_count": 200,
        "pin_numbers_and_names": "RP-008180-DS-9 section 4.2: all 200 pin numbers and names checked; no aliases; still unverified",
        "groups": "pins 1-100 and 101-200 grouped by connector and function; pins 57, 61-64, 67-70, 72-73 and 75 are the SD bus, present only on CM5Lite",
        "pin_types": {
            "verified": false,
            "policy": "module-side roles from RP-008180-DS-9 Table 4 and sections 2.1-2.12 and 3.4; descriptions with no stated direction stay passive with the reason recorded here",
            "power_output": [84, 86, 88, 90],
            "power": [76, 77, 78, 79, 81, 83, 85, 87, "GND pins"],
            "input": [16, 20, 73, 92, 93, 99, 101, 102, 116, 118, 128, 130, 143, 149, 151, 153, 157, 159],
            "output": [15, 17, 21, 75, 95, 109, 110, 111, 112, 122, 124, 140, 142, 146, 148, 152, 154, 158, 160, 164, 166, 169, 170, 171, 172, 176, 178, 182, 184, 188, 190],
            "io": [18, 24, 25, 26, 27, 28, 29, 30, 31, 34, 35, 36, 37, 38, 39, 40, 41, 44, 45, 46, 47, 48, 49, 50, 51, 54, 55, 56, 58, 80, 82, 89, 91, 97, 100, 145, 147, 199, 200],
            "open_collector": [19],
            "passive": {
                "pins": [3, 4, 5, 6, 9, 10, 11, 12, 57, 61, 62, 63, 64, 67, 68, 69, 70, 72, 94, 96, 103, 104, 105, 106, 115, 117, 121, 123, 127, 129, 133, 134, 135, 136, 139, 141, 163, 165, 175, 177, 181, 183, 187, 189, 193, 194, 195, 196],
                "reasons": {
                    "ethernet_pairs": {"pins": [3, 4, 5, 6, 9, 10, 11, 12], "reason": "Table 4 says connect to transformer or MagJack; no module-side direction is stated"},
                    "sd_bus": {"pins": [57, 61, 62, 63, 64, 67, 68, 69, 70, 72], "reason": "Table 4 names SD clock, command and data signals (CM5Lite only) without stating a direction"},
                    "usb_c_pd": {"pins": [94, 96], "reason": "CC1 and CC2 are USB PD negotiation signals; Table 4 states no input, output or bidirectional role"},
                    "usb_data_pairs": {"pins": [103, 105, 134, 136, 163, 165], "reason": "USB 2.0 D+/D- and USB3 DP/DM data pairs; Table 4 gives no direction or bidirectional label"},
                    "pcie_sideband": {"pins": [104, 106], "reason": "PCIE_nWAKE and PCIE_PWR_EN descriptions give the function or active level but no direction"},
                    "mipi": {"pins": [115, 117, 121, 123, 127, 129, 133, 135, 139, 141, 175, 177, 181, 183, 187, 189, 193, 194, 195, 196], "reason": "MIPI0/1 lanes are listed without direction; the interface can be DSI output or CSI input"}
                }
            },
            "limitation": "ambiguous directions stay passive with reasons under passive.reasons; the part remains unverified pending the remaining fit checks",
            "remaining_fit_checks": [
                "confirm the exact CM5 or CM5Lite variant, module revision and order code against RP-008180-DS-9 before marking the part verified; SD bus pins 57, 61-64, 67-70, 72-73 and 75 are CM5Lite-only exceptions",
                "check every passive pin (listed under passive.reasons) against the chosen carrier circuit and exact module variant",
                "confirm the exact mating connector part and clearance below on the real assembly: Amphenol 10164227-1001A1RLF (4.94 mm mounted height, no clearance below) or 10164227-1004A1RLF (7.44 mm mounted height, 2.5 mm clearance below); physical fit remains unverified",
                "confirm 10 mm antenna clearance, no metal beneath the antenna and the 6.5 x 11 mm minimum ground plane cutout; the antenna location is not dimensioned and is not guessed",
                "confirm each internal plane layer has its own separate layer-specific pour cutouts clearing every mounting hole by at least 3.05 mm after repour, and measure the fill or Gerber"
            ]
        },
        "note": "generated in loops from the datasheet pin table, no hand-drawn pins; unverified"
    });
    src["symbol"]["pin_groups"] = cm5_symbol::group_metadata();
    let holes = src["facts"]["mounting_holes"].clone();
    src["clearance"] = json!({
        "mounting_hole_copper_mm": holes["clearance_mm"].clone(),
        "keepout_radius_mm": holes["clearance_keepout_radius_mm"].clone(),
        "represented": holes["clearance_represented"].clone(),
        "unresolved": holes["clearance_unresolved"].clone(),
        "ordinary_copper": holes["clearance_ordinary_copper"].clone(),
        "internal_planes": holes["clearance_internal_planes"].clone(),
        "reference": holes["reference"].clone(),
        "geometry": holes["geometry"].clone()
    });
    src["assembly"] = json!({
        "mating_connectors": [
            {"mpn": "10164227-1001A1RLF", "mounted_height_mm": 4.94, "clearance_below_mm": 0.0},
            {"mpn": "10164227-1004A1RLF", "mounted_height_mm": 7.44, "clearance_below_mm": 2.5}
        ],
        "wireless_antenna": {
            "clearance_mm": 10.0,
            "no_metal_beneath": true,
            "plane_cutout_min_mm": [6.5, 11.0],
            "plane_cutout_ideal_mm": [8.0, 15.0],
            "antenna_location_guessed": false,
            "caveat": "keep 10 mm antenna clearance, no metal beneath the antenna, and a ground plane cutout of at least 6.5 x 11 mm (ideally 8 x 15 mm); antenna location is not dimensioned here and is not guessed"
        },
        "caveats": [
            "choose Amphenol 10164227-1001A1RLF (mounted height 4.94 mm, no clearance below) or 10164227-1004A1RLF (mounted height 7.44 mm, 2.5 mm clearance below)",
            "wireless placement: keep 10 mm antenna clearance, no metal beneath the antenna, and a ground plane cutout of at least 6.5 x 11 mm (ideally 8 x 15 mm); antenna location is not dimensioned here and is not guessed",
            "SD bus pins 57, 61-64, 67-70, 72-73 and 75 are present only on CM5Lite"
        ]
    });
    let pin_types = src["symbol"]["pin_types"].clone();
    src["pin_types"] = pin_types;
    src["limitations"] = json!([
        "unverified: all 200 pin numbers and names and all 200 pad positions and sizes were checked against RP-008180-DS-9 sections 4.1-4.2 and CM5IO rev 2, but the part is not marked verified",
        "ordinary-copper clearance is represented by native all-copper 3.05 mm radius footprint keepouts; internal plane clearance is not represented and requires separate per-layer pour_cutout sets and measured fill geometry in clearance.internal_planes",
        "pin electrical types were checked against RP-008180-DS-9 Table 4 and sections 2.1-2.12 and 3.4, are still unverified, and ambiguous directions stay passive with reasons in pin_types.passive",
        "physical fit is unverified; remaining fit checks are listed in pin_types.remaining_fit_checks; assembly caveats cover the exact mating connector choice and clearance below, wireless antenna clearance and CM5Lite-only SD bus pins"
    ]);
    src["verified"] = json!(false);
    let note = src["note"].as_str().unwrap_or("unverified").to_string();
    src["note"] = json!(format!(
        "{note}; mounting-hole clearance is structured in clearance (ordinary copper via native keepout; internal plane pours need layer-specific pour_cutout and measured fill geometry); pin electrical types are unverified; keep unverified"
    ));
    let mut p = make(
        "RASPBERRY-PI-CM5",
        "U",
        "Raspberry Pi Compute Module 5 (CM5), 200-pin module (pins 1-100 and 101-200), 4 unnumbered NPTH mounting holes; unverified",
        &[("Package", "CM5")],
        cm5_symbol::symbol(),
        (fp, src),
    );
    p.manufacturer = "Raspberry Pi".into();
    p.datasheet = CM5_DATASHEET.into();
    p.datasheet_rev = format!("{CM5_DATASHEET_REV}; CM5IO {CM5IO_REV}");
    p.verified = None;
    p.checked_against.clear();
    vec![p]
}

// ---- the library

/// Every family, in the order the README lists them.
pub fn families() -> Vec<Family> {
    vec![
        Family { path: "passives/resistors.cclib", title: "Chip resistors, 1 %, E24 10 R to 1 M, 0402 to 2512", parts: resistors() },
        Family { path: "passives/capacitors.cclib", title: "Ceramic chip capacitors, 10 pF to 22 uF, 0402 to 1812", parts: capacitors() },
        Family { path: "passives/crystals.cclib", title: "Crystals, 3.2 x 2.5 mm", parts: crystals() },
        Family { path: "discretes/leds.cclib", title: "Chip LEDs, 0402 to 1206", parts: leds() },
        Family { path: "connectors/headers.cclib", title: "Pin headers 1xN and 2xN, 2.54 and 1.27 mm", parts: headers() },
        Family { path: "connectors/usb.cclib", title: "USB-C 2.0 and USB-A receptacles", parts: usb() },
        Family { path: "modules/raspberry_pi.cclib", title: "Raspberry Pi Compute Module 5 (CM5), 200-pin module", parts: raspberry_pi() },
    ]
}

/// What is wrong with a part's symbol and footprint as a pair: pins without pads, pads without
/// pins, duplicate pin numbers, pins off the 100 mil grid, overlapping pads, thin annular rings,
/// empty pads and a missing courtyard. Empty when the part passes.
pub fn check(p: &Part) -> Vec<String> {
    let mut out = vec![];
    let pins: Vec<&coppercraft_model::sch::Pin> = p.pins().collect();
    let pads: Vec<&Pad> = p.footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(pad) = &i.kind { Some(pad) } else { None }).collect();
    let mut seen = std::collections::HashSet::new();
    for pin in &pins {
        if !seen.insert(&pin.number) {
            out.push(format!("pin {} is numbered twice", pin.number));
        }
        let h = pin.hot();
        if h.x % mil(100.0) != 0 || h.y % mil(100.0) != 0 {
            out.push(format!("pin {} ends off the 100 mil grid", pin.number));
        }
        if !pads.iter().any(|pad| pad.name == pin.number) {
            out.push(format!("pin {} has no pad", pin.number));
        }
    }
    for pad in pads.iter().filter(|pad| !pad.name.is_empty()) {
        if !pins.iter().any(|pin| pin.number == pad.name) {
            out.push(format!("pad {} has no pin", pad.name));
        }
    }
    for pad in &pads {
        if pad.size.x <= 0 || pad.size.y <= 0 {
            out.push(format!("pad {} has no size", pad.name));
        }
        if let Some(h) = &pad.hole
            && h.plated
            && pad.size.x.min(pad.size.y) - h.diameter < mm(0.2)
        {
            out.push(format!("pad {} leaves less than a 0.1 mm ring round its drill", pad.name));
        }
    }
    let rect = |p: &Pad| crate::tidy::pad_rect(p);
    for (i, a) in pads.iter().enumerate() {
        for b in pads[i + 1..].iter().filter(|b| a.name.is_empty() || a.name != b.name) {
            let (ra, rb) = (rect(a), rect(b));
            let dx = (rb.min.x - ra.max.x).max(ra.min.x - rb.max.x);
            let dy = (rb.min.y - ra.max.y).max(ra.min.y - rb.max.y);
            if dx < mm(0.1) && dy < mm(0.1) {
                out.push(format!("pads {} and {} are closer than 0.1 mm", a.name, b.name));
            }
        }
    }
    if !p.footprint.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Track { layer, .. } if *layer == Layer::COURTYARD)) {
        out.push("the footprint has no courtyard".into());
    }
    if p.footprint.name.is_empty() {
        out.push("the footprint has no name".into());
    }
    out.into_iter().map(|e| format!("{}: {e}", p.id)).collect()
}

fn sha(s: &str) -> String {
    Sha256::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn readme(manifest: &Value) -> String {
    let mut rows = String::new();
    for f in manifest["files"].as_array().into_iter().flatten() {
        rows += &format!("| `{}` | {} | {} | {} |\n", f["path"].as_str().unwrap_or(""), f["title"].as_str().unwrap_or(""), f["parts"], f["footprints"]);
    }
    format!(
        "# CopperCraft standard library

Parts for CopperCraft, one `.cclib` file per family. Each file is plain text: a header line, then
one JSON line per symbol, per footprint and per part. A part names its symbol and footprint by
id, so the 121 resistors of one size share one footprint line.

## Layout

| File | Family | Parts | Footprints |
|---|---|---|---|
{rows}
`{MANIFEST}` lists the files with their part counts and SHA-256, and the generator that made
them. Pin a commit of this repository in a project (Design > Add/Remove Library, with
the folder as the file) and every family's parts show in the Components panel.

## How it is made

Nothing here is drawn by hand. Every file is generated from parameters by CopperCraft:

    coppercraft-cli lib generate --out <this folder>

Running it again gives the same bytes, so a diff after regenerating shows exactly what a
generator change did. Do not edit the files by hand; change the generator instead.

Footprints follow the IPC-7351B equations at nominal density (density level B) from JEDEC or
typical package outlines, or CopperCraft's parametric generators for connectors and switches.
Each part records the numbers its footprint was made from in `footprint_source`.

## Trust

No part here is verified. Parts are named by manufacturer part number where a well-known one
exists; the rest are generic (package and value) with no MPN, and the BOM flags them. Before a
board goes to fab, check each part you use against the datasheet of the part you buy and record
it with `library.verify`.
"
    )
}

/// Write the library into `out`: every family's file, the manifest and the README. `only` limits
/// it to families whose path starts with one of the prefixes (all when empty). Returns the manifest.
pub fn write(out: &Path, only: &[String]) -> Result<Value, Error> {
    let chosen: Vec<Family> = families().into_iter().filter(|f| only.is_empty() || only.iter().any(|o| f.path.starts_with(o.as_str()))).collect();
    if chosen.is_empty() {
        return Err(Error::Io(std::io::Error::other(format!("no family path starts with {only:?}; families are under passives/, discretes/, connectors/ and modules/"))));
    }
    let mut files = vec![];
    for f in chosen {
        let path = out.join(f.path);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = cclib::to_text(&f.parts);
        std::fs::write(&path, &text)?;
        let count = |k: &str| text.lines().filter(|l| l.starts_with(&format!("{{\"{k}\""))).count();
        files.push(json!({"path": f.path, "title": f.title, "parts": f.parts.len(), "symbols": count("symbol"), "footprints": count("footprint"), "mpn": f.parts.iter().filter(|p| !p.mpn.is_empty()).count(), "sha256": sha(&text)}));
    }
    let manifest = json!({
        "format": MANIFEST_FORMAT,
        "name": "coppercraft-standard",
        "generator": "coppercraft-cli lib generate",
        "generator_version": env!("CARGO_PKG_VERSION"),
        "standard": ipc::STANDARD,
        "verified": false,
        "files": files,
    });
    std::fs::write(out.join(MANIFEST), serde_json::to_string_pretty(&manifest)? + "\n")?;
    std::fs::write(out.join("README.md"), readme(&manifest))?;
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_passes_the_pad_checks_and_ids_are_unique() {
        let mut ids = std::collections::HashSet::new();
        let mut errors = vec![];
        for f in families() {
            assert!(!f.parts.is_empty(), "{} is empty", f.path);
            for p in &f.parts {
                assert!(ids.insert(p.id.clone()), "duplicate id {}", p.id);
                assert!(p.verified.is_none(), "{} is marked verified", p.id);
                assert!(p.footprint_source.is_some(), "{} does not say how its footprint was made", p.id);
                errors.extend(check(p));
            }
        }
        assert!(errors.is_empty(), "{} problems, first: {:?}", errors.len(), &errors[..errors.len().min(10)]);
    }

    #[test]
    fn families_have_the_expected_counts() {
        let n = |f: fn() -> Vec<Part>| f().len();
        assert_eq!(n(resistors), 8 * 121);
        // The larger sizes: 2512 resistors rated 1 W on their own land, 1206 and 1812 capacitors, 1206 LEDs.
        assert!(resistors().iter().any(|p| p.id == "RES-2512-10k" && p.param("Power") == Some("1W") && p.footprint.name == "Chip_2512_6332Metric"));
        assert!(resistors().iter().any(|p| p.mpn == "RC1206FR-0710KL"));
        assert!(capacitors().iter().any(|p| p.mpn == "GRM31CR71E106KA12L"));
        assert!(capacitors().iter().any(|p| p.param("Package") == Some("1812")) && !capacitors().iter().any(|p| p.param("Package") == Some("2512")));
        assert!(leds().iter().any(|p| p.mpn == "LTST-C150KRKT"));
        // The quick `chip` generator draws from the same IPC table.
        assert_eq!(generate::footprint_for("chip", &json!({"size": "2512"})).unwrap().name, chip_fp("2512").0.name);
        assert_eq!(n(headers), 2 * 2 * 40);
        assert!(resistors().iter().any(|p| p.mpn == "RC0603FR-0710KL" && p.id == "RC0603FR-0710KL"));
        assert!(crystals().iter().any(|p| p.id == "ABM8-24.000MHZ-B2-T" && p.manufacturer == "Abracon"));
        assert!(capacitors().iter().any(|p| p.mpn == "GRM1555C1H180JA01D" && p.param("Dielectric") == Some("C0G")));
        assert!(capacitors().iter().any(|p| p.mpn == "GRM21BR61E475KA12L" && p.param("Voltage") == Some("25V")));
        // A part whose MPN has a confirmed JLC number carries it as LCSC; the rest carry none.
        assert!(resistors().iter().any(|p| p.mpn == "RC0603FR-0756KL" && p.param("LCSC") == Some("C114630")));
        assert!(crystals().iter().all(|p| p.param("LCSC") == Some("C596897")));
        assert!(families().into_iter().flat_map(|f| f.parts).all(|p| p.param("LCSC").map_or(true, |c| crate::lcsc::lcsc_for(&p.mpn) == Some(c))));
        assert!(headers().iter().any(|p| p.id == "HDR-2x20-1.27" && p.mpn.is_empty()));
        assert!(capacitors().iter().any(|p| p.mpn == "GRM188R71H104KA93D" && p.param("Voltage") == Some("50V") && p.param("Dielectric") == Some("X7R")));
        assert_eq!(n(raspberry_pi), 1);
        assert!(raspberry_pi().iter().any(|p| p.id == "RASPBERRY-PI-CM5" && p.mpn.is_empty() && p.symbol.pins.len() == 200));
    }

    fn generated_cm5(dir: &Path) -> Part {
        let only = vec!["modules/".to_string()];
        let m = write(dir, &only).unwrap();
        let files = m["files"].as_array().unwrap();
        assert_eq!(files.len(), 1, "{m}");
        assert_eq!(files[0]["path"], "modules/raspberry_pi.cclib");
        let parts = cclib::load(&dir.join("modules/raspberry_pi.cclib")).unwrap();
        parts.into_iter().find(|p| p.id == "RASPBERRY-PI-CM5").expect("CM5 entry in the generated library")
    }

    fn cm5_pins_bijective(p: &Part) {
        let pins: std::collections::BTreeMap<&str, &coppercraft_model::sch::Pin> = p.symbol.pins.iter().map(|pin| (pin.number.as_str(), pin)).collect();
        let pads: Vec<&Pad> = p.footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(pad) = &i.kind { Some(pad) } else { None }).collect();
        let numbered: Vec<&Pad> = pads.iter().copied().filter(|pad| !pad.name.is_empty()).collect();
        let by_name: std::collections::BTreeMap<&str, &Pad> = numbered.iter().map(|pad| (pad.name.as_str(), *pad)).collect();
        assert_eq!(pins.len(), 200, "200 distinct symbol pins");
        assert_eq!(numbered.len(), 200, "200 numbered pads");
        assert_eq!(by_name.len(), 200, "numbered pad names are unique");
        assert_eq!(pads.len(), 204, "200 numbered pads plus 4 unnumbered mounting holes");
        for n in 1..=200u16 {
            let number = n.to_string();
            let pin = pins.get(number.as_str()).unwrap_or_else(|| panic!("missing pin {n}"));
            let pad = by_name.get(number.as_str()).unwrap_or_else(|| panic!("missing pad {n}"));
            assert_eq!(pin.number, pad.name, "pin {n} maps to its pad");
            assert!(pad.hole.is_none(), "numbered pad {n} is an SMD pad, not a mounting hole");
        }
        assert!(pins.keys().all(|number| number.parse::<u16>().is_ok_and(|n| (1..=200).contains(&n))), "no extra numbered pins");
        assert!(by_name.keys().all(|number| number.parse::<u16>().is_ok_and(|n| (1..=200).contains(&n))), "no extra numbered pads or mounting holes");
        let holes: Vec<&Pad> = pads.iter().copied().filter(|pad| pad.hole.is_some()).collect();
        assert_eq!(holes.len(), 4);
        assert!(holes.iter().all(|hole| hole.name.is_empty() && !hole.hole.as_ref().unwrap().plated), "mounting holes are unnumbered NPTH");
    }

    #[test]
    fn cm5_registered_in_generated_library_with_source_metadata() {
        let dir = std::env::temp_dir().join(format!("coppercraft-stdlib-cm5-entry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = generated_cm5(&dir);
        assert_eq!(p.footprint.name, "RaspberryPi_CM5");
        assert_eq!(p.manufacturer, "Raspberry Pi");
        assert!(p.mpn.is_empty(), "no guessed order code");
        assert!(p.verified.is_none() && p.checked_against.is_empty());
        assert_eq!(p.trust(), crate::Trust::Unverified);
        assert_eq!(p.trust().label(), "no", "BOM status stays unverified");
        assert_eq!(p.datasheet, CM5_DATASHEET);
        assert!(p.datasheet_rev.contains("RP-008180-DS-9") && p.datasheet_rev.contains("RP-008099-DD-1"));
        let src = p.footprint_source.as_ref().expect("CM5 source metadata");
        assert_eq!(src["verified"], json!(false));
        assert_eq!(src["library"]["path"], json!("modules/raspberry_pi.cclib"));
        assert_eq!(src["library"]["part_id"], json!("RASPBERRY-PI-CM5"));
        assert_eq!(src["library"]["footprint"], json!("RaspberryPi_CM5"));
        assert_eq!(src["library"]["unverified"], json!(true));
        let lib = &src["library"];
        assert_eq!(lib["generate"]["command"], json!("library.generate.standard"));
        assert_eq!(lib["generate"]["params"]["out"], json!("coppercraft-library"));
        assert_eq!(lib["generate"]["params"]["only"], json!(["modules/"]));
        assert_eq!(lib["add"]["command"], json!("library.add"));
        assert!(lib["add"]["params"]["path"].as_str().is_some_and(|p| p.ends_with("modules/raspberry_pi.cclib")));
        assert_eq!(lib["search"]["command"], json!("library.search"));
        let placement = lib["placement"].as_array().expect("placement commands");
        let sch = placement.iter().find(|c| c["command"] == json!("sch.place.part")).expect("sch.place.part command");
        assert_eq!(sch["params"]["sheet"], json!(0));
        assert!(sch["params"]["at"].is_array());
        let board = placement.iter().find(|c| c["command"] == json!("pcb.component.place")).expect("pcb.component.place command");
        assert_eq!(board["params"]["board"], json!(0));
        assert_eq!(board["params"]["designator"], json!("U1"));
        assert!(board["params"]["at"].is_array());
        assert!(!lib.to_string().contains("for the board position"));
        assert_eq!(src["clearance"]["mounting_hole_copper_mm"], json!(1.7));
        assert_eq!(src["clearance"]["keepout_radius_mm"], json!(3.05));
        assert_eq!(src["clearance"]["represented"], json!(true));
        assert_eq!(src["clearance"]["unresolved"], json!(true));
        assert_eq!(src["clearance"]["ordinary_copper"]["represented"], json!(true));
        assert_eq!(src["clearance"]["ordinary_copper"]["unresolved"], json!(false));
        assert_eq!(src["clearance"]["internal_planes"]["represented"], json!(false));
        assert_eq!(src["clearance"]["internal_planes"]["unresolved"], json!(true));
        assert_eq!(src["clearance"]["internal_planes"]["requires_pour_cutout"], json!(true));
        assert_eq!(src["clearance"]["internal_planes"]["pour_cutout_radius_mm"], json!(3.05));
        let planes = &src["clearance"]["internal_planes"];
        assert_eq!(planes["supported"], json!(true));
        assert_eq!(planes["commands"][0]["command"], json!("pcb.place.region"));
        assert_eq!(planes["commands"][0]["params"]["kind"], json!("pour_cutout"));
        assert_eq!(planes["commands"][1]["command"], json!("pcb.pour.repour"));
        assert_eq!(planes["commands"][2]["command"], json!("pcb.pour.list"));
        assert_eq!(planes["verification"]["required"], json!(true));
        assert!(planes["verification"]["not_sufficient"].as_array().is_some_and(|a| a.iter().any(|v| v == "pcb.drc keep_out alone")));
        assert_eq!(src["symbol"]["pin_types"]["verified"], json!(false));
        let pin_groups = src["symbol"]["pin_groups"].as_array().expect("pin group metadata");
        assert_eq!(pin_groups.len(), 2);
        assert!(
            pin_groups[0]["right"].as_array().is_some_and(|groups| groups.iter().any(|g| g["title"] == "SD bus (CM5Lite only)")),
            "CM5Lite SD group title is recorded in source metadata"
        );
        assert_eq!(src["pin_types"]["input"], json!([16, 20, 73, 92, 93, 99, 101, 102, 116, 118, 128, 130, 143, 149, 151, 153, 157, 159]));
        assert_eq!(src["pin_types"]["output"].as_array().map(|a| a.len()), Some(31));
        assert_eq!(src["pin_types"]["io"].as_array().map(|a| a.len()), Some(39));
        assert_eq!(src["pin_types"]["open_collector"], json!([19]));
        assert_eq!(src["pin_types"]["power_output"], json!([84, 86, 88, 90]));
        assert_eq!(src["pin_types"]["passive"]["pins"].as_array().map(|a| a.len()), Some(48));
        assert_eq!(src["pin_types"]["passive"]["reasons"]["mipi"]["pins"].as_array().map(|a| a.len()), Some(20));
        assert_eq!(src["pin_types"]["remaining_fit_checks"].as_array().map(|a| a.len()), Some(5));
        assert_eq!(src["assembly"]["mating_connectors"][0]["mpn"], json!("10164227-1001A1RLF"));
        assert_eq!(src["assembly"]["wireless_antenna"]["antenna_location_guessed"], json!(false));
        let text = src.to_string();
        for needle in [
            "RP-008180-DS-9",
            "17 Dec 2026",
            "4.1-4.2",
            "RP-008099-DD-1",
            "6 Oct 2025",
            "modules/raspberry_pi.cclib",
            "RASPBERRY-PI-CM5",
            "RaspberryPi_CM5",
            "library.search",
            "sch.place.part",
            "pcb.component.place",
            "unverified",
            "1.7 mm",
            "3.05 mm radius",
            "native all-copper",
            "own keepout does not apply",
            "internal plane pours ignore keepouts",
            "each internal plane layer",
            "pour cutout",
            "pcb.place.region",
            "pcb.pour.repour",
            "pcb.drc keep_out",
            "keep unverified",
            "ambiguous directions stay passive",
            "remaining_fit_checks",
            "confirm the exact CM5 or CM5Lite variant",
            "10164227-1001A1RLF",
            "4.94",
            "10164227-1004A1RLF",
            "7.44",
            "2.5 mm",
            "10 mm antenna clearance",
            "no metal beneath the antenna",
            "CM5Lite",
            "no hand-drawn pins",
        ] {
            assert!(text.contains(needle), "CM5 source metadata lacks {needle}");
        }
        assert!(check(&p).is_empty(), "{:?}", check(&p));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cm5_registered_pins_map_bijectively_to_pads_and_survive_cclib_save_open() {
        let dir = std::env::temp_dir().join(format!("coppercraft-stdlib-cm5-pins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = generated_cm5(&dir);
        cm5_pins_bijective(&p);
        let saved = dir.join("cm5-roundtrip.cclib");
        cclib::save(&saved, std::slice::from_ref(&p)).unwrap();
        let back = cclib::load(&saved).unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0], p);
        cm5_pins_bijective(&back[0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_subset_writes_loads_and_regenerates_byte_for_byte() {
        let dir = std::env::temp_dir().join(format!("coppercraft-stdlib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let only = vec!["connectors/usb".to_string(), "discretes/".to_string()];
        let m = write(&dir, &only).unwrap();
        let files = m["files"].as_array().unwrap();
        assert_eq!(files.len(), 2, "{m}");
        let first: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(dir.join(f["path"].as_str().unwrap())).unwrap()).collect();
        for f in files {
            let parts = cclib::load(&dir.join(f["path"].as_str().unwrap())).unwrap();
            assert_eq!(parts.len() as u64, f["parts"].as_u64().unwrap());
            let errors: Vec<String> = parts.iter().flat_map(check).collect();
            assert!(errors.is_empty(), "{errors:?}");
        }
        write(&dir, &only).unwrap();
        let again: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(dir.join(f["path"].as_str().unwrap())).unwrap()).collect();
        assert_eq!(first, again, "regenerating changes nothing");
        assert!(std::fs::read_to_string(dir.join("README.md")).unwrap().contains("connectors/usb.cclib"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
