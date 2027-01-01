//! Small wording helpers for notes shown in panels and cards.

/// A note as a sentence: trailing full stops removed, the first letter capitalised and one full stop.
pub(super) fn sentence(text: &str) -> String {
    let text = text.trim_end_matches('.');
    let mut letters = text.chars();
    letters.next().map(|first| format!("{}{}.", first.to_uppercase(), letters.as_str())).unwrap_or_default()
}
