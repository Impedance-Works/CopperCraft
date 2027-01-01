//! Puts one entry into another program's JSON settings, or takes it out, and leaves every other byte as it was:
//! those files have comments, and an order their owner chose.

use serde_json::value::RawValue;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::ops::Range;

/// `text` with the comments and the commas before a closing bracket as spaces, so each place stays where it was.
fn plain(text: &str) -> String {
    let mut out = text.as_bytes().to_vec();
    let (mut i, mut comma) = (0, None);
    while i < out.len() {
        let end = match (out[i], out.get(i + 1)) {
            (b'"', _) => {
                let mut j = i + 1;
                while j < out.len() && out[j] != b'"' {
                    j += if out[j] == b'\\' { 2 } else { 1 };
                }
                comma = None;
                i = j + 1;
                continue;
            }
            (b'/', Some(b'/')) => text[i..].find('\n').map_or(out.len(), |n| i + n),
            (b'/', Some(b'*')) => text[i + 2..].find("*/").map_or(out.len(), |n| i + n + 4),
            (b',', _) => {
                comma = Some(i);
                i += 1;
                continue;
            }
            (b'}' | b']', _) => {
                if let Some(c) = comma.take() {
                    out[c] = b' ';
                }
                i += 1;
                continue;
            }
            (c, _) => {
                comma = comma.filter(|_| c.is_ascii_whitespace());
                i += 1;
                continue;
            }
        };
        out[i..end].iter_mut().filter(|b| !b.is_ascii_whitespace()).for_each(|b| *b = b' ');
        i = end;
    }
    String::from_utf8(out).unwrap_or_default()
}

/// Where the value under `keys` is in `plain`; None when a key is missing.
fn place(plain: &str, keys: &[&str]) -> Result<Option<Range<usize>>, String> {
    let mut at = 0..plain.len();
    for key in keys {
        let members: BTreeMap<String, &RawValue> = serde_json::from_str(&plain[at.clone()]).map_err(|e| e.to_string())?;
        let Some(value) = members.get(*key) else { return Ok(None) };
        let start = value.get().as_ptr() as usize - plain.as_ptr() as usize;
        at = start..start + value.get().len();
    }
    Ok(Some(at))
}

fn value(plain: &str) -> Result<Value, String> {
    let value: Value = serde_json::from_str(plain).map_err(|e| e.to_string())?;
    if value.is_object() { Ok(value) } else { Err("it does not hold a list of settings".into()) }
}

fn pretty(value: &Value, depth: usize) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default().replace('\n', &format!("\n{}", "  ".repeat(depth)))
}

/// The entry under `keys`, if there is one.
pub fn get(text: &str, keys: &[&str]) -> Result<Option<Value>, String> {
    let plain = plain(text);
    if plain.trim().is_empty() {
        return Ok(None);
    }
    Ok(keys.iter().try_fold(value(&plain)?, |mut v, k| v.get_mut(*k).map(Value::take)))
}

/// `text` with `entry` under `keys`, in place of what was there.
pub fn set(text: &str, keys: &[&str], entry: &Value) -> Result<String, String> {
    let nest = |keys: &[&str]| keys.iter().rev().fold(entry.clone(), |v, k| json!({ *k: v }));
    let plain = plain(text);
    if plain.trim().is_empty() {
        let gap = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
        return Ok(format!("{text}{gap}{}\n", pretty(&nest(keys), 0)));
    }
    let mut want = value(&plain)?;
    if let Some(at) = place(&plain, keys)? {
        let out = [&text[..at.start], &pretty(entry, keys.len()), &text[at.end..]].concat();
        *keys.iter().try_fold(&mut want, |v, k| v.get_mut(*k)).ok_or("the entry was not found")? = entry.clone();
        return checked(out, &want);
    }
    // The deepest of the lists that is there takes the rest.
    for depth in (0..keys.len()).rev() {
        let Some(at) = place(&plain, &keys[..depth])? else { continue };
        let list = keys[..depth].iter().try_fold(&mut want, |v, k| v.get_mut(*k)).and_then(Value::as_object_mut);
        let list = list.ok_or_else(|| format!("`{}` in it is not a list of settings", keys[..depth].join(".")))?;
        let open = at.start + plain[at].find('{').ok_or("it has no {")? + 1;
        let rest = nest(&keys[depth + 1..]);
        let indent = "  ".repeat(depth + 1);
        let end = if list.is_empty() { format!("\n{}", "  ".repeat(depth)) } else { ",".into() };
        let out = format!("{}\n{indent}\"{}\": {}{end}{}", &text[..open], keys[depth], pretty(&rest, depth + 1), &text[open..]);
        list.insert(keys[depth].into(), rest);
        return checked(out, &want);
    }
    Err("the place for the entry was not found".into())
}

/// `text` without the entry under `keys`; None when it is not there.
pub fn unset(text: &str, keys: &[&str]) -> Result<Option<String>, String> {
    let plain = plain(text);
    if plain.trim().is_empty() {
        return Ok(None);
    }
    let mut want = value(&plain)?;
    let (Some(at), Some((key, lists))) = (place(&plain, keys)?, keys.split_last()) else { return Ok(None) };
    let name = format!("\"{key}\"");
    let from = plain[..at.start].rfind(&name).filter(|i| plain[i + name.len()..at.start].trim() == ":").ok_or("the entry's name was not found")?;
    let before = plain[..from].trim_end().len();
    let after = at.end + (plain[at.end..].len() - plain[at.end..].trim_start().len());
    let out = if plain[after..].starts_with(',') {
        [&text[..before], &text[after + 1..]].concat()
    } else if plain[..before].ends_with(',') {
        [&text[..before - 1], &text[before..from], &text[at.end..]].concat()
    } else {
        [&text[..from], &text[at.end..]].concat()
    };
    lists.iter().try_fold(&mut want, |v, k| v.get_mut(*k)).and_then(Value::as_object_mut).and_then(|l| l.remove(*key));
    checked(out, &want).map(Some)
}

/// The edit is by position, so read it back before anyone writes it.
fn checked(out: String, want: &Value) -> Result<String, String> {
    if value(&plain(&out)).as_ref() == Ok(want) { Ok(out) } else { Err("the change could not be made safely".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEYS: [&str; 2] = ["servers", "cc"];

    #[test]
    fn everything_else_stays_as_it_was() {
        let entry = json!({"command": "/x/coppercraft-cli", "args": ["mcp"]});
        for text in [
            "{}",
            "{\n}\n",
            "{\"z\": 1, \"a\": 2}",
            "{\"servers\": {}}",
            "{\"servers\": {\"b\": {\"url\": \"https://x.y//z\"}}, \"a\": [1, 2,],}",
            "{\n  // mine, with a \"quote\" and a }\n  \"servers\": {\n    /* old, */ \"b\": {\"é\": \"\\\"}\"}, // last\n  },\n}\n",
        ] {
            let with = set(text, &KEYS, &entry).unwrap();
            assert_eq!(get(&with, &KEYS).unwrap().as_ref(), Some(&entry), "{with}");
            assert_eq!(set(&with, &KEYS, &entry).unwrap(), with);
            for part in ["// mine, with a \"quote\" and a }", "/* old, */", "// last", "https://x.y//z"] {
                assert_eq!(text.contains(part), with.contains(part), "{with}");
            }
            let without = unset(&with, &KEYS).unwrap().unwrap();
            assert_eq!(get(&without, &KEYS).unwrap(), None);
            assert_eq!(get(&without, &["servers", "b"]).unwrap(), get(text, &["servers", "b"]).unwrap(), "{without}");
            assert_eq!(unset(&without, &KEYS).unwrap(), None);
        }
    }

    #[test]
    fn an_entry_comes_out_from_any_place() {
        for (text, left) in [
            (r#"{"servers": {"a": 1, "cc": {"cc": 2}, "b": 3}}"#, json!({"a": 1, "b": 3})),
            (r#"{"servers": {"a": 1, "cc": 2 /* why */ }}"#, json!({"a": 1})),
            (r#"{"servers": {"cc": 2}}"#, json!({})),
            ("{\"servers\": {\"cc\": 2, // why\n \"b\": \"cc\"}}", json!({"b": "cc"})),
        ] {
            let out = unset(text, &KEYS).unwrap().unwrap();
            assert_eq!(get(&out, &["servers"]).unwrap(), Some(left), "{out}");
        }
    }

    #[test]
    fn a_comment_only_file_keeps_its_comment_above_the_entry() {
        for text in ["// mine", "/* mine */", "// mine\n", "  \n// mine"] {
            let entry = json!({"command": "/x/coppercraft-cli", "args": ["mcp"]});
            let out = set(text, &KEYS, &entry).unwrap();
            assert!(out.starts_with(text), "{out}");
            if !text.ends_with('\n') {
                assert!(out[text.len()..].starts_with('\n'), "{out}");
            }
            assert_eq!(get(&out, &KEYS).unwrap().as_ref(), Some(&entry), "{out}");
        }
    }

    #[test]
    fn a_file_it_cannot_read_is_refused() {
        for text in ["{", "[]", "3", "{\"servers\": 3}", "{\"servers\": []}", "{\"a\": 1 \"b\": 2}", "\u{feff}{}", "\"", "/*"] {
            let r = set(text, &KEYS, &json!({}));
            assert!(r.is_err() || text == "/*", "{text}: {r:?}");
        }
        assert_eq!(get(&set("", &KEYS, &json!(1)).unwrap(), &KEYS).unwrap(), Some(json!(1)));
    }
}
