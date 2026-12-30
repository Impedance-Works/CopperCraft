//! `skill_reference`: the list of guides, one guide or a section of it, and search across them.

use crate::{SKILLS, guide};
use serde_json::Value;
use solidcraft_mcp_server::text_result;

/// Most passages a search returns, and the most text they come to.
const MOST_FOUND: usize = 8;
const MOST_BYTES: usize = 8_000;

pub(crate) fn skill(a: &Value) -> Value {
    let said = |key: &str| a[key].as_str().map(str::trim).filter(|s| !s.is_empty());
    let topic = said("topic").map(|t| t.trim_end_matches(".md"));
    if let Some(words) = said("search") {
        return search(words, topic);
    }
    let Some(topic) = topic else { return list() };
    let Some(body) = guide(topic) else {
        return text_result(format!("no topic `{topic}`; topics: {}", SKILLS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ")), true);
    };
    match said("section") {
        None => text_result(body, false),
        Some(wanted) => section(topic, body, wanted),
    }
}

fn list() -> Value {
    let list: Vec<String> = SKILLS.iter().map(|(t, body)| format!("- {t}: {} ({} KB)", body.lines().next().unwrap_or("").trim_start_matches("# "), body.len().div_ceil(1000))).collect();
    text_result(format!("Topics (skill_reference {{\"topic\": name}}, with \"section\" for one part; or {{\"search\": words}}):\n{}", list.join("\n")), false)
}

/// The `##` sections of a guide, each with its heading.
fn sections(body: &str) -> impl Iterator<Item = (&str, &str)> {
    let starts: Vec<usize> = body.match_indices("\n## ").map(|(i, _)| i + 1).collect();
    let ends = starts.iter().copied().skip(1).chain([body.len()]).collect::<Vec<_>>();
    starts.into_iter().zip(ends).map(|(a, b)| {
        let text = body[a..b].trim_end();
        (text.lines().next().unwrap_or("").trim_start_matches("## "), text)
    })
}

fn section(topic: &str, body: &str, wanted: &str) -> Value {
    let wanted = wanted.to_lowercase();
    let found: Vec<&str> = sections(body).filter(|(heading, _)| heading.to_lowercase().contains(&wanted)).map(|(_, text)| text).collect();
    if !found.is_empty() {
        return text_result(found.join("\n\n"), false);
    }
    let headings: Vec<&str> = sections(body).map(|(h, _)| h).collect();
    let has = if headings.is_empty() { "none; ask for the whole guide".to_string() } else { headings.join("; ") };
    text_result(format!("`{topic}` has no section `{wanted}`; its sections: {has}"), true)
}

/// A guide's passages: each list item or paragraph, with the section it is in.
fn passages(body: &str) -> Vec<(&str, String)> {
    let mut out: Vec<(&str, String)> = vec![];
    let (mut heading, mut open) = ("", false);
    for line in body.lines() {
        if let Some(h) = line.strip_prefix("## ") {
            (heading, open) = (h, false);
        } else if line.trim().is_empty() || line.starts_with("# ") {
            open = false;
        } else if let Some((_, text)) = out.last_mut().filter(|_| open && !line.starts_with("- ")) {
            text.push('\n');
            text.push_str(line);
        } else {
            out.push((heading, line.to_string()));
            open = true;
        }
    }
    out
}

/// The passages that hold every one of `words`, in one guide or all of them.
fn search(words: &str, topic: Option<&str>) -> Value {
    let wanted: Vec<String> = words.to_lowercase().split_whitespace().map(String::from).collect();
    let (mut out, mut total, mut shown) = (String::new(), 0, 0);
    for (name, body) in SKILLS.iter().filter(|(name, _)| topic.is_none_or(|t| t == *name)) {
        for (heading, text) in passages(body) {
            let lower = text.to_lowercase();
            if !wanted.iter().all(|w| lower.contains(w)) {
                continue;
            }
            total += 1;
            if shown < MOST_FOUND && out.len() + text.len() <= MOST_BYTES {
                shown += 1;
                let at = if heading.is_empty() { (*name).to_string() } else { format!("{name} > {heading}") };
                out.push_str(&format!("\n[{at}]\n{text}\n"));
            } else if shown < MOST_FOUND {
                shown += 1;
                out.push_str(&format!("\n[{name} > {heading}] (long: ask for it with topic and section)\n"));
            }
        }
    }
    if total == 0 {
        return text_result(format!("no guide has a passage with all of `{words}`; try fewer words, find_commands for a command, or no arguments for the topics"), false);
    }
    text_result(format!("{total} passages hold `{words}`, {shown} shown.\n{out}"), false)
}
