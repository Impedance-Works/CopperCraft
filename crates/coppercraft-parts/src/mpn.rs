//! Orderable part numbers for the starter parts. Chip resistors, capacitors, LEDs and the
//! regulators depend on the value, so the number is picked when the part is placed. Only common,
//! stocked numbers are listed; anything else returns `None` and the BOM flags the missing MPN.

mod suggest;

pub use suggest::{Suggestion, decided, package_name, ratings_of, same_ratings, suggest};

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
        "USB-C-RECEPTACLE-16P" | "USB-C-16P" => ("HRO", "TYPE-C-31-M-12".into()),
        // Abracon ABM8, 3.2 x 2.5 mm, 18 pF load, 20 ppm.
        "XTAL-3225" if (parse_value(v.trim_end_matches(['z', 'Z']), 'h')? - 24e6).abs() < 1.0 => ("Abracon", "ABM8-24.000MHZ-B2-T".into()),
        id => {
            if let Some(rest) = id.strip_prefix("HDR-") {
                // HDR-1x04-2.54 -> TSW-104-07-G-S, HDR-2x05-2.54 -> TSW-105-07-G-D.
                // That series is straight and 2.54 mm: no number for another pitch or a right angle.
                let (rows, cols) = rest.strip_suffix("-2.54")?.split_once('x')?;
                let row = match rows { "1" => "S", "2" => "D", _ => return None };
                return Some(("Samtec", format!("TSW-1{:02}-07-G-{row}", cols.parse::<u32>().ok()?)));
            }
            let pins: u32 = id.strip_prefix("JST-PH-")?.trim_end_matches("-SIDE").parse().ok()?;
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

/// Whether 1 % resistors come in this value: it is one of E24 or E96.
fn made_at_1_percent(ohms: f64) -> bool {
    let mut x = ohms;
    while x < 99.9999 { x *= 10.0 }
    while x > 999.999 { x /= 10.0 }
    let three = x.round();
    let e96 = (0..96).any(|i| (100.0 * 10f64.powf(f64::from(i) / 96.0)).round() == three);
    (x - three).abs() < 1e-3 && (e96 || crate::stdlib::E24.iter().any(|&b| (b * 10) as f64 == three))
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
    if n < 1.0 || !made_at_1_percent(ohms) {
        return None;
    }
    // Written with the multiplier letter as the decimal point.
    let text = format!("{n:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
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
    let pf = parse_value(v, 'f')? * 1e12;
    CAPACITORS.iter().find(|(s, p, _)| *s == size && pf.is_finite() && (pf - *p as f64).abs() <= 1e-6 * pf.abs().max(*p as f64)).map(|(.., m)| *m)
}

/// The colours the chip LEDs come in, their order code suffix and the one size that has them.
const LED_COLOURS: [(&str, &str, &str); 5] = [
    ("red", "KRKT", ""),
    ("green", "KGKT", ""),
    ("yellow", "KSKT", "0603"),
    ("orange", "KFKT", "0603"),
    ("blue", "TBKT", "0603"),
];

/// Whether `text` is a colour the chip LEDs come in, ignoring case.
pub fn is_led_colour(text: &str) -> bool {
    LED_COLOURS.iter().any(|(colour, _, _)| colour.eq_ignore_ascii_case(text))
}

/// Lite-On LTST chip LEDs by colour.
fn led(size: &str, v: &str) -> Option<String> {
    let series = match size {
        "0603" => "C191",
        "0805" => "C171",
        "1206" => "C150",
        _ => return None,
    };
    let (_, colour, only) = LED_COLOURS.iter().find(|(name, _, _)| name.eq_ignore_ascii_case(v))?;
    if !only.is_empty() && *only != size {
        return None;
    }
    Some(format!("LTST-{series}{colour}"))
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

    #[test]
    fn no_number_is_made_up_for_a_part_it_does_not_fit() {
        let number = |id: &str, v: &str| mpn_for(id, v).map(|x| x.1);
        // Only straight 2.54 mm headers are TSW-1xx-07; finer pitches and right angle ones are not.
        for id in ["HDR-1x04-1.27", "HDR-2x05-1.27", "HDR-1x04-RA-2.54"] {
            assert_eq!(number(id, ""), None, "{id}");
        }
        // Nobody makes a 1 % resistor of a value outside E24 and E96, and none is rounded to one.
        for v in ["1.234k", "10.001k", "12.3k", "99k", "0.5R"] {
            assert_eq!(number("RES-0603", v), None, "{v}");
        }
        for (v, want) in [("10.7k", "RC0603FR-0710K7L"), ("49.9R", "RC0603FR-0749R9L"), ("9.1k", "RC0603FR-079K1L"), ("976k", "RC0603FR-07976KL"), ("10M", "RC0603FR-0710ML")] {
            assert_eq!(number("RES-0603", v).as_deref(), Some(want), "{v}");
        }
        // A capacitor value is matched as it is, not rounded to the nearest stocked one.
        assert_eq!(number("CAP-0603", "17.6p"), None);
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
