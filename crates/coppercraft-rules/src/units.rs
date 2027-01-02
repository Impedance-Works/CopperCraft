//! Lengths in rule values. Altium writes `10mil`, `0.254mm`, `1in` or a bare number (mil) and
//! stores 1/10000 mil internally, so values are kept as integer nanometres (1 mil = 25400 nm).

/// Nanometres per mil.
pub const NM_PER_MIL: i64 = 25_400;

/// A length in nanometres.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Length(pub i64);

impl Length {
    pub const ZERO: Length = Length(0);

    pub const fn nm(nm: i64) -> Length {
        Length(nm)
    }

    /// Whole mils.
    pub const fn mil(mil: i64) -> Length {
        Length(mil * NM_PER_MIL)
    }

    /// Millimetres (rounded to the nearest nanometre).
    pub fn mm(mm: f64) -> Length {
        Length((mm * 1_000_000.0).round() as i64)
    }

    /// Altium text form: mil with up to four decimals (its internal resolution), `10mil`.
    pub fn to_altium(self) -> String {
        format_length(self.0)
    }
}

impl std::fmt::Display for Length {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_altium())
    }
}

/// Round a nanometre count to whole nanometres when it fits in an `i64`.
pub fn checked_nm(nm: f64) -> Option<i64> {
    let r = nm.round();
    (r.is_finite() && r >= i64::MIN as f64 && r < i64::MAX as f64).then_some(r as i64)
}

/// Parse an Altium length (`10mil`, `0.254mm`, `0.1in`, `25um`, `3.5` = mil) into nanometres.
pub fn parse_length(s: &str) -> Option<i64> {
    let s = s.trim();
    let split = s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let v: f64 = num.trim().parse().ok()?;
    let nm = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "mil" | "mils" => v * NM_PER_MIL as f64,
        "mm" => v * 1_000_000.0,
        "in" | "inch" => v * 25_400_000.0,
        "um" => v * 1_000.0,
        "cm" => v * 10_000_000.0,
        _ => return None,
    };
    checked_nm(nm)
}

/// Nanometres to Altium text: mil, rounded to 1/10000 mil, trailing zeros trimmed.
pub fn format_length(nm: i64) -> String {
    // 1/10000 mil = 2.54 nm; work in those units to avoid float noise.
    let n = i128::from(nm) * 100;
    let units = (n + if n >= 0 { 127 } else { -127 }) / 254;
    let neg = units < 0;
    let a = units.unsigned_abs();
    let (int, frac) = (a / 10_000, a % 10_000);
    let mut s = String::new();
    if neg {
        s.push('-');
    }
    s.push_str(&int.to_string());
    if frac != 0 {
        let f = format!("{frac:04}");
        s.push('.');
        s.push_str(f.trim_end_matches('0'));
    }
    s.push_str("mil");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse() {
        assert_eq!(parse_length("10mil"), Some(254_000));
        assert_eq!(parse_length("0.254mm"), Some(254_000));
        assert_eq!(parse_length("1in"), Some(25_400_000));
        assert_eq!(parse_length("2.5"), Some(63_500));
        assert_eq!(parse_length(" -1mil "), Some(-25_400));
        assert_eq!(parse_length("10 furlongs"), None);
        assert_eq!(parse_length(""), None);
        assert_eq!(parse_length("999999999999999mm"), None);
        assert_eq!(parse_length("-999999999999999mm"), None);
        assert_eq!(parse_length("1e300mm"), None);
    }

    #[test]
    fn format() {
        assert_eq!(format_length(254_000), "10mil");
        assert_eq!(format_length(0), "0mil");
        assert_eq!(format_length(100_000), "3.937mil");
        assert_eq!(format_length(-12_700), "-0.5mil");
        assert_eq!(Length::mm(0.254), Length::mil(10));
    }
}
