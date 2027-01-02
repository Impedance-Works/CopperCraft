//! The settings of a sheet or board that was changed both here and in Altium, put together.

use crate::altium_twins::{Key, Named, by_name, json};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::BTreeSet;

/// The settings `ours` and `theirs` of a sheet or board, changed from `base`, in one: setting by
/// setting, and in a list of named things (parameters) name by name. One that both changed goes to
/// `clashes`, and the lists that are in `but` are ours.
pub(crate) fn heads<T: Serialize + DeserializeOwned>([b, o, t]: [&T; 3], of: &str, but: &[&str], clashes: &mut Vec<String>) -> Result<T, String> {
    let pick = |[b, o, t]: [&Value; 3], what: String, clashes: &mut Vec<String>| {
        if b != o && b != t && o != t {
            clashes.push(what);
        }
        if b == o { t.clone() } else { o.clone() }
    };
    let [b, o, t] = [b, o, t].map(json);
    let keys: BTreeSet<&String> = [&o, &t].into_iter().filter_map(Value::as_object).flat_map(|m| m.keys()).collect();
    let mut out = serde_json::Map::new();
    for k in keys {
        let [b, o, t] = [&b, &o, &t].map(|v| v.get(k).unwrap_or(&Value::Null));
        let words = k.replace('_', " ");
        let v = if but.contains(&k.as_str()) {
            o.clone()
        } else if let Some([b, o, t]) = by_name([b, o, t]).filter(|_| b != o && b != t) {
            let names: Vec<&Key> = o.iter().chain(t.iter().filter(|x| !o.iter().any(|y| y.0 == x.0))).map(|x| &x.0).collect();
            let has = |v: &Named, k: &Key| v.iter().find(|x| x.0 == *k).map_or(Value::Null, |x| x.1.clone());
            names.into_iter().map(|k| pick([&has(&b, k), &has(&o, k), &has(&t, k)], format!("{} {} of {of}", words.replace("params", "parameter"), k.0), clashes)).filter(|v| !v.is_null()).collect()
        } else {
            pick([b, o, t], format!("the {words} of {of}"), clashes)
        };
        if !v.is_null() {
            out.insert(k.clone(), v);
        }
    }
    serde_json::from_value(out.into()).map_err(|e| format!("the two could not be put together ({of}: {e})"))
}
