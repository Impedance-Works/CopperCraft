//! What an import could not keep, gathered so that a hundred alike make one sentence.

/// How many objects one sentence names.
const NAMED: usize = 5;

struct Note {
    text: String,
    of: Vec<String>,
    count: usize,
    /// Files for a fab can be wrong because of it.
    fab: bool,
}

#[derive(Default)]
pub(super) struct Notes(Vec<Note>);

impl Notes {
    fn add(&mut self, text: &str, of: &str, fab: bool) {
        let i = self.0.iter().position(|n| n.text == text).unwrap_or_else(|| {
            self.0.push(Note { text: text.into(), of: vec![], count: 0, fab });
            self.0.len() - 1
        });
        let n = &mut self.0[i];
        n.count += 1;
        n.fab |= fab;
        if n.of.len() < NAMED && !of.is_empty() && !n.of.iter().any(|o| o == of) {
            n.of.push(of.into());
        }
    }

    /// `text` is true of the object `of`.
    pub fn note(&mut self, text: &str, of: &str) {
        self.add(text, of, false);
    }

    /// As [`note`](Self::note), for what a fab would make differently.
    pub fn fab(&mut self, text: &str, of: &str) {
        self.add(text, of, true);
    }

    /// The sentences, each with whether it matters to a fab.
    pub fn sentences(&self, file: &str) -> Vec<(String, bool)> {
        self.0.iter().map(|n| {
            let more = n.count.saturating_sub(n.of.len());
            let of = match (n.of.is_empty(), more) {
                (true, 0 | 1) => String::new(),
                (true, _) => format!(" ({} of them)", n.count),
                (false, 0) => format!(" ({})", n.of.join(", ")),
                (false, _) => format!(" ({} and {more} more)", n.of.join(", ")),
            };
            (format!("{file}: {}{of}", n.text), n.fab)
        }).collect()
    }
}
