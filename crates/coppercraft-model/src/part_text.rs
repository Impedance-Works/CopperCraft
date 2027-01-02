//! A part's designator or comment text set by hand: where it is, which way it reads, and its font
//! and size. Kept as a hidden parameter of the part, and only when something differs from the
//! default, so other files are unchanged.

use crate::geom::Point;
use crate::params::ParamText;
use crate::pcb::{self, TextFont};
use crate::sch::{Component, Justify, LabelPlace};
use serde::{Deserialize, Serialize};

pub const DESIGNATOR_TEXT: &str = "_DesignatorText";
pub const COMMENT_TEXT: &str = "_CommentText";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PartText {
    /// The anchor in the symbol's frame, so the text moves, turns and mirrors with the part.
    /// `None` is Altium's Autoposition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Point>,
    /// Degrees in the symbol's frame (with `at`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub angle: f64,
    #[serde(default, skip_serializing_if = "crate::sch::is_bottom_left")]
    pub justify: Justify,
    /// Autoposition turned on for a part that came with fixed text places (an Altium import).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto: bool,
    /// Text height in nanometres; 0 is the default.
    #[serde(default, skip_serializing_if = "is_default_size")]
    pub size: i64,
    #[serde(default, skip_serializing_if = "TextFont::is_default")]
    pub font: TextFont,
    /// The text keeps its place: it cannot be moved or turned by hand, and tidying leaves it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
}

fn is_zero(a: &f64) -> bool {
    *a == 0.0
}

fn is_default_size(s: &i64) -> bool {
    *s == 0
}

pub fn get(c: &Component, name: &str) -> PartText {
    crate::param(&c.params, name).and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default()
}

/// The font a part's designator or comment is drawn in: the one chosen for it, else the sheet's
/// system font.
pub fn drawn_font(c: &Component, name: &str, system: &TextFont) -> TextFont {
    let chosen = get(c, name).font;
    if !chosen.is_default() {
        return chosen;
    }
    let shown = if name == DESIGNATOR_TEXT { "Designator" } else if name == COMMENT_TEXT { "Comment" } else { name };
    crate::params::shown_font(c, shown, system)
}

pub fn set(c: &mut Component, name: &str, t: &PartText) {
    c.params.retain(|p| !p.name.eq_ignore_ascii_case(name));
    if *t != PartText::default() {
        c.params.push(crate::Param { name: name.into(), value: serde_json::to_string(t).unwrap_or_default() });
    }
}

/// Marks a board part whose designator (or comment) was placed by hand: automatic placement leaves
/// it alone until it is reset.
const BY_HAND: [&str; 2] = ["_DesignatorByHand", "_CommentByHand"];

/// The name in `word`, `.Name` or `'.Name'`; none unless it starts with a letter, so `.5mm`, `...`
/// and `(.GTL)` are words.
fn dot_name(word: &str) -> Option<&str> {
    let w = word.strip_prefix('\'').and_then(|w| w.strip_suffix('\'')).unwrap_or(word);
    w.strip_prefix('.').filter(|n| n.starts_with(char::is_alphabetic))
}

/// The `.Name`s between the spaces and line breaks of board text.
pub fn dot_names(text: &str) -> impl Iterator<Item = &str> {
    text.split_whitespace().filter_map(dot_name)
}

/// Board text as Altium shows it: a `.Name` that is the whole text becomes its value, and in a text
/// with a box (`boxed`) so does each one among other words. Single quotes round a name go with it.
/// Anything else, and a name with no value, is kept as typed.
pub fn fill<'a>(text: &str, boxed: bool, value: impl Fn(&str) -> Option<&'a str>) -> String {
    if let Some(v) = dot_name(text.trim()).and_then(&value) {
        return v.to_string();
    }
    if !boxed {
        return text.to_string();
    }
    let word = |w: &str| dot_name(w.trim_end()).and_then(&value).map_or_else(|| w.to_string(), |v| format!("{v}{}", &w[w.trim_end().len()..]));
    text.split_inclusive(char::is_whitespace).map(word).collect()
}

/// Whether `.name` depends on the day or on the layer plotted, which board text cannot show.
pub fn per_plot(name: &str) -> bool {
    ["Layer_Name", "Legend", "Plot_File_Name", "Print_Date", "Print_Scale", "Print_Time"].iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// A footprint string as Altium converts it ([`fill`]): `.Designator`, `.Comment` (the value when
/// the part has no comment) and any `.Name` the part has a parameter for. In a text with a box
/// (`boxed`) each `.Name` among other words is filled too.
pub fn special_boxed(c: &pcb::Component, text: &str, boxed: bool) -> String {
    fill(text, boxed, |name| {
        if name.eq_ignore_ascii_case("Designator") {
            return Some(&c.designator);
        }
        let value = || name.eq_ignore_ascii_case("Comment").then(|| crate::param(&c.params, "Value")).flatten();
        crate::param(&c.params, name).or_else(value)
    })
}

/// [`special_boxed`] for a text without a box.
pub fn special(c: &pcb::Component, text: &str) -> String {
    special_boxed(c, text, false)
}

/// Which of a board part's own texts `t` is: `Some(false)` its designator, `Some(true)` its
/// comment (the value), `None` any other text of the footprint.
pub fn board_text(c: &pcb::Component, t: &pcb::Text) -> Option<bool> {
    let is = |name| crate::param(&c.params, name).is_some_and(|v| !v.is_empty() && v == t.text);
    if t.text == c.designator || t.text.eq_ignore_ascii_case(".Designator") {
        Some(false)
    } else {
        (t.text.eq_ignore_ascii_case(".Comment") || is("Value") || is("Comment")).then_some(true)
    }
}

/// [`board_text`] for the copy on the silkscreen, the one automatic placement moves and the
/// placed-by-hand mark is about. `None` for a copy on a fab or other layer.
pub fn silk_text(c: &pcb::Component, t: &pcb::Text) -> Option<bool> {
    board_text(c, t).filter(|_| matches!(t.layer, pcb::Layer::TopOverlay | pcb::Layer::BottomOverlay))
}

pub fn by_hand(c: &pcb::Component, comment: bool) -> bool {
    crate::param(&c.params, BY_HAND[usize::from(comment)]).is_some()
}

pub fn set_by_hand(c: &mut pcb::Component, comment: bool, on: bool) {
    let name = BY_HAND[usize::from(comment)];
    c.params.retain(|p| p.name != name);
    if on {
        c.params.push(crate::Param { name: name.into(), value: "true".into() });
    }
}

/// `drawn` (the automatic or imported place) with what was set by hand laid over it.
pub(crate) fn styled(c: &Component, name: &str, drawn: LabelPlace, auto: impl FnOnce() -> Option<LabelPlace>) -> LabelPlace {
    let t = get(c, name);
    let mut l = drawn;
    if t.auto && t.at.is_none() && c.shown.is_some()
        && let Some(a) = auto()
    {
        l = a;
    }
    if t.size > 0 {
        l.size = t.size;
    }
    if let Some(at) = t.at {
        let p = ParamText { name: String::new(), at, size: l.size, angle: t.angle, justify: t.justify, show_name: false, font: None };
        // The words are the label's own; only the place comes from the stored text.
        l = crate::params::text_place(c, &p, l.text.clone());
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each line is what Altium lists for the public boards, or text it leaves alone.
    #[test]
    fn special_strings_of_any_case_name_the_parts_own_texts() {
        let c = pcb::Component {
            id: crate::Id(1), origin: None, designator: "R1".into(), placement: Default::default(),
            footprint: pcb::Footprint { name: String::new(), description: String::new(), items: vec![], bodies: vec![] },
            params: vec![crate::Param { name: "Value".into(), value: "10k".into() }],
            unique_id: String::new(), locked: false, part: String::new(),
        };
        let text = |s: &str| pcb::Text {
            on_baseline: false,
            layer: pcb::Layer::TopOverlay, at: crate::geom::pt(0, 0), text: s.into(), height: 1, width: None,
            stroke: 0, angle: 0.0, mirror: false, font: TextFont::default(), text_box: None,
        };
        assert_eq!(board_text(&c, &text(".designator")), Some(false));
        assert_eq!(silk_text(&c, &text(".DESIGNATOR")), Some(false));
        assert_eq!(board_text(&c, &text(".comment")), Some(true));
        assert_eq!(silk_text(&c, &text(".COMMENT")), Some(true));
    }

    #[test]
    fn names_fill_in_as_altium_shows_them() {
        let params = [("project_title", "DD2090 4CAM FFC"), ("rev", "R7M1E7")].map(|(n, v)| crate::Param { name: n.into(), value: v.into() });
        let shown = |text: &str, boxed| fill(text, boxed, |n| crate::param(&params, n));
        assert_eq!(shown(".project_title  .rev", true), "DD2090 4CAM FFC  R7M1E7");
        assert_eq!(shown(".project_title \r\n.rev", true), "DD2090 4CAM FFC \r\nR7M1E7");
        assert_eq!(shown(".project_title  .rev", false), ".project_title  .rev", "without a box only a name alone counts");
        assert_eq!([shown(".PROJECT_TITLE", false), shown("'.Rev'", false), shown(".Rev\r\n", true)], ["DD2090 4CAM FFC", "R7M1E7", "R7M1E7"].map(String::from));
        assert_eq!(shown("REV .rev .lot 'x'", true), "REV R7M1E7 .lot 'x'");
        for plain in [".5mm", "...", ".", "", "'", "''", "(.GTL)", "a.rev", "It's 1.rev", ". rev"] {
            assert_eq!((shown(plain, true).as_str(), dot_names(plain).count()), (plain, 0));
        }
        assert_eq!(dot_names(".rev\n'.Lot' .5mm").collect::<Vec<_>>(), ["rev", "Lot"]);
        assert!(per_plot("print_date") && !per_plot("rev"));
    }
}
