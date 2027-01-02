//! Land patterns read from manufacturers' datasheets, kept as numbers so a footprint can be
//! compared with them. Each entry names the document, revision and page the numbers came from.
//! Nothing here marks a part verified: [`compare`] only reports how far a footprint is from the
//! datasheet's recommended pattern.

use coppercraft_model::pcb::Footprint;

/// One pad of a datasheet land pattern, millimetres, Y up, pad centre and size.
#[derive(Debug, Clone, Copy)]
pub struct DsPad {
    pub number: &'static str,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// A recommended land pattern from a datasheet.
pub struct Land {
    pub part_id: &'static str,
    pub mpn: &'static str,
    pub manufacturer: &'static str,
    pub datasheet: &'static str,
    /// Revision and page of the drawing.
    pub rev: &'static str,
    /// The drawing's own dimensions, as printed.
    pub dims: &'static str,
    pub pads: Vec<DsPad>,
}

fn p(number: &'static str, x: f64, y: f64, w: f64, h: f64) -> DsPad {
    DsPad { number, x, y, w, h }
}

/// Four sides of `n` pads: pin 1 at the top of the left side, counter-clockwise (the drawings turn
/// the package a quarter, so only the geometry is compared). `pad` is (length, width).
fn quad(n: usize, pitch: f64, centre: f64, pad: (f64, f64)) -> Vec<DsPad> {
    let num = |i: usize| -> &'static str { Box::leak((i + 1).to_string().into_boxed_str()) };
    let y0 = (n as f64 - 1.0) * pitch / 2.0;
    let mut v = vec![];
    for i in 0..n {
        v.push(p(num(i), -centre, y0 - i as f64 * pitch, pad.0, pad.1));
        v.push(p(num(n + i), -y0 + i as f64 * pitch, -centre, pad.1, pad.0));
        v.push(p(num(2 * n + i), centre, -y0 + i as f64 * pitch, pad.0, pad.1));
        v.push(p(num(3 * n + i), y0 - i as f64 * pitch, centre, pad.1, pad.0));
    }
    v
}

/// Two rows of `n` pads: pin 1 top left, numbered down the left side then up the right.
fn dual(n: usize, pitch: f64, row_x: f64, w: f64, h: f64) -> Vec<DsPad> {
    const NUM: [&str; 8] = ["1", "2", "3", "4", "5", "6", "7", "8"];
    let half = (n as f64 - 1.0) / 2.0 * pitch;
    let mut v = vec![];
    for i in 0..n {
        v.push(p(NUM[i], -row_x, half - i as f64 * pitch, w, h));
    }
    for i in 0..n {
        v.push(p(NUM[n + i], row_x, -half + i as f64 * pitch, w, h));
    }
    v
}

/// SOT-23 with 3 pins: 1 and 2 on the left, 3 on the right, 0.95 mm pitch.
fn sot23(row_x: f64, w: f64, h: f64) -> Vec<DsPad> {
    vec![p("1", -row_x, 0.95, w, h), p("2", -row_x, -0.95, w, h), p("3", row_x, 0.0, w, h)]
}

/// The pattern AOS prints for its SOT-23 MOSFETs.
fn aos(id: &'static str) -> Land {
    Land { part_id: id, mpn: id, manufacturer: "Alpha & Omega Semiconductor", datasheet: "https://www.aosmd.com/sites/default/files/res/packaging_information/SOT23.pdf", rev: "PO-00001 version M (SOT23 package outline), recommended land pattern", dims: "pads 0.80 x 0.80, rows 2.40 apart, pitch 0.95", pads: sot23(1.2, 0.8, 0.8) }
}

/// Every land pattern read so far.
pub fn lands() -> Vec<Land> {
    let mut sot25 = vec![];
    // AP2112 SOT25: Z 3.20, G 1.60, X 0.55, Y 0.80, C1 2.40, C2 0.95 (pads 1..3 left, 4, 5 right).
    for (i, n) in ["1", "2", "3"].into_iter().enumerate() {
        sot25.push(p(n, -1.2, 0.95 - i as f64 * 0.95, 0.80, 0.55));
    }
    sot25.push(p("4", 1.2, -0.95, 0.80, 0.55));
    sot25.push(p("5", 1.2, 0.95, 0.80, 0.55));
    // USBLC6-2SC6, figure 19: pads 0.60 x 1.20, pitch 0.95, rows 2.30 apart (3.50 overall). The
    // figure draws the package turned a quarter and gives no pin numbers, so the pads are laid
    // out like our footprint, pin 1 top left, and only the geometry is compared.
    let mut sot23_6 = vec![];
    for (i, n) in ["1", "2", "3"].into_iter().enumerate() {
        sot23_6.push(p(n, -1.15, 0.95 - i as f64 * 0.95, 1.20, 0.60));
    }
    for (i, n) in ["4", "5", "6"].into_iter().enumerate() {
        sot23_6.push(p(n, 1.15, -0.95 + i as f64 * 0.95, 1.20, 0.60));
    }
    // TI DSG0008A example board layout: pads 0.5 x 0.25 at +/-0.95, pitch 0.5, exposed pad 0.9 x 1.6.
    let mut wson8_tps = vec![];
    for (i, n) in ["1", "2", "3", "4"].into_iter().enumerate() {
        wson8_tps.push(p(n, -0.95, 0.75 - i as f64 * 0.5, 0.5, 0.25));
    }
    for (i, n) in ["5", "6", "7", "8"].into_iter().enumerate() {
        wson8_tps.push(p(n, 0.95, -0.75 + i as f64 * 0.5, 0.5, 0.25));
    }
    wson8_tps.push(p("9", 0.0, 0.0, 0.9, 1.6));
    // RP2040 datasheet figure 168: 14 pads a side, 0.875 x 0.20, pitch 0.40, 6.00 between pad
    // inner edges (7.75 over the outer edges), exposed pad 3.20 x 3.20.
    let mut qfn56 = quad(14, 0.4, 3.4375, (0.875, 0.2));
    qfn56.push(p("EP", 0.0, 0.0, 3.2, 3.2));
    // STM32F103 figure 56: 12 pads a side, 1.20 x 0.30, pitch 0.50, 7.30 between pad inner edges
    // (9.70 over the outer edges).
    let lqfp48 = quad(12, 0.5, 4.25, (1.2, 0.3));
    vec![
        Land { part_id: "AP2112K-3.3TRG1", mpn: "AP2112K-3.3TRG1", manufacturer: "Diodes Incorporated", datasheet: "https://www.diodes.com/assets/Datasheets/AP2112.pdf", rev: "DS39724 Rev. 2-2, Suggested Pad Layout (SOT25), page 14", dims: "Z 3.20, G 1.60, X 0.55, Y 0.80, C1 2.40, C2 0.95", pads: sot25 },
        // The AOS and Microchip documents are about the package; each part's own datasheet names that package.
        aos("AO3400A"),
        aos("AO3401A"),
        Land { part_id: "MCP1700T-3302E/TT", mpn: "MCP1700T-3302E/TT", manufacturer: "Microchip", datasheet: "https://ww1.microchip.com/downloads/en/PackagingSpec/00000049BQ.pdf", rev: "Packaging Specification DS00000049BQ, 3-Lead SOT-23 (TT), drawing C04-2104A, page 59", dims: "Y 1.05, X 0.65, C 2.30, E 0.95", pads: sot23(1.15, 1.05, 0.65) },
        // TI D0008A: 8X 1.55 x 0.6, pitch 1.27, 5.4 between pad centre lines.
        Land { part_id: "LM358DR", mpn: "LM358DR", manufacturer: "Texas Instruments", datasheet: "https://www.ti.com/lit/ds/symlink/lm358.pdf", rev: "SLOS068AB (October 2024), D0008A Example Board Layout", dims: "8X 1.55 x 0.6, 6X 1.27 pitch, 5.4 centre to centre", pads: dual(4, 1.27, 2.7, 1.55, 0.6) },
        Land { part_id: "USBLC6-2SC6", mpn: "USBLC6-2SC6", manufacturer: "STMicroelectronics", datasheet: "https://www.st.com/resource/en/datasheet/usblc6-2.pdf", rev: "DS4260 Rev 7 (December 2021), figure 19 Footprint recommendations, page 13", dims: "pads 0.60 x 1.20, pitch 0.95, rows 2.30 apart, 3.50 overall", pads: sot23_6 },
        Land { part_id: "TPS62160DSG", mpn: "TPS62160DSG", manufacturer: "Texas Instruments", datasheet: "https://www.ti.com/lit/ds/symlink/tps62160.pdf", rev: "SLVSAM2E (May 2017), DSG0008A Example Board Layout, PDF page 40", dims: "8X 0.5 x 0.25, 6X 0.5 pitch, columns 1.9 apart, exposed pad 0.9 x 1.6", pads: wson8_tps },
        Land { part_id: "RP2040", mpn: "RP2040", manufacturer: "Raspberry Pi", datasheet: "https://datasheets.raspberrypi.com/rp2040/rp2040-datasheet.pdf", rev: "RP2040 Datasheet, 5.1.2 Recommended PCB Footprint, figure 168, page 584", dims: "pads 0.875 x 0.20, pitch 0.40, 6.00 inner to inner, 7.75 outer, exposed pad 3.20 x 3.20", pads: qfn56 },
        Land { part_id: "STM32F103C8T6", mpn: "STM32F103C8T6", manufacturer: "STMicroelectronics", datasheet: "https://www.st.com/resource/en/datasheet/stm32f103c8.pdf", rev: "DS5319 Rev 20, figure 56 LQFP48 Footprint example, page 100", dims: "pads 1.20 x 0.30, pitch 0.50, 7.30 inner to inner, 9.70 outer", pads: lqfp48 },
        Land { part_id: "XTAL-3225-12M", mpn: "ABM8 series", manufacturer: "Abracon", datasheet: "https://abracon.com/Resonators/ABM8.pdf", rev: "ABM8 (revised 07-29-20), recommended land pattern, page 2", dims: "pads 1.3 x 1.05, gap 1.0 across and 0.7 between rows", pads: vec![p("1", -1.15, -0.875, 1.3, 1.05), p("2", 1.15, -0.875, 1.3, 1.05), p("3", 1.15, 0.875, 1.3, 1.05), p("4", -1.15, 0.875, 1.3, 1.05)] },
        Land { part_id: "XTAL-HC49-SMD", mpn: "ABLS-8.000MHZ-B4-T", manufacturer: "Abracon", datasheet: "https://abracon.com/Resonators/ABLS.pdf", rev: "Abracon drawing 450669 revision AD (7 Sept 2022), Recommended land pattern, page 3", dims: "pads 5.6 x 2.1, 9.5 centre to centre (HC49/US 11.4 x 4.7 body, the same body as KiCad Crystal_SMD_HC49-SD)", pads: vec![p("1", -4.75, 0.0, 5.6, 2.1), p("2", 4.75, 0.0, 5.6, 2.1)] },
    ]
}

/// How a footprint's pads differ from a datasheet pattern, in millimetres.
#[derive(Debug, Clone, PartialEq)]
pub struct Delta {
    /// Largest difference in pad centre position over all pads.
    pub centre: f64,
    /// Largest difference in pad width or height.
    pub size: f64,
    pub missing: Vec<String>,
}

impl Delta {
    pub fn within(&self, tol: f64) -> bool {
        self.missing.is_empty() && self.centre <= tol + 1e-9 && self.size <= tol + 1e-9
    }
}

/// Compare a footprint's pads with a land pattern, matching pads by number. Pad sizes are
/// compared as width and height with the rotation applied, so a pad drawn turned compares equal.
pub fn compare(fp: &Footprint, land: &Land) -> Delta {
    let mm = |v: i64| v as f64 / 1e6;
    let pads: Vec<_> = fp.items.iter().filter_map(|i| if let coppercraft_model::pcb::Kind::Pad(p) = &i.kind { Some(p) } else { None }).collect();
    let mut d = Delta { centre: 0.0, size: 0.0, missing: vec![] };
    for want in &land.pads {
        let Some(have) = pads.iter().find(|p| p.name == want.number) else {
            d.missing.push(want.number.into());
            continue;
        };
        let (w, h) = if (have.angle.rem_euclid(180.0) - 90.0).abs() < 1.0 { (mm(have.size.y), mm(have.size.x)) } else { (mm(have.size.x), mm(have.size.y)) };
        d.centre = d.centre.max((mm(have.at.x) - want.x).abs()).max((mm(have.at.y) - want.y).abs());
        d.size = d.size.max((w - want.w).abs()).max((h - want.h).abs());
    }
    d
}

/// One pad of a recorded datasheet pattern, as kept inside a part's `footprint_source`.
#[derive(Debug, Clone, PartialEq)]
pub struct LandPad {
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// The datasheet pads recorded with a part (`footprint_source.land_pads`), empty when none.
pub fn recorded_pads(part: &crate::Part) -> Vec<LandPad> {
    let Some(v) = part.footprint_source.as_ref().and_then(|v| v["land_pads"].as_array()) else { return vec![] };
    v.iter().filter_map(|p| Some(LandPad { name: p["name"].as_str()?.into(), x: p["x"].as_f64()?, y: p["y"].as_f64()?, w: p["w"].as_f64()?, h: p["h"].as_f64()? })).collect()
}

/// One row of the comparison table: our pad against the datasheet's, millimetres (ours minus theirs).
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub pad: String,
    pub dx: f64,
    pub dy: f64,
    pub dw: f64,
    pub dh: f64,
    /// The footprint has no pad with this name.
    pub missing: bool,
}

impl Row {
    pub fn worst(&self) -> f64 {
        self.dx.abs().max(self.dy.abs()).max(self.dw.abs()).max(self.dh.abs())
    }
}

/// Pad by pad differences between a footprint and recorded datasheet pads.
pub fn rows(fp: &Footprint, land: &[LandPad]) -> Vec<Row> {
    let mm = |v: i64| v as f64 / 1e6;
    let pads: Vec<_> = fp.items.iter().filter_map(|i| if let coppercraft_model::pcb::Kind::Pad(p) = &i.kind { Some(p) } else { None }).collect();
    land.iter().map(|want| match pads.iter().find(|p| p.name == want.name) {
        None => Row { pad: want.name.clone(), dx: 0.0, dy: 0.0, dw: 0.0, dh: 0.0, missing: true },
        Some(have) => {
            let (w, h) = if (have.angle.rem_euclid(180.0) - 90.0).abs() < 1.0 { (mm(have.size.y), mm(have.size.x)) } else { (mm(have.size.x), mm(have.size.y)) };
            Row { pad: want.name.clone(), dx: mm(have.at.x) - want.x, dy: mm(have.at.y) - want.y, dw: w - want.w, dh: h - want.h, missing: false }
        }
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn land_patterns_are_recorded_with_their_deltas() {
        let lib = crate::builtin();
        for land in lands() {
            let part = lib.iter().find(|p| p.id == land.part_id).unwrap_or_else(|| panic!("no part {}", land.part_id));
            let d = compare(&part.footprint, &land);
            assert!(d.missing.is_empty(), "{} lacks pads {:?}", land.part_id, d.missing);
            // The part carries the same comparison, and claims a match only when it holds.
            let v = part.footprint_source.as_ref().expect("land pattern recorded");
            assert_eq!(v["footprint_matches_within_0.05mm"], d.within(0.05), "{}", land.part_id);
            assert_eq!(part.checked_against.contains("recommended land pattern"), d.within(0.05), "{}", land.part_id);
            // A SOT-23 footprint claims nothing unless it matches the land pattern.
            let sot23 = part.footprint.name.starts_with("SOT-23-");
            assert_eq!(part.trust() == crate::Trust::Unverified, sot23 && !d.within(0.05), "{}", land.part_id);
            assert!(part.datasheet.starts_with("https://"));
            // The pads kept for the review overlay give the same worst delta.
            let rows = rows(&part.footprint, &recorded_pads(part));
            assert_eq!(rows.len(), land.pads.len());
            let worst = rows.iter().map(Row::worst).fold(0.0, f64::max);
            assert!((worst - d.centre.max(d.size)).abs() < 1e-9, "{}", land.part_id);
        }
    }
}

#[cfg(test)]
mod mcu_tests {
    use super::*;

    #[test]
    fn rp2040_and_stm32_pads_match_their_datasheets() {
        let lib = crate::builtin();
        for (id, pads) in [("RP2040", 57), ("STM32F103C8T6", 48)] {
            let part = lib.iter().find(|p| p.id == id).unwrap();
            let land = lands().into_iter().find(|l| l.part_id == id).unwrap();
            assert_eq!(land.pads.len(), pads);
            let d = compare(&part.footprint, &land);
            assert!(d.within(0.05), "{id}: centre {} size {}", d.centre, d.size);
            assert_eq!(part.footprint_source.as_ref().unwrap()["footprint_matches_within_0.05mm"], true);
        }
    }
}

#[cfg(test)]
mod header_tests {
    #[test]
    fn straight_headers_carry_the_samtec_hole_check() {
        let h = crate::builtin().into_iter().find(|p| p.id == "HDR-1x04-2.54").unwrap();
        assert_eq!(h.footprint_source.as_ref().unwrap()["footprint_matches_within_0.05mm"], true);
        assert!(h.checked_against.contains("Samtec TSW"));
        let ra = crate::builtin().into_iter().find(|p| p.id == "HDR-1x04-RA-2.54").unwrap();
        assert!(ra.footprint_source.is_none());
    }
}
