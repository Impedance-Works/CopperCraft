//! Component parameters as Altium shows them on a sheet: each visible parameter is its own text,
//! placed, sized and justified on its own, showing its value (and its name when asked). A
//! comment of `=Value` shows the Value parameter; the same `=Name` indirection works in text.

use crate::pcb::TextFont;
use crate::sch::{Component, Justify, LabelPlace, justify_anchor, part_designator, upright};
use crate::{Param, param};
use coppercraft_geom::Point;
use serde::{Deserialize, Serialize};

/// One visible parameter of a part (Altium's parameter object with IsHidden off). `name` is a
/// parameter of the part, or `Designator` or `Comment`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParamText {
    pub name: String,
    /// The text's anchor in the symbol's frame: it moves and turns with the part.
    pub at: Point,
    pub size: i64,
    /// Degrees in the symbol's frame; drawn upright whatever way the part turns.
    #[serde(default)]
    pub angle: f64,
    #[serde(default)]
    pub justify: Justify,
    /// Draw `Name: value` rather than the value alone (Altium's name visibility).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_name: bool,
    /// The font of its text; `None` is the sheet's system font.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<TextFont>,
}

/// Names a part answers without a parameter of that name.
pub const BUILT_IN: [&str; 4] = ["Designator", "Comment", "Description", "LibReference"];

/// The value a part shows for `name`: a parameter, or Designator, Comment, Description or
/// LibReference. `=Other` in a parameter's value is followed one step. None when there is none.
pub fn value_of(c: &Component, name: &str) -> Option<String> {
    match name.to_ascii_lowercase().as_str() {
        "designator" => Some(part_designator(c)),
        "comment" => comment(c),
        "description" if param(&c.params, name).is_none() => Some(c.description.clone()),
        "libreference" if param(&c.params, name).is_none() => Some(c.lib_ref.clone()),
        _ => param(&c.params, name).map(|v| indirect(c, &c.params, v)),
    }
}

/// The part's comment: its Comment parameter with `=Name` followed (`=Value` shows the value),
/// else its Value. None when it has neither.
pub fn comment(c: &Component) -> Option<String> {
    comment_with_params(c, &c.params)
}

/// Resolve the comment using an effective parameter set, such as one with variant overrides.
pub fn comment_with_params(c: &Component, params: &[Param]) -> Option<String> {
    match param(params, "Comment") {
        Some(v) => Some(indirect(c, params, v)),
        None => param(params, "Value").map(str::to_string),
    }
}

/// `=Name` becomes that parameter's value (`*` when the part has none, as Altium shows it);
/// anything else is itself.
fn indirect(c: &Component, params: &[Param], v: &str) -> String {
    let Some(n) = reference_name(v) else { return v.to_string() };
    if n.eq_ignore_ascii_case("comment") {
        return "*".into();
    }
    match n.to_ascii_lowercase().as_str() {
        "designator" => part_designator(c),
        "description" => c.description.clone(),
        "libreference" => c.lib_ref.clone(),
        _ => param(params, n).map_or_else(|| "*".into(), str::to_string),
    }
}

/// Give a board part its schematic part's parameters, as Update PCB does (ones set only on the
/// board stay); returns how many changed.
pub fn follow(sheet: &[Param], board: &mut Vec<Param>) -> usize {
    let mut changed = 0;
    for p in sheet.iter().filter(|p| !p.name.starts_with('_')) {
        match board.iter_mut().find(|q| q.name.eq_ignore_ascii_case(&p.name)) {
            Some(q) if q.value == p.value => continue,
            Some(q) => q.value = p.value.clone(),
            None => board.push(p.clone()),
        }
        changed += 1;
    }
    changed
}

/// The parameter name in an indirect value, when the full value is a reference.
pub fn reference_name(value: &str) -> Option<&str> {
    value.strip_prefix('=').map(str::trim).filter(|name| !name.is_empty() && !name.contains(' '))
}

/// Special strings in free text: a text that is `=Name` shows the parameter `Name` of the first
/// scope that has it (the sheet, then the project), or `*`. Other text is itself.
pub fn special(text: &str, scopes: &[&[Param]]) -> String {
    let Some(n) = reference_name(text) else { return text.to_string() };
    // Altium stores `*` for the fields it fills in when it prints, so that is not a value.
    scopes.iter().find_map(|s| s.iter().find(|p| p.name.eq_ignore_ascii_case(n) && p.value != "*")).map(|p| p.value.clone()).or_else(|| live(n)).unwrap_or_else(|| "*".into())
}

/// The parameters a sheet's text can show besides its own: the project's, then the document and
/// project names Altium fills in for `=DocumentName` and `=ProjectName`.
pub fn project_scope(project: &crate::Project, sheet: &crate::sch::Sheet) -> Vec<Param> {
    let mut out = project.params.clone();
    let project_name = if project.name.is_empty() { String::new() } else { format!("{}.PrjPcb", project.name) };
    for (name, value) in [("DocumentName", sheet.file.as_str()), ("ProjectName", project_name.as_str())] {
        if !value.is_empty() && !out.iter().any(|p| p.name.eq_ignore_ascii_case(name) && p.value != "*") {
            out.push(Param { name: name.into(), value: value.into() });
        }
    }
    out
}

/// The special strings Altium fills in when it prints: `CurrentDate` and `CurrentTime`, where this
/// computer is.
pub fn live(name: &str) -> Option<String> {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    at(name, secs, &jiff::tz::TimeZone::system())
}

/// [`live`] at Unix time `secs` in `zone`.
fn at(name: &str, secs: i64, zone: &jiff::tz::TimeZone) -> Option<String> {
    let secs = secs + jiff::Timestamp::from_second(secs).map_or(0, |t| i64::from(zone.to_offset(t).seconds()));
    match name.to_ascii_lowercase().as_str() {
        "currentdate" => Some(crate::frame::date_of(secs)),
        "currenttime" => Some(format!("{:02}:{:02}:{:02}", secs.rem_euclid(86400) / 3600, secs.rem_euclid(3600) / 60, secs.rem_euclid(60))),
        _ => None,
    }
}

/// The font a shown parameter text draws in: its own, else `system` (the sheet's system font).
pub fn param_font(t: &ParamText, system: &TextFont) -> TextFont {
    t.font.clone().unwrap_or_else(|| system.clone())
}

/// The font parameter `name` of `c` draws in when it is shown: its own, else `system`.
pub fn shown_font(c: &Component, name: &str, system: &TextFont) -> TextFont {
    c.shown.iter().flatten().find(|t| t.name.eq_ignore_ascii_case(name)).map(|t| param_font(t, system)).unwrap_or_else(|| system.clone())
}

/// Where a visible parameter draws, or None when the part has no such parameter or it is empty.
pub fn shown_label(c: &Component, t: &ParamText) -> Option<LabelPlace> {
    let value = value_of(c, &t.name)?;
    if value.is_empty() {
        return None;
    }
    let text = if t.show_name { format!("{}: {value}", t.name) } else { value };
    Some(text_place(c, t, text))
}

/// Where `text` draws when it is placed as `t` says.
pub(crate) fn text_place(c: &Component, t: &ParamText, text: String) -> LabelPlace {
    let turned = c.placement.angle(t.angle);
    let (angle, anchor) = upright(turned, justify_anchor(t.justify));
    let flipped = (turned.rem_euclid(360.0) - 180.0).abs() < 1.0;
    LabelPlace { text, at: c.placement.apply(t.at), anchor, size: if t.size > 0 { t.size } else { crate::sch_look::TEXT_H }, angle, flipped }
}

/// The visible parameters a part draws besides its designator and comment, by name.
pub fn component_params(c: &Component) -> Vec<(String, LabelPlace)> {
    let Some(shown) = &c.shown else { return vec![] };
    shown
        .iter()
        .filter(|t| !t.name.eq_ignore_ascii_case("designator") && !t.name.eq_ignore_ascii_case("comment"))
        .filter_map(|t| shown_label(c, t).map(|l| (t.name.clone(), l)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sch::{Component, Symbol};
    use coppercraft_geom::{Placement, pt};

    #[test]
    fn print_time_is_the_zones_own() {
        let zone = jiff::tz::TimeZone::fixed(jiff::tz::offset(10));
        // 2026-12-24 20:00:00 UTC is Christmas morning ten hours east.
        let secs = 1_798_156_800 - 4 * 3600;
        assert_eq!(at("CurrentTime", secs, &zone).as_deref(), Some("06:00:00"));
        assert_eq!(at("CurrentDate", secs, &zone).as_deref(), Some("2026-12-25"));
    }

    fn part(params: &[(&str, &str)]) -> Component {
        Component {
            designator: "R1".into(),
            part: 1,
            part_count: 1,
            placement: Placement { at: pt(1_000_000, 2_000_000), rotation: 0.0, mirror: false },
            symbol: Symbol::default(),
            lib_ref: "RES".into(),
            description: "Resistor".into(),
            params: params.iter().map(|(n, v)| Param { name: (*n).into(), value: (*v).into() }).collect(),
            footprints: vec![],
            unique_id: String::new(),
            shown: None, attrs: Default::default(),
        }
    }

    #[test]
    fn comment_follows_equals_names() {
        assert_eq!(comment(&part(&[("Value", "10k")])).as_deref(), Some("10k"));
        assert_eq!(comment(&part(&[("Comment", "=Value"), ("Value", "4k7")])).as_deref(), Some("4k7"));
        assert_eq!(comment(&part(&[("Comment", "=Tolerance")])).as_deref(), Some("*"));
        assert_eq!(comment(&part(&[("Comment", "=Comment")])).as_deref(), Some("*"), "no loop");
        assert_eq!(comment(&part(&[("Comment", "= not a name")])).as_deref(), Some("= not a name"));
        assert_eq!(value_of(&part(&[]), "Designator").as_deref(), Some("R1"));
        assert_eq!(value_of(&part(&[]), "Description").as_deref(), Some("Resistor"));
        assert_eq!(value_of(&part(&[]), "MPN"), None);
        assert_eq!(special("=Revision", &[&[], &[Param { name: "Revision".into(), value: "B".into() }]]), "B");
        assert_eq!(special("=Nope", &[&[]]), "*");
    }

    #[test]
    fn shown_parameters_draw_with_the_part() {
        let mut c = part(&[("Value", "10k"), ("Tolerance", "1%")]);
        let t = |name: &str, show_name| ParamText { name: name.into(), at: pt(0, -1_000_000), size: 0, angle: 0.0, justify: Justify::BottomLeft, show_name, font: None };
        c.shown = Some(vec![t("Designator", false), t("Tolerance", true), t("MPN", false)]);
        let p = component_params(&c);
        assert_eq!(p.len(), 1, "a parameter the part lacks draws nothing");
        assert_eq!((p[0].1.text.as_str(), p[0].1.at), ("Tolerance: 1%", pt(1_000_000, 1_000_000)));
        c.placement.rotation = 90.0;
        assert_eq!(component_params(&c)[0].1.at, pt(2_000_000, 2_000_000), "turns with the part");
        c.placement.rotation = 180.0;
        assert!(component_params(&c)[0].1.flipped, "Altium prints it upside down");
        c.placement.rotation = 90.0;
        let (d, v) = crate::sch::component_labels(&c);
        assert_eq!(d.text, "R1");
        assert!(v.is_none(), "the comment is hidden: it is not in the list");
    }
}
