//! Sheets imported before [`crate::sch::LOOKS_REV`], when some of how an object looks was not
//! read. The project has the default there, which is no edit: Altium's own is kept, and named.

use coppercraft_altium::sch::Record;
use coppercraft_model::geom::Point;
use coppercraft_model::Shared;
use coppercraft_model::sch::{Item, Kind, Sheet, SheetFrame};
use std::collections::BTreeSet;

/// Set `was` to its default if `now` has that, as the older import would have read it. True when
/// that hides what the file has. Anything else in `now` was set since, and is written.
pub(super) fn unread<T: PartialEq + Default>(was: &mut T, now: &T) -> bool {
    *now == T::default() && std::mem::take(was) != T::default()
}

/// The object `was`, which record `r` gives today, as the older import read it, to compare `now`
/// with. What the project does not have of it is added to `kept`.
fn as_read(was: &Item, now: &Item, r: &Record, kept: &mut BTreeSet<String>) -> Item {
    let mut was = was.clone();
    let mut hidden = vec![];
    let name = match (&mut was.kind, &now.kind) {
        (Kind::NetLabel(a), Kind::NetLabel(b)) => {
            hidden.push(("justification", unread(&mut a.justify, &b.justify)));
            format!("net label {}", a.text)
        }
        (Kind::Port(a), Kind::Port(b)) => {
            hidden.push(("name colour", unread(&mut a.text_color, &b.text_color)));
            // The fill was read only of a port marked solid, which Altium's own are not.
            hidden.push(("fill colour", r.get_bool("ISSOLID") != Some(true) && unread(&mut was.style.fill, &now.style.fill)));
            format!("port {}", a.name)
        }
        (Kind::TextFrame(a), Kind::TextFrame(b)) => {
            hidden.push(("underline", unread(&mut a.style.underline, &b.style.underline)));
            hidden.push(("collapsed", unread(&mut a.style.collapsed, &b.style.collapsed)));
            if a.note {
                // A note's box colours were the item's: read, but kept in another place.
                (was.style.color, was.style.fill) = (a.style.border_color, a.style.fill_color);
                unread(&mut a.style.border_color, &b.style.border_color);
                unread(&mut a.style.fill_color, &b.style.fill_color);
            }
            format!("{} \"{}\"", if a.note { "note" } else { "text frame" }, a.text.lines().next().unwrap_or_default())
        }
        (Kind::Component(a), Kind::Component(b)) => {
            hidden.push(("Type", unread(&mut a.attrs.kind, &b.attrs.kind)));
            format!("part {}", b.designator)
        }
        _ => return was,
    };
    let hidden: Vec<&str> = hidden.into_iter().filter(|h| h.1).map(|h| h.0).collect();
    if !hidden.is_empty() {
        kept.insert(format!("{name} ({})", hidden.join(", ")));
    }
    was
}

/// The object `was`, which record `r` gives today, as revision `rev` of the import read it, to
/// compare `now` with. None when that is the same, and an error when `now` cannot be compared.
pub(super) fn as_imported(was: &Item, now: &Item, r: &Record, rev: u32, templated: bool, kept: &mut BTreeSet<String>) -> Result<Option<Item>, String> {
    if rev < crate::sch::POINTS_REV && let Some((fewer, all)) = with_fewer_points(was, r) {
        if line(&fewer.kind) != line(&now.kind) {
            return Err(format!("a wire of {all} points was changed here, but an older CopperCraft did not read all of them. The SchDoc keeps its own: import it again, then change it"));
        }
        kept.insert(format!("a wire of {all} points (import the project again to have all of it here)"));
        return Ok(Some(fewer));
    }
    let mut read = (rev < crate::sch::LOOKS_REV).then(|| as_read(was, now, r, kept));
    // A template's frame that is one here was given its box again, with all of it read.
    let boxed_again = templated && matches!(now.kind, Kind::TextFrame(_));
    if rev < crate::sch::FRAMES_REV && !boxed_again && matches!(was.kind, Kind::TextFrame(_)) {
        read = Some(without_box(read.unwrap_or_else(|| was.clone()), now, r));
    }
    Ok(read)
}

/// The frame `was` as an import from before [`crate::sch::FRAMES_REV`] read it: without wrap and
/// clip, and as plain text where `now` still is one, as a template's frame then was.
fn without_box(mut was: Item, now: &Item, r: &Record) -> Item {
    let Kind::TextFrame(f) = &mut was.kind else { return was };
    match &now.kind {
        Kind::TextFrame(n) => {
            unread(&mut f.style.no_wrap, &n.style.no_wrap);
            unread(&mut f.style.clip, &n.style.clip);
        }
        Kind::Text(_) => {
            let colour = r.get_i64("TEXTCOLOR").or_else(|| r.get_i64("COLOR")).map_or(0, crate::sch::rgb);
            (was.style.color, was.style.fill) = (Some(colour), f.style.fill_color);
            was.kind = Kind::Text(crate::frames::flat(f));
        }
        _ => {}
    }
    was
}

/// The points of a wire or bus.
fn line(k: &Kind) -> Option<&[Point]> {
    if let Kind::Wire { points, .. } | Kind::Bus { points, .. } = k { Some(points) } else { None }
}

/// The wire or bus `was` as an import from before [`crate::sch::POINTS_REV`] read it, without the
/// points after the 50th or with a coordinate left out, and how many it has. None when it read all.
fn with_fewer_points(was: &Item, r: &Record) -> Option<(Item, usize)> {
    let mut was = was.clone();
    let (Kind::Wire { points, .. } | Kind::Bus { points, .. }) = &mut was.kind else { return None };
    let (names, all) = (r.points(), points.len());
    let mut names = names.iter();
    points.retain(|_| names.next().is_none_or(|[x, y]| !x.starts_with('E') && r.coord(x).is_some() && r.coord(y).is_some()));
    (points.len() < all).then_some((was, all))
}

/// The frame `was` of a sheet from before [`crate::sch::PAPER_REV`] as that import read it, to
/// compare `sheet` with. What the project does not have of it is added to `kept`.
pub(super) fn frame_as_read(was: &SheetFrame, sheet: &Sheet, kept: &mut BTreeSet<String>) -> SheetFrame {
    let mut was = *was;
    if sheet.imported < crate::sch::PAPER_REV {
        let hidden = [("the sheet's colour", unread(&mut was.sheet_color, &sheet.frame.sheet_color)), ("its title block without a border", unread(&mut was.hide_border, &sheet.frame.hide_border))];
        kept.extend(hidden.iter().filter(|h| h.1).map(|h| h.0.to_string()));
    }
    was
}

/// `items`, as read today, in the order that revision `rev` of the import had them in: before
/// [`crate::sch::TEMPLATE_REV`] the objects `template` lay over what is drawn on the sheet.
pub(super) fn order<'a>(items: &'a [Shared<Item>], rev: u32, template: &BTreeSet<u32>) -> impl Iterator<Item = &'a Shared<Item>> {
    let mut all: Vec<_> = items.iter().collect();
    if rev < crate::sch::TEMPLATE_REV {
        all.sort_by_key(|i| (crate::sch::read_last(i), i.origin.as_ref().is_some_and(|o| o.stream == "FileHeader" && template.contains(&o.index))));
    }
    all.into_iter()
}

/// Whether the sheet's template is not the one the file gives, `now`. The older import called
/// Altium's plain border by another name.
pub(super) fn template_changed(now: &str, sheet: &Sheet) -> bool {
    now != sheet.template && !(sheet.imported < crate::sch::LOOKS_REV && (now, sheet.template.as_str()) == ("Edge Border", "Altium Border"))
}

pub(super) fn warning(file: &str, kept: &BTreeSet<String>) -> Option<String> {
    let kept: Vec<&str> = kept.iter().map(String::as_str).collect();
    (!kept.is_empty()).then(|| format!("{file}: this sheet was imported by an older CopperCraft that did not read all of these, so the SchDoc keeps its own: {}. If you meant to change one to the default, change it in Altium", kept.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::writeback::Report;
    use coppercraft_altium::ole::{Compound, Stream};
    use coppercraft_altium::sch::{RecordStream, SchDoc};
    use coppercraft_model::Project;
    use coppercraft_model::sch::Justify;

    const RECORDS: [&str; 11] = [
        "|HEADER=Protel for Windows - Schematic Capture Binary File Version 5.0|",
        "|RECORD=31|FONTIDCOUNT=2|SIZE1=10|FONTNAME1=Arial|SIZE2=10|FONTNAME2=Arial|UNDERLINE2=T|BORDERON=T|",
        "|RECORD=25|LOCATION.X=100|LOCATION.Y=100|FONTID=1|JUSTIFICATION=2|TEXT=SDA|",
        "|RECORD=18|LOCATION.X=100|LOCATION.Y=200|WIDTH=60|HEIGHT=10|STYLE=3|COLOR=128|AREACOLOR=65280|TEXTCOLOR=255|NAME=SIG|",
        "|RECORD=209|LOCATION.X=100|LOCATION.Y=300|CORNER.X=200|CORNER.Y=350|COLOR=128|AREACOLOR=65535|FONTID=1|ISSOLID=T|SHOWBORDER=T|WORDWRAP=T|COLLAPSED=T|TEXT=Check|AUTHOR=TH|",
        "|RECORD=28|LOCATION.X=100|LOCATION.Y=400|CORNER.X=200|CORNER.Y=450|COLOR=128|AREACOLOR=65535|FONTID=2|ISSOLID=T|SHOWBORDER=T|WORDWRAP=T|TEXT=Title|",
        // Nothing the older import did not read.
        "|RECORD=25|LOCATION.X=100|LOCATION.Y=500|FONTID=1|TEXT=SCL|",
        "|RECORD=18|LOCATION.X=100|LOCATION.Y=600|WIDTH=60|HEIGHT=10|STYLE=3|COLOR=128|AREACOLOR=8454143|TEXTCOLOR=128|NAME=CLK|",
        "|RECORD=28|LOCATION.X=100|LOCATION.Y=700|CORNER.X=200|CORNER.Y=750|COLOR=128|AREACOLOR=65535|FONTID=1|ISSOLID=T|SHOWBORDER=T|WORDWRAP=T|TEXT=Plain|",
        "|RECORD=1|LIBREFERENCE=X|PARTCOUNT=2|CURRENTPARTID=1|LOCATION.X=500|LOCATION.Y=100|COMPONENTKIND=4|",
        "|RECORD=34|OWNERINDEX=8|LOCATION.X=500|LOCATION.Y=110|FONTID=1|NAME=Designator|TEXT=R3|",
    ];

    fn doc() -> SchDoc {
        let records = RECORDS.iter().map(|l| Record::new_text(l.trim_matches('|').split('|').map(|f| f.split_once('=').unwrap()).map(|(k, v)| (k.to_string(), v.as_bytes().to_vec())).collect())).collect();
        let data = RecordStream { records, trailing: vec![] }.encode().unwrap();
        SchDoc::from_compound(Compound { streams: vec![Stream { path: "/FileHeader".into(), data }], ..Compound::default() }).unwrap()
    }

    /// The sheet of [`doc`] as 0.1.0 imported it.
    fn old_sheet() -> (Project, Sheet) {
        let mut p = Project::new("scratch");
        let mut s = crate::sch::sheet(&mut p, &doc(), "Main.SchDoc", &mut vec![]);
        s.imported = 1;
        s.template = "Altium Border".into();
        for it in &mut s.items {
            let it = &mut **it;
            match &mut it.kind {
                Kind::NetLabel(l) => l.justify = Justify::default(),
                Kind::Component(c) => c.attrs.kind = Default::default(),
                Kind::Port(q) => (q.text_color, it.style.fill) = (None, None),
                Kind::TextFrame(f) => {
                    (f.style.underline, f.style.collapsed) = (false, false);
                    if f.note {
                        (it.style.color, it.style.fill) = (f.style.border_color.take(), f.style.fill_color.take());
                    }
                }
                _ => {}
            }
        }
        (p, s)
    }

    /// The records after writing `s` back, and the warnings.
    fn write(p: &Project, s: &Sheet) -> (Vec<Record>, Vec<String>) {
        let (mut d, mut report) = (doc(), Report::default());
        crate::writeback::sch::write_sheet(p, p, s, &mut d, &mut crate::writeback::new::added::Added::new(p, &[]), &mut report);
        (d.objects().to_vec(), report.warnings)
    }

    fn field(r: &[Record], i: usize, key: &str) -> Option<i64> {
        r[i].get_i64(key)
    }

    #[test]
    fn an_unedited_older_sheet_keeps_every_record_and_names_what_it_did_not_read() {
        let (p, s) = old_sheet();
        let (after, warnings) = write(&p, &s);
        assert_eq!(after, doc().objects());
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        for name in ["net label SDA (justification)", "port SIG (name colour, fill colour)", "note \"Check\" (collapsed)", "text frame \"Title\" (underline)", "part R3 (Type)"] {
            assert!(warnings[0].contains(name), "{name}: {warnings:?}");
        }
        assert!(["SCL", "CLK", "Plain"].iter().all(|n| !warnings[0].contains(n)), "{warnings:?}");
    }

    #[test]
    fn edits_to_an_older_sheet_are_written_and_leave_the_rest_of_the_object() {
        let (p, mut s) = old_sheet();
        let by = coppercraft_model::geom::pt(2_540_000, 0);
        for it in &mut s.items {
            let it = &mut **it;
            match &mut it.kind {
                Kind::NetLabel(l) if l.text == "SDA" => l.at = l.at + by,
                Kind::NetLabel(l) => l.justify = Justify::TopCentre,
                Kind::Port(q) if q.name == "SIG" => (q.at, q.text_color) = (q.at + by, Some(0x00_00FF)),
                Kind::Port(_) => it.style.fill = Some(0x00_00FF),
                Kind::TextFrame(f) if f.note => (f.a, f.b, f.style.fill_color) = (f.a + by, f.b + by, Some(0x00_00FF)),
                Kind::TextFrame(f) if f.text == "Title" => (f.a, f.b) = (f.a + by, f.b + by),
                Kind::Component(c) => (c.placement.at, c.designator) = (c.placement.at + by, "R33".into()),
                _ => {}
            }
        }
        let (r, warnings) = write(&p, &s);
        assert_eq!((field(&r, 1, "LOCATION.X"), field(&r, 1, "JUSTIFICATION")), (Some(110), Some(2)), "a moved label");
        assert_eq!(field(&r, 5, "JUSTIFICATION"), Some(7), "a label justified since");
        assert_eq!((field(&r, 2, "LOCATION.X"), field(&r, 2, "TEXTCOLOR"), field(&r, 2, "AREACOLOR")), (Some(110), Some(0xFF_0000), Some(65280)), "a port moved and its name coloured since");
        assert_eq!((field(&r, 6, "AREACOLOR"), field(&r, 6, "TEXTCOLOR")), (Some(0xFF_0000), Some(128)), "a port filled since");
        assert_eq!((field(&r, 3, "LOCATION.X"), field(&r, 3, "AREACOLOR"), field(&r, 3, "COLOR"), r[3].get_bool("COLLAPSED")), (Some(110), Some(0xFF_0000), Some(128), Some(true)), "a note moved and filled since");
        assert_eq!((field(&r, 4, "LOCATION.X"), field(&r, 4, "FONTID")), (Some(110), Some(2)), "a moved underlined frame");
        assert_eq!((field(&r, 8, "LOCATION.X"), field(&r, 8, "COMPONENTKIND"), r[9].get_str("TEXT").as_deref()), (Some(510), Some(4), Some("R33")), "a part moved and renamed since");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("port SIG (fill colour)") && !warnings[0].contains("CLK"), "{warnings:?}");
    }

    #[test]
    fn a_sheet_imported_now_writes_a_look_set_back_to_the_default() {
        let (p, _) = old_sheet();
        let mut s = crate::sch::sheet(&mut p.clone(), &doc(), "Main.SchDoc", &mut vec![]);
        for it in &mut s.items {
            if let Kind::NetLabel(l) = &mut it.kind {
                l.justify = Justify::default();
            }
        }
        let (r, warnings) = write(&p, &s);
        assert_eq!((field(&r, 1, "JUSTIFICATION"), warnings), (None, vec![]));
    }
}
