//! Reading a distributor's package name ("VQFN-36-EP(6x6)", "SOT-23-5", "LQFP-48(7x7)") as a
//! starting point for the IPC-7351B footprint generators in [`crate::ipc`]: which kind, how many
//! pins and the nominal body size. Only a starting point: the land pattern still needs the
//! datasheet's [min, max] numbers.

/// What a package name says about the footprint to make.
#[derive(Debug, Clone, PartialEq)]
pub struct Guess {
    /// An [`crate::ipc::KINDS`] name.
    pub kind: &'static str,
    pub pins: Option<usize>,
    /// Nominal body (width, length) in mm, from a "(6x6)" or "-6x6" suffix.
    pub body: Option<(f64, f64)>,
    /// A chip size code (0603) for the `chip` kind.
    pub size: Option<String>,
}

/// The generator kind, pin count and body a package name points at, if it is one we know.
pub fn guess(package: &str) -> Option<Guess> {
    let up = package.trim().to_ascii_uppercase();
    let body = body_of(&up);
    let token: String = up.split(['_', ' ', '(']).next()?.to_string();
    let parts: Vec<&str> = token.split('-').filter(|s| !s.is_empty()).collect();
    let family = *parts.first()?;
    let num = |i: usize| parts.get(i).and_then(|s| s.trim_end_matches(|c: char| c.is_ascii_alphabetic()).parse::<usize>().ok());
    let g = |kind, pins| Some(Guess { kind, pins, body, size: None });
    if matches!(family, "0201" | "0402" | "0603" | "0805" | "1206" | "1210" | "2010" | "2512") {
        return Some(Guess { kind: "chip", pins: None, body: None, size: Some(family.to_string()) });
    }
    match family {
        "SOT" if parts.get(1) == Some(&"23") => g("sot23", Some(num(2).unwrap_or(3))),
        "SOT23" => g("sot23", Some(num(1).unwrap_or(3))),
        "SOT" if parts.get(1) == Some(&"223") => g("sot223", None),
        "SOT223" => g("sot223", None),
        f if f.ends_with("QFN") => g("qfn", num(1)),
        "DFN" | "UDFN" | "WDFN" | "SON" | "VSON" | "WSON" | "USON" | "XSON" => g("dfn", num(1)),
        "SOIC" | "SOP" | "SO" => g("soic", num(1)),
        "TSSOP" | "HTSSOP" | "SSOP" => g("tssop", num(1)),
        "MSOP" | "VSSOP" | "HVSSOP" => g("msop", num(1)),
        f if f.ends_with("QFP") => g("qfp", num(1)),
        f if f.ends_with("BGA") => g("bga", num(1)),
        _ => None,
    }
}

/// "(6x6)", "(7x7)", "-6X6MM" style body sizes: the first `AxB` with numbers on both sides.
fn body_of(up: &str) -> Option<(f64, f64)> {
    let b = up.as_bytes();
    for (i, c) in b.iter().enumerate() {
        if *c != b'X' || i == 0 {
            continue;
        }
        let start = up[..i].rfind(|ch: char| !(ch.is_ascii_digit() || ch == '.')).map_or(0, |j| j + 1);
        let end = up[i + 1..].find(|ch: char| !(ch.is_ascii_digit() || ch == '.')).map_or(up.len(), |j| i + 1 + j);
        if let (Ok(w), Ok(l)) = (up[start..i].parse::<f64>(), up[i + 1..end].parse::<f64>())
            && w > 0.0
            && l > 0.0
        {
            return Some((w, l));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distributor_package_names_point_at_a_generator() {
        let g = guess("VQFN-36-EP(6x6)").unwrap();
        assert_eq!((g.kind, g.pins, g.body), ("qfn", Some(36), Some((6.0, 6.0))));
        assert_eq!(guess("SOT-23-5").unwrap().pins, Some(5));
        assert_eq!(guess("SOT-23-5L").unwrap().pins, Some(5));
        assert_eq!(guess("SOT-23-6L").unwrap().pins, Some(6));
        assert_eq!(guess("SOT23-5L").unwrap().pins, Some(5));
        assert_eq!(guess("SOT-23").unwrap(), Guess { kind: "sot23", pins: Some(3), body: None, size: None });
        assert_eq!(guess("SOT-223").unwrap().kind, "sot223");
        let q = guess("LQFP-48(7x7)").unwrap();
        assert_eq!((q.kind, q.pins, q.body), ("qfp", Some(48), Some((7.0, 7.0))));
        assert_eq!(guess("SOIC-8_3.9x4.9mm_P1.27mm").unwrap().kind, "soic");
        assert_eq!(guess("TSSOP-20").unwrap().pins, Some(20));
        assert_eq!(guess("DFN-8-EP(2x3)").unwrap().body, Some((2.0, 3.0)));
        assert_eq!(guess("0603").unwrap().size.as_deref(), Some("0603"));
        assert_eq!(guess("TFBGA-64(5x5)").unwrap().kind, "bga");
        assert!(guess("SMD3225-4P").is_none());
        assert!(guess("").is_none());
        // Every kind named is one the generators know.
        for p in ["VQFN-36", "SOT-23", "SOT-223", "DFN-8", "SOIC-8", "TSSOP-14", "MSOP-10", "LQFP-32", "BGA-64", "0402"] {
            let k = guess(p).unwrap().kind;
            assert!(crate::ipc::KINDS.iter().any(|x| x.0 == k), "{p} -> {k}");
        }
    }
}
