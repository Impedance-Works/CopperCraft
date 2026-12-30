//! How `find_commands` ranks commands: words of the id, title, other names and help.

use coppercraft_engine::Command;

/// Other words a command is found by, `command = words` a line.
const NAMES: &str = include_str!("../../../apps/coppercraft/ui/search_names.txt");

const SMALL: &[&str] = &["a", "an", "the", "to", "of", "in", "on", "my", "for", "and", "all", "with", "how", "do", "i"];
const ENDINGS: &[&str] = &["ally", "ing", "es", "s"];

fn other_names(command: &str) -> &'static str {
    NAMES.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once(" = ")).find(|(c, _)| *c == command).map_or("", |(_, words)| words)
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
}

fn stems(word: &str) -> impl Iterator<Item = &str> {
    std::iter::once(word).chain(ENDINGS.iter().filter_map(move |e| word.strip_suffix(*e).filter(|s| !s.is_empty())))
}

fn starts(text: &str, token: &str) -> bool {
    words(text).any(|w| w.starts_with(token))
}

/// Points for one `token` against a command's text, 0 when it is not found.
fn token_score(title: &str, names: &str, id: &str, help: &str, token: &str) -> u32 {
    let exact = |text: &str| words(text).any(|w| w == token);
    if exact(title) || exact(names) {
        6
    } else if starts(title, token) || starts(names, token) {
        5
    } else if starts(id, token) {
        4
    } else if starts(help, token) {
        1
    } else {
        0
    }
}

fn word_score(title: &str, names: &str, id: &str, help: &str, word: &str) -> u32 {
    stems(word).map(|t| token_score(title, names, id, help, t)).max().unwrap_or(0)
}

/// The first sentence of `help`, for one-line replies.
pub(crate) fn about(help: &str) -> &str {
    match help.find(". ") {
        Some(i) => &help[..=i],
        None => help,
    }
}

/// The commands `query` finds, best first: more matched query words, then more points, then the
/// shorter id, then by id.
pub(crate) fn ranked<'a>(commands: &[&'a Command], query: &str) -> Vec<&'a Command> {
    let lower = query.to_ascii_lowercase();
    let query_words: Vec<&str> = words(&lower).filter(|w| !SMALL.contains(w)).collect();
    let mut scored: Vec<(usize, u32, &'a Command)> = commands
        .iter()
        .filter_map(|c| {
            let id = c.id.to_ascii_lowercase();
            let title = c.title.to_ascii_lowercase();
            let names = other_names(c.id).to_ascii_lowercase();
            let help = c.help.to_ascii_lowercase();
            let (mut matched, mut points) = (0usize, 0u32);
            for w in &query_words {
                let s = word_score(&title, &names, &id, &help, w);
                if s > 0 {
                    matched += 1;
                    points += s;
                }
            }
            (matched > 0).then_some((matched, points, *c))
        })
        .collect();
    scored.sort_by(|(ma, pa, a), (mb, pb, b)| mb.cmp(ma).then(pb.cmp(pa)).then(a.id.len().cmp(&b.id.len())).then(a.id.cmp(b.id)));
    scored.into_iter().map(|(_, _, c)| c).collect()
}
