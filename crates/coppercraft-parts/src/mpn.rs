//! Orderable part numbers for the starter parts. Chip resistors, capacitors, LEDs and the
//! regulators depend on the value, so the number is picked when the part is placed. Only common,
//! stocked numbers are listed; anything else returns `None` and the BOM flags the missing MPN.

use crate::{Library, Part, Trust, generics, lcsc};

/// The manufacturer and part number for a starter part with this value, if one is known.
pub fn mpn_for(part_id: &str, value: &str) -> Option<(&'static str, String)> {
    let v = value.trim();
    if let Some(size) = part_id.strip_prefix("RES-") {
        return Some(("Yageo", resistor(size, v)?));
    }
    if let Some(size) = part_id.strip_prefix("CAP-") {
        return Some(("Murata", capacitor(size, v)?.into()));
    }
    if let Some(size) = part_id.strip_prefix("LED-") {
        return Some(("Lite-On", led(size, v)?));
    }
    let volts = |v: &str| v.trim_end_matches(['V', 'v']).parse::<f64>().ok();
    Some(match part_id {
        "LDO-SOT23-5" => {
            let code = match volts(v)? {
                x if (x - 1.2).abs() < 0.01 => "1.2",
                x if (x - 1.8).abs() < 0.01 => "1.8",
                x if (x - 2.5).abs() < 0.01 => "2.5",
                x if (x - 3.3).abs() < 0.01 => "3.3",
                _ => return None,
            };
            ("Diodes Inc", format!("AP2112K-{code}TRG1"))
        }
        "LDO-SOT23-3" | "LDO-SOT23-3-GND-OUT-IN" => {
            let code = match volts(v)? {
                x if (x - 1.8).abs() < 0.01 => "18",
                x if (x - 2.5).abs() < 0.01 => "25",
                x if (x - 3.3).abs() < 0.01 => "33",
                x if (x - 5.0).abs() < 0.01 => "50",
                _ => return None,
            };
            ("Microchip", format!("MCP1700T-{code}02E/TT"))
        }
        "SOT23-NPN" | "SOT23-NPN-BEC" => ("onsemi", "MMBT3904LT1G".into()),
        "SOT23-NMOS" | "SOT23-NMOS-GSD" => ("onsemi", "2N7002LT1G".into()),
        "SW-TACT-6MM" => ("Omron", "B3F-1000".into()),
        "USB-C-16P" => ("HRO", "TYPE-C-31-M-12".into()),
        // Abracon ABM8, 3.2 x 2.5 mm, 18 pF load, 20 ppm.
        "XTAL-3225" if (parse_value(v.trim_end_matches(['z', 'Z']), 'h')? - 24e6).abs() < 1.0 => ("Abracon", "ABM8-24.000MHZ-B2-T".into()),
        id => {
            if let Some(rest) = id.strip_prefix("HDR-") {
                // HDR-1x04-2.54 -> TSW-104-07-G-S, HDR-2x05-2.54 -> TSW-105-07-G-D.
                let (rows, cols) = rest.split_once('-')?.0.split_once('x')?;
                let row = match rows { "1" => "S", "2" => "D", _ => return None };
                return Some(("Samtec", format!("TSW-1{:02}-07-G-{row}", cols.parse::<u32>().ok()?)));
            }
            let pins: u32 = id.strip_prefix("JST-PH-")?.parse().ok()?;
            ("JST", format!("S{pins}B-PH-K-S"))
        }
    })
}

/// A value in base units from text like `4k7`, `4.7k`, `10K`, `100R`, `1M`, `100n`, `4.7uF`.
pub fn parse_value(s: &str, unit: char) -> Option<f64> {
    let s = s.trim().trim_end_matches(|c: char| c == unit || c == unit.to_ascii_uppercase() || c == 'Ω' || c.is_whitespace());
    let scale = |c: char| {
        Some(match c {
            'p' => 1e-12,
            'n' => 1e-9,
            'u' | 'µ' => 1e-6,
            'm' => 1e-3,
            'R' | 'r' => 1.0,
            'k' | 'K' => 1e3,
            'M' => 1e6,
            _ => return None,
        })
    };
    if let Ok(x) = s.parse::<f64>() {
        return Some(x);
    }
    let (i, c) = s.char_indices().find(|(_, c)| !c.is_ascii_digit() && *c != '.')?;
    let m = scale(c)?;
    let (whole, frac) = (&s[..i], &s[i + c.len_utf8()..]);
    if !frac.chars().all(|c| c.is_ascii_digit()) || (whole.contains('.') && !frac.is_empty()) {
        return None;
    }
    let num: f64 = if frac.is_empty() { whole.parse().ok()? } else { format!("{whole}.{frac}").parse().ok()? };
    Some(num * m)
}

/// The value of a chip resistor or capacitor whose number says it, as text like `4k7` or `100n`:
/// the Yageo RC numbers [`mpn_for`] writes, in any tolerance and reel, and the Murata ones it lists.
pub fn value_of(mpn: &str) -> Option<String> {
    let mpn = mpn.trim();
    if let Some((_, pf, _)) = CAPACITORS.iter().find(|(.., m)| m.eq_ignore_ascii_case(mpn)) {
        return Some(match *pf as f64 {
            x if x >= 1e6 => format!("{}u", x / 1e6),
            x if x >= 1e3 => format!("{}n", x / 1e3),
            x => format!("{x}p"),
        });
    }
    let (series, code) = mpn.strip_prefix("RC")?.split_once('-')?;
    let size = series.get(..4).filter(|s| s.bytes().all(|b| b.is_ascii_digit()));
    // After the reel (07, 10, 13) the value, then L for lead free.
    let code = ["07", "10", "13"].iter().find_map(|r| code.strip_prefix(r))?.strip_suffix('L')?;
    size.filter(|_| parse_value(code, 'r').is_some()).map(|_| code.replace('K', "k"))
}

/// The number at the start of a value such as `10k 1%`, `4.7uF/16V` or `10 kOhm`, and whether it
/// has no letter to say how large it is.
fn number(value: &str) -> Option<(f64, bool)> {
    let mut words = value.split(|c: char| c.is_whitespace() || matches!(c, '/' | ',' | '_')).filter(|w| !w.is_empty());
    let mut first = words.next()?.to_string();
    if first.parse::<f64>().is_ok() && let Some(unit) = words.next().filter(|w| w.starts_with(char::is_alphabetic)) {
        first.push_str(unit);
    }
    let end = ["ohms", "ohm", "hz"].iter().find(|e| first.is_char_boundary(first.len().saturating_sub(e.len())) && first[first.len().saturating_sub(e.len())..].eq_ignore_ascii_case(e)).map_or(0, |e| e.len());
    let text = first[..first.len() - end].trim_end_matches(['Ω', 'Ω', 'F', 'f', 'H', 'h', 'V', 'v']);
    Some((parse_value(text, 'Ω').filter(|n| n.is_finite())?, text.parse::<f64>().is_ok()))
}

/// Whether two values are the same number, however each is written; none when one of them is not a
/// number, or has no unit and may be in another (`100` for `100p`).
pub fn same_value(a: &str, b: &str) -> Option<bool> {
    let ((a, bare_a), (b, bare_b)) = (number(a)?, number(b)?);
    if (bare_a && b < 1e-3 && b > 0.0) || (bare_b && a < 1e-3 && a > 0.0) {
        return None;
    }
    Some((a - b).abs() <= 1e-6 * a.abs().max(b.abs()))
}

/// Yageo RC series, 1 %: RC0603FR-0710KL, RC0603FR-074K7L, RC0603FR-07100RL. Zero ohm is 5 %.
fn resistor(size: &str, v: &str) -> Option<String> {
    if !["0402", "0603", "0805", "1206"].contains(&size) {
        return None;
    }
    let ohms = parse_value(v, 'r')?;
    if ohms == 0.0 {
        return Some(format!("RC{size}JR-070RL"));
    }
    let (n, letter) = match ohms {
        x if x < 1e3 => (x, 'R'),
        x if x < 1e6 => (x / 1e3, 'K'),
        x if x <= 10e6 => (x / 1e6, 'M'),
        _ => return None,
    };
    // Three significant figures at most, written with the multiplier letter as the decimal point.
    let text = format!("{:.2}", n);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    let digits: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.trim_start_matches('0').len() > 3 || n < 1.0 {
        return None;
    }
    let code = match text.split_once('.') {
        Some((a, b)) => format!("{a}{letter}{b}"),
        None => format!("{text}{letter}"),
    };
    Some(format!("RC{size}FR-07{code}L"))
}

/// Common Murata GRM X7R/X5R/C0G numbers by size and value in picofarads.
const CAPACITORS: [(&str, u64, &str); 17] = [
    ("0402", 100_000, "GRM155R71C104KA88D"),
    ("0402", 1_000_000, "GRM155R61A105KE15D"),
    ("0402", 10_000, "GRM155R71H103KA88D"),
    ("0402", 18, "GRM1555C1H180JA01D"),
    ("0603", 100_000, "GRM188R71H104KA93D"),
    ("0603", 1_000_000, "GRM188R71E105KA12D"),
    ("0603", 4_700_000, "GRM188R61A475KE15D"),
    ("0603", 10_000_000, "GRM188R61A106KE69D"),
    ("0603", 10_000, "GRM188R71H103KA01D"),
    ("0603", 22, "GRM1885C1H220JA01D"),
    ("0603", 18, "GRM1885C1H180JA01D"),
    ("0805", 100_000, "GRM21BR71H104KA01L"),
    ("0805", 1_000_000, "GRM21BR71H105KA12L"),
    ("0805", 4_700_000, "GRM21BR61E475KA12L"),
    ("0805", 10_000_000, "GRM21BR61E106KA73L"),
    ("1206", 10_000_000, "GRM31CR71E106KA12L"),
    ("1206", 22_000_000, "GRM31CR61C226ME15L"),
];

fn capacitor(size: &str, v: &str) -> Option<&'static str> {
    let pf = (parse_value(v, 'f')? * 1e12).round() as u64;
    CAPACITORS.iter().find(|(s, p, _)| *s == size && *p == pf).map(|(.., m)| *m)
}

/// Lite-On LTST chip LEDs by colour.
fn led(size: &str, v: &str) -> Option<String> {
    let series = match size {
        "0603" => "C191",
        "0805" => "C171",
        "1206" => "C150",
        _ => return None,
    };
    let colour = match v.to_ascii_lowercase().as_str() {
        "red" => "KRKT",
        "green" => "KGKT",
        "yellow" if size == "0603" => "KSKT",
        "orange" if size == "0603" => "KFKT",
        "blue" if size == "0603" => "TBKT",
        _ => return None,
    };
    Some(format!("LTST-{series}{colour}"))
}


/// One part number that fits a placed part: from the built-in table or from a library part.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub mpn: String,
    pub manufacturer: String,
    pub lcsc: Option<String>,
    pub description: String,
    /// The id of the library part this number belongs to, when there is one.
    pub part: Option<String>,
    pub trust: Trust,
}

/// The numbers known to fit `part` with `value`: the built-in number from [`mpn_for`] first, then
/// library parts with an MPN of the same kind or generic, package, value and pinout. A part whose
/// package, value or pinout cannot be read is left out, and no number is listed twice.
pub fn suggest(library: &Library, part: &Part, value: &str) -> Vec<Suggestion> {
    let mut out: Vec<Suggestion> = vec![];
    if let Some((manufacturer, mpn)) = mpn_for(&part.id, value) {
        let lcsc = lcsc::lcsc_for(&mpn).map(str::to_string);
        put(&mut out, Suggestion { mpn, manufacturer: manufacturer.to_string(), lcsc, description: String::new(), part: None, trust: Trust::Unverified });
    }
    let (Some(pkg), true) = (package_of(part), !value.trim().is_empty()) else { return out };
    let placed_value = value.trim();
    for candidate in &library.parts {
        let mpn = candidate.mpn.trim();
        if mpn.is_empty() || !compatible_kind(part, candidate) {
            continue;
        }
        let Some(cpkg) = package_of(candidate) else { continue };
        if !cpkg.eq_ignore_ascii_case(&pkg) {
            continue;
        }
        let Some(cvalue) = part_value(candidate) else { continue };
        if same_value(placed_value, &cvalue) != Some(true) || !pinout_fits(part, candidate) {
            continue;
        }
        let lcsc = candidate.param("LCSC").map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).or_else(|| lcsc::lcsc_for(mpn).map(str::to_string));
        put(&mut out, Suggestion {
            mpn: mpn.to_string(),
            manufacturer: candidate.manufacturer.trim().to_string(),
            lcsc,
            description: candidate.description.clone(),
            part: Some(candidate.id.clone()),
            trust: candidate.trust(),
        });
    }
    out
}

fn put(out: &mut Vec<Suggestion>, mut s: Suggestion) {
    if s.mpn.trim().is_empty() {
        return;
    }
    if let Some(old) = out.iter_mut().find(|x| x.mpn.trim().eq_ignore_ascii_case(s.mpn.trim())) {
        if old.description.trim().is_empty() {
            old.description = std::mem::take(&mut s.description);
        }
        if old.manufacturer.trim().is_empty() {
            old.manufacturer = std::mem::take(&mut s.manufacturer);
        }
        if old.lcsc.is_none() {
            old.lcsc = s.lcsc.take();
        }
        if old.part.is_none() {
            old.part = s.part.take();
        }
        if old.trust == Trust::Unverified {
            old.trust = s.trust;
        }
        return;
    }
    out.push(s);
}

/// The package of a part as a short name such as `0603` or `SOT-23`: from its generic choice,
/// its Package parameter or its footprint name. None when it cannot be read.
pub fn package_of(part: &Part) -> Option<String> {
    if let Some((_, choice)) = generics::of_part(&part.id) {
        return choice.and_then(|c| package_text(&c.package)).or_else(|| footprint_package(&part.footprint.name));
    }
    part.param("Package").and_then(package_text)
        .or_else(|| footprint_package(&part.footprint.name))
        .or_else(|| id_package(&part.id))
}

fn compatible_kind(a: &Part, b: &Part) -> bool {
    match (generics::of_part(&a.id), generics::of_part(&b.id)) {
        (Some((x, _)), Some((y, _))) => x.name.eq_ignore_ascii_case(&y.name),
        _ => a.category().eq_ignore_ascii_case(b.category()),
    }
}

fn part_value(part: &Part) -> Option<String> {
    part.param("Value").map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).or_else(|| value_of(&part.mpn))
}

fn named_pins(part: &Part) -> bool {
    part.pins().any(|p| {
        let name = p.name.trim();
        !name.is_empty() && name != p.number.trim()
    }) || generics::of_part(&part.id).and_then(|(_, c)| c).is_some_and(|c| !c.pinout.trim().is_empty())
}

fn pins_of(part: &Part) -> Option<Vec<(String, String)>> {
    let mut out = vec![];
    for p in part.pins() {
        let (name, number) = (p.name.trim().to_ascii_uppercase(), p.number.trim().to_ascii_uppercase());
        if name.is_empty() || number.is_empty() {
            return None;
        }
        out.push((name, number));
    }
    out.sort();
    (!out.is_empty()).then_some(out)
}

fn pinout_fits(a: &Part, b: &Part) -> bool {
    match (pins_of(a), pins_of(b)) {
        (Some(x), Some(y)) => x == y,
        (None, None) => !named_pins(a) && !named_pins(b) && a.pins().next().is_none() && b.pins().next().is_none(),
        _ => false,
    }
}

fn numbers(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    for c in s.chars() {
        if c.is_ascii_digit() || c == '.' {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn header_package(u: &str) -> Option<String> {
    let right_angle = u.contains("RIGHT ANGLE") || u.ends_with("HORIZONTAL");
    let (pitch, rows, cols) = match u.split_once(',') {
        Some((p, rest)) if p.trim().ends_with(" MM") => {
            let pitch = p.trim().trim_end_matches("MM").trim().to_string();
            let shape = rest.split(',').next()?.trim();
            let (r, c) = shape.split_once('X')?;
            (pitch, r.trim().parse::<u32>().ok()?, c.trim().parse::<u32>().ok()?)
        }
        None => {
            let (shape, rest) = u.split_once(' ')?;
            let (r, c) = shape.split_once('X')?;
            let rest = rest.split_whitespace().next()?;
            let pitch = rest.strip_prefix('P').unwrap_or(rest).trim_end_matches("MM").trim().to_string();
            (pitch, r.parse::<u32>().ok()?, c.parse::<u32>().ok()?)
        }
        _ => return None,
    };
    let mut out = format!("{rows}X{cols:02}-{pitch}");
    if right_angle {
        out.push_str("-RA");
    }
    Some(out)
}

fn package_text(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    let u = t.to_ascii_uppercase();
    for (needle, name) in [("TO-252", "TO-252"), ("TO-263", "TO-263"), ("SOD-80", "SOD-80"), ("HC-49", "HC49-SMD")] {
        if u.contains(needle) {
            return Some(name.into());
        }
    }
    if u.starts_with("USB-C") || u.contains("TYPE-C") {
        return Some("USB-C-16P".into());
    }
    if u.starts_with("USB-A") {
        return Some("USB-A".into());
    }
    if u.starts_with("JST PH") || u.starts_with("JST-PH") {
        return numbers(&u).first().map(|n| format!("JST-PH-{n}"));
    }
    if let Some(rest) = u.strip_prefix("SMD ELECTROLYTIC,") {
        let n = numbers(rest);
        return (n.len() >= 2).then(|| format!("ELEC-{}x{}", n[0], n[1]));
    }
    if let Some(rest) = u.strip_prefix("RADIAL,") {
        return numbers(rest).first().map(|d| format!("RADIAL-{d}"));
    }
    if let Some(rest) = u.strip_prefix("POWER,") {
        let n = numbers(rest);
        return (n.len() >= 2).then(|| format!("IND-{}x{}", n[0], n[1]));
    }
    if let Some(rest) = u.strip_prefix("AXIAL,") {
        return numbers(rest).first().map(|p| format!("AXIAL-{p}"));
    }
    if let Some(h) = header_package(&u) {
        return Some(h);
    }
    if u.starts_with("6 MM") {
        return Some("SW-6MM".into());
    }
    if let Some(rest) = u.strip_suffix(" MM PAD") {
        return numbers(rest).first().map(|d| format!("TP-{d}"));
    }
    let tok = u.split([',', '(', '[', ' ', '\t']).next()?.trim();
    (!tok.is_empty()).then(|| tok.to_string())
}

fn footprint_package(name: &str) -> Option<String> {
    let n = name.trim();
    if n.is_empty() {
        return None;
    }
    let u = n.to_ascii_uppercase();
    for prefix in ["R_", "C_", "LED_", "CHIP_LED_", "CHIP_"] {
        if let Some(rest) = u.strip_prefix(prefix)
            && let Some(tok) = rest.split('_').next()
            && tok.len() == 4
            && tok.bytes().all(|b| b.is_ascii_digit())
        {
            return Some(tok.to_string());
        }
    }
    for (prefix, pkg) in [("SOT-23-5", "SOT-23-5"), ("SOT-23-6", "SOT-23-6"), ("SOT-23", "SOT-23"), ("SOT-323", "SOT-323"), ("SOT-363", "SOT-363"), ("SOT-223", "SOT-223"), ("SOT-89", "SOT-89")] {
        if u.starts_with(prefix) {
            return Some(pkg.into());
        }
    }
    for pkg in ["TO-252", "TO-263", "TO-220", "TO-92"] {
        if u.starts_with(pkg) {
            return Some(pkg.into());
        }
    }
    if u.starts_with("PINHEADER_") {
        let rest = &u["PINHEADER_".len()..];
        let rest = rest.replace('_', " ");
        return header_package(&rest);
    }
    if u.starts_with("JST_PH_") {
        return numbers(&u["JST_PH_".len()..]).first().map(|n| format!("JST-PH-{n}"));
    }
    if u.starts_with("JST_SH_") {
        return numbers(&u["JST_SH_".len()..]).first().map(|n| format!("JST-SH-{n}"));
    }
    if let Some(rest) = u.strip_prefix("D_") {
        for (prefix, pkg) in [("SOD-123", "SOD-123"), ("SOD-323", "SOD-323"), ("SMA", "SMA"), ("SMB", "SMB"), ("SMC", "SMC"), ("MINIMELF", "SOD-80"), ("DO-35", "DO-35"), ("DO-41", "DO-41")] {
            if rest.starts_with(prefix) {
                return Some(pkg.into());
            }
        }
    }
    if u.starts_with("LED_PLCC-2") {
        return Some("PLCC-2".into());
    }
    if u.starts_with("LED_PLCC4") {
        return Some("PLCC-4".into());
    }
    if let Some(rest) = u.strip_prefix("CP_ELEC_") {
        let n = numbers(rest);
        return (n.len() >= 2).then(|| format!("ELEC-{}x{}", n[0], n[1]));
    }
    if let Some(rest) = u.strip_prefix("CP_RADIAL_D") {
        return numbers(rest).first().map(|d| format!("RADIAL-{d}"));
    }
    if let Some(rest) = u.strip_prefix("L_SMD_") {
        let n = numbers(rest);
        return (n.len() >= 2).then(|| format!("IND-{}x{}", n[0], n[1]));
    }
    if u.starts_with("R_AXIAL_") {
        let rest = u.split("_P").nth(1)?;
        return numbers(rest).first().map(|p| format!("AXIAL-{p}"));
    }
    if u.starts_with("CRYSTAL_SMD_") {
        let rest = &u["CRYSTAL_SMD_".len()..];
        if rest.starts_with("HC49") {
            return Some("HC49-SMD".into());
        }
        return numbers(rest).into_iter().find(|n| n.len() == 4);
    }
    if u.starts_with("SW_PUSH_") {
        return numbers(&u).first().map(|d| format!("SW-{d}MM"));
    }
    if u.starts_with("USB_C_") {
        return Some("USB-C-16P".into());
    }
    if u.starts_with("USB_A_") {
        return Some("USB-A".into());
    }
    if let Some(rest) = u.strip_prefix("TESTPOINT_PAD_D") {
        return numbers(rest).first().map(|d| format!("TP-{d}"));
    }
    if u.starts_with("FIDUCIAL_") {
        return Some("FIDUCIAL-1MM".into());
    }
    for prefix in ["SOIC-", "TSSOP-", "MSOP-", "SSOP-", "QFP-", "LQFP-", "TQFP-"] {
        if u.starts_with(prefix) {
            return u.split(['_', '(']).next().map(str::to_string);
        }
    }
    None
}

fn id_package(id: &str) -> Option<String> {
    let u = id.trim().to_ascii_uppercase();
    for prefix in ["RES-", "CAP-", "LED-"] {
        if let Some(rest) = u.strip_prefix(prefix) {
            let tok = rest.split('-').next()?;
            if tok.len() == 4 && tok.bytes().all(|b| b.is_ascii_digit()) {
                return Some(tok.to_string());
            }
        }
    }
    if let Some(rest) = u.strip_prefix("HDR-") {
        let f: Vec<&str> = rest.split('-').collect();
        let (rows, cols) = (*f.first()?).split_once('X')?;
        let pitch = *f.last()?;
        let mut out = format!("{}X{:02}-{pitch}", rows.parse::<u32>().ok()?, cols.parse::<u32>().ok()?);
        if f.iter().any(|x| x.eq_ignore_ascii_case("RA")) {
            out.push_str("-RA");
        }
        return Some(out);
    }
    if let Some(rest) = u.strip_prefix("JST-PH-") {
        return numbers(rest).first().map(|n| format!("JST-PH-{n}"));
    }
    if let Some(rest) = u.strip_prefix("XTAL-") {
        if rest.starts_with("HC49") {
            return Some("HC49-SMD".into());
        }
        return numbers(rest).first().filter(|n| n.len() == 4).cloned();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_dependent_part_numbers() {
        let m = |id: &str, v: &str| mpn_for(id, v).map(|(_, m)| m);
        assert_eq!(m("RES-0603", "10k").as_deref(), Some("RC0603FR-0710KL"));
        assert_eq!(m("RES-0603", "4k7").as_deref(), Some("RC0603FR-074K7L"));
        assert_eq!(m("RES-0603", "4.7k").as_deref(), Some("RC0603FR-074K7L"));
        assert_eq!(m("RES-0603", "5.1k").as_deref(), Some("RC0603FR-075K1L"));
        assert_eq!(m("RES-0402", "100").as_deref(), Some("RC0402FR-07100RL"));
        assert_eq!(m("RES-0805", "1M").as_deref(), Some("RC0805FR-071ML"));
        assert_eq!(m("RES-0603", "330R").as_deref(), Some("RC0603FR-07330RL"));
        assert_eq!(m("RES-0603", "0").as_deref(), Some("RC0603JR-070RL"));
        assert_eq!(m("RES-0603", "banana"), None);
        assert_eq!(m("CAP-0603", "100n").as_deref(), Some("GRM188R71H104KA93D"));
        assert_eq!(m("CAP-0603", "1uF").as_deref(), Some("GRM188R71E105KA12D"));
        assert_eq!(m("CAP-0603", "0.1u").as_deref(), Some("GRM188R71H104KA93D"));
        assert_eq!(m("CAP-0603", "3.3n"), None);
        assert_eq!(m("CAP-0402", "18p").as_deref(), Some("GRM1555C1H180JA01D"));
        assert_eq!(m("CAP-0805", "4.7u").as_deref(), Some("GRM21BR61E475KA12L"));
        assert_eq!(m("RES-0603", "12k").as_deref(), Some("RC0603FR-0712KL"));
        assert_eq!(m("XTAL-3225", "24M").as_deref(), Some("ABM8-24.000MHZ-B2-T"));
        assert_eq!(m("XTAL-3225", "24MHz").as_deref(), Some("ABM8-24.000MHZ-B2-T"));
        assert_eq!(m("LED-0603", "Red").as_deref(), Some("LTST-C191KRKT"));
        assert_eq!(m("LDO-SOT23-5", "3.3V").as_deref(), Some("AP2112K-3.3TRG1"));
        assert_eq!(m("LDO-SOT23-3", "3.3").as_deref(), Some("MCP1700T-3302E/TT"));
        assert_eq!(m("HDR-1x04-2.54", "").as_deref(), Some("TSW-104-07-G-S"));
        assert_eq!(m("HDR-2x05-2.54", "").as_deref(), Some("TSW-105-07-G-D"));
        assert_eq!(m("JST-PH-2", "").as_deref(), Some("S2B-PH-K-S"));
        assert_eq!(m("SW-TACT-6MM", "").as_deref(), Some("B3F-1000"));
        assert_eq!(m("XTAL-3225", "16M"), None);
    }

    fn with_value(mut p: Part, value: &str) -> Part {
        p.params.retain(|q| !q.name.eq_ignore_ascii_case("Value"));
        p.params.push(coppercraft_model::Param { name: "Value".into(), value: value.into() });
        p
    }

    #[test]
    fn suggest_offers_fitting_parts_only() {
        let lib = Library::default();
        let placed = lib.get("RES-0603").expect("RES-0603");
        let got = suggest(&lib, placed, "10k");
        let first = mpn_for("RES-0603", "10k").unwrap().1;
        assert_eq!(got[0].mpn, first);
        assert_eq!(got[0].part.as_deref(), Some("RC0603FR-0710KL"));
        let other = mpn_for("RES-0805", "10k").unwrap().1;
        assert!(got.iter().all(|s| s.mpn != other), "an 0805 part was offered: {got:?}");
        let mut seen = std::collections::HashSet::new();
        assert!(got.iter().all(|s| seen.insert(s.mpn.to_ascii_lowercase())), "a number was listed twice: {got:?}");
        assert_eq!(package_of(lib.get("RES-0603").unwrap()).as_deref(), Some("0603"));
        assert_eq!(package_of(lib.get("RC0603FR-0710KL").unwrap()).as_deref(), Some("0603"));
    }

    #[test]
    fn chip_footprint_families_read_as_the_same_package() {
        let lib = Library::default();
        let mut a = lib.get("RES-0603").unwrap().clone();
        a.id = "A".into();
        a.params.retain(|p| p.name != "Package");
        let mut b = a.clone();
        b.id = "B".into();
        b.footprint.name = "Chip_0603_1608Metric".into();
        assert_eq!(package_of(&a).as_deref(), Some("0603"));
        assert_eq!(package_of(&b).as_deref(), Some("0603"));
    }

    #[test]
    fn suggest_keeps_pinout_and_leaves_unreadable_parts_out() {
        let lib = Library::default();
        let placed = lib.get("SOT23-NMOS-GSD").expect("SOT23-NMOS-GSD");
        let (maker, good_mpn) = mpn_for("SOT23-NPN", "").unwrap();
        let (_, bad_mpn) = mpn_for("LDO-SOT23-5", "3.3V").unwrap();
        let (_, unknown_mpn) = mpn_for("RES-0603", "10k").unwrap();
        let mut good = with_value(lib.get("SOT23-NMOS-GSD").unwrap().clone(), "10k");
        good.id = "GOOD".into();
        good.mpn = good_mpn.clone();
        good.manufacturer = maker.into();
        let mut bad = with_value(lib.get("SOT23-NMOS-GDS").unwrap().clone(), "10k");
        bad.id = "BAD".into();
        bad.mpn = bad_mpn.clone();
        bad.manufacturer = maker.into();
        let mut unknown = good.clone();
        unknown.id = "UNKNOWN".into();
        unknown.mpn = unknown_mpn.clone();
        unknown.footprint.name = "SOMETHING ELSE".into();
        let custom = Library { base: 0, parts: vec![good, bad, unknown] };
        let got = suggest(&custom, placed, "10k");
        assert!(got.iter().any(|s| s.mpn == good_mpn), "{got:?}");
        assert!(got.iter().all(|s| s.mpn != bad_mpn), "another pinout was offered: {got:?}");
        assert!(got.iter().all(|s| s.mpn != unknown_mpn), "a part without a readable package was offered: {got:?}");
    }

    #[test]
    fn a_part_number_says_its_value() {
        for (mpn, want) in [("RC0603FR-0710KL", Some("10k")), ("RC0402JR-074K7L", Some("4k7")), ("RC0603JR-070RL", Some("0R")), ("RC0805FR-131ML", Some("1M")), ("GRM21BR61E475KA12L", Some("4.7u")), ("GRM188R71H104KA93D", Some("100n")), ("RC0603FR-07L", None), ("RCA-10", None), ("LM358", None), ("", None)] {
            assert_eq!(value_of(mpn).as_deref(), want, "{mpn}");
        }
        for (a, b, want) in [("10k", "10K 1%", Some(true)), ("4.7uF/16V", "4u7", Some(true)), ("10 kOhm", "10k", Some(true)), ("100n 50V", "0.1uF", Some(true)), ("10Ω", "10R", Some(true)), ("22k", "10k", Some(false)),
            ("0", "0R", Some(true)), ("0.1", "100n", None), ("100", "100p", None), ("100", "10k", Some(false)), ("red", "10k", None), ("1N4148", "10k", None), ("ohm", "1", None), ("é", "1", None), ("", "1", None)] {
            assert_eq!(same_value(a, b), want, "{a} {b}");
        }
    }
}
