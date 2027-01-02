//! Fonts on a sheet: a record names one by its number in the table on the sheet's own record. A
//! port, power port, sheet symbol or sheet entry that names none has the sheet's system font.

use super::sch::altium_family;
use coppercraft_altium::sch::{RecordType as T, SchDoc};
use coppercraft_model::pcb::TextFont;
use coppercraft_model::sch::{Font, Kind};

const NO_TABLE: &str = "fonts on sheets without a font table";
/// What an entry has besides its name, weight and slant.
const CELL: [&str; 4] = ["SIZE", "ROTATION", "UNDERLINE", "STRIKEOUT"];

/// The number of the table's entry for `face` at `height` (as entry `like` when not given), which
/// is like entry `like` in the rest. An entry whose name maps to the same family keeps its name
/// (an Arial text made bold stays Arial). With no matching entry the table gains one. The
/// schematic default is Altium's Times New Roman.
pub(super) fn entry(doc: &mut SchDoc, like: i64, height: Option<i64>, face: &TextFont) -> Result<i64, &'static str> {
    let sheet = doc.objects().first().filter(|r| r.kind() == Some(T::Sheet) && r.is_text()).ok_or(NO_TABLE)?;
    let count = sheet.count("FONTIDCOUNT");
    let like = like.clamp(1, count.max(1));
    let field = |k: &str, j: i64| sheet.get_str(&format!("{k}{j}")).unwrap_or_default();
    let flag = |k: &str, j: i64| sheet.get_bool(&format!("{k}{j}")).unwrap_or(false);
    let own = field("FONTNAME", like);
    let (name, bold, italic) = match face {
        TextFont::Stroke | TextFont::StrokeAltium => ("Times New Roman".to_string(), false, false),
        TextFont::TrueType { family, bold, italic } if crate::family_of(&own) == family.as_str() && !own.is_empty() => (own, *bold, *italic),
        TextFont::TrueType { family, bold, italic } => (altium_family(family).to_string(), *bold, *italic),
    };
    let mut cell = CELL.map(|k| field(k, like));
    if let Some(h) = height {
        // Points of 10 mil.
        cell[0] = ((h + 127_000) / 254_000).max(1).to_string();
    }
    let same = |j: i64| CELL.iter().zip(&cell).all(|(k, v)| field(k, j) == *v) && field("FONTNAME", j).eq_ignore_ascii_case(&name) && flag("BOLD", j) == bold && flag("ITALIC", j) == italic;
    if let Some(j) = (1..=count).find(|&j| same(j)) {
        return Ok(j);
    }
    let styled = [("BOLD", bold), ("ITALIC", italic)].into_iter().filter(|(_, on)| *on).map(|(k, _)| (k, "T".to_string()));
    Ok(add(doc, count, CELL.into_iter().zip(cell).chain([("FONTNAME", name)]).chain(styled)))
}

/// Add an entry with these `fields` to the sheet's table of `count`. Gives its number.
pub(super) fn add(doc: &mut SchDoc, count: i64, fields: impl IntoIterator<Item = (&'static str, String)>) -> i64 {
    let j = count + 1;
    let sheet = &mut doc.objects_mut()[0];
    for (k, v) in fields.into_iter().filter(|(_, v)| !v.is_empty()) {
        sheet.set(&format!("{k}{j}"), v);
    }
    sheet.set("FONTIDCOUNT", j.to_string());
    j
}

/// Point object `i` (a net label, label or text frame) at the table's entry for `face`, at the
/// size and rotation its own entry has.
pub(super) fn set_face(doc: &mut SchDoc, i: usize, face: &TextFont) -> Result<(), &'static str> {
    set_key(doc, i, "FONTID", face, None)
}

/// Point object `i`'s font field `key` at the table's entry for `face`, like its own entry (or
/// `height` when given).
pub(super) fn set_key(doc: &mut SchDoc, i: usize, key: &str, face: &TextFont, height: Option<i64>) -> Result<(), &'static str> {
    let was = doc.objects()[i].get_i64(key);
    let like = was.filter(|&n| n > 0).unwrap_or_else(|| doc.objects()[0].get_i64("SYSTEMFONT").unwrap_or(1));
    let id = entry(doc, like, height, face)?;
    if was != Some(id) {
        doc.objects_mut()[i].set(key, id.to_string());
    }
    Ok(())
}

/// Write the sheet's system font.
pub(super) fn set_system(doc: &mut SchDoc, font: &Font) -> Result<(), &'static str> {
    let was = doc.objects().first().and_then(|r| r.get_i64("SYSTEMFONT")).unwrap_or(1);
    let id = entry(doc, was, Some(font.height()), &font.face)?;
    doc.objects_mut()[0].set("SYSTEMFONT", id.to_string());
    Ok(())
}

/// The fonts of an object: the record that names each, and the field it is in.
fn places<'a>(doc: &SchDoc, i: usize, it: &'a Kind) -> Vec<(usize, &'static str, &'a Font)> {
    match it {
        Kind::PowerPort(p) => vec![(i, "FONTID", &p.font)],
        Kind::Port(p) => vec![(i, if doc.objects()[i].get("TEXTFONTID").is_some() { "TEXTFONTID" } else { "FONTID" }, &p.font)],
        Kind::SheetSymbol(s) => {
            let of = |t: T| doc.children(i).filter(|&k| doc.objects()[k].kind() == Some(t)).collect::<Vec<_>>();
            let mut all: Vec<_> = [(T::SheetName, &s.name_font), (T::FileName, &s.file_font)].into_iter().filter_map(|(t, f)| Some((*of(t).first()?, "FONTID", f))).collect();
            let entries = of(T::SheetEntry);
            if entries.len() == s.entries.len() {
                all.extend(entries.into_iter().zip(&s.entries).map(|(k, e)| (k, "TEXTFONTID", &e.font)));
            }
            all
        }
        _ => vec![],
    }
}

/// Give object `i` the fonts of `now`, where they are not the ones the file gives it. `was` is
/// the object as the file had it; without it, `i` is a new record. An object that names no font
/// gets one when the system font changed under it.
pub(super) fn write(doc: &mut SchDoc, i: usize, was: Option<&Kind>, now: &Kind) -> Result<(), &'static str> {
    let old = was.map(|k| places(doc, i, k));
    for (n, (r, key, font)) in places(doc, i, now).into_iter().enumerate() {
        let id = doc.objects()[r].get_i64(key).unwrap_or(0);
        let same = old.as_ref().is_some_and(|o| o.get(n).is_some_and(|o| o.2 == font));
        if (same && id > 0) || crate::sch::fonts(doc.objects().first()).nth(id) == *font {
            continue;
        }
        if font.is_default() {
            doc.objects_mut()[r].remove(key);
            continue;
        }
        let like = if id > 0 { id } else { doc.objects()[0].get_i64("SYSTEMFONT").unwrap_or(1) };
        let id = entry(doc, like, Some(font.height()), &font.face)?;
        doc.objects_mut()[r].set(key, id.to_string());
    }
    Ok(())
}
