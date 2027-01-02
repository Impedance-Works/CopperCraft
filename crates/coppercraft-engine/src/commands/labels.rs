//! A part's designator and comment text on their own: place, angle, font and size.

use super::{Len, P};
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::part_text::{self, COMMENT_TEXT, DESIGNATOR_TEXT, PartText};
use coppercraft_model::sch::{self, COMMENT_OFFSET, DESIGNATOR_OFFSET, LabelPlace};
use serde::Deserialize;
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&SCH_LABEL_MOVE, &SCH_LABEL_SET, &SCH_LABELS_TIDY]
}

/// One of a part's two texts: where to find it and how it draws now.
struct Text {
    sheet: usize,
    item: usize,
    comment: bool,
    drawn: LabelPlace,
}

impl Text {
    fn names(&self) -> (&'static str, &'static str) {
        if self.comment { (COMMENT_TEXT, COMMENT_OFFSET) } else { (DESIGNATOR_TEXT, DESIGNATOR_OFFSET) }
    }
}

fn find(s: &Session, designator: &str, unit: Option<u32>, which: Option<&str>) -> Result<Text> {
    let comment = match which {
        None | Some("designator") => false,
        Some("comment" | "value") => true,
        Some(w) => return Err(Error::Refused(format!("`which` is \"designator\" or \"comment\", not \"{w}\""))),
    };
    for (si, sheet) in s.project.sheets.iter().enumerate() {
        for (ii, item) in sheet.items.iter().enumerate() {
            let sch::Kind::Component(c) = &item.kind else { continue };
            if c.designator != designator || unit.is_some_and(|u| u != c.part) {
                continue;
            }
            let (d, k) = sch::LabelRoom::new(sheet).labels(c);
            let drawn = if comment { k } else { Some(d) };
            let what = if comment { "comment (value)" } else { "designator" };
            let drawn = drawn.filter(|l| !l.text.is_empty()).ok_or_else(|| {
                Error::Refused(format!("{designator} shows no {what} text (sch.component.set_param with `visible`: true shows it first)"))
            })?;
            return Ok(Text { sheet: si, item: ii, comment, drawn });
        }
    }
    Err(Error::Refused(format!("no component {designator} on any sheet")))
}

/// One of the `texts` a command takes instead of a single `designator`.
#[derive(Deserialize)]
struct One { designator: String, #[serde(default)] unit: Option<u32>, #[serde(default)] which: Option<String>, #[serde(default)] at: Option<P>, #[serde(default)] rotation: Option<f64> }

/// The texts a command names, each where it is drawn before any of them changes: `texts`, or the
/// one of `designator`.
fn named(s: &Session, designator: Option<String>, unit: Option<u32>, which: Option<String>, texts: Vec<One>) -> Result<Vec<(One, Text)>> {
    let all = match designator {
        Some(designator) if texts.is_empty() => vec![One { designator, unit, which, at: None, rotation: None }],
        None if !texts.is_empty() => texts,
        _ => return Err(Error::Refused("name the text with `designator`, or several with `texts`: [{\"designator\": \"R1\"}, {\"designator\": \"R1\", \"which\": \"comment\"}]".into())),
    };
    all.into_iter().map(|o| find(s, &o.designator, o.unit, o.which.as_deref()).map(|t| (o, t))).collect()
}

/// The answer for one text, or the list for several.
fn answer(mut done: Vec<serde_json::Value>) -> serde_json::Value {
    if done.len() == 1 { done.remove(0) } else { json!({"texts": done}) }
}

fn component<'a>(s: &'a mut Session, t: &Text) -> &'a mut sch::Component {
    match &mut s.project.sheets[t.sheet].items[t.item].kind {
        sch::Kind::Component(c) => c,
        _ => unreachable!("find returns parts"),
    }
}

/// Fix the text at `at`, reading at `angle` degrees on the sheet (Autoposition off).
fn fix(c: &mut sch::Component, t: &Text, style: &mut PartText, at: coppercraft_model::geom::Point, angle: f64) {
    // The anchor as it is before the turn that keeps text upright, then the new angle.
    let (_, anchor) = sch::upright(t.drawn.angle, t.drawn.anchor);
    let p = super::comp_params::to_param_text(c, "", &LabelPlace { at, angle, anchor, ..t.drawn.clone() });
    (style.at, style.angle, style.justify, style.auto) = (Some(p.at), p.angle, p.justify, false);
    let offset = t.names().1;
    c.params.retain(|p| !p.name.eq_ignore_ascii_case(offset));
}

/// Autoposition on: forget the hand-set place.
fn unfix(c: &mut sch::Component, t: &Text, style: &mut PartText) {
    (style.at, style.angle, style.justify, style.auto) = (None, 0.0, Default::default(), c.shown.is_some());
    let offset = t.names().1;
    c.params.retain(|p| !p.name.eq_ignore_ascii_case(offset));
}

/// Refuse to move the Designator or Comment text of `c` when it is locked.
pub(super) fn refuse_text_locked(c: &sch::Component, name: &str) -> Result<()> {
    let comment = name.eq_ignore_ascii_case("comment");
    if !comment && !name.eq_ignore_ascii_case("designator") {
        return Ok(());
    }
    let style = part_text::get(c, if comment { COMMENT_TEXT } else { DESIGNATOR_TEXT });
    refuse_locked(&style, &c.designator, comment)
}

/// A locked text refuses to move or turn.
fn refuse_locked(style: &PartText, designator: &str, comment: bool) -> Result<()> {
    if !style.locked {
        return Ok(());
    }
    let (what, which) = if comment { ("comment", ", \"which\": \"comment\"") } else { ("designator", "") };
    Err(Error::Refused(format!("the {what} text of {designator} is locked; unlock it first with sch.label.set {{\"designator\": \"{designator}\"{which}, \"locked\": false}} (or its lock in Properties)")))
}

/// The sheet angle the text reads at.
fn sheet_angle(c: &sch::Component, t: &Text) -> f64 {
    let style = part_text::get(c, t.names().0);
    style.at.map_or(t.drawn.angle, |_| c.placement.angle(style.angle)).rem_euclid(360.0).round()
}

cmd!(SCH_LABEL_MOVE, "sch.label.move", "Move Designator", "Move a part's designator (or its comment text, with `which`: \"comment\") by dx, dy without moving the part (`unit`: which unit of a multi-unit part, from 1). This turns the text's Autoposition off; `reset: true` turns it on again, putting the text back where it is placed by default. `texts` ([{designator, unit, which}]) instead of `designator` moves several together, as one step.", edits: true,
    example: json!({"designator": "U1", "dx": "100mil", "dy": "200mil"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { designator: Option<String>, #[serde(default)] unit: Option<u32>, #[serde(default)] which: Option<String>, #[serde(default)] texts: Vec<One>, #[serde(default)] dx: Option<Len>, #[serde(default)] dy: Option<Len>, #[serde(default)] reset: bool }
        let a: A = params("sch.label.move", v)?;
        let by = coppercraft_model::geom::pt(a.dx.map_or(0, |l| l.0), a.dy.map_or(0, |l| l.0));
        let mut done = vec![];
        for (one, t) in named(s, a.designator, a.unit, a.which, a.texts)? {
            let c = component(s, &t);
            let mut style = part_text::get(c, t.names().0);
            refuse_locked(&style, &one.designator, t.comment)?;
            if a.reset {
                unfix(c, &t, &mut style);
            } else if by != coppercraft_model::geom::pt(0, 0) {
                let angle = sheet_angle(c, &t);
                fix(c, &t, &mut style, t.drawn.at + by, angle);
            }
            part_text::set(c, t.names().0, &style);
            done.push(json!({"designator": one.designator, "autoposition": style.at.is_none()}));
        }
        Ok(answer(done))
    });

cmd!(SCH_LABEL_SET, "sch.label.set", "Part Text Properties", "Set how a part's designator (or its comment/value text, with `which`: \"comment\") looks on the sheet: `at` [x, y] on the sheet, `rotation` 0, 90, 180 or 270, `font` (\"stroke\" or a TrueType family, with `bold` and `italic`), `size` (text height) and `autoposition`. Setting a place or rotation turns Autoposition off; `autoposition: true` puts the text back by the part. `locked: true` keeps the text where it is: moving, turning and tidying it are refused until `locked: false`. The text still follows the part when it moves, rotates or mirrors. `texts` ([{designator, unit, which, at, rotation}]) instead of `designator` sets several alike, as one step, each at its own `at` and `rotation` when given.", edits: true,
    example: json!({"designator": "U1", "rotation": 90, "size": "80mil", "font": "stroke"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { designator: Option<String>, unit: Option<u32>, which: Option<String>, #[serde(default)] texts: Vec<One>, at: Option<P>, rotation: Option<f64>, font: Option<String>, bold: Option<bool>, italic: Option<bool>, size: Option<Len>, autoposition: Option<bool>, locked: Option<bool> }
        let a: A = params("sch.label.set", v)?;
        let turns: Vec<f64> = a.texts.iter().map(|t| t.rotation).chain([a.rotation]).flatten().collect();
        if a.autoposition == Some(true) && (a.at.is_some() || a.texts.iter().any(|t| t.at.is_some()) || !turns.is_empty()) {
            return Err(Error::Refused("Autoposition chooses the place and rotation: leave out `autoposition`, or `at` and `rotation`".into()));
        }
        if let Some(r) = turns.iter().find(|r| ![0.0, 90.0, 180.0, 270.0].contains(&r.rem_euclid(360.0))) {
            return Err(Error::Refused(format!("rotation is 0, 90, 180 or 270, not {r}")));
        }
        if a.size.is_some_and(|l| l.0 <= 0) {
            return Err(Error::Refused("size is the text height, above 0 (such as \"100mil\")".into()));
        }
        if a.at.is_some() && !a.texts.is_empty() {
            return Err(Error::Refused("several texts cannot share one place: give each of `texts` its own `at`".into()));
        }
        let mut done = vec![];
        for (one, t) in named(s, a.designator, a.unit, a.which, a.texts)? {
            let at = one.at.or(a.at).map(P::pt);
            let rotation = one.rotation.or(a.rotation);
            let c = component(s, &t);
            let mut style = part_text::get(c, t.names().0);
            let font = super::board::font_arg(&style.font.clone().unwrap_or_default(), a.font.as_deref(), a.bold, a.italic)?;
            if a.font.is_some() || a.bold.is_some() || a.italic.is_some() {
                style.font = Some(font);
            }
            if a.locked != Some(false) && (at.is_some() || rotation.is_some() || a.autoposition.is_some()) {
                refuse_locked(&style, &one.designator, t.comment)?;
            }
            if let Some(locked) = a.locked {
                style.locked = locked;
            }
            if let Some(l) = a.size {
                style.size = l.0;
            }
            if a.autoposition == Some(true) {
                unfix(c, &t, &mut style);
            } else if at.is_some() || rotation.is_some() || a.autoposition == Some(false) {
                let angle = rotation.unwrap_or_else(|| sheet_angle(c, &t));
                fix(c, &t, &mut style, at.unwrap_or(t.drawn.at), angle);
            }
            part_text::set(c, t.names().0, &style);
            done.push(json!({"designator": one.designator, "autoposition": style.at.is_none()}));
        }
        Ok(answer(done))
    });

cmd!(SCH_LABELS_TIDY, "sch.labels.tidy", "Tidy Designators", "Move each part's designator and value text to the nearest spot that is clear of other text, part bodies and wires (the default spot first, then above, below and to the sides, nearest first), never further from its own part than from another one, and at most 400 mil away. `sheet` limits it to one sheet and `designators` to some parts. Text placed by hand (Autoposition off) stays put unless `designators` names its part, which turns its Autoposition on again. Text that finds no such spot is listed in `stuck` and left where it is; move the power port or wire in its way.", edits: true,
    example: json!({"sheet": 0}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: Option<usize>, #[serde(default)] designators: Vec<String> }
        let a: A = params("sch.labels.tidy", v)?;
        for d in &a.designators {
            if !s.project.sch_components().any(|(_, c)| &c.designator == d) {
                return Err(Error::Refused(format!("no component {d} on any sheet")));
            }
        }
        let (mut moved, mut stuck) = (vec![], vec![]);
        for si in 0..s.project.sheets.len() {
            if a.sheet.is_some_and(|x| x != si) {
                continue;
            }
            let sheet = &mut s.project.sheets[si];
            let only: Vec<coppercraft_model::Id> = sheet.items.iter().filter(|i| matches!(&i.kind, sch::Kind::Component(c) if !a.designators.is_empty() && a.designators.contains(&c.designator))).map(|i| i.id).collect();
            let all = a.designators.is_empty();
            tidy_sheet(sheet, if all { None } else { Some(&only) }, true, &mut moved, &mut stuck);
        }
        Ok(json!({"moved": moved, "stuck": stuck}))
    });

/// Put the designator and value text of the chosen parts (all, with `None`) where nothing else is.
/// With `reset`, every label starts from its default spot; without, a label that is already clear
/// stays where a person put it. Parts go left to right, each avoiding the ones before it.
pub(crate) fn tidy_sheet(sheet: &mut sch::Sheet, only: Option<&[coppercraft_model::Id]>, reset: bool, moved: &mut Vec<serde_json::Value>, stuck: &mut Vec<serde_json::Value>) {
    let mut order: Vec<usize> = (0..sheet.items.len()).filter(|&i| matches!(&sheet.items[i].kind, sch::Kind::Component(_)) && only.is_none_or(|o| o.contains(&sheet.items[i].id))).collect();
    order.sort_by_key(|&i| match &sheet.items[i].kind { sch::Kind::Component(c) => (c.placement.at.x, -c.placement.at.y), _ => (0, 0) });
    if reset {
        for &i in &order {
            if let sch::Kind::Component(c) = &mut sheet.items[i].kind {
                // Tidying a named part turns its Autoposition back on; the font and size chosen
                // stay. A locked text stays, and one placed by hand when no part is named.
                for (name, offset) in [(DESIGNATOR_TEXT, DESIGNATOR_OFFSET), (COMMENT_TEXT, COMMENT_OFFSET)] {
                    let t = part_text::get(c, name);
                    if !t.locked && (only.is_some() || t.at.is_none()) {
                        c.params.retain(|p| !p.name.eq_ignore_ascii_case(offset));
                        part_text::set(c, name, &PartText { size: t.size, font: t.font, auto: t.auto, ..Default::default() });
                    }
                }
            }
        }
    }
    for &i in &order {
        for (label, name) in [(1u8, DESIGNATOR_OFFSET), (2u8, COMMENT_OFFSET)] {
            let step = 635_000;
            let now = match &sheet.items[i].kind {
                // Autoposition is off: the text is where a person put it.
                sch::Kind::Component(c) if { let t = part_text::get(c, if label == 1 { DESIGNATOR_TEXT } else { COMMENT_TEXT }); t.at.is_some() || t.locked } => continue,
                sch::Kind::Component(c) => sch::label_offset(c, name),
                _ => continue,
            };
            let mut cands = vec![(now.x, now.y), (0, 0)];
            for k in 1..=24i64 {
                for (dx, dy) in [(0, k), (0, -k), (k * 4, 0), (-k * 4, 0), (k * 4, k), (-k * 4, k), (k * 4, -k), (-k * 4, -k)] {
                    cands.push((dx * step, dy * step));
                }
            }
            let id = sheet.items[i].id;
            let mut best = None;
            for (dx, dy) in cands {
                if let sch::Kind::Component(c) = &mut sheet.items[i].kind {
                    c.params.retain(|p| !p.name.eq_ignore_ascii_case(name));
                    if (dx, dy) != (0, 0) {
                        c.params.push(coppercraft_model::Param { name: name.into(), value: format!("{dx},{dy}") });
                    }
                }
                let texts = sch::sheet_texts(sheet);
                let Some(t) = texts.iter().find(|t| t.item == id && t.label == label) else {
                    // This part shows no such text.
                    best = Some((now.x, now.y));
                    break;
                };
                if sch::text_hits(sheet, &texts, t).is_empty() && sch::beside_own_part(sheet, t) {
                    best = Some((dx, dy));
                    break;
                }
            }
            let sch::Kind::Component(c) = &mut sheet.items[i].kind else { continue };
            let what = format!("{} {}", sch::part_designator(c), if label == 1 { "designator" } else { "value" });
            match best {
                Some(o) if o != (now.x, now.y) => moved.push(json!(what)),
                Some(_) => {}
                None => {
                    // Nowhere clear: back to where the label was.
                    c.params.retain(|p| !p.name.eq_ignore_ascii_case(name));
                    if (now.x, now.y) != (0, 0) {
                        c.params.push(coppercraft_model::Param { name: name.into(), value: format!("{},{}", now.x, now.y) });
                    }
                    stuck.push(json!(what));
                }
            }
        }
    }
    // Power-port names: the same search, on the port's own offset.
    let mut ports: Vec<usize> = (0..sheet.items.len()).filter(|&i| matches!(&sheet.items[i].kind, sch::Kind::PowerPort(p) if p.show_net) && only.is_none_or(|o| o.contains(&sheet.items[i].id))).collect();
    ports.sort_by_key(|&i| match &sheet.items[i].kind { sch::Kind::PowerPort(p) => (p.at.x, -p.at.y), _ => (0, 0) });
    for &i in &ports {
        let id = sheet.items[i].id;
        let was = match &sheet.items[i].kind { sch::Kind::PowerPort(p) => p.label, _ => continue };
        let step = 635_000;
        let mut cands = vec![was, coppercraft_model::geom::Point::ZERO];
        for k in 1..=24i64 {
            for (dx, dy) in [(k * 3, 0), (-k * 3, 0), (0, k), (0, -k), (k * 3, k), (-k * 3, k), (k * 3, -k), (-k * 3, -k)] {
                cands.push(coppercraft_model::geom::Point { x: dx * step, y: dy * step });
            }
        }
        let mut best = None;
        for c in cands {
            if let sch::Kind::PowerPort(p) = &mut sheet.items[i].kind {
                p.label = c;
            }
            let texts = sch::sheet_texts(sheet);
            let Some(t) = texts.iter().find(|t| t.item == id && t.label == 3) else { break };
            if sch::text_hits(sheet, &texts, t).is_empty() {
                best = Some(c);
                break;
            }
        }
        let sch::Kind::PowerPort(p) = &mut sheet.items[i].kind else { continue };
        let what = format!("{} port", p.net);
        match best {
            Some(c) if c != was => moved.push(json!(what)),
            Some(_) => {}
            None => {
                p.label = was;
                stuck.push(json!(what));
            }
        }
    }
}

/// The automatic place of the designator or comment of a part with an explicit list, if no text the
/// part shows is there. What was set by hand is left out: it still applies when the text draws.
pub(super) fn automatic_place(room: &sch::LabelRoom, c: &mut sch::Component, name: &str) -> Option<coppercraft_model::params::ParamText> {
    if name != "Designator" && name != "Comment" {
        return None;
    }
    let taken: Vec<_> = {
        let (d, v) = sch::component_labels(c);
        std::iter::once(d).chain(v).chain(coppercraft_model::params::component_params(c).into_iter().map(|(_, l)| l)).filter(|l| !l.text.is_empty()).map(|l| sch::label_rect(&l)).collect()
    };
    let (shown, set) = (c.shown.take(), c.params.clone());
    super::comp_params::placed_by_list(c, name);
    let (d, v) = room.labels(c);
    (c.shown, c.params) = (shown, set);
    let l = if name == "Designator" { Some(d) } else { v }.filter(|l| !l.text.is_empty())?;
    let b = sch::label_rect(&l);
    let free = !taken.iter().any(|o| o.min.x < b.max.x && b.min.x < o.max.x && o.min.y < b.max.y && b.min.y < o.max.y);
    free.then(|| super::comp_params::to_param_text(c, name, &l))
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::sch;
    use serde_json::json;

    #[test]
    fn multi_unit_parts_place_annotate_and_count_once() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        for (i, y) in [(0, 4000), (1, 3000), (2, 2000), (3, 1000)] {
            let r = s.run("sch.place.part", json!({"sheet": 0, "part": "OPAMP-DUAL-SOIC8", "at": [format!("{}mil", 1000 + 2000 * (i % 2)), format!("{y}mil")]})).unwrap();
            assert_eq!(r["unit"], 1 + (i % 2), "units go down in turn: {r}");
        }
        s.run("sch.tools.annotate", json!({})).unwrap();
        let mut names: Vec<(String, u32)> = s.project.sch_components().map(|(_, c)| (coppercraft_model::sch::part_designator(c), c.part)).collect();
        names.sort();
        let names: Vec<&str> = names.iter().map(|n| n.0.as_str()).collect();
        assert_eq!(names, ["U1A", "U1B", "U2A", "U2B"], "annotate keeps the units together");
        // Pin numbers are the package's: U1.7 is unit B's output, U1.1 unit A's.
        let nl = |s: &mut Session| s.run("design.netlist", json!({})).unwrap();
        s.run("sch.connect", json!({"from": "U1.1", "to": "U1.6"})).unwrap();
        let n = nl(&mut s);
        assert!(n["nets"].as_array().unwrap().iter().any(|n| { let p = n["pins"].as_array().unwrap(); p.len() == 2 }), "{n}");
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert_eq!(s.project.boards[0].components.len(), 2, "one footprint per package");
        let v = s.run("sch.erc", json!({})).unwrap().to_string();
        assert!(!v.contains("duplicate_designator"), "{v}");
        s.run("edit.delete", json!({"items": [{"in": "sheet", "sheet": 0, "id": s.project.sheets[0].items.iter().find(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.designator == "U2" && c.part == 2)).unwrap().id.0}]})).unwrap();
        let v = s.run("sch.erc", json!({})).unwrap().to_string();
        assert!(v.contains("missing_unit") && v.contains("U2B"), "{v}");
    }

    #[test]
    fn tidy_clears_overlapping_part_text_and_erc_warns_before() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.erc.set_level", json!({"kind": "overlapping_text", "level": "Warning"})).unwrap();
        // R3 sits close under R1: the automatic text keeps clear of it, but R1's value dragged
        // down lands on R3.
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1", "value": "5.1k"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "850mil"], "designator": "R3", "value": "5.1k"})).unwrap();
        for pin in ["R1.1", "R1.2", "R3.1", "R3.2"] {
            s.run("sch.place.no_erc", json!({"pin": pin})).unwrap();
        }
        let kinds = |s: &mut Session| s.run("sch.erc", json!({})).unwrap().to_string();
        assert!(!kinds(&mut s).contains("overlapping_text"), "{}", kinds(&mut s));
        s.run("sch.label.move", json!({"designator": "R1", "which": "comment", "dy": "-150mil"})).unwrap();
        assert!(kinds(&mut s).contains("overlapping_text"), "{}", kinds(&mut s));
        // Placed by hand, it stays until its part is named.
        s.run("sch.labels.tidy", json!({})).unwrap();
        assert!(kinds(&mut s).contains("overlapping_text"));
        let r = s.run("sch.labels.tidy", json!({"designators": ["R1"]})).unwrap();
        assert!(r["stuck"].as_array().unwrap().is_empty(), "{r}");
        assert!(!kinds(&mut s).contains("overlapping_text"), "{}", kinds(&mut s));
        // Idempotent: a second run moves nothing new and keeps the text clear.
        s.run("sch.labels.tidy", json!({})).unwrap();
        assert!(!kinds(&mut s).contains("overlapping_text"));
        assert!(s.run("sch.labels.tidy", json!({"designators": ["R9"]})).is_err());
    }

    /// With wires all over the sheet around R1, the only clear spots are far away, beside another
    /// part: the text stays with its own part and is listed as stuck (#809).
    #[test]
    fn tidy_never_moves_a_name_away_to_another_part() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        for (d, x) in [("R1", "3000mil"), ("R2", "5000mil")] {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, "3000mil"], "designator": d, "value": "5.1k"})).unwrap();
        }
        for y in (2000..=4000).step_by(25) {
            s.run("sch.place.wire", json!({"sheet": 0, "points": [["1500mil", format!("{y}mil")], ["4500mil", format!("{y}mil")]]})).unwrap();
        }
        let rect = |s: &Session| {
            let sheet = &s.project.sheets[0];
            let c = s.project.sch_components().find(|(_, c)| c.designator == "R1").unwrap().1;
            (sch::label_rect(&sch::component_labels_in(sheet, c).0), sch::component_extent(c))
        };
        let r = s.run("sch.labels.tidy", json!({})).unwrap();
        assert!(r["stuck"].to_string().contains("R1 designator"), "{r}");
        let (text, part) = rect(&s);
        assert!(text.intersects(&part.inflate(400 * 25_400)), "{text:?} {part:?}");
    }

    #[test]
    fn a_locked_part_text_stays_put() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1", "value": "5.1k"})).unwrap();
        s.run("sch.label.move", json!({"designator": "R1", "which": "comment", "dx": "300mil"})).unwrap();
        s.run("sch.label.set", json!({"designator": "R1", "which": "comment", "locked": true})).unwrap();
        let text = |s: &Session| s.project.sch_components().map(|(_, c)| coppercraft_model::part_text::get(c, coppercraft_model::part_text::COMMENT_TEXT)).next().unwrap();
        let before = text(&s);
        assert!(before.locked && before.at.is_some());
        for (cmd, p) in [
            ("sch.label.move", json!({"designator": "R1", "which": "comment", "dx": "100mil"})),
            ("sch.label.move", json!({"designator": "R1", "which": "comment", "reset": true})),
            ("sch.label.set", json!({"designator": "R1", "which": "comment", "rotation": 90})),
            ("sch.label.set", json!({"designator": "R1", "which": "comment", "autoposition": true})),
            ("sch.component.set_param", json!({"designator": "R1", "name": "Comment", "by": ["100mil", 0]})),
        ] {
            let e = s.run(cmd, p).unwrap_err().to_string();
            assert!(e.contains("comment text of R1 is locked") && e.contains("\"locked\": false"), "{cmd}: {e}");
        }
        s.run("sch.labels.tidy", json!({"sheet": 0})).unwrap();
        assert_eq!(text(&s), before, "tidy leaves a locked text");
        // The designator is not locked, and the size of a locked text may still change.
        s.run("sch.label.move", json!({"designator": "R1", "dx": "100mil"})).unwrap();
        s.run("sch.label.set", json!({"designator": "R1", "which": "comment", "size": "80mil"})).unwrap();
        s.run("sch.label.set", json!({"designator": "R1", "which": "comment", "locked": false})).unwrap();
        s.run("sch.label.move", json!({"designator": "R1", "which": "comment", "dx": "100mil"})).unwrap();
    }

    #[test]
    fn a_text_moves_in_the_step_that_locks_or_unlocks_it() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1", "value": "5.1k"})).unwrap();
        let comment = |s: &Session| s.project.sch_components().map(|(_, c)| coppercraft_model::part_text::get(c, coppercraft_model::part_text::COMMENT_TEXT)).next().unwrap();
        s.run("sch.label.set", json!({"designator": "R1", "which": "comment", "rotation": 90, "locked": true})).unwrap();
        assert!(comment(&s).locked && comment(&s).at.is_some());
        let e = s.run("sch.label.set", json!({"designator": "R1", "which": "comment", "rotation": 180})).unwrap_err().to_string();
        assert!(e.contains("locked"), "{e}");
        s.run("sch.label.set", json!({"designator": "R1", "which": "comment", "autoposition": true, "locked": false})).unwrap();
        assert!(!comment(&s).locked && comment(&s).at.is_none());
    }

    #[test]
    fn several_texts_move_and_change_as_one_step() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1", "value": "5.1k"})).unwrap();
        let drawn = |s: &Session| {
            let sheet = &s.project.sheets[0];
            let (d, k) = sch::component_labels_in(sheet, s.project.sch_components().next().unwrap().1);
            [d, k.unwrap()]
        };
        let texts = json!([{"designator": "R1"}, {"designator": "R1", "which": "comment"}]);
        let before = drawn(&s);
        s.run("sch.label.move", json!({"texts": texts, "dx": "300mil", "dy": "-200mil"})).unwrap();
        let by = coppercraft_model::geom::pt(300 * 25_400, -200 * 25_400);
        assert_eq!(drawn(&s).map(|l| l.at), before.each_ref().map(|l| l.at + by), "both go the same way");
        s.run("sch.label.set", json!({"texts": texts, "size": "80mil"})).unwrap();
        assert_eq!(drawn(&s).map(|l| l.size), [80 * 25_400; 2]);
        s.run("edit.undo", json!({})).unwrap();
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(drawn(&s), before, "one undo each");
        // One that cannot move keeps the other in its place.
        s.run("sch.label.set", json!({"designator": "R1", "which": "comment", "locked": true})).unwrap();
        s.run("sch.label.move", json!({"texts": texts, "dx": "300mil"})).unwrap_err();
        assert_eq!(drawn(&s), before);
        for p in [json!({"dx": 1}), json!({"designator": "R1", "texts": texts}), json!({"texts": texts, "at": [0, 0]})] {
            let e = s.run("sch.label.set", p).unwrap_err().to_string();
            assert!(e.contains("`texts`") || e.contains("dx"), "{e}");
        }
        s.run("sch.label.set", json!({"texts": [{"designator": "R1", "rotation": 45}]})).unwrap_err();
        s.run("sch.label.set", json!({"texts": [{"designator": "R1", "at": [0, 0]}], "autoposition": true})).unwrap_err();
    }

    #[test]
    fn tidy_moves_power_port_names_off_wires() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.place.power_port", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "net": "VBUS", "angle": 90})).unwrap();
        s.run("sch.erc.set_level", json!({"kind": "overlapping_text", "level": "Warning"})).unwrap();
        // A wire running through where the name is drawn.
        s.run("sch.place.wire", json!({"sheet": 0, "points": [["600mil", "1150mil"], ["1400mil", "1150mil"]]})).unwrap();
        assert!(s.run("sch.erc", json!({})).unwrap().to_string().contains("overlapping_text"));
        let r = s.run("sch.labels.tidy", json!({})).unwrap();
        assert!(r["moved"].to_string().contains("VBUS port") && r["stuck"].as_array().unwrap().is_empty(), "{r}");
        assert!(!s.run("sch.erc", json!({})).unwrap().to_string().contains("overlapping_text"));
        let sch::Kind::PowerPort(p) = &s.project.sheets[0].items.iter().find(|i| matches!(i.kind, sch::Kind::PowerPort(_))).unwrap().kind else { unreachable!() };
        assert_ne!(p.label, coppercraft_model::geom::Point::ZERO);
    }
}
