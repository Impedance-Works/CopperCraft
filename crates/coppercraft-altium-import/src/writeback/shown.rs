//! Which texts of a part a sheet shows (its designator and parameters), and where and how.

use super::ends::e5;
use super::part_edits::Later;
use super::sch::{Frame, quarter, set_coord, set_flag, set_int};
use super::{fonts, new};
use coppercraft_altium::sch::{Record, RecordType as T, SchDoc};
use coppercraft_model::params::ParamText;
use coppercraft_model::sch::Component;

/// A part whose texts are at their usual places, where the file has them placed, or the other way.
pub(super) const USUAL: &str = "which of its texts are shown, and where";
const NOT_THERE: &str = "texts shown for parameters it does not store";

fn text<'a>(all: &'a [ParamText], name: &str) -> Option<&'a ParamText> {
    all.iter().find(|t| t.name.eq_ignore_ascii_case(name))
}

/// The texts `c` shows, by the parameter each is drawn from: a comment that the part does not have
/// is drawn as its value.
pub(super) fn texts(c: &Component) -> Option<Vec<ParamText>> {
    let mut all = c.shown.clone()?;
    let has = |name: &str| coppercraft_model::param(&c.params, name).is_some();
    let as_value = !has("Comment") && has("Value") && text(&all, "Value").is_none();
    for t in all.iter_mut().filter(|t| as_value && t.name.eq_ignore_ascii_case("Comment")) {
        t.name = "Value".into();
    }
    Some(all)
}

/// The name record `r` has among the shown texts of its part.
fn name(r: &Record) -> Option<String> {
    match r.kind() {
        Some(T::Designator) => Some("Designator".into()),
        Some(T::Parameter) => r.get_str("NAME"),
        _ => None,
    }
}

/// The font record `r` is to have for `text`: its typeface, the one `r` already has when it names
/// none, at its height.
fn font(doc: &mut SchDoc, r: &Record, text: &ParamText) -> Result<i64, &'static str> {
    let like = r.get_i64("FONTID").unwrap_or(1);
    let face = text.font.clone().unwrap_or_else(|| crate::sch::fonts(doc.objects().first()).nth(like).face);
    fonts::entry(doc, like, Some(text.size), &face)
}

/// Write on `r` how `now` differs from `was`; all of it for a text that was hidden.
fn show(doc: &mut SchDoc, r: &mut Record, f: &Frame, was: Option<&ParamText>, now: &ParamText) -> Result<(), &'static str> {
    let differs = |same: fn(&ParamText, &ParamText) -> bool| was.is_none_or(|w| !same(w, now));
    let turned = quarter(f.sheet_angle(now.angle))?;
    if now.font.is_none() && was.is_some_and(|w| w.font.is_some()) {
        r.remove("FONTID");
    } else if differs(|a, b| a.size == b.size && a.font == b.font) {
        let id = font(doc, r, now)?;
        set_int(r, "FONTID", id);
    }
    if differs(|a, b| a.at == b.at) {
        let at = f.apply(now.at);
        set_coord(r, "LOCATION.X", e5(at.x));
        set_coord(r, "LOCATION.Y", e5(at.y));
    }
    if differs(|a, b| a.angle == b.angle) {
        set_int(r, "ORIENTATION", turned);
    }
    if differs(|a, b| a.justify == b.justify) {
        set_int(r, "JUSTIFICATION", new::justification(now.justify));
    }
    set_flag(r, "SHOWNAME", now.show_name);
    set_flag(r, "ISHIDDEN", false);
    Ok(())
}

/// Write the texts part `i`, which stands at `f`, shows in `b` and not so in `a`; those of
/// parameters it is to get are in `later`. Gives what could not be written.
pub(super) fn write(doc: &mut SchDoc, i: usize, f: &Frame, a: &Component, b: &Component, later: &mut Later) -> Vec<&'static str> {
    let (Some(was), Some(now)) = (texts(a), texts(b)) else {
        return if a.shown == b.shown { vec![] } else { vec![USUAL] };
    };
    let mut left = vec![];
    let kids: Vec<usize> = doc.children(i).filter(|k| !later.gone.contains(k)).collect();
    let named = |doc: &SchDoc, t: &str| kids.iter().copied().filter(|&k| name(&doc.objects()[k]).is_some_and(|n| n.eq_ignore_ascii_case(t))).collect::<Vec<_>>();
    for t in was.iter().filter(|t| text(&now, &t.name).is_none()) {
        for k in named(doc, &t.name) {
            set_flag(&mut doc.objects_mut()[k], "ISHIDDEN", true);
        }
    }
    // One that was empty drew nothing, though the file has it shown.
    for p in b.params.iter().filter(|p| !p.value.is_empty() && text(&now, &p.name).is_none() && coppercraft_model::param(&a.params, &p.name).is_some_and(str::is_empty)) {
        for k in named(doc, &p.name) {
            set_flag(&mut doc.objects_mut()[k], "ISHIDDEN", true);
        }
    }
    for t in now.iter().filter(|t| text(&was, &t.name) != Some(t)) {
        let done = match named(doc, &t.name)[..] {
            [k] => {
                let mut r = doc.objects()[k].clone();
                let done = show(doc, &mut r, f, text(&was, &t.name), t);
                doc.objects_mut()[k] = r;
                done
            }
            [] => match later.records(i).find(|r| name(r).is_some_and(|n| n.eq_ignore_ascii_case(&t.name))) {
                Some(r) => show(doc, r, f, None, t),
                None => Err(NOT_THERE),
            },
            _ => Err("texts shown for two parameters of one name"),
        };
        left.extend(done.err());
    }
    left
}
