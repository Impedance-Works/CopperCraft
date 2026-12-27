//! Layer Stack Manager > Impedance: suggest profiles from impedance targets written in board text.

use crate::{Command, Error, params};
use coppercraft_model::impedance as imp;
use coppercraft_model::pcb::{self, StackKind};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_IMPEDANCE_SUGGEST]
}

/// Words that make a bare `100R` an impedance rather than a resistor value.
const CONTEXT: &[&str] = &["impedance", "microstrip", "stripline", "differential", "diff", "pair", "coupled", "coplanar", "single", "trace", "track"];

/// Words that make the suggestion a differential pair.
const DIFFERENTIAL: &[&str] = &["differential", "diff", "pair", "coupled"];

fn has_word(text: &str, words: &[&str]) -> bool {
    text.split(|c: char| !c.is_alphanumeric()).any(|w| words.iter().any(|k| w.eq_ignore_ascii_case(k)))
}

/// Whether `lower_text` holds `phrase` as whole words, case already lowered.
fn contains_phrase(lower_text: &str, phrase: &str) -> bool {
    let phrase = phrase.trim().to_lowercase();
    if phrase.is_empty() {
        return false;
    }
    let mut from = 0;
    while let Some(i) = lower_text[from..].find(phrase.as_str()) {
        let start = from + i;
        let end = start + phrase.len();
        let boundary = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
        if boundary(lower_text[..start].chars().next_back()) && boundary(lower_text[end..].chars().next()) {
            return true;
        }
        from = start + lower_text[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn number_end(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut i = start;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i + 1 < bytes.len() && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    i
}

/// The unit at `text[at..]`: where it ends, and whether it is a bare `R`.
fn unit_at(text: &str, at: usize) -> Option<(usize, bool)> {
    let rest = &text[at..];
    let first = rest.chars().next()?;
    let boundary = |end: usize| text[end..].chars().next().is_none_or(|c| !c.is_alphanumeric());
    if matches!(first, 'Ω' | 'ω' | '\u{2126}') {
        let end = at + first.len_utf8();
        return boundary(end).then_some((end, false));
    }
    if first.is_ascii_alphabetic() {
        for (unit, is_r) in [("ohms", false), ("ohm", false), ("r", true)] {
            if rest.get(..unit.len()).is_some_and(|s| s.eq_ignore_ascii_case(unit)) && boundary(at + unit.len()) {
                return Some((at + unit.len(), is_r));
            }
        }
    }
    None
}

/// The first impedance target `20` to `200` ohm written in `text`, or None.
fn find_target(text: &str) -> Option<f64> {
    let mut i = 0;
    while i < text.len() {
        let c = text[i..].chars().next()?;
        if !c.is_ascii_digit() {
            i += c.len_utf8();
            continue;
        }
        let end = number_end(text, i);
        let prev = text[..i].chars().next_back();
        if prev.is_some_and(|c| c.is_alphanumeric() || c == '.') {
            i = end;
            continue;
        }
        let mut j = end;
        while let Some(c) = text[j..].chars().next().filter(|c| c.is_whitespace()) {
            j += c.len_utf8();
        }
        let value = text[i..end].parse::<f64>().ok().filter(|z| (20.0..=200.0).contains(z));
        if let Some((unit_end, is_r)) = unit_at(text, j) {
            if let Some(z) = value
                && (!is_r || has_word(text, CONTEXT))
            {
                return Some(z);
            }
            i = unit_end;
            continue;
        }
        i = end;
    }
    None
}

fn number_text(z: f64) -> String {
    if z.fract() == 0.0 { format!("{}", z as i64) } else { format!("{z}") }
}

fn number_json(z: f64) -> Value {
    if z.fract() == 0.0 { json!(z as i64) } else { json!(z) }
}

fn layers(b: &pcb::Board, text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let top = contains_phrase(&lower, "top layer");
    let bottom = contains_phrase(&lower, "bottom layer");
    let copper: Vec<&pcb::StackLayer> = b.stack.layers.iter().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).collect();
    let first = copper.first().map(|l| l.name.as_str());
    let last = copper.last().map(|l| l.name.as_str());
    copper.into_iter().filter(|l| contains_phrase(&lower, &l.name) || (top && Some(l.name.as_str()) == first) || (bottom && Some(l.name.as_str()) == last)).map(|l| l.name.clone()).collect()
}

cmd!(PCB_IMPEDANCE_SUGGEST, "pcb.impedance.suggest", "Suggest Impedance Profiles", "Read the free texts and text frames on board `board` for impedance targets written in them, such as \"85 Ohm coupled microstrip line\" or \"50R single ended\", without changing anything. Each is returned with its `target` (20 to 200 ohm), whether it is `differential`, whether it is `coplanar`, the copper `layers` it names, the whole `text`, where it is (`at`) and its `id`, and a `name` no profile has. The same target and kind appear once, with the first text. No widths are worked out; add one with pcb.impedance.profile.", edits: false, effect: Reads,
    example: json!({"board": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct A { #[serde(default)] board: usize }
        let a: A = params("pcb.impedance.suggest", v)?;
        let b = s.project.boards.get(a.board).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no board {} (the project has {})", a.board, s.project.boards.len())))?;
        let mut seen: Vec<(f64, bool)> = vec![];
        let mut out = vec![];
        for i in &b.items {
            let pcb::Kind::Text(t) = &i.kind else { continue };
            let Some(target) = find_target(&t.text) else { continue };
            let differential = has_word(&t.text, DIFFERENTIAL);
            if seen.iter().any(|&(z, d)| z == target && d == differential) {
                continue;
            }
            seen.push((target, differential));
            let base = format!("{}{}", number_text(target), if differential { "R Diff" } else { "R" });
            out.push(json!({
                "target": number_json(target),
                "differential": differential,
                "coplanar": has_word(&t.text, &["coplanar"]),
                "layers": layers(b, &t.text),
                "text": t.text.clone(),
                "at": [t.at.x, t.at.y],
                "id": i.id.0,
                "name": imp::fresh_name(&b.impedance, &base),
            }));
        }
        Ok(json!({"suggestions": out}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    fn session(texts: &[&str]) -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        for (i, text) in texts.iter().enumerate() {
            s.run("pcb.place.text", json!({"board": 0, "at": [0, (i as i64) * 2_000_000], "text": text})).unwrap();
        }
        s
    }

    #[test]
    fn finds_impedance_targets_written_in_text() {
        let mut s = session(&["85 Ohm coupled microstrip line (Bottom layer)", "50Ω single ended", "90 ohm USB pair"]);
        let r = s.run("pcb.impedance.suggest", json!({"board": 0})).unwrap();
        let list = r["suggestions"].as_array().unwrap();
        assert_eq!(list.len(), 3, "{r}");
        assert_eq!(list[0]["target"], 85);
        assert_eq!(list[0]["differential"], true);
        assert_eq!(list[0]["coplanar"], false);
        assert_eq!(list[0]["layers"], json!(["Bottom Layer"]));
        assert_eq!(list[0]["text"], "85 Ohm coupled microstrip line (Bottom layer)");
        assert_eq!(list[0]["name"], "85R Diff");
        assert!(list[0]["id"].as_u64().is_some());
        assert_eq!(list[1]["target"], 50);
        assert_eq!(list[1]["differential"], false);
        assert_eq!(list[1]["layers"], json!([]));
        assert_eq!(list[1]["name"], "50R");
        assert_eq!(list[2]["target"], 90);
        assert_eq!(list[2]["differential"], true);
        assert_eq!(list[2]["layers"], json!([]));
    }

    #[test]
    fn a_bare_resistor_and_other_text_are_not_impedance() {
        let mut s = session(&["100R", "Power supply"]);
        let r = s.run("pcb.impedance.suggest", json!({"board": 0})).unwrap();
        assert_eq!(r["suggestions"], json!([]), "{r}");
    }

    #[test]
    fn a_bare_r_counts_with_a_context_word() {
        let mut s = session(&["100R microstrip"]);
        let r = s.run("pcb.impedance.suggest", json!({"board": 0})).unwrap();
        assert_eq!(r["suggestions"][0]["target"], 100, "{r}");
    }

    #[test]
    fn the_same_target_and_kind_appear_once_with_the_first_text() {
        let mut s = session(&["50 ohm trace", "50Ω single ended"]);
        let r = s.run("pcb.impedance.suggest", json!({"board": 0})).unwrap();
        let list = r["suggestions"].as_array().unwrap();
        assert_eq!(list.len(), 1, "{r}");
        assert_eq!(list[0]["text"], "50 ohm trace");
    }

    #[test]
    fn a_suggested_name_is_free_on_the_board() {
        let mut s = session(&["50 ohm single ended"]);
        s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50})).unwrap();
        let r = s.run("pcb.impedance.suggest", json!({"board": 0})).unwrap();
        assert_eq!(r["suggestions"][0]["name"], "50R 2", "{r}");
    }
}
