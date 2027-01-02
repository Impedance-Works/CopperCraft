use super::*;
use crate::Library;
use coppercraft_model::pcb;
use std::collections::{HashMap, HashSet};

fn pinout_pairs(pinout: &str) -> Vec<(String, String)> {
    pinout
        .split(',')
        .map(|row| {
            let f: Vec<&str> = row.split_whitespace().collect();
            assert_eq!(f.len(), 2, "pinout row `{row}`");
            (f[0].to_string(), f[1].to_string())
        })
        .collect()
}

/// Names the table and a symbol spell differently but mean the same. Empty: every name matches.
const SAME_NAMES: &[(&str, &str)] = &[];

fn same_name(table: &str, symbol: &str) -> bool {
    table == symbol || SAME_NAMES.iter().any(|(a, b)| (table == *a && symbol == *b) || (table == *b && symbol == *a))
}

#[test]
fn every_part_id_exists_and_is_listed_once() {
    let lib = Library::default();
    let mut seen = HashSet::new();
    for g in all() {
        for c in &g.choices {
            assert!(lib.get(&c.part).is_some(), "{}: no part {}", g.name, c.part);
            for id in std::iter::once(&c.part).chain(&c.older) {
                assert!(lib.get(id).is_some(), "{}: no part {id}", g.name);
                assert!(seen.insert(id.to_lowercase()), "part {id} listed twice");
            }
        }
        if let Some(id) = &g.later {
            assert!(lib.get(id).is_some(), "{}: no later part {id}", g.name);
            assert!(seen.insert(id.to_lowercase()), "part {id} listed twice");
        }
    }
}

#[test]
fn names_packages_and_pinouts_are_unique() {
    let mut names = HashSet::new();
    for g in all() {
        assert!(names.insert(g.name.to_lowercase()), "generic {} repeated", g.name);
        let mut rows = HashSet::new();
        let mut packages: HashMap<&str, Vec<&Choice>> = HashMap::new();
        for c in &g.choices {
            assert!(rows.insert((c.package.clone(), c.pinout.clone())), "{} repeats {} / {}", g.name, c.package, c.pinout);
            packages.entry(c.package.as_str()).or_default().push(c);
        }
        for (package, lines) in packages {
            if lines.len() > 1 {
                for c in lines {
                    assert!(!c.pinout.is_empty(), "{} {package}: repeated package has no pinout on {}", g.name, c.part);
                    assert!(!c.source.is_empty(), "{} {package}: pinout of {} has no source", g.name, c.part);
                }
            }
        }
        for c in g.choices.iter().filter(|c| !c.pinout.is_empty()) {
            assert!(!c.source.is_empty(), "{} {}: pinout has no source", g.name, c.part);
        }
    }
}

#[test]
fn every_pinout_matches_its_symbol_and_footprint() {
    let lib = Library::default();
    for g in all() {
        for c in &g.choices {
            if c.pinout.trim().is_empty() {
                continue;
            }
            let part = lib.get(&c.part).unwrap_or_else(|| panic!("{}: no part {}", g.name, c.part));
            let mut want = pinout_pairs(&c.pinout);
            want.sort();
            let mut got: Vec<(String, String)> = part.pins().map(|p| (p.number.clone(), p.name.clone())).collect();
            got.sort();
            assert_eq!(got.len(), want.len(), "{} works out {} pins", c.part, want.len());
            for ((gnum, gname), (wnum, wname)) in got.iter().zip(&want) {
                assert_eq!(gnum, wnum, "{} pin numbers", c.part);
                assert!(same_name(wname, gname), "{} pin {wnum}: table `{wname}`, symbol `{gname}`", c.part);
            }
            let pads: Vec<&str> = part.footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(p.name.as_str()) } else { None }).collect();
            for (number, _) in &want {
                assert!(pads.contains(&number.as_str()), "{}: no pad {number}", c.part);
            }
        }
    }
}

/// An older part of a choice differs from the one placed now in its pads or its drawing, never in
/// its pins' numbers and names.
#[test]
fn an_older_part_has_the_same_pins() {
    let lib = Library::default();
    let pins = |id: &str| lib.get(id).unwrap().symbol.pins.iter().map(|p| (p.number.clone(), p.name.clone())).collect::<std::collections::BTreeSet<_>>();
    let mut found = 0;
    for c in all().iter().flat_map(|g| &g.choices) {
        for id in &c.older {
            assert_eq!(pins(id), pins(&c.part), "{id} and {}", c.part);
            found += 1;
        }
    }
    assert!(found > 0);
}

/// A generic with two pinouts in one package can leave the choice for later; no other offers to.
#[test]
fn only_a_choice_of_pinouts_can_be_left_for_later() {
    for g in all() {
        let mut packages = HashSet::new();
        let open = g.choices.iter().any(|c| !packages.insert(c.package.as_str()));
        assert!(!open || g.later.is_some(), "{} has a package with two pinouts and no later part", g.name);
    }
}

#[test]
fn choose_later_parts_have_no_footprint_and_are_offered() {
    let lib = Library::default();
    for g in all() {
        let Some(id) = &g.later else { continue };
        let part = lib.get(id).unwrap_or_else(|| panic!("no later part {id}"));
        assert!(part.symbol_only(), "{id} has a footprint");
        assert!(later().iter().any(|p| p.id.eq_ignore_ascii_case(id)), "{id} is not in generics::later()");
    }
}

#[test]
fn lookup_and_search_ignore_case_and_match_generic_ids() {
    assert_eq!(by_name("npn transistor").map(|g| g.name.as_str()), Some("NPN transistor"));
    assert!(by_name("NPN TRANSISTOR").is_some());
    let (g, c) = of_part("sot23-npn").expect("SOT23-NPN belongs to a generic");
    assert_eq!(g.name, "NPN transistor");
    assert_eq!(c.expect("a choice").part, "SOT23-NPN-BEC");
    let (g, c) = of_part("npn-later").expect("NPN-LATER belongs to a generic");
    assert_eq!(g.name, "NPN transistor");
    assert!(c.is_none());
    assert!(of_part("RES-0603").is_some());
    assert!(of_part("NO-SUCH-PART").is_none());
    assert_eq!(search("").len(), all().len());
    assert_eq!(search("npn").first().map(|g| g.name.as_str()), Some("NPN transistor"));
    assert!(search("0603").iter().any(|g| g.name == "Resistor"));
    assert!(search("sot23-pnp").iter().any(|g| g.name == "PNP transistor"), "finds a part id");
}

#[test]
fn every_built_in_part_is_a_choice_a_single_value_or_a_manufacturer_part() {
    let lib = Library::default();
    let mut choices = 0;
    let mut hidden = 0;
    let mut manufacturer = 0;
    for p in &lib.parts {
        if of_part(&p.id).is_some() {
            choices += 1;
        } else if is_single_value(p) {
            hidden += 1;
            assert!(p.mpn.trim().is_empty(), "{} is hidden but has an MPN", p.id);
        } else {
            manufacturer += 1;
        }
    }
    assert!(choices > 0 && hidden > 0 && manufacturer > 0, "{choices} choices, {hidden} hidden, {manufacturer} manufacturer");
    let part = |id: &str| lib.parts.iter().find(|p| p.id == id).unwrap_or_else(|| panic!("no built-in part {id}"));
    assert!(is_single_value(part("RES-1210-10k")));
    assert!(!is_single_value(part("RES-0603")) && of_part("RES-0603").is_some());
    assert!(!is_single_value(part("RP2040")) && of_part("RP2040").is_none());
    for p in &lib.parts {
        if is_single_value(p) {
            assert!(of_part(&p.id).is_none(), "{} is a generic choice and a hidden single value", p.id);
        }
    }
}

#[test]
fn choose_follows_the_package_and_pinout_rules() {
    let npn = by_name("NPN transistor").unwrap();
    assert_eq!(choose(npn, "SOT-23", "1 B, 2 E, 3 C").unwrap().part, "SOT23-NPN-BEC");
    assert_eq!(choose(npn, "sot-23", "1b2e3c").unwrap().part, "SOT23-NPN-BEC");
    assert_eq!(choose(npn, "SOT-23", "1 E, 2 B, 3 C").unwrap().part, "SOT23-NPN-EBC");
    let e = choose(npn, "SOT-23", "").unwrap_err();
    assert!(e.contains("NPN transistor") && e.contains("1 B, 2 E, 3 C") && e.contains("1 E, 2 B, 3 C"), "{e}");
    let e = choose(npn, "", "").unwrap_err();
    assert!(e.contains("NPN transistor") && e.contains("SOT-23"), "{e}");
    assert!(!package_matches("SOT-23-5", "SOT-23"), "SOT-23 ends at a hyphen, not a boundary");
    assert!(package_matches("0603 (1608 metric)", "0603"));
    let res = by_name("Resistor").unwrap();
    assert_eq!(choose(res, "0603", "").unwrap().part, "RES-0603");
    assert_eq!(choose(res, "0603 (1608 metric)", "").unwrap().part, "RES-0603");
    let e = choose(res, "0603", "1 B, 2 E, 3 C").unwrap_err();
    assert!(e.contains("leave `pinout` out"), "{e}");
    let enable = by_name("Regulator with enable").unwrap();
    let e = choose(enable, "SOT-23", "1 IN, 2 GND, 3 EN, 4 NC, 5 OUT").unwrap_err();
    assert!(e.contains("SOT-23-5"), "SOT-23 does not fit SOT-23-5: {e}");
    let ic = by_name("IC, any pin count").unwrap();
    let e = choose(ic, "SOT-23", "").unwrap_err();
    assert!(e.contains("SOT-23-5") && e.contains("SOT-23-6"), "SOT-23 does not fit SOT-23-5 or SOT-23-6: {e}");
    let e = choose(ic, "NO-SUCH-PACKAGE", "").unwrap_err();
    assert!(e.contains("IC, any pin count") && e.contains("SOIC-8"), "{e}");
    let polar = by_name("Capacitor, polarised").unwrap();
    let e = choose(polar, "Radial", "").unwrap_err();
    assert!(e.contains("Radial, 5 mm can") && e.contains("Radial, 10 mm can"), "{e}");
    let pair = by_name("Dual diode, common cathode").unwrap();
    assert_eq!(choose(pair, "SOT-23", "").unwrap().part, "DUAL-CC-SOT23");
    let header = by_name("Pin header").unwrap();
    let e = choose(header, "", "").unwrap_err();
    assert!(e.contains("Pin header") && e.contains("more"), "{e}");
    assert_eq!(e.matches('`').count(), 24, "lists at most 12 choices: {e}");
}

#[test]
fn a_transistor_says_its_kind_from_its_symbol() {
    let lib = Library::default();
    let kind = |id: &str| transistor_kind(lib.get(id).unwrap());
    for (id, want) in [("AO3400A", "N-channel MOSFET"), ("AO3401A", "P-channel MOSFET"), ("MMBT3904", "NPN transistor"), ("MMBT3906", "PNP transistor")] {
        assert_eq!(kind(id), Some(want), "{id}");
    }
    assert_eq!(kind("RES-0603"), None);
    let mut other = lib.get("AO3400A").unwrap().clone();
    other.id = "MMBT3904".into();
    assert_eq!(transistor_kind(&other), Some("N-channel MOSFET"), "the name does not count");
    other.symbol.shapes.clear();
    assert_eq!(transistor_kind(&other), Some("FET"), "another drawing, but the pins are a FET's");
}

#[test]
fn a_search_names_a_package_and_a_value() {
    let one = |q: &str, name: &str| {
        query::find(q).into_iter().find(|f| f.generic.name == name)
            .unwrap_or_else(|| panic!("no {name} in {q}: {:?}", search(q).iter().map(|g| g.name.as_str()).collect::<Vec<_>>()))
    };
    for q in ["10k 0603", "0603 10k"] {
        let res = one(q, "Resistor");
        assert_eq!(res.package.as_deref(), Some("0603 (1608 metric)"), "{q}");
        assert_eq!(res.value.as_deref(), Some("10k"), "{q}");
    }
    let res = one("4k7 0805 resistor", "Resistor");
    assert_eq!(res.package.as_deref(), Some("0805 (2012 metric)"));
    assert_eq!(res.value.as_deref(), Some("4k7"));
    let cap = one("100n 0402", "Capacitor");
    assert_eq!(cap.package.as_deref(), Some("0402 (1005 metric)"));
    assert_eq!(cap.value.as_deref(), Some("100n"));
    assert_eq!(search("100n 0402").iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), vec!["Capacitor"]);
    for q in ["1n4148", "1n914", "2n7002", "2n3904"] {
        assert!(query::find(q).iter().all(|f| f.value.is_none()), "{q} is a part number, not a value");
    }
    assert_eq!(one("0R005", "Resistor").value.as_deref(), Some("0R005"));
    let names: Vec<&str> = search("10u").iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, vec!["Capacitor", "Capacitor, polarised", "Inductor"]);
    for g in ["Capacitor", "Inductor"] {
        assert_eq!(one("10u", g).value.as_deref(), Some("10u"), "{g}");
    }
    let led = one("red 0603", "LED");
    assert_eq!(led.package.as_deref(), Some("0603 (1608 metric)"));
    assert_eq!(led.value.as_deref(), Some("red"));
    let res = one("0603", "Resistor");
    assert_eq!(res.package.as_deref(), Some("0603 (1608 metric)"));
    assert_eq!(res.value, None);
    assert!(query::find("0603").iter().all(|f| f.value.is_none()));
    let bare = query::find("100");
    assert!(!bare.is_empty());
    assert!(bare.iter().all(|f| f.value.is_none()), "{bare:?}");
    let res = one("resistor 100", "Resistor");
    assert_eq!(res.value.as_deref(), Some("100"));
    assert_eq!(res.package, None);
    let npn = one("npn sot-23", "NPN transistor");
    assert_eq!(npn.package.as_deref(), Some("SOT-23"));
    assert_eq!(npn.value, None);
    assert!(search("10k sot-23").is_empty());
}

#[test]
fn a_search_ignores_a_tolerance_or_rating_after_a_value() {
    let one = |q: &str, name: &str| query::find(q).into_iter().find(|f| f.generic.name == name).unwrap_or_else(|| panic!("no {name} in {q}"));
    for q in ["10R 1%", "10R 50V", "10R X7R", "10R C0G"] {
        assert_eq!(one(q, "Resistor").value.as_deref(), Some("10R"), "{q}");
    }
    let cap = one("100n 50V 0603", "Capacitor");
    assert_eq!(cap.package.as_deref(), Some("0603 (1608 metric)"));
    assert_eq!(cap.value.as_deref(), Some("100n"));
    for (q, name, want) in [
        ("4k7", "Resistor", "4k7"), ("100R", "Resistor", "100R"), ("0R1", "Resistor", "0R1"), ("1M", "Resistor", "1M"),
        ("4.7uF", "Capacitor", "4.7uF"), ("22p", "Capacitor", "22p"), ("10uH", "Inductor", "10uH"),
    ] {
        assert_eq!(one(q, name).value.as_deref(), Some(want), "{q}");
    }
}

#[test]
fn a_search_joins_a_unit_and_reads_a_header_by_its_rows_and_columns() {
    let one = |q: &str, name: &str| query::find(q).into_iter().find(|f| f.generic.name == name).unwrap_or_else(|| panic!("no {name} in {q}"));
    let res = one("10 k", "Resistor");
    assert_eq!(res.value.as_deref(), Some("10k"));
    assert_eq!(res.package, None);
    assert_eq!(one("100 nF", "Capacitor").value.as_deref(), Some("100nF"));
    let header = one("header 2x5", "Pin header");
    assert!(header.package.is_none() || header.package.as_deref().unwrap().contains("2 x 5"));
    assert_eq!(one("inductor 4x4", "Inductor").package.as_deref(), Some("Power, 4 x 4 mm"));
    assert!(one("axial 7.62 mm", "Resistor").value.is_none(), "a length is not a value");
}

#[test]
fn a_single_letter_is_a_word_or_the_start_of_one() {
    let names = |q: &str| search(q).iter().map(|g| g.name.as_str()).collect::<Vec<_>>();
    assert_eq!(names("mosfet n"), ["N-channel MOSFET", "Dual N-channel MOSFET"]);
    assert_eq!(names("mosfet p"), ["P-channel MOSFET"]);
    assert_eq!(names("usb c"), ["USB-C socket"]);
    // Every name is listed at each letter as it is typed.
    for g in all() {
        for (end, c) in g.name.char_indices() {
            let typed = &g.name[..end + c.len_utf8()];
            let got = names(typed);
            assert!(!got.is_empty(), "nothing at {typed:?}");
            let first_word = !typed.trim_end().contains(' ');
            assert!(!first_word || got.contains(&g.name.as_str()), "{} is not listed at {typed:?}: {got:?}", g.name);
        }
    }
}

#[test]
fn every_generic_name_still_finds_it_first() {
    for g in all() {
        assert_eq!(search(&g.name).first().map(|f| f.name.as_str()), Some(g.name.as_str()), "{}", g.name);
    }
}
