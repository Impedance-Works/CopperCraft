//! What says which part to buy: the order fields, and the names libraries give them.

use crate::{Param, param};

/// The parameters that say what to order.
pub const ORDER_FIELDS: [&str; 6] = ["MPN", "Manufacturer", "LCSC", "LCSC Part #", "Supplier", "Supplier PN"];

/// The order fields that are a number to order by.
const NUMBERS: [&str; 4] = ["MPN", "LCSC", "LCSC Part #", "Supplier PN"];

/// How good a source a parameter is for its order field, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    /// The field itself.
    Own,
    /// Another name of it, such as `Manufacturer Part Number` or `Supplier 1`.
    Alias,
    /// A bare `Part Number`, which some libraries use for their own number and not the maker's.
    PartNumber,
    /// A second source, such as `Manufacturer Part Number 2`: never the part's number.
    Other,
}

/// The order field that `name` is or stands for: `Manufacturer1 Part Number` is an MPN.
pub fn order_field(name: &str) -> Option<(&'static str, Source)> {
    // Most parameters are something else, and a BOM asks about every one.
    if !matches!(name.trim_start().as_bytes().first(), Some(b'm' | b'M' | b'p' | b'P' | b's' | b'S' | b'l' | b'L' | b'j' | b'J')) {
        return None;
    }
    if let Some(f) = ORDER_FIELDS.iter().find(|f| f.eq_ignore_ascii_case(name.trim())) {
        return Some((f, Source::Own));
    }
    let (mut key, mut n, mut number) = ([0u8; 28], 0, 0u32);
    for b in name.bytes() {
        if b.is_ascii_digit() {
            number = number.saturating_mul(10).saturating_add(u32::from(b - b'0'));
        } else if b.is_ascii_alphabetic() || b == b'#' {
            *key.get_mut(n)? = b.to_ascii_lowercase();
            n += 1;
        }
    }
    let (field, source) = match &key[..n] {
        b"mpn" | b"manufacturerpartnumber" | b"manufacturerpartno" | b"manufacturerpart#" | b"manufacturerpn" | b"mfrpartnumber" | b"mfrpartno" | b"mfrpart#" | b"mfrpn" | b"mfgpartnumber" | b"mfgpartno" | b"mfgpart#" | b"mfgpn" => ("MPN", Source::Alias),
        b"partnumber" => ("MPN", Source::PartNumber),
        b"manufacturer" | b"manufacturername" | b"mfr" | b"mfrname" | b"mfg" | b"mfgname" => ("Manufacturer", Source::Alias),
        b"supplier" | b"suppliername" => ("Supplier", Source::Alias),
        b"supplierpn" | b"supplierpartnumber" | b"supplierpartno" | b"supplierpart#" => ("Supplier PN", Source::Alias),
        b"lcsc" | b"lcscpart" | b"lcscpart#" | b"lcscpartnumber" | b"lcscpn" | b"jlcpcbpart#" | b"jlcpcbpartnumber" => ("LCSC", Source::Alias),
        _ => return None,
    };
    Some((field, if number > 1 { Source::Other } else { source }))
}

/// Whether a value says something (Altium writes `*` for a parameter nobody filled in).
fn given(v: &str) -> bool {
    !matches!(v.trim(), "" | "*")
}

/// The parameter that says `field` of a part best, when the field itself is not there.
fn best<'a>(params: impl Iterator<Item = &'a Param>, field: &str) -> Option<(&'a Param, Source)> {
    params.filter(|p| given(&p.value)).filter_map(|p| order_field(&p.name).filter(|(f, s)| *f == field && *s != Source::Other).map(|(_, s)| (p, s))).min_by_key(|(_, s)| *s)
}

/// What a part says for an order field, as the BOM reads it: the field itself, else the best other
/// name of it. A field that is there but empty was cleared, and says nothing.
pub fn order_value<'a>(params: &'a [Param], field: &str) -> Option<&'a str> {
    match param(params, field) {
        Some(own) => given(own).then(|| own.trim()),
        None => best(params.iter(), field).map(|(p, _)| p.value.trim()),
    }
}

/// Make `field` say `value`. An empty value clears it, under its other names too.
pub fn set_order(params: &mut Vec<Param>, field: &str, value: &str) {
    if let Some(p) = params.iter_mut().find(|p| p.name.eq_ignore_ascii_case(field)) {
        p.value = value.to_string();
    } else if !value.is_empty() || order_value(params, field).is_some() {
        params.push(Param { name: field.to_string(), value: value.to_string() });
    }
}

/// Give a part each order field it has only under another name. One that is there but empty was
/// cleared, and stays so.
pub fn fill_order(params: &mut Vec<Param>) {
    let mut found: [Option<(Source, usize)>; ORDER_FIELDS.len()] = [None; ORDER_FIELDS.len()];
    for (i, p) in params.iter().enumerate() {
        let Some((field, source)) = order_field(&p.name) else { continue };
        let slot = &mut found[ORDER_FIELDS.iter().position(|f| *f == field).unwrap_or(0)];
        if source == Source::Own || (source != Source::Other && given(&p.value) && slot.is_none_or(|(s, _)| source < s)) {
            *slot = Some((source, i));
        }
    }
    // Either name of the LCSC number is enough.
    if matches!(found[3], Some((Source::Own, _))) {
        found[2] = None;
    }
    for (field, slot) in ORDER_FIELDS.iter().zip(found) {
        if let Some((source, i)) = slot && source != Source::Own {
            params.push(Param { name: field.to_string(), value: params[i].value.clone() });
        }
    }
}

/// The order field a variant's `overrides` give under another name, to the value it means:
/// for an alternate part whatever they say, else one that names the maker's or supplier's, or
/// changes the very parameter `own` had the field from.
pub(crate) fn overridden(overrides: &[&Param], own: &[Param], alternate: bool) -> Vec<(&'static str, String)> {
    let mut out = vec![];
    for field in ORDER_FIELDS {
        if overrides.iter().any(|q| q.name.eq_ignore_ascii_case(field) && given(&q.value)) {
            continue;
        }
        let Some((q, source)) = best(overrides.iter().copied(), field) else { continue };
        let had = param(own, field).filter(|v| given(v));
        if alternate || source == Source::Alias || had.is_none() || had == param(own, &q.name) {
            out.push((field, q.value.clone()));
        }
    }
    out
}

/// Whether `name` is a parameter that holds a number to order a part by, under any name for it.
pub(crate) fn is_order_number(name: &str) -> bool {
    order_field(name).map_or_else(|| custom_order_number(name), |(f, s)| s != Source::Other && NUMBERS.contains(&f))
}

/// The endings that make a parameter of your own an order number, compared without case or spaces.
const ORDER_NUMBER_ENDINGS: [&str; 8] = ["pn", "p/n", "partnumber", "part#", "sku", "ordercode", "ordernumber", "stockcode"];

/// Whether `name` is an order number the BOM does not already know (`Digikey PN`, `Farnell Order Code`).
/// The maker's part number is not one: parts that differ only there share a line, with a warning.
pub fn custom_order_number(name: &str) -> bool {
    if order_field(name).is_some_and(|(f, s)| f == "MPN" && s != Source::Other) {
        return false;
    }
    let c: String = name.split_whitespace().collect::<String>().to_ascii_lowercase();
    ORDER_NUMBER_ENDINGS.iter().any(|e| c.ends_with(e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(all: &[(&str, &str)]) -> Vec<Param> {
        all.iter().map(|(n, v)| Param { name: n.to_string(), value: v.to_string() }).collect()
    }

    #[test]
    fn names_libraries_use_mean_the_order_fields() {
        for (name, want) in [
            ("mpn", Some(("MPN", Source::Own))),
            ("Manufacturer Part Number", Some(("MPN", Source::Alias))),
            ("Manufacturer1 Part Number", Some(("MPN", Source::Alias))),
            ("MANUFACTURER_PART_NUMBER", Some(("MPN", Source::Alias))),
            ("Mfr. Part #", Some(("MPN", Source::Alias))),
            ("Manufacturer Part Number 2", Some(("MPN", Source::Other))),
            ("Part Number", Some(("MPN", Source::PartNumber))),
            ("Manufacturer 1", Some(("Manufacturer", Source::Alias))),
            ("Supplier Part Number 1", Some(("Supplier PN", Source::Alias))),
            ("Supplier 3", Some(("Supplier", Source::Other))),
            ("LCSC Part #", Some(("LCSC Part #", Source::Own))),
            ("LCSC Part Number", Some(("LCSC", Source::Alias))),
            ("Digikey PN", None),
            ("Manufacturer1 Example", None),
            ("Part Description", None),
            ("Manufacturer lifecycle status of the part as last checked", None),
            ("", None),
        ] {
            assert_eq!(order_field(name), want, "{name}");
        }
    }

    #[test]
    fn the_best_name_fills_a_field_and_a_cleared_one_stays_clear() {
        let filled = |all: &[(&str, &str)], n: &str| {
            let mut v = p(all);
            fill_order(&mut v);
            param(&v, n).map(str::to_string)
        };
        assert_eq!(filled(&[("Part Number", "IN-HOUSE"), ("Manufacturer Part Number", "REAL")], "MPN").as_deref(), Some("REAL"));
        assert_eq!(filled(&[("Part Number", "ONLY"), ("Manufacturer Part Number", "*")], "MPN").as_deref(), Some("ONLY"));
        assert_eq!(filled(&[("Manufacturer Part Number", "REAL"), ("MPN", "")], "MPN").as_deref(), Some(""));
        assert_eq!(filled(&[("Manufacturer Part Number 2", "SECOND")], "MPN"), None);
        assert_eq!(filled(&[("LCSC Part Number", "C2"), ("LCSC Part #", "C1")], "LCSC"), None);
    }
}
