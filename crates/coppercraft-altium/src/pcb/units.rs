//! Coordinate units. Altium stores board coordinates as `i32` in 1/10000 mil. One mil is
//! 25400 nm, so one unit is exactly 2.54 nm.

/// Altium coordinate units to nanometres, rounded to the nearest nanometre.
pub fn units_to_nm(v: i32) -> i64 {
    let n = i64::from(v) * 254;
    (n + if n >= 0 { 50 } else { -50 }) / 100
}

/// Nanometres to Altium coordinate units, rounded to the nearest unit and saturated to `i32`.
pub fn nm_to_units(nm: i64) -> i32 {
    let n = nm * 100;
    let r = (n + if n >= 0 { 127 } else { -127 }) / 254;
    r.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Floating point Altium units (as used by region vertices) to nanometres.
pub fn units_f_to_nm(v: f64) -> f64 {
    v * 2.54
}

/// Parse an Altium length string such as `12.5mil`, `0.3mm` or `3.5` (mil) into units.
pub fn parse_length(s: &str) -> Option<i32> {
    let s = s.trim();
    let split = s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let v: f64 = num.trim().parse().ok()?;
    let units = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "mil" => v * 10_000.0,
        "mm" => v * 1_000_000.0 / 2.54,
        "in" | "inch" => v * 10_000_000.0,
        "um" => v * 1_000.0 / 2.54,
        _ => return None,
    };
    Some(units.round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions() {
        assert_eq!(units_to_nm(10_000), 25_400);
        assert_eq!(units_to_nm(1), 3);
        assert_eq!(units_to_nm(-10_000), -25_400);
        assert_eq!(nm_to_units(25_400), 10_000);
        assert_eq!(nm_to_units(-25_400), -10_000);
        assert_eq!(nm_to_units(units_to_nm(123_456)), 123_456);
    }

    #[test]
    fn lengths() {
        assert_eq!(parse_length("1mil"), Some(10_000));
        assert_eq!(parse_length("2.54mm"), Some(1_000_000));
        assert_eq!(parse_length("0mil"), Some(0));
        assert_eq!(parse_length("1.5"), Some(15_000));
        assert_eq!(parse_length("x"), None);
    }
}
