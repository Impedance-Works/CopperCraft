//! Text property records: `u32 length`, then `|KEY=VALUE|KEY=VALUE|...` and a NUL. Used by
//! Board6, Components6, Nets6, Classes6, Rules6, Polygons6, Models/Data and many small streams.
//!
//! The record keeps its raw bytes. `set` splices only the one value (or appends a new pair) and
//! fixes the length, so untouched pairs, odd spacing and encodings survive an edit.

use std::collections::HashMap;

use super::{OutlineArc, OutlineVertex};
use super::record::{Record, rd_u32};
use crate::sch::{decode_cp1252, encode_cp1252};

/// A property record with `P` prefix bytes before the length (Rules6 has a 2 byte rule kind).
#[derive(Debug, Clone, PartialEq)]
pub struct PropRec<const P: usize> {
    raw: Vec<u8>,
}

/// The usual record: `u32 length`, properties.
pub type PropRecord = PropRec<0>;
/// Rules6 record: `u16 rule kind`, `u32 length`, properties.
pub type RuleRecord = PropRec<2>;

/// A record's values by key, split once: for reading many keys of a long record, as a polygon's
/// corners are, where each [`PropRec::get`] would go through all of it again.
pub struct Values<'a>(HashMap<&'a [u8], &'a [u8]>);

impl Values<'_> {
    /// What [`PropRec::get`] gives for `key`.
    pub fn get(&self, key: &str) -> Option<String> {
        self.0.get(format!("%UTF8%{key}").as_bytes()).or_else(|| self.0.get(key.as_bytes())).map(|v| lossy(v))
    }
}

impl<const P: usize> Record for PropRec<P> {
    fn frame(data: &[u8]) -> Option<usize> {
        if data.len() < P + 4 {
            return None;
        }
        // The high byte is a flag in some streams (sch uses it for text/binary); the payload
        // length is the low 24 bits.
        let n = (rd_u32(data, P) & 0x00FF_FFFF) as usize;
        (P + 4 + n <= data.len()).then_some(P + 4 + n)
    }

    fn from_raw(raw: Vec<u8>) -> Self {
        PropRec { raw }
    }

    fn raw(&self) -> &[u8] {
        &self.raw
    }
}

impl<const P: usize> PropRec<P> {
    /// The bytes before the length prefix (Rules6 rule kind).
    pub fn prefix(&self) -> &[u8] {
        &self.raw[..P]
    }

    /// Build a record from `(key, value)` pairs. Text is written as [`PropRec::set`] writes it.
    pub fn from_pairs<K: AsRef<str>, V: AsRef<str>>(pairs: &[(K, V)]) -> Self {
        let mut body = Vec::new();
        for (k, v) in pairs {
            let (k, v) = (k.as_ref(), v.as_ref());
            let (bytes, fits) = value_bytes(k, v);
            push_pair(&mut body, k, &bytes);
            let utf = format!("%UTF8%{k}");
            if !fits && !pairs.iter().any(|p| p.0.as_ref() == utf) {
                push_pair(&mut body, &utf, &value_bytes(&utf, v).0);
            }
        }
        body.push(0);
        let mut raw = vec![0; P];
        raw.extend_from_slice(&(body.len() as u32).to_le_bytes());
        raw.extend_from_slice(&body);
        PropRec { raw }
    }

    /// The text between the length prefix and the trailing NUL (if any).
    pub fn body(&self) -> &[u8] {
        let b = &self.raw[P + 4..];
        b.strip_suffix(&[0]).unwrap_or(b)
    }

    /// Byte ranges of each `KEY=VALUE` segment inside `raw` (without the separating pipes).
    fn segments(&self) -> Vec<(usize, usize)> {
        let body_end = P + 4 + self.body().len();
        let mut out = Vec::new();
        let mut start = P + 4;
        for i in (P + 4)..=body_end {
            if i == body_end || self.raw[i] == b'|' {
                if i > start {
                    out.push((start, i));
                }
                start = i + 1;
            }
        }
        out
    }

    /// All pairs in file order. A segment without `=` has an empty value.
    pub fn pairs(&self) -> Vec<(String, String)> {
        self.segments()
            .into_iter()
            .map(|(s, e)| {
                let seg = &self.raw[s..e];
                match seg.iter().position(|&c| c == b'=') {
                    Some(p) => (lossy(&seg[..p]), lossy(&seg[p + 1..])),
                    None => (lossy(seg), String::new()),
                }
            })
            .collect()
    }

    fn find(&self, key: &str) -> Option<(usize, usize)> {
        let k = key.as_bytes();
        self.segments().into_iter().find_map(|(s, e)| {
            let seg = &self.raw[s..e];
            (seg.len() > k.len() && &seg[..k.len()] == k && seg[k.len()] == b'=').then_some((s + k.len() + 1, e))
        })
    }

    /// Value of `key`: its `%UTF8%KEY` variant (Altium's copy for non ASCII text) when present, else the plain key.
    pub fn get(&self, key: &str) -> Option<String> {
        if let Some((s, e)) = self.find(&format!("%UTF8%{key}")) {
            return Some(lossy(&self.raw[s..e]));
        }
        self.find(key).map(|(s, e)| lossy(&self.raw[s..e]))
    }

    /// All values by key, the first where a key repeats.
    pub fn values(&self) -> Values<'_> {
        let mut out = HashMap::new();
        for (s, e) in self.segments() {
            let seg = &self.raw[s..e];
            if let Some(p) = seg.iter().position(|&c| c == b'=') {
                out.entry(&seg[..p]).or_insert(&seg[p + 1..]);
            }
        }
        Values(out)
    }

    pub fn get_i64(&self, key: &str) -> Option<i64> {
        self.get(key)?.trim().parse().ok()
    }

    pub fn get_f64(&self, key: &str) -> Option<f64> {
        self.get(key)?.trim().parse().ok()
    }

    pub fn get_bool(&self, key: &str) -> Option<bool> {
        match self.get(key)?.trim().to_ascii_uppercase().as_str() {
            "TRUE" | "T" | "1" => Some(true),
            "FALSE" | "F" | "0" => Some(false),
            _ => None,
        }
    }

    /// The number of vertices an outline record has: its `VXn` keys.
    fn outline_count(&self) -> usize {
        self.pairs().iter().filter(|(k, _)| k.strip_prefix("VX").is_some_and(|r| !r.is_empty() && r.bytes().all(|c| c.is_ascii_digit()))).count()
    }

    /// Outline values that are not lengths, as `(vertex, key, text)`.
    pub fn outline_unreadable(&self) -> Vec<(usize, &'static str, String)> {
        let v = self.values();
        let mut out = vec![];
        for i in 0..self.outline_count() {
            for key in ["VX", "VY"] {
                if let Some(text) = v.get(&format!("{key}{i}"))
                    && super::units::parse_length(&text).is_none()
                {
                    out.push((i, key, text));
                }
            }
        }
        out
    }

    /// The outline of a Board6 or Polygons6 record: its vertices (`VXn`, `VYn`, `KINDn`), an arc
    /// from the ones that have one.
    pub fn outline(&self) -> Vec<OutlineVertex> {
        let n = self.outline_count();
        let v = self.values();
        let len = |k: &str, i: usize| v.get(&format!("{k}{i}")).and_then(|t| super::units::parse_length(&t)).unwrap_or(0);
        let num = |k: &str, i: usize| v.get(&format!("{k}{i}")).and_then(|t| t.trim().parse().ok()).unwrap_or(0.0);
        let arc = |i| OutlineArc { cx: len("CX", i), cy: len("CY", i), radius: len("R", i), start_angle: num("SA", i), end_angle: num("EA", i) };
        (0..n).map(|i| OutlineVertex { x: len("VX", i), y: len("VY", i), arc: (num("KIND", i) == 1.0).then(|| arc(i)) }).collect()
    }

    pub fn contains(&self, key: &str) -> bool {
        self.find(key).is_some()
    }

    /// Set `key` to `value`, replacing the existing value in place or appending a new pair. The
    /// text is Windows-1252, as Altium writes it, with a `%UTF8%` twin when a letter is not in
    /// that; a twin already there follows.
    pub fn set(&mut self, key: &str, value: &str) {
        let (bytes, fits) = value_bytes(key, value);
        self.put(key, &bytes);
        let utf = format!("%UTF8%{key}");
        if !fits || self.contains(&utf) {
            self.put(&utf, &value_bytes(&utf, value).0);
        }
    }

    fn put(&mut self, key: &str, value: &[u8]) {
        match self.find(key) {
            Some((s, e)) => {
                self.raw.splice(s..e, value.iter().copied());
            }
            None => {
                let at = P + 4 + self.body().len();
                let mut add = vec![];
                push_pair(&mut add, key, value);
                if at == P + 4 {
                    // empty body: it still needs the trailing NUL
                    add.push(0);
                }
                self.raw.splice(at..at, add);
            }
        }
        self.fix_len();
    }

    /// Remove `key` if present. Returns whether it existed.
    pub fn remove(&mut self, key: &str) -> bool {
        let k = key.as_bytes();
        let hit = self.segments().into_iter().find(|&(s, e)| {
            let seg = &self.raw[s..e];
            seg.len() > k.len() && &seg[..k.len()] == k && seg[k.len()] == b'='
        });
        match hit {
            Some((s, e)) => {
                // take the pipe before the segment with it
                self.raw.drain(s.saturating_sub(1).max(P + 4)..e);
                self.fix_len();
                true
            }
            None => false,
        }
    }

    fn fix_len(&mut self) {
        let n = (self.raw.len() - P - 4) as u32;
        let flag = self.raw[P + 3];
        self.raw[P..P + 4].copy_from_slice(&n.to_le_bytes());
        self.raw[P + 3] = flag;
    }
}

fn push_pair(out: &mut Vec<u8>, key: &str, value: &[u8]) {
    out.push(b'|');
    out.extend_from_slice(key.as_bytes());
    out.push(b'=');
    out.extend_from_slice(value);
}

/// The bytes of `value` under `key`, and whether they hold every letter of it. A `|` would end the
/// value there and start another, so it is written as `?`.
fn value_bytes(key: &str, value: &str) -> (Vec<u8>, bool) {
    let value = &value.replace('|', "?");
    if key.starts_with("%UTF8%") { (value.as_bytes().to_vec(), true) } else { encode_cp1252(value) }
}

fn lossy(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => decode_cp1252(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(body: &str) -> PropRecord {
        let mut b = body.as_bytes().to_vec();
        b.push(0);
        let mut raw = (b.len() as u32).to_le_bytes().to_vec();
        raw.extend(b);
        PropRecord::from_raw(raw)
    }

    #[test]
    fn reads_pairs() {
        let r = rec("|RECORD=Net|NAME=GND|ID=3");
        assert_eq!(r.get("NAME").as_deref(), Some("GND"));
        assert_eq!(r.get_i64("ID"), Some(3));
        assert_eq!(r.get("NOPE"), None);
        assert_eq!(r.pairs().len(), 3);
        assert_eq!(r.pairs()[0], ("RECORD".into(), "Net".into()));
    }

    #[test]
    fn values_reads_what_get_reads() {
        let r = rec("|A=1|A=2|%UTF8%N=caf\u{e9}|N=cafe|BARE|BARE=x|E=|=y|V=a=b");
        let v = r.values();
        for key in ["A", "N", "%UTF8%N", "BARE", "E", "V", "", "NOPE"] {
            assert_eq!(v.get(key), r.get(key), "{key}");
        }
        assert_eq!((v.get("A").as_deref(), v.get("N").as_deref(), v.get("V").as_deref()), (Some("1"), Some("caf\u{e9}"), Some("a=b")));
    }

    #[test]
    fn set_in_place_and_append() {
        let mut r = rec("|A=1|B=22|C=3");
        r.set("B", "x");
        assert_eq!(r.get("B").as_deref(), Some("x"));
        assert_eq!(r.get("C").as_deref(), Some("3"));
        let before = r.raw().to_vec();
        r.set("D", "4");
        assert_eq!(r.get("D").as_deref(), Some("4"));
        assert_eq!(&r.raw()[4..before.len() - 1], &before[4..before.len() - 1]);
        assert_eq!(rd_u32(r.raw(), 0) as usize, r.raw().len() - 4);
        assert_eq!(*r.raw().last().unwrap(), 0);
        assert!(r.remove("A"));
        assert_eq!(r.get("A"), None);
        assert_eq!(r.pairs().len(), 3);
    }

    /// Real boards hold "±1%" and "™" as one byte a letter, with no twin.
    #[test]
    fn text_is_written_as_windows_1252() {
        let mut r = PropRecord::from_pairs(&[("A", "\u{b1}1% \u{2122}"), ("B", "10 k\u{3a9}")]);
        assert_eq!(r.body(), b"|A=\xb11% \x99|B=10 k?|%UTF8%B=10 k\xce\xa9");
        assert_eq!((r.get("A").as_deref(), r.get("B").as_deref()), (Some("\u{b1}1% \u{2122}"), Some("10 k\u{3a9}")));
        r.set("A", "\u{3a9}");
        r.set("B", "5 \u{b0}");
        assert_eq!(r.body(), b"|A=?|B=5 \xb0|%UTF8%B=5 \xc2\xb0|%UTF8%A=\xce\xa9");
        // Text read before the bytes 80 to 9F were read as letters goes back to the same byte.
        assert_eq!(encode_cp1252("\u{99}"), (vec![0x99], true));
    }

    #[test]
    fn utf8_variant_and_tail() {
        let r = rec("|%UTF8%NAME=caf\u{e9}|NAME=cafe");
        assert_eq!(r.get("NAME").as_deref(), Some("caf\u{e9}"));
        let recs = Records::<PropRecord>::decode(&[r.raw(), &[1, 2][..]].concat());
        assert_eq!(recs.len(), 1);
        assert_eq!(recs.tail, vec![1, 2]);
        assert_eq!(recs.encode(), [r.raw(), &[1, 2][..]].concat());
    }

    use super::super::record::Records;

    #[test]
    fn rule_prefix() {
        let inner = rec("|NAME=Clearance");
        let mut raw = vec![0x3e, 0x00];
        raw.extend_from_slice(inner.raw());
        let mut r = RuleRecord::from_raw(raw.clone());
        assert_eq!(RuleRecord::frame(&raw), Some(raw.len()));
        assert_eq!(r.prefix(), &[0x3e, 0]);
        r.set("NAME", "X");
        assert_eq!(r.get("NAME").as_deref(), Some("X"));
        assert_eq!(&r.raw()[..2], &[0x3e, 0]);
        assert_eq!(RuleRecord::frame(r.raw()), Some(r.raw().len()));
    }
}
