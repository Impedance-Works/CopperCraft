//! Which known MPNs fit a part on a sheet: the one its value and package decide, and those of
//! library parts of the same kind, package, pinout and value. Nothing is guessed from a likeness:
//! whatever cannot be read, or differs, gives no number.

use super::{mpn_for, same_value, value_of};
use crate::{Library, Part, Trust, generics, lcsc};

/// One MPN that fits a part.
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

/// The manufacturer and MPN that the value, package and pinout of `part` decide, or why none does.
/// `part` is as it stands on the sheet, so a footprint or pinout changed there counts. A transistor
/// has a number only when its value names it: a pinout alone says nothing about which one to order.
pub fn decided(part: &Part, value: &str) -> Result<(&'static str, String), &'static str> {
    const UNKNOWN: &str = "no MPN is known for the value and package";
    let value = value.trim();
    let starter = crate::starter().iter().find(|p| p.id.eq_ignore_ascii_case(&part.id)).ok_or(UNKNOWN)?;
    let (manufacturer, mpn) = mpn_for(&starter.id, value).ok_or(if value.is_empty() { "there is no value to go by" } else { UNKNOWN })?;
    if !same_package(part, starter) || pins(part) != pins(starter) {
        return Err("the footprint or pinout is not the one the known MPN has");
    }
    if starter.category() == "Transistor" && !names(value, &mpn) {
        return Err("pick the MPN by hand: several transistors share this package and pinout");
    }
    Ok((manufacturer, mpn))
}

/// The MPNs known to fit `part` with `value`: the one they decide first, then library parts.
pub fn suggest(library: &Library, part: &Part, value: &str) -> Vec<Suggestion> {
    let mut out: Vec<Suggestion> = vec![];
    if let Ok((manufacturer, mpn)) = decided(part, value) {
        let lcsc = lcsc::lcsc_for(&mpn).map(str::to_string);
        out.push(Suggestion { mpn, manufacturer: manufacturer.to_string(), lcsc, description: String::new(), part: None, trust: Trust::Unverified });
    }
    if value.trim().is_empty() {
        return out;
    }
    for p in library.parts.iter().filter(|p| !p.mpn.trim().is_empty() && fits(part, p) && value_fits(value, p)) {
        let mpn = p.mpn.trim();
        match out.iter_mut().find(|x| x.mpn.eq_ignore_ascii_case(mpn)) {
            Some(known) if known.part.is_none() => {
                known.part = Some(p.id.clone());
                known.description = p.description.clone();
                known.trust = p.trust();
            }
            Some(_) => {}
            None => out.push(Suggestion {
                mpn: mpn.to_string(),
                manufacturer: p.manufacturer.trim().to_string(),
                lcsc: p.param("LCSC").map(str::trim).filter(|v| !v.is_empty()).or_else(|| lcsc::lcsc_for(mpn)).map(str::to_string),
                description: p.description.clone(),
                part: Some(p.id.clone()),
                trust: p.trust(),
            }),
        }
    }
    out
}

/// Same kind of part, in the same package, with the same function on every pin.
fn fits(a: &Part, b: &Part) -> bool {
    let kind = match a.category() {
        "Other" => false,
        "Transistor" => generics::transistor_kind(a).is_some() && generics::transistor_kind(a) == generics::transistor_kind(b),
        // The drawing tells a Schottky, a Zener and an LED apart; the pins are the same.
        "Diode" => a.symbol.shapes == b.symbol.shapes,
        _ => true,
    };
    kind && a.category() == b.category() && same_package(a, b) && pins(a) == pins(b)
}

/// Each pin's number and name in capitals, sorted. A pin without a name has its number for one.
fn pins(part: &Part) -> Vec<(String, String)> {
    let mut v: Vec<_> = part.pins().map(|p| {
        let (number, name) = (p.number.trim().to_uppercase(), p.name.trim().to_uppercase());
        let name = if name.is_empty() || name == "~" { number.clone() } else { name };
        (number, name)
    }).collect();
    v.sort();
    v
}

fn same_package(a: &Part, b: &Part) -> bool {
    let (a, b) = (package_name(&a.footprint.name), package_name(&b.footprint.name));
    !a.is_empty() && a.eq_ignore_ascii_case(b)
}

/// The package a footprint name states, where that alone settles the pads: the chip size (`0603` of
/// `R_0603_1608Metric`) or the SOT or SOD outline. Any other footprint keeps its whole name, as
/// `SOIC-16` comes in two widths and `1x04` in several pitches.
pub fn package_name(footprint: &str) -> &str {
    let name = footprint.trim();
    let settles = |w: &&str| (w.len() == 4 && w.bytes().all(|b| b.is_ascii_digit())) || ["SOT-", "SOD-"].iter().any(|p| w.get(..4).is_some_and(|s| s.eq_ignore_ascii_case(p)));
    let word = name.split('_').find(settles).unwrap_or(name);
    if word.eq_ignore_ascii_case("SOT-23-3") { &word[..6] } else { word }
}

/// Whether `value` names the part `mpn` orders: all of it, or the type number it starts with
/// (`2N7002` of `2N7002LT1G`), never just a few letters or part of a longer number.
fn names(value: &str, mpn: &str) -> bool {
    let (value, mpn) = (value.trim(), mpn.trim());
    let starts = mpn.get(..value.len()).is_some_and(|m| m.eq_ignore_ascii_case(value));
    let whole = mpn.get(value.len()..).is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()));
    let type_number = value.len() >= 4 && value.contains(|c: char| c.is_ascii_digit()) && value.contains(|c: char| c.is_ascii_alphabetic());
    starts && whole && type_number
}

/// Whether library part `p` has the value asked for, and all else the text asks for, such as a
/// voltage or a tolerance.
fn value_fits(value: &str, p: &Part) -> bool {
    if names(value, &p.mpn) {
        return true;
    }
    let Some(own) = p.param("Value").map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).or_else(|| value_of(&p.mpn)) else { return false };
    own.eq_ignore_ascii_case(value.trim()) || (same_value(value, &own) == Some(true) && ratings(value).iter().all(|r| states(p, r)))
}

/// The words of a value after the number and its unit: `1%` and `50V` of `10 kOhm 1% 50V`.
fn ratings(value: &str) -> Vec<String> {
    let mut words = value.split(|c: char| c.is_whitespace() || matches!(c, '/' | ',' | '_')).filter(|w| !w.is_empty()).peekable();
    if words.next().is_some_and(|w| w.parse::<f64>().is_ok()) {
        words.next_if(|w| w.starts_with(char::is_alphabetic));
    }
    words.map(|w| w.trim_start_matches(['±', '(']).trim_end_matches(')').to_lowercase()).filter(|w| !w.is_empty()).collect()
}

/// Whether the parameters or description of `p` say `word`, with or without a space before the
/// unit, and not as the end of a longer number (`5v` is not in `25 V`).
fn states(p: &Part, word: &str) -> bool {
    let digit = |c: char| c.is_ascii_digit() || c == '.';
    p.params.iter().map(|q| &q.value).chain([&p.description]).any(|text| {
        let text: String = text.to_lowercase().split_whitespace().collect();
        text.match_indices(word).any(|(i, _)| {
            let longer_before = word.starts_with(digit) && text[..i].ends_with(digit);
            let longer_after = word.ends_with(digit) && text[i + word.len()..].starts_with(digit);
            !(longer_before || longer_after)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(id: &str) -> Part {
        Library::default().get(id).unwrap_or_else(|| panic!("no {id}")).clone()
    }

    fn offered(p: &Part, value: &str) -> Vec<String> {
        suggest(&Library::default(), p, value).into_iter().map(|s| s.mpn).collect()
    }

    #[test]
    fn a_resistor_gets_its_own_value_and_size_only() {
        let got = suggest(&Library::default(), &part("RES-0603"), "10k");
        assert_eq!(got[0].mpn, "RC0603FR-0710KL");
        assert_eq!(got[0].lcsc.as_deref(), lcsc::lcsc_for("RC0603FR-0710KL"));
        assert!(got[0].part.is_some() && !got[0].description.is_empty(), "{got:?}");
        for s in &got {
            let p = part(s.part.as_deref().unwrap());
            assert_eq!(package_name(&p.footprint.name), "0603", "{s:?}");
            assert_eq!(same_value("10k", &p.param("Value").map(str::to_string).or_else(|| value_of(&p.mpn)).unwrap()), Some(true), "{s:?}");
        }
        let mut seen: Vec<_> = got.iter().map(|s| &s.mpn).collect();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), got.len(), "a number twice: {got:?}");
    }

    #[test]
    fn every_number_a_library_part_gives_has_the_value_asked_for() {
        let lib = Library::default();
        for (id, value) in [("RES-0402", "4.7k"), ("RES-0805", "0R"), ("CAP-0603", "100n"), ("CAP-0805", "10u"), ("CAP-0402", "47n")] {
            for s in suggest(&lib, &part(id), value) {
                assert_eq!(value_of(&s.mpn).and_then(|v| same_value(value, &v)), Some(true), "{id} {value}: {s:?}");
            }
        }
    }

    #[test]
    fn a_rating_in_the_value_must_be_the_parts_too() {
        let c = part("CAP-0603");
        assert!(offered(&c, "100n").contains(&"GRM188R71H104KA93D".to_string()));
        assert!(offered(&c, "100n 50V").contains(&"GRM188R71H104KA93D".to_string()));
        assert!(offered(&c, "100nF/50V X7R").contains(&"GRM188R71H104KA93D".to_string()));
        assert_eq!(offered(&c, "100n 100V"), Vec::<String>::new());
        assert_eq!(offered(&c, "100n 5V"), Vec::<String>::new());
        assert!(offered(&part("RES-0603"), "10k 0.1%").is_empty());
    }

    #[test]
    fn a_changed_footprint_or_pinout_gets_no_number_of_the_old_one() {
        let mut r = part("RES-0603");
        r.footprint.name = "R_0805_2012Metric".into();
        assert!(decided(&r, "10k").is_err());
        assert!(offered(&r, "10k").iter().all(|m| m.starts_with("RC0805")));
        r.footprint.name = "R_0603_1608Metric_HandSolder".into();
        assert!(decided(&r, "10k").is_ok());
        r.footprint.name = String::new();
        assert!(offered(&r, "10k").is_empty());

        let mut q = part("SOT23-NMOS-GSD");
        assert_eq!(decided(&q, "2N7002").unwrap().1, "2N7002LT1G");
        let (a, b) = (q.symbol.pins[0].number.clone(), q.symbol.pins[1].number.clone());
        q.symbol.pins[0].number = b;
        q.symbol.pins[1].number = a;
        assert!(decided(&q, "2N7002").is_err() && offered(&q, "2N7002").is_empty());
    }

    #[test]
    fn a_transistor_needs_a_value_that_names_it() {
        let q = part("SOT23-NMOS-GSD");
        for v in ["", "2", "2N", "2N70", "2N700", "N-channel MOSFET", "SOT23-NMOS-GSD", "BC847", "AO3400A"] {
            assert!(decided(&q, v).is_err(), "{v}");
        }
        assert_eq!(offered(&q, "AO3400A"), ["AO3400A"]);
        assert_eq!(offered(&q, "AO3400"), ["AO3400A"]);
        // The same outline and another pinout, and the other channel.
        assert!(offered(&part("SOT23-NMOS-GDS"), "AO3400A").is_empty());
        assert!(offered(&part("SOT23-PMOS-GSD"), "AO3400A").is_empty());
        assert!(offered(&q, "N-channel MOSFET").is_empty());
    }

    #[test]
    fn a_package_name_is_short_only_where_that_settles_the_pads() {
        for (name, want) in [
            ("R_0603_1608Metric", "0603"), ("Chip_LED_0603_1608Metric", "0603"), ("SOT-23-3", "SOT-23"), ("SOT-23", "SOT-23"), ("SOT-23-5", "SOT-23-5"),
            ("D_SOD-123", "SOD-123"), ("SOIC-16_3.9x9.9mm_P1.27mm", "SOIC-16_3.9x9.9mm_P1.27mm"), ("PinHeader_1x04_P2.54mm", "PinHeader_1x04_P2.54mm"), ("", ""),
        ] {
            assert_eq!(package_name(name), want, "{name}");
        }
    }

    #[test]
    fn every_starter_part_with_a_known_number_still_gets_it() {
        for (id, value) in [
            ("RES-0402", "1k"), ("CAP-0805", "10u"), ("LED-0603", "Red"), ("LDO-SOT23-5", "3.3V"), ("LDO-SOT23-3", "3.3V"), ("LDO-SOT23-3-GND-OUT-IN", "5V"), ("SOT23-NPN", "MMBT3904"),
            ("SOT23-NPN-BEC", "MMBT3904"), ("SOT23-NMOS", "2N7002"), ("SW-TACT-6MM", ""), ("USB-C-16P", ""), ("XTAL-3225", "24M"), ("HDR-1x04-2.54", ""), ("JST-PH-3", ""),
        ] {
            assert_eq!(decided(&part(id), value).ok(), mpn_for(id, value), "{id}");
        }
    }
}
