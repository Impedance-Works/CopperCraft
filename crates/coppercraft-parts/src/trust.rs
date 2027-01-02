//! Part trust: datasheet links, verification, the reference a footprint was checked against and
//! the KiCad 3D model that matches it. Built-in parts are annotated here, in one place.

use crate::Part;

/// The environment variable KiCad 10 itself uses for its stock 3D models.
pub const MODEL_DIR: &str = "${KICAD10_3DMODEL_DIR}";

/// Today on the user's clock: the date a verification is stamped with, the same one reports use.
pub use coppercraft_model::date::today;

/// Manufacturer datasheet pages for built-in parts, only where the canonical URL is known.
const DATASHEETS: &[(&str, &str)] = &[
    ("AMS1117-3.3", "http://www.advanced-monolithic.com/pdf/ds1117.pdf"),
    ("LM358DR", "https://www.ti.com/lit/ds/symlink/lm358.pdf"),
    ("SS34", "https://www.vishay.com/docs/88751/ss32.pdf"),
    ("RP2040", "https://datasheets.raspberrypi.com/rp2040/rp2040-datasheet.pdf"),
    ("ATMEGA328P-AU", "https://ww1.microchip.com/downloads/en/DeviceDoc/ATmega48A-PA-88A-PA-168A-PA-328-P-DS-DS40002061A.pdf"),
    ("STM32F103C8T6", "https://www.st.com/resource/en/datasheet/stm32f103c8.pdf"),
    ("AP2112K-3.3TRG1", "https://www.diodes.com/assets/Datasheets/AP2112.pdf"),
    ("USBLC6-2SC6", "https://www.st.com/resource/en/datasheet/usblc6-2.pdf"),
    ("AO3400A", "https://www.aosmd.com/res/data_sheets/AO3400A.pdf"),
];

/// Footprint name to KiCad 3D model (`Folder/Name`, no extension), where the name is not derived by rule.
const MODELS: &[(&str, &str)] = &[
    ("SOT-23-3", "Package_TO_SOT_SMD/SOT-23"),
    ("SOT-23-5", "Package_TO_SOT_SMD/SOT-23-5"),
    ("SOT-23-6", "Package_TO_SOT_SMD/SOT-23-6"),
    ("SOT-223-3_TabPin2", "Package_TO_SOT_SMD/SOT-223"),
    ("SOT-89-3", "Package_TO_SOT_SMD/SOT-89-3"),
    ("TO-252-3_TabPin2", "Package_TO_SOT_SMD/TO-252-3_TabPin2"),
    ("SOT-363_SC-70-6", "Package_TO_SOT_SMD/SOT-363_SC-70-6"),
    ("SOIC-8_3.9mm_P1.27mm", "Package_SO/SOIC-8_3.9x4.9mm_P1.27mm"),
    ("SOIC-14_3.9mm_P1.27mm", "Package_SO/SOIC-14_3.9x8.7mm_P1.27mm"),
    ("SOIC-16_3.9mm_P1.27mm", "Package_SO/SOIC-16_3.9x9.9mm_P1.27mm"),
    ("TSSOP-14_4.4mm_P0.65mm", "Package_SO/TSSOP-14_4.4x5mm_P0.65mm"),
    ("TSSOP-20_4.4mm_P0.65mm", "Package_SO/TSSOP-20_4.4x6.5mm_P0.65mm"),
    ("TSSOP-28_4.4mm_P0.65mm", "Package_SO/TSSOP-28_4.4x9.7mm_P0.65mm"),
    ("MSOP-8_3x3mm_P0.65mm", "Package_SO/MSOP-8_3x3mm_P0.65mm"),
    ("MSOP-10_3x3mm_P0.5mm", "Package_SO/MSOP-10_3x3mm_P0.5mm"),
    ("SSOP-16_5.3x6.2mm_P0.65mm", "Package_SO/SSOP-16_5.3x6.2mm_P0.65mm"),
    ("SSOP-20_5.3x7.2mm_P0.65mm", "Package_SO/SSOP-20_5.3x7.2mm_P0.65mm"),
    ("SSOP-24_5.3x8.2mm_P0.65mm", "Package_SO/SSOP-24_5.3x8.2mm_P0.65mm"),
    ("SSOP-28_5.3x10.2mm_P0.65mm", "Package_SO/SSOP-28_5.3x10.2mm_P0.65mm"),
    ("QFN-56-1EP_7x7mm_P0.4mm_EP3.2x3.2mm", "Package_DFN_QFN/QFN-56-1EP_7x7mm_P0.4mm_EP3.2x3.2mm"),
    ("TQFP-32_7x7mm_P0.8mm", "Package_QFP/TQFP-32_7x7mm_P0.8mm"),
    ("LQFP-48_7x7mm_P0.5mm", "Package_QFP/LQFP-48_7x7mm_P0.5mm"),
    ("D_SOD-123", "Diode_SMD/D_SOD-123"),
    ("D_SOD-323", "Diode_SMD/D_SOD-323"),
    ("D_SMA", "Diode_SMD/D_SMA"),
    ("D_SMB", "Diode_SMD/D_SMB"),
    ("D_SMC", "Diode_SMD/D_SMC"),
    ("LED_PLCC4_5.0x5.0mm_P3.2mm", "LED_SMD/LED_WS2812B_PLCC4_5.0x5.0mm_P3.2mm"),
    ("Crystal_SMD_3225-4Pin_3.2x2.5mm", "Crystal/Crystal_SMD_3225-4Pin_3.2x2.5mm"),
    ("SW_Push_6mm", "Button_Switch_THT/SW_PUSH_6mm"),
    ("CP_Elec_4x5.4", "Capacitor_SMD/CP_Elec_4x5.4"),
    ("CP_Elec_5x5.4", "Capacitor_SMD/CP_Elec_5x5.4"),
    ("CP_Elec_6.3x5.4", "Capacitor_SMD/CP_Elec_6.3x5.4"),
    ("CP_Elec_6.3x7.7", "Capacitor_SMD/CP_Elec_6.3x7.7"),
    ("CP_Elec_8x10", "Capacitor_SMD/CP_Elec_8x10"),
    ("CP_Elec_10x10", "Capacitor_SMD/CP_Elec_10x10"),
    ("CP_Radial_D5mm_P2.00mm", "Capacitor_THT/CP_Radial_D5.0mm_P2.00mm"),
    ("CP_Radial_D6.3mm_P2.50mm", "Capacitor_THT/CP_Radial_D6.3mm_P2.50mm"),
    ("CP_Radial_D8mm_P5.00mm", "Capacitor_THT/CP_Radial_D8.0mm_P5.00mm"),
    ("CP_Radial_D10mm_P5.00mm", "Capacitor_THT/CP_Radial_D10.0mm_P5.00mm"),
    ("TerminalBlock_1x02_P5.00mm_Horizontal", "TerminalBlock_Phoenix/TerminalBlock_Phoenix_MKDS-1,5-2_1x02_P5.00mm_Horizontal"),
    ("TerminalBlock_1x02_P5.08mm_Horizontal", "TerminalBlock_Phoenix/TerminalBlock_Phoenix_MKDS-1,5-2-5.08_1x02_P5.08mm_Horizontal"),
];

/// The KiCad stock 3D model (relative, no extension) for a footprint name, when there is a matching one.
pub fn model_for(name: &str) -> Option<String> {
    if let Some((_, m)) = MODELS.iter().find(|(n, _)| *n == name) {
        return Some((*m).into());
    }
    let chip = |prefix: &str, dir: &str| name.strip_prefix(prefix).filter(|s| s.contains("Metric")).map(|_| format!("{dir}/{name}"));
    chip("R_", "Resistor_SMD").or_else(|| chip("C_", "Capacitor_SMD")).or_else(|| chip("LED_", "LED_SMD")).or_else(|| {
        if name.starts_with("PinHeader_") {
            Some(format!("Connector_PinHeader_2.54mm/{}", if name.ends_with("_Horizontal") { name.to_string() } else { format!("{name}_Vertical") }))
        } else if name.starts_with("JST_PH_") {
            Some(format!("Connector_JST/{name}"))
        } else if name.starts_with("R_Axial_") {
            Some(format!("Resistor_THT/{name}"))
        } else {
            None
        }
    })
}

/// Fill in the trust fields of a built-in part.
pub fn annotate(mut p: Part) -> Part {
    if let Some((_, url)) = DATASHEETS.iter().find(|(id, _)| *id == p.id) {
        p.datasheet = (*url).into();
    } else if p.id.starts_with("JST-SH-") {
        p.datasheet = "https://www.jst-mfg.com/product/pdf/eng/eSH.pdf".into();
    }
    if let Some(m) = model_for(&p.footprint.name) {
        p.model3d = format!("{MODEL_DIR}/{}.3dshapes/{}.step", m.split_once('/').map_or("", |x| x.0), m.split_once('/').map_or("", |x| x.1));
    }
    // SOT-23 footprints are worked from package drawing ranges and have not been compared with
    // KiCad's library or with the datasheet the part names, so they claim no check.
    let sot23 = p.footprint.name.strip_prefix("SOT-23-").and_then(|n| n.parse::<usize>().ok());
    if let Some(pins) = sot23
        && let Ok((_, mut record)) = crate::ipc::generate("sot23", &serde_json::json!({ "pins": pins }))
    {
        record["note"] = if pins == 3 {
            "not compared with KiCad or this part's datasheet; the 0.40 mm minimum lead length (JEDEC TO-236) is unconfirmed, TI DBZ0003A gives 0.20"
        } else {
            "not compared with KiCad or this part's datasheet"
        }
        .into();
        p.footprint_source = Some(record);
    }
    // Footprints of everything else but the generic inductors were compared with KiCad's stock library.
    if !p.id.starts_with("IND-") && sot23.is_none() && p.checked_against.is_empty() {
        p.checked_against = format!("KiCad 10 stock footprint library (pad positions and sizes), footprint {}", p.footprint.name);
        // Generic chip passives follow the IPC-7351B standard, not one manufacturer's part, so they are never Verified.
        if (p.id.starts_with("RES-") || p.id.starts_with("CAP-")) && p.footprint.name.contains("Metric") {
            p.checked_against.push_str("; land pattern follows the IPC-7351B standard chip footprint (generic, no manufacturer datasheet)");
        }
    }
    // Straight 2.54 mm headers: Samtec TSW gives the pitch and a recommended hole of 1.02 +/- 0.03 mm.
    if p.id.starts_with("HDR-") && !p.id.contains("-RA-") {
        const URL: &str = "https://suddendocs.samtec.com/catalog_english/tsw_th.pdf";
        let holes: Vec<f64> = p.footprint.items.iter().filter_map(|i| if let coppercraft_model::pcb::Kind::Pad(a) = &i.kind { a.hole.as_ref().map(|h| h.diameter as f64 / 1e6) } else { None }).collect();
        let delta = holes.iter().map(|h| (h - 1.02).abs()).fold(0.0, f64::max);
        p.datasheet = URL.into();
        p.footprint_source = Some(serde_json::json!({
            "kind": "datasheet_recommended_hole", "document": URL, "revision": "Samtec TSW/HTSW series, page 1 (post .025 in square, pitch 2.54 mm)",
            "dims": "recommended hole size 1.02 mm +/- 0.03", "max_hole_delta_mm": (delta * 1000.0).round() / 1000.0,
            "footprint_matches_within_0.05mm": !holes.is_empty() && delta <= 0.05 + 1e-9,
            "note": "the datasheet gives no pad size; the 1.7 mm pad follows KiCad's PinHeader footprints",
        }));
        if !holes.is_empty() && delta <= 0.05 + 1e-9 {
            p.checked_against = format!("{} and the Samtec TSW recommended hole size 1.02 mm within 0.05 mm", p.checked_against);
        }
    }
    // The manufacturer's recommended land pattern, where one has been read: kept with the part
    // and compared with the footprint. A footprint more than 0.05 mm from it is not claimed to match.
    if let Some(land) = crate::datasheet::lands().into_iter().find(|l| l.part_id == p.id) {
        let d = crate::datasheet::compare(&p.footprint, &land);
        let r = |x: f64| (x * 1000.0).round() / 1000.0;
        let generator = p.footprint_source.take();
        p.footprint_source = Some(serde_json::json!({
            "kind": "datasheet_land_pattern", "document": land.datasheet, "revision": land.rev, "dims": land.dims,
            "max_pad_centre_delta_mm": r(d.centre), "max_pad_size_delta_mm": r(d.size),
            "footprint_matches_within_0.05mm": d.within(0.05),
            "land_pads": land.pads.iter().map(|q| serde_json::json!({"name": q.number, "x": q.x, "y": q.y, "w": q.w, "h": q.h})).collect::<Vec<_>>(),
        }));
        if let (Some(g), Some(f)) = (generator, p.footprint_source.as_mut()) {
            f["generator"] = g;
        }
        if p.datasheet.is_empty() {
            p.datasheet = land.datasheet.into();
        }
        if p.datasheet_rev.is_empty() {
            p.datasheet_rev = land.rev.into();
        }
        if d.within(0.05) {
            let also = if p.checked_against.is_empty() { String::new() } else { format!("{} and ", p.checked_against) };
            p.checked_against = format!("{also}the {} recommended land pattern ({}), pad positions and sizes within 0.05 mm", land.manufacturer, land.rev);
        }
    }
    p
}
