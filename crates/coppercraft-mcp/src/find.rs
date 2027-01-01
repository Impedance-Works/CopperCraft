//! How `find_commands` ranks commands: words of the id, title, other names and help.

use coppercraft_engine::Command;

/// Other words a command is found by, `command = words` a line.
const NAMES: &str = include_str!("../../../apps/coppercraft/ui/search_names.txt");

const SMALL: &[&str] = &["a", "an", "the", "to", "of", "in", "on", "my", "for", "and", "all", "with", "how", "do", "i"];
const ENDINGS: &[&str] = &["ally", "ing", "es", "s"];

/// Words a request can have between those of a [`NOT_DONE`] phrase. Not "of" or "on": "layer order
/// of the board" is not an order for a board.
const FILLER: &[&str] = &["a", "an", "the", "my", "all", "some"];

/// Requests for what CopperCraft does not do: the phrases that make one, what to say,
/// and the nearest commands, best first.
const NOT_DONE: &[(&[&str], &str, &[&str])] = &[
    (&["autoroute", "autorouter", "auto route", "auto router", "route automatically", "route board automatically", "route pcb automatically", "route everything"],
        "CopperCraft has no autorouter. pcb.route routes one connection at a time, pad to pad, around or shoving other copper; run it for each unrouted connection that pcb.drc lists.",
        &["pcb.route", "pcb.fanout", "pcb.drc"]),
    (&["autoplace", "auto place", "place automatically", "place components automatically", "place parts automatically", "automatic placement"],
        "CopperCraft does not work out the best place for each part. pcb.arrange.by_sheet and pcb.arrange.within_rectangle set parts down in groups to start from; move them from there with edit.move.",
        &["pcb.arrange.by_sheet", "pcb.arrange.within_rectangle", "edit.move"]),
    (&["order board", "order pcb", "order boards", "order pcbs", "buy board", "buy pcb"],
        "CopperCraft does not order boards or send anything to a manufacturer. Run design.check, then write the files to upload: export.gerbers, or project.add_template with a fab's export set and outjob.run.",
        &["design.check", "export.gerbers", "project.add_template", "outjob.run"]),
    (&["simulate", "simulation", "spice"],
        "CopperCraft has no circuit simulator. sch.erc checks the schematic's connections, not what the circuit does.",
        &["sch.erc"]),
];

fn not_done(query: &str) -> Option<(&'static str, &'static [&'static str])> {
    let said: Vec<&str> = words(query).filter(|w| !FILLER.contains(w)).collect();
    let asked = |phrase: &&str| {
        let phrase: Vec<&str> = words(phrase).collect();
        said.windows(phrase.len()).any(|w| w == phrase.as_slice())
    };
    NOT_DONE.iter().find(|(phrases, _, _)| phrases.iter().any(asked)).map(|(_, note, near)| (*note, *near))
}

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
/// project's own, then the shorter id, then by id. For something CopperCraft does not do, also what to say about it.
pub(crate) fn ranked<'a>(commands: &[&'a Command], query: &str) -> (Vec<&'a Command>, Option<&'static str>) {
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
    // Of two as good, the one for the whole project comes before the one for a part of it.
    let part = |c: &Command| !c.id.starts_with("project.");
    scored.sort_by(|(ma, pa, a), (mb, pb, b)| mb.cmp(ma).then(pb.cmp(pa)).then(part(a).cmp(&part(b))).then(a.id.len().cmp(&b.id.len())).then(a.id.cmp(b.id)));
    let mut found: Vec<&'a Command> = scored.into_iter().map(|(_, _, c)| c).collect();
    let Some((note, near)) = not_done(&lower) else { return (found, None) };
    // The nearest things we do have come first, whatever the words of the query matched.
    let first: Vec<&'a Command> = near.iter().filter_map(|id| commands.iter().copied().find(|c| c.id == *id)).collect();
    found.retain(|c| !near.contains(&c.id));
    (first.into_iter().chain(found).collect(), Some(note))
}
