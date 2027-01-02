//! Component parameters as Altium has them: add, change, rename and remove a part's parameters,
//! and show or hide each one on the sheet as its own text (placed, sized, justified, with or
//! without its name). Place > Parameter puts a free parameter on a sheet.

use super::sheets::{canonical, set_param};
use super::{Len, P, push_sch, sheet_mut};
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::geom::Point;
use coppercraft_model::params::ParamText;
use coppercraft_model::sch::{self, Justify, LabelPlace};
use coppercraft_model::sch_look::TEXT_H;
use serde::Deserialize;
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&SCH_COMPONENT_SET_PARAM, &SCH_COMPONENT_SET_PIN, &SCH_COMPONENT_REMOVE_PARAM, &SCH_PLACE_PARAMETER, &SCH_PARAMS_ADD_COLUMN, &SCH_PARAMS_REMOVE_COLUMN, &SCH_PARAMS_RENAME_COLUMN]
}

/// The sheet and item index of the part named by `sheet` and `id`, or by `designator`.
pub(super) fn find(s: &Session, sheet: Option<usize>, id: Option<u64>, designator: Option<&str>) -> Result<(usize, usize)> {
    for (si, sh) in s.project.sheets.iter().enumerate() {
        if sheet.is_some_and(|x| x != si) {
            continue;
        }
        for (ii, it) in sh.items.iter().enumerate() {
            let sch::Kind::Component(c) = &it.kind else { continue };
            if id.is_some_and(|x| x == it.id.0) || (id.is_none() && designator.is_some_and(|d| d.eq_ignore_ascii_case(&c.designator) || d.eq_ignore_ascii_case(&sch::part_designator(c)))) {
                return Ok((si, ii));
            }
        }
    }
    Err(Error::Refused(match (id, designator) {
        (Some(i), _) => format!("no part {i} on sheet {} (give the part's `sheet` and `id`, or its `designator`)", sheet.unwrap_or(0)),
        (None, Some(d)) => format!("no part {d} on the schematics (check the designator, or annotate first)"),
        (None, None) => "name the part: `sheet` and `id`, or `designator`".into(),
    }))
}

/// The justification whose anchor (0 to 1 across and up the text) is nearest `anchor`.
pub(super) fn justify_of(anchor: (f64, f64)) -> Justify {
    let col = if anchor.0 < 0.25 { 0 } else if anchor.0 > 0.75 { 2 } else { 1 };
    let row = if anchor.1 < 0.25 { 0 } else if anchor.1 > 0.75 { 2 } else { 1 };
    [[Justify::BottomLeft, Justify::BottomCentre, Justify::BottomRight], [Justify::MiddleLeft, Justify::MiddleCentre, Justify::MiddleRight], [Justify::TopLeft, Justify::TopCentre, Justify::TopRight]][row][col]
}

/// A text drawn at `l` (sheet frame, upright) as a parameter text of `c` (symbol frame).
pub(super) fn to_param_text(c: &sch::Component, name: &str, l: &LabelPlace) -> ParamText {
    // The symbol-frame angle that the placement turns to the label's sheet angle.
    let angle = if c.placement.mirror { 180.0 - (l.angle - c.placement.rotation) } else { l.angle - c.placement.rotation };
    ParamText { name: name.into(), at: c.placement.unapply(l.at), size: l.size, angle: angle.rem_euclid(360.0), justify: justify_of(l.anchor), show_name: false, font: None }
}

/// Turn a part with automatic labels into one with an explicit list, keeping where they draw.
/// `hiding` is the text about to be hidden: its place set by hand waits until it is shown again.
fn make_explicit(c: &mut sch::Component, drawn: (sch::LabelPlace, Option<sch::LabelPlace>), hiding: Option<&str>) {
    if c.shown.is_some() {
        return;
    }
    let (d, v) = drawn;
    let mut list = vec![];
    if !d.text.is_empty() {
        list.push(to_param_text(c, "Designator", &d));
    }
    if let Some(v) = v {
        list.push(to_param_text(c, "Comment", &v));
    }
    c.shown = Some(list);
    for name in ["Designator", "Comment"] {
        if hiding.is_none_or(|h| !h.eq_ignore_ascii_case(name)) {
            placed_by_list(c, name);
        }
    }
}

/// The place and size of built-in text `name` are in the shown list now: drop what was set by
/// hand, which would win over it, and the dragged offset. A chosen font stays, and so does a lock.
pub(super) fn placed_by_list(c: &mut sch::Component, name: &str) {
    use coppercraft_model::part_text::{self, PartText};
    let (key, offset) = if name == "Designator" { (part_text::DESIGNATOR_TEXT, sch::DESIGNATOR_OFFSET) } else { (part_text::COMMENT_TEXT, sch::COMMENT_OFFSET) };
    let PartText { font, locked, .. } = part_text::get(c, key);
    part_text::set(c, key, &PartText { font, locked, ..Default::default() });
    c.params.retain(|p| !p.name.eq_ignore_ascii_case(offset));
}

/// Where a newly shown parameter goes: under the part's lowest text, left aligned, or when that
/// lands on a wire, another part or a text, above its highest text, then right, then left of it.
fn next_place(room: &sch::LabelRoom, c: &sch::Component, name: &str) -> ParamText {
    let r = sch::component_extent(c);
    let (d, v) = sch::component_labels(c);
    let own: Vec<coppercraft_model::geom::Rect> = std::iter::once((coppercraft_model::part_text::DESIGNATOR_TEXT.to_string(), d))
        .chain(v.map(|l| (coppercraft_model::part_text::COMMENT_TEXT.to_string(), l)))
        .chain(coppercraft_model::params::component_params(c))
        .filter(|(_, l)| !l.text.is_empty())
        .map(|(name, l)| {
            let font = if name == coppercraft_model::part_text::DESIGNATOR_TEXT || name == coppercraft_model::part_text::COMMENT_TEXT {
                coppercraft_model::part_text::drawn_font(c, &name, &Default::default())
            } else {
                coppercraft_model::params::shown_font(c, &name, &Default::default())
            };
            sch::label_rect_font(&font, &l)
        }).collect();
    let low = own.iter().map(|b| b.min.y - 300_000).fold(r.min.y - 600_000, i64::min);
    let high = own.iter().map(|b| b.max.y + 300_000).fold(r.max.y + 600_000, i64::max);
    let right = own.iter().map(|b| b.max.x).fold(r.max.x, i64::max) + 600_000;
    let left = own.iter().map(|b| b.min.x).fold(r.min.x, i64::min) - 600_000;
    let text = coppercraft_model::param(&c.params, name).filter(|v| !v.is_empty()).unwrap_or(name).to_string();
    let at = |x, y, anchor| LabelPlace { text: text.clone(), at: Point { x, y }, anchor, size: TEXT_H, angle: 0.0, flipped: false };
    let tries = [at(r.min.x, low, (0.0, 1.0)), at(r.min.x, high, (0.0, 0.0)), at(right, r.max.y, (0.0, 1.0)), at(left, r.max.y, (1.0, 1.0))];
    let fits = |l: &LabelPlace| {
        // With a margin: the drawn font runs a little wider than the estimate.
        let b = sch::label_rect(l);
        room.clear(c, b.inflate(250_000)) && !own.iter().any(|o| o.min.x < b.max.x && b.min.x < o.max.x && o.min.y < b.max.y && b.min.y < o.max.y)
    };
    let l = tries.iter().find(|l| fits(l)).unwrap_or(&tries[0]);
    to_param_text(c, name, l)
}

/// The item, copied now if undo still shares it. A [`sch::LabelRoom`] knows a part by its address,
/// so a part that will change is copied before the room is built, or its own text is in its way.
pub(super) fn owned(item: &mut coppercraft_model::Shared<sch::Item>) -> &mut sch::Item {
    item
}

/// Show or hide parameter text `name` on `c`, turning automatic labels into an explicit list and
/// placing a newly shown text clear of other objects; the designator and comment go back to their
/// own place when it is free. `drawn` is where its automatic labels draw.
pub(super) fn set_visible(room: &sch::LabelRoom, c: &mut sch::Component, drawn: (sch::LabelPlace, Option<sch::LabelPlace>), name: &str, visible: bool) {
    make_explicit(c, drawn, (!visible).then_some(name));
    if !visible {
        if let Some(l) = &mut c.shown {
            l.retain(|t| !t.name.eq_ignore_ascii_case(name));
        }
        return;
    }
    if c.shown.as_ref().is_some_and(|l| l.iter().any(|t| t.name.eq_ignore_ascii_case(name))) {
        return;
    }
    let t = super::labels::automatic_place(room, c, name).unwrap_or_else(|| next_place(room, c, name));
    if let Some(l) = &mut c.shown {
        l.push(t);
    }
}

const BUILT_IN_HELP: &str = "Designator, Comment, Description and LibReference";

/// Rename parameter `old` of `c` to `new`, with its text on the sheet. False when `c` has no `old`.
fn rename_param(c: &mut sch::Component, old: &str, new: &str) -> Result<bool> {
    use coppercraft_model::{Param, param, params::reference_name};

    let Some(index) = c.params.iter().position(|p| p.name.eq_ignore_ascii_case(old)) else {
        return Ok(false);
    };
    let refers_to_old = |value: &str| reference_name(value).is_some_and(|name| name.eq_ignore_ascii_case(old));
    let implicit_comment = old.eq_ignore_ascii_case("Value") && param(&c.params, "Comment").is_none();
    let reference = format!("={new}");
    if reference_name(&reference).is_none() && (implicit_comment || c.params.iter().any(|p| refers_to_old(&p.value))) {
        return Err(Error::Refused(format!("cannot rename `{old}` to `{new}` because parameter references require a name without spaces")));
    }
    c.params[index].name = new.to_string();
    for p in c.params.iter_mut().filter(|p| refers_to_old(&p.value)) {
        p.value.clone_from(&reference);
    }
    if implicit_comment && !new.eq_ignore_ascii_case("Value") {
        c.params.push(Param { name: "Comment".into(), value: reference });
    }
    for t in c.shown.iter_mut().flatten().filter(|t| t.name.eq_ignore_ascii_case(old)) {
        t.name = new.to_string();
    }
    Ok(true)
}

/// A column the Parameter Manager may remove or rename: not empty, internal or built in.
fn own_column(name: &str, what: &str) -> Result<()> {
    if name.is_empty() || name.starts_with('_') || coppercraft_model::params::BUILT_IN.iter().any(|b| b.eq_ignore_ascii_case(name)) {
        return Err(Error::Refused(format!("`{name}` cannot be {what}: {BUILT_IN_HELP} are built in (hide them with sch.component.set_param {{visible: false}}) and _ names are internal")));
    }
    Ok(())
}

/// The parts `designators` names: none, or a non-empty list of parts that are on the schematics.
pub(super) fn check_designators(s: &Session, ds: Option<&[String]>) -> Result<()> {
    let Some(ds) = ds else { return Ok(()) };
    if ds.is_empty() {
        return Err(Error::Refused("`designators` is empty: no designators were given; list the parts to change, such as [\"R1\", \"C3\"]".into()));
    }
    if let Some(d) = ds.iter().find(|d| !s.project.sheets.iter().flat_map(|sh| &sh.items).any(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator.eq_ignore_ascii_case(d)))) {
        let d = d.as_str();
        return Err(super::channels::no_component(&s.project, d, &format!("no component {d} in the schematic (check the designator, or annotate first)")));
    }
    Ok(())
}

cmd!(SCH_COMPONENT_SET_PARAM, "sch.component.set_param", "Set Component Parameter", "Add or change a parameter of a schematic part, as the Properties panel does. Name the part by `sheet` and `id` or by `designator`. `value` sets the value (a new name adds the parameter; `Designator` renames the part; a `Comment` of `=Value` shows the Value parameter). `new_name` renames the parameter. `visible` shows or hides it on the sheet; `show_name` draws `Name: value`; `at` (sheet point) or `by` (a move, e.g. [\"100mil\", 0]), `size`, `angle` and `justify` (bottom_left ... top_right) place its text. Parameters go to the BOM and to the footprint on Update PCB. Automatic text placement keeps clear of other objects, and (a CopperCraft choice) a connector's comment that only repeats its library name is left off the sheet when there is no room for it.", edits: true,
    example: json!({"designator": "R1", "name": "Tolerance", "value": "1%", "visible": true}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            sheet: Option<usize>, id: Option<u64>, designator: Option<String>, name: String,
            value: Option<String>, new_name: Option<String>, visible: Option<bool>, show_name: Option<bool>,
            at: Option<P>, by: Option<P>, size: Option<Len>, angle: Option<f64>, justify: Option<Justify>,
        }
        let a: A = params("sch.component.set_param", v)?;
        let name = a.name.trim().to_string();
        if name.is_empty() {
            return Err(Error::Refused("the parameter needs a `name` (e.g. Tolerance)".into()));
        }
        if name.starts_with('_') {
            return Err(Error::Refused(format!("`{name}` is an internal name (names starting with _ are kept for CopperCraft)")));
        }
        let (si, ii) = find(s, a.sheet, a.id, a.designator.as_deref())?;
        let id = s.project.sheets[si].items[ii].id;
        let is_des = name.eq_ignore_ascii_case("designator");
        let built_in = coppercraft_model::params::BUILT_IN.iter().any(|b| b.eq_ignore_ascii_case(&name));
        if let Some(value) = &a.value
            && is_des
        {
            // Renaming one unit of a multi-unit part renames them all.
            (super::SCH_SET_PARAM.run)(s, json!({"sheet": si, "id": id.0, "name": "Designator", "value": value}))?;
        }
        // Where the automatic labels draw now, kept if the part gets an explicit list.
        owned(&mut s.project.sheets[si].items[ii]);
        let room = sch::LabelRoom::new(&s.project.sheets[si]);
        let drawn = match &s.project.sheets[si].items[ii].kind { sch::Kind::Component(c) => room.labels(c), _ => unreachable!() };
        let item = &mut s.project.sheets[si].items[ii];
        let sch::Kind::Component(c) = &mut item.kind else { unreachable!() };
        let has = |c: &sch::Component, n: &str| coppercraft_model::param(&c.params, n).is_some();
        if !built_in && !has(c, &name) && a.value.is_none() {
            let names: Vec<&str> = c.params.iter().map(|p| p.name.as_str()).filter(|n| !n.starts_with('_')).collect();
            return Err(Error::Refused(format!("{} has no parameter `{name}`; give `value` to add it (it has {})", c.designator, if names.is_empty() { "none".into() } else { names.join(", ") })));
        }
        if a.size.is_some_and(|z| z.0 <= 0) {
            return Err(Error::Refused("`size` must be more than 0 (e.g. \"80mil\")".into()));
        }
        if let Some(value) = a.value.filter(|_| !is_des) {
            match name.to_ascii_lowercase().as_str() {
                "description" => c.description = value,
                "libreference" => {
                    c.lib_ref = value;
                    c.attrs.library = Default::default();
                }
                _ => set_param(&mut c.params, &canonical(&name), value),
            }
        }
        let mut name = coppercraft_model::params::BUILT_IN.iter().find(|b| b.eq_ignore_ascii_case(&name)).map_or(name, |b| b.to_string());
        if let Some(new) = a.new_name.map(|n| n.trim().to_string()).filter(|n| !n.eq_ignore_ascii_case(&name)) {
            if built_in {
                return Err(Error::Refused(format!("{name} cannot be renamed ({BUILT_IN_HELP} are built in); add a new parameter instead")));
            }
            if new.is_empty() || new.starts_with('_') || has(c, &new) || coppercraft_model::params::BUILT_IN.iter().any(|b| b.eq_ignore_ascii_case(&new)) {
                return Err(Error::Refused(format!("cannot rename {name} to `{new}`: it is empty, internal or already a parameter of {}", c.designator)));
            }
            rename_param(c, &name, &new)?;
            name = new;
        }
        let places = a.show_name.is_some() || a.at.is_some() || a.by.is_some() || a.size.is_some() || a.angle.is_some() || a.justify.is_some();
        if a.at.is_some() || a.by.is_some() || a.angle.is_some() || a.justify.is_some() {
            super::labels::refuse_text_locked(c, &name)?;
        }
        if a.visible.is_some() || places {
            // A place given here starts from where the text is drawn, wherever that was set.
            let own = match name.as_str() { "Designator" => Some(drawn.0.clone()), "Comment" => drawn.1.clone(), _ => None };
            if places && c.shown.is_some() && (name == "Designator" || name == "Comment") {
                if let Some(l) = own.filter(|l| !l.text.is_empty()) {
                    let now = to_param_text(c, &name, &l);
                    c.shown.iter_mut().flatten().filter(|t| t.name.eq_ignore_ascii_case(&name)).for_each(|t| *t = ParamText { show_name: t.show_name, font: t.font.clone(), ..now.clone() });
                }
                placed_by_list(c, &name);
            }
            set_visible(&room, c, drawn, &name, a.visible.unwrap_or(true));
            let placement = c.placement;
            if a.visible != Some(false)
                && let Some(t) = c.shown.as_mut().and_then(|l| l.iter_mut().find(|t| t.name.eq_ignore_ascii_case(&name)))
            {
                if let Some(b) = a.show_name {
                    t.show_name = b;
                }
                if let Some(p) = a.at {
                    t.at = placement.unapply(p.pt());
                }
                if let Some(d) = a.by {
                    t.at = placement.unapply(placement.apply(t.at) + d.pt());
                }
                if let Some(z) = a.size {
                    t.size = z.0;
                }
                if let Some(g) = a.angle {
                    t.angle = (if placement.mirror { 180.0 - (g - placement.rotation) } else { g - placement.rotation }).rem_euclid(360.0);
                }
                if let Some(j) = a.justify {
                    t.justify = j;
                }
            }
        }
        let visible = match &c.shown {
            Some(l) => l.iter().any(|t| t.name.eq_ignore_ascii_case(&name)),
            None => name == "Designator" || name == "Comment",
        };
        Ok(json!({"sheet": si, "id": id.0, "designator": c.designator, "name": name, "value": coppercraft_model::params::value_of(c, &name), "visible": visible}))
    });

cmd!(SCH_COMPONENT_SET_PIN, "sch.component.set_pin", "Show Or Hide Pin", "Hide or show one pin of a placed schematic part, as the eye in the Pins list of its Properties does. Name the part by `sheet` and `id` or by `designator`, and the pin by its number `pin`. A hidden pin is not drawn but still joins by name, except that on a sheet made here a name of only digits joins no net; only this placed part changes, not its library part.", edits: true,
    example: json!({"designator": "U1", "pin": "8", "hidden": true}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: Option<usize>, id: Option<u64>, designator: Option<String>, pin: String, hidden: bool }
        let a: A = params("sch.component.set_pin", v)?;
        let (si, ii) = find(s, a.sheet, a.id, a.designator.as_deref())?;
        let item = &mut s.project.sheets[si].items[ii];
        let id = item.id.0;
        let sch::Kind::Component(c) = &mut item.kind else { unreachable!() };
        let (unit, designator) = (c.part, c.designator.clone());
        let mut pins: Vec<&mut sch::Pin> = c.symbol.pins.iter_mut().filter(|p| p.number == a.pin && (p.part == 0 || p.part == unit)).collect();
        if pins.is_empty() {
            let have: Vec<&str> = c.symbol.pins.iter().filter(|p| p.part == 0 || p.part == unit).map(|p| p.number.as_str()).collect();
            return Err(Error::Refused(format!("{designator} has no pin `{}` (its pins are {})", a.pin, have.join(", "))));
        }
        pins.iter_mut().for_each(|p| p.hidden = a.hidden);
        Ok(json!({"sheet": si, "id": id, "designator": designator, "pin": a.pin, "hidden": a.hidden}))
    });

cmd!(SCH_COMPONENT_REMOVE_PARAM, "sch.component.remove_param", "Remove Component Parameter", "Delete a parameter from a schematic part (and its text from the sheet). Name the part by `sheet` and `id` or by `designator`. Designator, Description and LibReference cannot be removed; hide them with sch.component.set_param {visible: false}.", edits: true,
    example: json!({"designator": "R1", "name": "Tolerance"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: Option<usize>, id: Option<u64>, designator: Option<String>, name: String }
        let a: A = params("sch.component.remove_param", v)?;
        let trimmed = a.name.trim();
        let (si, ii) = find(s, a.sheet, a.id, a.designator.as_deref())?;
        let item = &mut s.project.sheets[si].items[ii];
        let sch::Kind::Component(c) = &mut item.kind else { unreachable!() };
        if ["designator", "description", "libreference"].contains(&trimmed.to_ascii_lowercase().as_str()) {
            return Err(Error::Refused(format!("{trimmed} is built in and cannot be removed; hide it with sch.component.set_param {{\"name\": \"{trimmed}\", \"visible\": false}}")));
        }
        let stored = if let Some(p) = c.params.iter().find(|p| p.name.eq_ignore_ascii_case(&a.name)) {
            Some(p.name.clone())
        } else if !trimmed.is_empty() {
            c.params.iter().find(|p| p.name.eq_ignore_ascii_case(trimmed)).map(|p| p.name.clone())
        } else {
            c.params.iter().find(|p| p.name.trim().is_empty()).map(|p| p.name.clone())
        };
        let Some(name) = stored else {
            if trimmed.is_empty() {
                return Err(Error::Refused("the parameter needs a `name` (e.g. Tolerance)".into()));
            }
            let names: Vec<&str> = c.params.iter().map(|p| p.name.as_str()).filter(|n| !n.starts_with('_')).collect();
            return Err(Error::Refused(format!("{} has no parameter `{trimmed}` (it has {})", c.designator, if names.is_empty() { "none".into() } else { names.join(", ") })));
        };
        c.params.retain(|p| !p.name.eq_ignore_ascii_case(&name));
        if let Some(l) = &mut c.shown {
            l.retain(|t| !t.name.eq_ignore_ascii_case(&name));
        }
        Ok(json!({"removed": name}))
    });

cmd!(SCH_PLACE_PARAMETER, "sch.place.parameter", "Parameter", "Place a free parameter on a sheet (Place > Parameter): the sheet gets the parameter `name` = `value`, and a text at `at` shows its value. The text reads `=name`, so changing the sheet parameter (sch.sheet.set params) changes what it shows.", edits: true,
    example: json!({"sheet": 0, "at": ["1000mil", "500mil"], "name": "Approved", "value": "TH"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: usize, at: P, name: String, value: Option<String>, size: Option<Len> }
        let a: A = params("sch.place.parameter", v)?;
        let name = a.name.trim().to_string();
        if name.is_empty() || name.chars().any(char::is_whitespace) {
            return Err(Error::Refused(format!("`{name}` is not a parameter name (one word, like Approved or PartNumber)")));
        }
        if a.size.is_some_and(|z| z.0 <= 0) {
            return Err(Error::Refused("the text `size` must be more than 0, such as \"1.8mm\"".into()));
        }
        let sheet = sheet_mut(s, a.sheet)?;
        match a.value {
            Some(value) => set_param(&mut sheet.params, &name, value),
            None if coppercraft_model::param(&sheet.params, &name).is_none() => {
                return Err(Error::Refused(format!("sheet {} has no parameter `{name}` yet; give `value` to create it", a.sheet)));
            }
            None => {}
        }
        let size = a.size.map_or(TEXT_H, |z| z.0);
        let r = push_sch(s, a.sheet, sch::Kind::Text(sch::Text { at: a.at.pt(), text: format!("={name}"), size, angle: 0.0, justify: Justify::BottomLeft, font: Default::default() }))?;
        Ok(json!({"id": r["id"], "name": name}))
    });

cmd!(SCH_PARAMS_ADD_COLUMN, "sch.parameters.add_column", "Add Parameter Column", "Parameter Manager > Add Column: give every schematic part (or the `designators` listed) the parameter `name` with `value` (default empty), in one undo step. Parts that already have it keep their value. Returns how many parts got it.", edits: true,
    example: json!({"name": "Tolerance", "value": "1%"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { name: String, #[serde(default)] value: String, designators: Option<Vec<String>> }
        let a: A = params("sch.parameters.add_column", v)?;
        let name = canonical(a.name.trim());
        if name.is_empty() || name.starts_with('_') || coppercraft_model::params::BUILT_IN.iter().any(|b| b.eq_ignore_ascii_case(&name)) {
            return Err(Error::Refused(format!("`{name}` cannot be a new column: give a name that is not empty, internal (_...) or built in ({BUILT_IN_HELP})")));
        }
        check_designators(s, a.designators.as_deref())?;
        let mut added = 0;
        for sheet in &mut s.project.sheets {
            for it in &mut sheet.items {
                let sch::Kind::Component(c) = &mut it.kind else { continue };
                if a.designators.as_ref().is_some_and(|ds| !ds.iter().any(|d| d.eq_ignore_ascii_case(&c.designator))) || coppercraft_model::param(&c.params, &name).is_some() {
                    continue;
                }
                c.params.push(coppercraft_model::Param { name: name.clone(), value: a.value.clone() });
                added += 1;
            }
        }
        if added == 0 {
            return Err(Error::Refused(format!("no part got `{name}`: every part named already has it, or there are no parts (place parts first)")));
        }
        Ok(json!({"added": added, "name": name}))
    });

cmd!(SCH_PARAMS_REMOVE_COLUMN, "sch.parameters.remove_column", "Remove Parameter Column", "Parameter Manager > Remove Column: delete the parameter `name` from every schematic part (or the `designators` listed), with its text on the sheet, in one undo step. Built-in parameters cannot be removed. Returns how many parts lost it.", edits: true,
    example: json!({"name": "Tolerance"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { name: String, designators: Option<Vec<String>> }
        let a: A = params("sch.parameters.remove_column", v)?;
        let name = a.name.trim();
        own_column(name, "removed")?;
        check_designators(s, a.designators.as_deref())?;
        let mut removed = 0;
        for sheet in &mut s.project.sheets {
            for it in &mut sheet.items {
                let sch::Kind::Component(c) = &mut it.kind else { continue };
                if a.designators.as_ref().is_some_and(|ds| !ds.iter().any(|d| d.eq_ignore_ascii_case(&c.designator))) || coppercraft_model::param(&c.params, name).is_none() {
                    continue;
                }
                c.params.retain(|p| !p.name.eq_ignore_ascii_case(name));
                if let Some(l) = &mut c.shown {
                    l.retain(|t| !t.name.eq_ignore_ascii_case(name));
                }
                removed += 1;
            }
        }
        if removed == 0 {
            return Err(Error::Refused(format!("no part has `{name}`; check the spelling")));
        }
        Ok(json!({"removed": removed, "name": name}))
    });

cmd!(SCH_PARAMS_RENAME_COLUMN, "sch.parameters.rename_column", "Rename Parameter Column", "Parameter Manager > Rename Column: rename the parameter `name` to `to` on every schematic part that has it, keeping values and sheet texts, in one undo step. Refused when a part already has `to`, or for built-in parameters. Returns how many parts changed.", edits: true,
    example: json!({"name": "Tolerance", "to": "Tol"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { name: String, to: String }
        let a: A = params("sch.parameters.rename_column", v)?;
        let (name, to) = (a.name.trim(), canonical(a.to.trim()));
        own_column(name, "renamed")?;
        own_column(&to, "a new column name")?;
        let mut renamed = 0;
        for sheet in &mut s.project.sheets {
            for it in &mut sheet.items {
                let sch::Kind::Component(c) = &mut it.kind else { continue };
                if coppercraft_model::param(&c.params, name).is_none() {
                    continue;
                }
                if !to.eq_ignore_ascii_case(name) && coppercraft_model::param(&c.params, &to).is_some() {
                    return Err(Error::Refused(format!("{} already has `{to}`: remove one of the two columns first (sch.parameters.remove_column)", c.designator)));
                }
                renamed += usize::from(rename_param(c, name, &to)?);
            }
        }
        if renamed == 0 {
            return Err(Error::Refused(format!("no part has `{name}`; check the spelling")));
        }
        Ok(json!({"renamed": renamed, "name": to}))
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;

    #[test]
    fn a_placed_parts_pin_hides_and_shows() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        let hidden = |s: &Session| s.project.sch_components().flat_map(|(_, c)| c.symbol.pins.iter().map(|p| p.hidden).collect::<Vec<_>>()).collect::<Vec<_>>();
        let r = s.run("sch.component.set_pin", json!({"designator": "R1", "pin": "2", "hidden": true})).unwrap();
        assert_eq!((r["pin"].as_str(), r["hidden"].as_bool()), (Some("2"), Some(true)));
        assert_eq!(hidden(&s), [false, true]);
        assert!(s.library.get("RES-0603").unwrap().symbol.pins.iter().all(|p| !p.hidden), "the library part is untouched");
        s.run("sch.component.set_pin", json!({"designator": "R1", "pin": "2", "hidden": false})).unwrap();
        assert_eq!(hidden(&s), [false, false]);
        let e = s.run("sch.component.set_pin", json!({"designator": "R1", "pin": "9", "hidden": true})).unwrap_err().to_string();
        assert!(e.contains("R1 has no pin `9`") && e.contains("1, 2"), "{e}");
    }

    #[test]
    fn automatic_labels_keep_clear_of_wires_and_neighbours() {
        let mut s = crate::session();
        // Up to the save: the rest writes the project and its outputs into the working folder.
        let script: Vec<serde_json::Value> = serde_json::from_str(include_str!("../../../../examples/usb_led_board.json")).unwrap();
        let end = script.iter().position(|c| c["command"] == "project.save").unwrap_or(script.len());
        s.run_script(&serde_json::Value::Array(script[..end].to_vec())).unwrap();
        let sheet = &s.project.sheets[0];
        let texts = coppercraft_model::sch::sheet_texts(sheet);
        // R1 and R2 sit one grid apart, and U1 has wires under it from its bottom pins.
        for t in texts.iter().filter(|t| t.label != 0 && ["R1", "R2", "U1"].iter().any(|d| t.what == *d || t.what.starts_with(&format!("{d} value")))) {
            let hits = coppercraft_model::sch::text_hits(sheet, &texts, t);
            assert!(hits.is_empty(), "{} hits {hits:?}", t.what);
        }
        // A newly shown parameter finds a clear place too: R1's would land on R2, U1's on its
        // ground wire.
        s.run("sch.component.set_param", json!({"designator": "R1", "name": "Tolerance", "value": "1%", "visible": true})).unwrap();
        s.run("sch.component.set_param", json!({"designator": "U1", "name": "MPN", "value": "AP2112K-3.3", "visible": true})).unwrap();
        let sheet = &s.project.sheets[0];
        let (texts, room) = (coppercraft_model::sch::sheet_texts(sheet), coppercraft_model::sch::LabelRoom::new(sheet));
        for d in ["R1", "U1"] {
            let (_, c) = s.project.sch_components().find(|(_, c)| c.designator == d).unwrap();
            let t = texts.iter().find(|t| t.what.starts_with(&format!("{d} parameter"))).unwrap();
            assert!(coppercraft_model::sch::text_hits(sheet, &texts, t).is_empty() && room.clear(c, t.rect), "{} is not clear", t.what);
        }
        // A part with nothing around it keeps Altium's layout: designator above, comment below.
        let mut lone = crate::session();
        lone.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        lone.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [0, 0], "designator": "R1", "value": "1k"})).unwrap();
        let coppercraft_model::sch::Kind::Component(c) = &lone.project.sheets[0].items[0].kind else { panic!() };
        assert_eq!(coppercraft_model::sch::component_labels_in(&lone.project.sheets[0], c), coppercraft_model::sch::component_labels(c));
    }

    #[test]
    fn a_connector_comment_that_repeats_its_library_name_is_dropped_when_it_has_no_room() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "A"})).unwrap();
        // A header with wires leaving both pins up and down, and a capacitor close on its right.
        for (part, at, rotation) in [("HDR-1x02-2.54", ["2000mil", "3500mil"], 0), ("CAP-0603", ["2300mil", "3300mil"], 90)] {
            s.run("sch.place.part", json!({"sheet": 0, "part": part, "at": at, "rotation": rotation})).unwrap();
        }
        s.run("sch.tools.annotate", json!({})).unwrap();
        for points in [
            [["1900mil", "3500mil"], ["1800mil", "3500mil"]],
            [["1800mil", "3500mil"], ["1800mil", "3700mil"]],
            [["1800mil", "3700mil"], ["2500mil", "3700mil"]],
            [["1900mil", "3400mil"], ["1800mil", "3400mil"]],
            [["1800mil", "3400mil"], ["1800mil", "3000mil"]],
            [["1800mil", "3000mil"], ["2300mil", "3000mil"]],
        ] {
            s.run("sch.place.wire", json!({"sheet": 0, "points": points})).unwrap();
        }
        let sheet = &s.project.sheets[0];
        let room = coppercraft_model::sch::LabelRoom::new(sheet);
        let (_, j1) = s.project.sch_components().find(|(_, c)| c.designator == "J1").unwrap();
        let (designator, comment) = room.labels(j1);
        assert!(comment.is_none(), "J1's HDR-1x02-2.54 comment would sit on its wires: {comment:?}");
        assert!(room.clear(j1, coppercraft_model::sch::label_rect(&designator)));
    }

    fn session() -> Session {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1", "value": "10k"})).unwrap();
        s
    }

    fn part(s: &Session) -> &coppercraft_model::sch::Component {
        s.project.sch_components().next().unwrap().1
    }

    #[test]
    fn set_show_rename_and_remove_a_parameter() {
        let mut s = session();
        let r = s.run("sch.component.set_param", json!({"designator": "R1", "name": "Tolerance", "value": "1%", "visible": true})).unwrap();
        assert_eq!((r["value"].as_str(), r["visible"].as_bool()), (Some("1%"), Some(true)), "{r}");
        let c = part(&s);
        let names: Vec<&str> = c.shown.as_ref().unwrap().iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Designator", "Comment", "Tolerance"], "the automatic labels stay and the new one joins them");
        let drawn = coppercraft_model::params::component_params(c);
        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0].1.text, "1%");
        let (d, v) = coppercraft_model::sch::component_labels(c);
        assert_eq!((d.text.as_str(), v.map(|v| v.text)), ("R1", Some("10k".to_string())));

        s.run("sch.component.set_param", json!({"designator": "R1", "name": "Tolerance", "show_name": true, "new_name": "Tol"})).unwrap();
        assert_eq!(coppercraft_model::params::component_params(part(&s))[0].1.text, "Tol: 1%");
        s.run("sch.component.set_param", json!({"designator": "R1", "name": "Comment", "visible": false})).unwrap();
        assert!(coppercraft_model::sch::component_labels(part(&s)).1.is_none(), "comment hidden");
        s.run("sch.component.set_param", json!({"designator": "R1", "name": "Comment", "value": "=Tol", "visible": true})).unwrap();
        assert_eq!(coppercraft_model::sch::component_labels(part(&s)).1.unwrap().text, "1%", "=Tol shows the parameter");

        s.run("sch.component.remove_param", json!({"designator": "R1", "name": "Tol"})).unwrap();
        assert!(coppercraft_model::param(&part(&s).params, "Tol").is_none());
        assert!(coppercraft_model::params::component_params(part(&s)).is_empty());
        assert_eq!(coppercraft_model::sch::component_labels(part(&s)).1.unwrap().text, "*", "a missing parameter shows *");
        s.undo();
        assert_eq!(coppercraft_model::params::component_params(part(&s)).len(), 1, "one undo step brings it back");
    }

    #[test]
    fn column_rename_keeps_implicit_and_explicit_value_references() {
        for explicit_comment in [false, true] {
            let mut s = session();
            if explicit_comment {
                s.run("sch.component.set_param", json!({"designator": "R1", "name": "Comment", "value": "=  vAlUe  "})).unwrap();
            }
            s.run("sch.component.set_param", json!({"designator": "R1", "name": "Display", "value": "=Value"})).unwrap();
            assert!(s.run("sch.parameters.rename_column", json!({"name": "Value", "to": "Nominal Value"})).is_err());
            s.run("sch.parameters.rename_column", json!({"name": "Value", "to": "Nominal"})).unwrap();
            let c = part(&s);
            assert_eq!(coppercraft_model::params::comment(c).as_deref(), Some("10k"));
            assert_eq!(coppercraft_model::params::value_of(c, "Display").as_deref(), Some("10k"));
            assert_eq!(coppercraft_model::param(&c.params, "Value"), None);
        }
    }

    #[test]
    fn refusals_say_what_to_do() {
        let mut s = session();
        let e = s.run("sch.component.set_param", json!({"designator": "R1", "name": "Approved", "visible": true})).unwrap_err().to_string();
        assert!(e.contains("give `value`"), "{e}");
        let e = s.run("sch.component.set_param", json!({"designator": "R9", "name": "MPN", "value": "x"})).unwrap_err().to_string();
        assert!(e.contains("no part R9"), "{e}");
        let e = s.run("sch.component.remove_param", json!({"designator": "R1", "name": "Designator"})).unwrap_err().to_string();
        assert!(e.contains("visible"), "{e}");
        let e = s.run("sch.component.set_param", json!({"designator": "R1", "name": "Designator", "new_name": "Ref"})).unwrap_err().to_string();
        assert!(e.contains("built in"), "{e}");
    }

    #[test]
    fn designator_renames_and_places() {
        let mut s = session();
        s.run("sch.component.set_param", json!({"designator": "R1", "name": "Designator", "value": "R7", "at": ["1000mil", "1300mil"], "justify": "middle_centre"})).unwrap();
        let (d, _) = coppercraft_model::sch::component_labels(part(&s));
        assert_eq!(d.text, "R7");
        assert_eq!(d.at, coppercraft_model::geom::pt(25_400_000, 33_020_000));
        assert_eq!(d.anchor, (0.5, 0.5));
    }

    #[test]
    fn remove_and_rename_a_column_on_every_part() {
        let mut s = session();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "1000mil"], "designator": "R2"})).unwrap();
        s.run("sch.parameters.add_column", json!({"name": "Approved", "value": "no"})).unwrap();
        s.run("sch.component.set_param", json!({"designator": "R1", "name": "Approved", "visible": true})).unwrap();
        let r = s.run("sch.parameters.rename_column", json!({"name": "approved", "to": "Checked"})).unwrap();
        assert_eq!(r["renamed"], 2, "{r}");
        let vals: Vec<_> = s.project.sch_components().map(|(_, c)| coppercraft_model::param(&c.params, "Checked").map(str::to_string)).collect();
        assert_eq!(vals, [Some("no".to_string()), Some("no".to_string())]);
        assert_eq!(coppercraft_model::params::component_params(part(&s))[0].0, "Checked", "the sheet text follows");
        let r = s.run("sch.parameters.remove_column", json!({"name": "Checked"})).unwrap();
        assert_eq!(r["removed"], 2, "{r}");
        assert!(s.project.sch_components().all(|(_, c)| coppercraft_model::param(&c.params, "Checked").is_none()));
        assert!(coppercraft_model::params::component_params(part(&s)).is_empty(), "its text went too");
        s.undo();
        assert!(s.project.sch_components().all(|(_, c)| coppercraft_model::param(&c.params, "Checked").is_some()), "one undo step");
        for (cmd, p) in [("sch.parameters.remove_column", json!({"name": "Designator"})), ("sch.parameters.rename_column", json!({"name": "Comment", "to": "X"})), ("sch.parameters.remove_column", json!({"name": "Nope"}))] {
            assert!(s.run(cmd, p).is_err());
        }
        s.run("sch.component.set_param", json!({"designator": "R2", "name": "Tol", "value": "1%"})).unwrap();
        let e = s.run("sch.parameters.rename_column", json!({"name": "Checked", "to": "Tol"})).unwrap_err().to_string();
        assert!(e.contains("R2 already has"), "{e}");
    }

    #[test]
    fn add_column_gives_every_part_the_parameter_once() {
        let mut s = session();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "1000mil"], "designator": "R2"})).unwrap();
        s.run("sch.component.set_param", json!({"designator": "R2", "name": "Approved", "value": "TH"})).unwrap();
        let r = s.run("sch.parameters.add_column", json!({"name": "Approved", "value": "no"})).unwrap();
        assert_eq!(r["added"], 1, "{r}");
        let ap: Vec<_> = s.project.sch_components().map(|(_, c)| coppercraft_model::param(&c.params, "Approved").unwrap().to_string()).collect();
        assert_eq!(ap, ["no", "TH"], "R2 keeps its own value");
        assert!(s.run("sch.parameters.add_column", json!({"name": "Approved"})).is_err(), "nothing left to add");
    }

    #[test]
    fn by_moves_a_shown_parameter_on_the_sheet() {
        let mut s = session();
        s.run("sch.component.set_param", json!({"designator": "R1", "name": "Approved", "value": "TH", "visible": true})).unwrap();
        let place = |s: &Session| coppercraft_model::params::component_params(part(s)).into_iter().find(|(n, _)| n == "Approved").unwrap().1.at;
        let before = place(&s);
        s.run("sch.component.set_param", json!({"designator": "R1", "name": "Approved", "by": ["100mil", 0]})).unwrap();
        let after = place(&s);
        assert_eq!((after.x - before.x, after.y - before.y), (2_540_000, 0), "moves in sheet coordinates");
    }

    #[test]
    fn parameters_follow_the_part_to_the_pcb() {
        let mut s = session();
        s.run("sch.component.set_param", json!({"designator": "R1", "name": "Approved", "value": "TH"})).unwrap();
        s.run("pcb.board.add", json!({"name": "PCB1"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        let on_pcb = |s: &Session| coppercraft_model::param(&s.project.boards[0].components[0].params, "Approved").map(str::to_string);
        assert_eq!(on_pcb(&s).as_deref(), Some("TH"));
        s.run("sch.component.set_param", json!({"designator": "R1", "name": "Approved", "value": "JM"})).unwrap();
        let r = s.run("pcb.update_from_schematic", json!({})).unwrap();
        assert_eq!(r["params_changed"], 1, "{r}");
        assert_eq!(on_pcb(&s).as_deref(), Some("JM"));
    }

    /// A label placed with sch.label.set goes where it is told here too (#631).
    #[test]
    fn a_label_placed_by_hand_still_moves() {
        use coppercraft_model::{geom::pt, sch::LabelRoom};
        for which in ["Designator", "Comment"] {
            let mut s = session();
            let drawn = |s: &Session| {
                let (d, c) = LabelRoom::new(&s.project.sheets[0]).labels(part(s));
                if which == "Designator" { d } else { c.unwrap() }
            };
            s.run("sch.component.set_param", json!({"designator": "R1", "name": which, "visible": true})).unwrap();
            s.run("sch.label.set", json!({"designator": "R1", "which": which.to_lowercase(), "at": ["1300mil", "1200mil"], "rotation": 90, "size": "80mil"})).unwrap();
            let before = drawn(&s);
            assert_eq!((before.at, before.angle, before.size), (pt(33_020_000, 30_480_000), 90.0, 2_032_000), "{which}");
            s.run("sch.component.set_param", json!({"designator": "R1", "name": which, "by": ["100mil", 0]})).unwrap();
            let by = drawn(&s);
            assert_eq!((by.at, by.angle, by.size), (pt(35_560_000, 30_480_000), 90.0, 2_032_000), "{which}, moved");
            s.run("sch.component.set_param", json!({"designator": "R1", "name": which, "at": ["1500mil", "1500mil"], "angle": 0, "size": "50mil"})).unwrap();
            let at = drawn(&s);
            assert_eq!((at.at, at.angle, at.size), (pt(38_100_000, 38_100_000), 0.0, 1_270_000), "{which}, placed");
        }
    }

    #[test]
    fn a_free_parameter_shows_the_sheet_value() {
        let mut s = session();
        let r = s.run("sch.place.parameter", json!({"sheet": 0, "at": ["100mil", "100mil"], "name": "Approved", "value": "TH"})).unwrap();
        let sh = &s.project.sheets[0];
        let t = sh.items.iter().find(|i| i.id.0 == r["id"].as_u64().unwrap()).unwrap();
        let coppercraft_model::sch::Kind::Text(t) = &t.kind else { panic!() };
        assert_eq!(coppercraft_model::params::special(&t.text, &[&sh.params, &s.project.params]), "TH");
        assert!(s.run("sch.place.parameter", json!({"sheet": 0, "at": [0, 0], "name": "Nope"})).is_err());
    }
    #[test]
    fn parameter_column_designators_must_exist_and_not_be_empty() {
        let mut s = session();
        let before = s.project.clone();
        for (cmd, p) in [
            ("sch.parameters.add_column", json!({"name": "Tol", "designators": []})),
            ("sch.parameters.remove_column", json!({"name": "Value", "designators": []})),
            ("sch.parameters.add_column", json!({"name": "Tol", "designators": ["R9"]})),
            ("sch.parameters.remove_column", json!({"name": "Value", "designators": ["R9"]})),
        ] {
            let e = s.run(cmd, p).unwrap_err().to_string();
            assert!(e.contains("empty") || e.contains("R9"), "{cmd}: {e}");
            assert_eq!(s.project, before);
        }
    }

    #[test]
    fn hidden_text_size_must_still_be_positive() {
        let mut s = session();
        let e = s.run("sch.component.set_param", json!({"designator": "R1", "name": "Value", "visible": false, "size": 0})).unwrap_err().to_string();
        assert!(e.contains("size") && e.contains("more than 0"), "{e}");
        assert!(part(&s).shown.is_none(), "nothing changed");
    }

    #[test]
    fn removing_a_parameter_trims_its_name_and_refuses_empty() {
        let mut s = session();
        s.run("sch.component.set_param", json!({"designator": "R1", "name": "Tolerance", "value": "1%"})).unwrap();
        let e = s.run("sch.component.remove_param", json!({"designator": "R1", "name": "  "})).unwrap_err().to_string();
        assert!(e.contains("needs a `name`"), "{e}");
        s.run("sch.component.remove_param", json!({"designator": "R1", "name": " Tolerance "})).unwrap();
        assert!(coppercraft_model::param(&part(&s).params, "Tolerance").is_none());
    }

    #[test]
    fn removing_a_parameter_finds_a_name_with_spaces_round_it() {
        let mut s = session();
        s.run("sch.set_param", json!({"designator": "R1", "name": " Tolerance ", "value": "1%"})).unwrap();
        assert_eq!(coppercraft_model::param(&part(&s).params, " Tolerance "), Some("1%"));
        s.run("sch.component.remove_param", json!({"designator": "R1", "name": " Tolerance "})).unwrap();
        assert!(coppercraft_model::param(&part(&s).params, " Tolerance ").is_none());
    }

    #[test]
    fn an_existing_unnamed_parameter_can_still_be_edited_and_removed() {
        let mut s = session();
        if let coppercraft_model::sch::Kind::Component(c) = &mut s.project.sheets[0].items[0].kind {
            c.params.push(coppercraft_model::Param { name: String::new(), value: "old".into() });
        }
        s.run("sch.set_param", json!({"designator": "R1", "name": "", "value": "new"})).unwrap();
        assert_eq!(coppercraft_model::param(&part(&s).params, ""), Some("new"));
        s.run("sch.parameters.apply", json!({"changes": [{"designator": "R1", "name": "", "value": "newer"}]})).unwrap();
        assert_eq!(coppercraft_model::param(&part(&s).params, ""), Some("newer"));
        s.run("sch.component.remove_param", json!({"designator": "R1", "name": ""})).unwrap();
        assert!(coppercraft_model::param(&part(&s).params, "").is_none());
    }

    #[test]
    fn padded_and_unnamed_names_match_through_set_param() {
        let mut s = session();
        s.run("sch.set_param", json!({"designator": "R1", "name": " Tolerance ", "value": "1%"})).unwrap();
        s.run("sch.parameters.apply", json!({"changes": [{"designator": "R1", "name": " Tolerance ", "value": "2%"}]})).unwrap();
        assert_eq!(coppercraft_model::param(&part(&s).params, " Tolerance "), Some("2%"));
        assert!(coppercraft_model::param(&part(&s).params, "Tolerance").is_none());
        if let coppercraft_model::sch::Kind::Component(c) = &mut s.project.sheets[0].items[0].kind {
            c.params.push(coppercraft_model::Param { name: String::new(), value: "old".into() });
        }
        s.run("sch.set_param", json!({"designator": "R1", "name": "  ", "value": "new"})).unwrap();
        assert_eq!(coppercraft_model::param(&part(&s).params, ""), Some("new"));
        assert_eq!(part(&s).params.iter().filter(|p| p.name.trim().is_empty()).count(), 1);
    }

}
