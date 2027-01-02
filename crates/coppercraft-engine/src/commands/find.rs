//! Edit > Find Text and Replace Text across the schematic: designators, values, net labels,
//! power ports, ports and text.

use crate::{Command, Error, Result, Sel, Session, params};
use coppercraft_model::sch;
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&EDIT_FIND_TEXT, &EDIT_REPLACE_TEXT]
}

#[derive(Deserialize)]
struct Opts {
    /// Which text to look in: designators, values, net_labels, power_ports, ports, text (default all).
    #[serde(default)]
    r#in: Vec<String>,
    #[serde(default)]
    case_sensitive: bool,
    #[serde(default)]
    whole_word: bool,
}

impl Opts {
    fn check(&self) -> Result<()> {
        const ALL: [&str; 6] = ["designators", "values", "net_labels", "power_ports", "ports", "text"];
        if let Some(bad) = self.r#in.iter().find(|x| !ALL.contains(&x.as_str())) {
            return Err(Error::Refused(format!("`in` has `{bad}`; use any of {}", ALL.join(", "))));
        }
        Ok(())
    }

    fn wants(&self, what: &str) -> bool {
        self.r#in.is_empty() || self.r#in.iter().any(|x| x == what)
    }
}

/// The text with every match of `find` replaced, or None with no match.
fn replace_in(text: &str, find: &str, with: &str, o: &Opts) -> Option<String> {
    let (hay, needle) = if o.case_sensitive { (text.to_string(), find.to_string()) } else { (text.to_ascii_lowercase(), find.to_ascii_lowercase()) };
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let (mut out, mut at, mut hit) = (String::new(), 0, false);
    while let Some(i) = hay[at..].find(&needle).map(|i| i + at) {
        let end = i + needle.len();
        let ok = !o.whole_word || (!text[..i].chars().next_back().is_some_and(word) && !text[end..].chars().next().is_some_and(word));
        if ok {
            out.push_str(&text[at..i]);
            out.push_str(with);
            hit = true;
        } else {
            out.push_str(&text[at..end]);
        }
        at = end;
    }
    out.push_str(&text[at..]);
    hit.then_some(out)
}

/// The parameter a part's value is read from and its text: its Value, else its Comment (as a
/// part imported from Altium has it), the parameter itself rather than a `=Name` it would follow.
fn shown_value(c: &sch::Component) -> (&'static str, &str) {
    if let Some(v) = coppercraft_model::param(&c.params, "Value").filter(|v| !v.trim().is_empty()) {
        return ("Value", v);
    }
    match coppercraft_model::param(&c.params, "Comment").filter(|v| !v.trim().is_empty() && *v != "*") {
        Some(v) => ("Comment", v),
        None => ("Value", ""),
    }
}

/// One match: where it is and what the text becomes.
struct Hit {
    sheet: usize,
    id: u64,
    field: &'static str,
    text: String,
    becomes: String,
}

fn scan(s: &Session, find: &str, with: &str, o: &Opts) -> Result<Vec<Hit>> {
    if find.is_empty() {
        return Err(Error::Refused("give the text to find (`text` or `find`)".into()));
    }
    o.check()?;
    let mut hits = vec![];
    for (si, sheet) in s.project.sheets.iter().enumerate() {
        for item in &sheet.items {
            let mut add = |field: &'static str, text: &str| {
                if let Some(becomes) = replace_in(text, find, with, o) {
                    hits.push(Hit { sheet: si, id: item.id.0, field, text: text.to_string(), becomes });
                }
            };
            match &item.kind {
                sch::Kind::Component(c) => {
                    if o.wants("designators") {
                        add("designator", &c.designator);
                    }
                    if o.wants("values") {
                        let (_, value) = shown_value(c);
                        add("value", value);
                    }
                }
                sch::Kind::NetLabel(l) if o.wants("net_labels") => add("net label", &l.text),
                sch::Kind::PowerPort(p) if o.wants("power_ports") => add("power port", &p.net),
                sch::Kind::Port(p) if o.wants("ports") => add("port", &p.name),
                sch::Kind::Text(t) if o.wants("text") => add("text", &t.text),
                sch::Kind::TextFrame(f) if o.wants("text") => add("text", &f.text),
                _ => {}
            }
        }
    }
    Ok(hits)
}

fn list(hits: &[Hit]) -> Vec<Value> {
    hits.iter().map(|h| json!({"sheet": h.sheet, "id": h.id, "field": h.field, "text": h.text, "becomes": h.becomes})).collect()
}

cmd!(EDIT_FIND_TEXT, "edit.find_text", "Find Text", "Find `text` in designators, values (a part's Value, or its Comment when it has no Value), net labels, power ports, ports and text (including text frames and notes) on every sheet (`in` limits it to some of: designators, values, net_labels, power_ports, ports, text; `case_sensitive`, `whole_word`). The matching objects become the selection.", edits: false, effect: Selects,
    example: json!({"text": "VBUS", "in": ["net_labels", "power_ports"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { text: String, #[serde(flatten)] o: Opts }
        let a: A = params("edit.find_text", v)?;
        let hits = scan(s, &a.text, "", &a.o)?;
        s.selection = hits.iter().map(|h| Sel::Sheet { sheet: h.sheet, id: h.id }).collect();
        s.selection.dedup();
        Ok(json!({"count": hits.len(), "matches": list(&hits)}))
    });

cmd!(EDIT_REPLACE_TEXT, "edit.replace_text", "Replace Text", "Replace `find` with `replace` in designators, values (a part's Value, or its Comment when it has no Value), net labels, power ports, ports and text on every sheet (options as edit.find_text). `dry_run: true` only lists what would change. A designator that would clash with another part is refused.", edits: true,
    example: json!({"find": "10k", "replace": "4k7", "in": ["values"]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { find: String, replace: String, #[serde(default)] dry_run: bool, #[serde(flatten)] o: Opts }
        let a: A = params("edit.replace_text", v)?;
        let hits = scan(s, &a.find, &a.replace, &a.o)?;
        // Designators: no two different parts may end up with the same one, and none may go empty.
        let mut after: Vec<(String, usize, u64)> = vec![];
        for (si, sheet) in s.project.sheets.iter().enumerate() {
            for item in &sheet.items {
                if let sch::Kind::Component(c) = &item.kind {
                    let d = hits.iter().find(|h| h.sheet == si && h.id == item.id.0 && h.field == "designator").map_or(c.designator.clone(), |h| h.becomes.clone());
                    after.push((d, si, item.id.0));
                }
            }
        }
        for h in hits.iter().filter(|h| h.field == "designator") {
            if h.becomes.trim().is_empty() {
                return Err(Error::Refused(format!("replacing in {} would leave it with no designator; keep some of the text", h.text)));
            }
            // Another part ends up with this designator, unless it is a sibling unit renamed with this one.
            let clash = after.iter().filter(|(d, si, id)| *d == h.becomes && (*si, *id) != (h.sheet, h.id)).any(|(_, si, id)| {
                s.project.sheets[*si].items.iter().find(|i| i.id.0 == *id).is_some_and(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator != h.text))
            });
            if clash && !h.becomes.contains('?') {
                return Err(Error::Refused(format!("{} would become {}, which another part already has; replace in fewer places (use `whole_word`) or rename it first", h.text, h.becomes)));
            }
        }
        if !a.dry_run {
            for h in &hits {
                let Some(item) = s.project.sheets[h.sheet].items.iter_mut().find(|i| i.id.0 == h.id) else { continue };
                match &mut item.kind {
                    sch::Kind::Component(c) if h.field == "designator" => c.designator = h.becomes.clone(),
                    sch::Kind::Component(c) => {
                        let (name, _) = shown_value(c);
                        super::sheets::set_param(&mut c.params, name, h.becomes.clone());
                    }
                    sch::Kind::NetLabel(l) => l.text = h.becomes.clone(),
                    sch::Kind::PowerPort(p) => p.net = h.becomes.clone(),
                    sch::Kind::Port(p) => p.name = h.becomes.clone(),
                    sch::Kind::Text(t) => t.text = h.becomes.clone(),
                    sch::Kind::TextFrame(f) => f.text = h.becomes.clone(),
                    _ => {}
                }
            }
        }
        Ok(json!({"count": hits.len(), "changed": !a.dry_run, "matches": list(&hits)}))
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn find_and_replace_across_sheets() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "B"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1", "value": "10k"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R2", "value": "10K"})).unwrap();
        s.run("sch.place.net_label", json!({"sheet": 0, "at": ["2000mil", "1000mil"], "text": "VBUS_SENSE"})).unwrap();
        s.run("sch.place.power_port", json!({"sheet": 1, "at": ["2000mil", "1000mil"], "net": "VBUS", "angle": 90})).unwrap();
        let r = s.run("edit.find_text", json!({"text": "vbus"})).unwrap();
        assert_eq!(r["count"], 2);
        assert_eq!(s.selection.len(), 2);
        assert_eq!(s.run("edit.find_text", json!({"text": "vbus", "case_sensitive": true})).unwrap()["count"], 0);
        assert_eq!(s.run("edit.find_text", json!({"text": "vbus", "whole_word": true})).unwrap()["count"], 1);
        let dry = s.run("edit.replace_text", json!({"find": "10k", "replace": "4k7", "in": ["values"], "dry_run": true})).unwrap();
        assert_eq!(dry["count"], 2);
        assert!(s.project.sheets[0].items.iter().any(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if coppercraft_model::param(&c.params, "Value") == Some("10k"))));
        s.run("edit.replace_text", json!({"find": "10k", "replace": "4k7", "in": ["values"]})).unwrap();
        assert_eq!(s.run("edit.find_text", json!({"text": "4k7"})).unwrap()["count"], 2);
        s.run("edit.replace_text", json!({"find": "VBUS", "replace": "VIN"})).unwrap();
        assert_eq!(s.run("edit.find_text", json!({"text": "VIN"})).unwrap()["count"], 2);
        // R1 -> R2 would clash with the part on sheet B.
        let e = s.run("edit.replace_text", json!({"find": "R1", "replace": "R2", "in": ["designators"]})).unwrap_err().to_string();
        assert!(e.contains("already has"), "{e}");
        assert!(s.run("edit.replace_text", json!({"find": "", "replace": "x"})).is_err());
        assert!(s.run("edit.find_text", json!({"text": "R", "in": ["pins"]})).unwrap_err().to_string().contains("use any of"));
        s.run("edit.replace_text", json!({"find": "R1", "replace": "R7", "in": ["designators"]})).unwrap();
    }

    #[test]
    fn find_and_replace_see_text_frames() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.place.drawing_tools.text_frame", json!({"sheet": 0, "a": ["1000mil", "1000mil"], "b": ["3000mil", "2000mil"], "text": "TODO: check"})).unwrap();
        let r = s.run("edit.find_text", json!({"text": "TODO"})).unwrap();
        assert_eq!(r["count"], 1, "{r}");
        assert_eq!(r["matches"][0]["field"], "text");
        assert_eq!(s.selection.len(), 1);
        s.run("edit.replace_text", json!({"find": "TODO", "replace": "DONE"})).unwrap();
        assert_eq!(s.run("edit.find_text", json!({"text": "TODO"})).unwrap()["count"], 0);
        assert_eq!(s.run("edit.find_text", json!({"text": "DONE"})).unwrap()["count"], 1);
        let frame = s.project.sheets[0].items.iter().find_map(|i| match &i.kind {
            coppercraft_model::sch::Kind::TextFrame(f) => Some(f.text.as_str()),
            _ => None,
        }).unwrap();
        assert_eq!(frame, "DONE: check");
    }

    #[test]
    fn unknown_in_is_refused_on_an_empty_project() {
        let mut s = crate::session();
        let e = s.run("edit.find_text", json!({"text": "x", "in": ["pins"]})).unwrap_err().to_string();
        assert!(e.contains("`in` has `pins`") && e.contains("use any of"), "{e}");
        let e = s.run("edit.replace_text", json!({"find": "x", "replace": "y", "in": ["pins"]})).unwrap_err().to_string();
        assert!(e.contains("`in` has `pins`") && e.contains("use any of"), "{e}");
    }

    #[test]
    fn find_and_replace_values_use_the_comment_when_there_is_no_value() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1", "value": "10k"})).unwrap();
        s.run("sch.component.remove_param", json!({"designator": "R1", "name": "Value"})).unwrap();
        s.run("sch.component.set_param", json!({"designator": "R1", "name": "Comment", "value": "10k"})).unwrap();
        let r = s.run("edit.find_text", json!({"text": "10k", "in": ["values"]})).unwrap();
        assert_eq!(r["count"], 1, "{r}");
        s.run("edit.replace_text", json!({"find": "10k", "replace": "4k7", "in": ["values"]})).unwrap();
        let c = s.project.sheets[0].items.iter().find_map(|i| match &i.kind {
            coppercraft_model::sch::Kind::Component(c) => Some(c),
            _ => None,
        }).unwrap();
        assert_eq!(coppercraft_model::param(&c.params, "Comment"), Some("4k7"));
        assert_eq!(coppercraft_model::param(&c.params, "Value"), None, "the Comment is changed, with no second Value beside it");
        assert_eq!(s.run("edit.find_text", json!({"text": "10k", "in": ["values"]})).unwrap()["count"], 0);
        assert_eq!(s.run("edit.find_text", json!({"text": "4k7", "in": ["values"]})).unwrap()["count"], 1);
    }

    #[test]
    fn replacing_a_designator_leaves_a_comment_that_shows_it_alone() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.run("sch.component.remove_param", json!({"designator": "R1", "name": "Value"})).unwrap();
        s.run("sch.component.set_param", json!({"designator": "R1", "name": "Comment", "value": "=Designator"})).unwrap();
        s.run("edit.replace_text", json!({"find": "R1", "replace": "R7"})).unwrap();
        let c = s.project.sheets[0].items.iter().find_map(|i| match &i.kind {
            coppercraft_model::sch::Kind::Component(c) => Some(c),
            _ => None,
        }).unwrap();
        assert_eq!(c.designator, "R7");
        assert_eq!(coppercraft_model::param(&c.params, "Comment"), Some("=Designator"), "the Comment still follows the designator");
        assert_eq!(coppercraft_model::params::comment(c).as_deref(), Some("R7"));
    }
}
