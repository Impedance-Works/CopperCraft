//! Text frames and notes of a sheet's template, which were imported as plain text without their box.

use crate::sch::{FRAMES_REV, SPECIAL_REV, special};
use coppercraft_model::sch::{Justify, Kind, Sheet, Text, TextFrame};
use coppercraft_model::geom::pt;
use coppercraft_model::Project;
use std::collections::BTreeSet;
use std::path::Path;

/// The text an older import made of a template's frame `f`: no box, hanging from its top left.
pub(crate) fn flat(f: &TextFrame) -> Text {
    Text { at: pt(f.a.x.min(f.b.x), f.a.y.max(f.b.y)), text: f.text.clone(), size: f.size, angle: 0.0, justify: Justify::TopLeft, font: f.font.clone() }
}

/// Whether `s` is from before [`FRAMES_REV`] and has a text that a frame may have been made into.
fn may_be_flat(s: &Sheet) -> bool {
    (1..FRAMES_REV).contains(&s.imported) && s.items.iter().any(|i| i.origin.is_some() && matches!(&i.kind, Kind::Text(t) if t.justify == Justify::TopLeft && t.angle == 0.0))
}

/// Give each text of `ours` that is still exactly what an older import made of a frame of `fresh`
/// its box back. One moved, edited or recoloured since stays as it is. How many were given one.
pub(crate) fn box_again(ours: &mut Sheet, fresh: &Sheet, project: &Project) -> usize {
    let mut done = 0;
    let pname = if project.name.is_empty() { String::new() } else { format!("{}.PrjPcb", project.name) };
    for i in 0..ours.items.len() {
        let old = &ours.items[i];
        let Kind::Text(t) = &old.kind else { continue };
        let Some(new) = old.origin.as_ref().and_then(|o| fresh.items.iter().find(|n| n.origin.as_ref() == Some(o))) else { continue };
        let Kind::TextFrame(f) = &new.kind else { continue };
        // The old text had the frame's text colour, or the border's where the file names none.
        let colour = old.style.color == f.color || f.color == Some(0) && old.style.color == f.style.border_color;
        // Imports before [`SPECIAL_REV`] showed `=Name` as the parameter's value.
        let mut was = flat(f);
        if ours.imported < SPECIAL_REV && t.text == special(&f.text, &fresh.params, &project.params, &fresh.file, &pname) {
            was.text.clone_from(&t.text);
        }
        if *t != was || !colour || old.style.fill != f.style.fill_color || (old.style.dash, old.style.hollow) != (new.style.dash, new.style.hollow) {
            continue;
        }
        let item = &mut ours.items[i];
        let item = &mut **item;
        (item.kind, item.style) = (new.kind.clone(), new.style);
        done += 1;
    }
    done
}

/// [`box_again`] for a sheet from before [`FRAMES_REV`], and give its other frames what that
/// import did not read of them, so that comparing it with `fresh` lists no change. A frame of the
/// template, the objects `template`, is one given its box again with all of it read.
pub(crate) fn as_read_now(ours: &mut Sheet, fresh: &Sheet, project: &Project, template: &BTreeSet<u32>) {
    box_again(ours, fresh, project);
    for i in 0..ours.items.len() {
        let old = &ours.items[i];
        let Kind::TextFrame(a) = &old.kind else { continue };
        if old.origin.as_ref().is_some_and(|o| o.stream == "FileHeader" && template.contains(&o.index)) {
            continue;
        }
        let Some(Kind::TextFrame(b)) = old.origin.as_ref().and_then(|o| fresh.items.iter().find(|n| n.origin.as_ref() == Some(o))).map(|n| &n.kind) else { continue };
        let (no_wrap, clip) = (a.style.no_wrap || b.style.no_wrap, a.style.clip || b.style.clip);
        if (no_wrap, clip) != (a.style.no_wrap, a.style.clip)
            && let Kind::TextFrame(a) = &mut ours.items[i].kind
        {
            (a.style.no_wrap, a.style.clip) = (no_wrap, clip);
        }
    }
}

/// Whether a sheet of `p` may have a frame that an older import made into plain text.
pub fn may_need_boxes(p: &Project) -> bool {
    p.sheets.iter().any(|s| may_be_flat(s))
}

/// Give a project from an older import the boxes of its template frames back, reading only the
/// sheets that may need it, from `prj`, the project file of the copy kept of what was imported.
/// What cannot be read is left as it is. How many texts got a box.
pub fn box_again_from(ours: &mut Project, prj: &Path) -> usize {
    let Ok(bytes) = std::fs::read(prj) else { return 0 };
    let whole = crate::ext(prj) == "prjpcb";
    let text = String::from_utf8_lossy(&bytes);
    let parsed = if whole { crate::prj::Prj::parse(&text) } else { crate::prj::Prj::parse("") };
    let mut scratch = Project::new(&prj.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    parsed.apply(&mut scratch);
    let dir = prj.parent().unwrap_or(Path::new("."));
    let docs: Vec<_> = if whole {
        parsed.documents().iter().map(|d| crate::document(dir, d)).filter(|p| crate::ext(p) == "schdoc" && p.is_file()).collect()
    } else if crate::ext(prj) == "schdoc" && prj.is_file() {
        vec![prj.to_path_buf()]
    } else {
        vec![]
    };
    let names = crate::document_names(dir, &docs);
    let mut done = 0;
    for k in 0..ours.sheets.len() {
        if !may_be_flat(&ours.sheets[k]) {
            continue;
        }
        let Some((doc, name)) = docs.iter().zip(&names).find(|(_, n)| **n == ours.sheets[k].file) else { continue };
        let Ok(doc) = coppercraft_altium::sch::SchDoc::read(doc) else { continue };
        let fresh = crate::sch::sheet(&mut scratch, &doc, name, &mut vec![]);
        let mut sheet = (*ours.sheets[k]).clone();
        let boxed = box_again(&mut sheet, &fresh, &scratch);
        if boxed > 0 {
            *ours.sheets[k] = sheet;
            done += boxed;
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use crate::writeback::Report;
    use coppercraft_altium::ole::{Compound, Stream};
    use coppercraft_altium::sch::{Record, RecordStream, SchDoc};
    use coppercraft_model::Project;
    use coppercraft_model::sch::{Item, Kind, Sheet, TextFrame};

    const RECORDS: [&str; 5] = [
        "|HEADER=Protel for Windows - Schematic Capture Binary File Version 5.0|",
        "|RECORD=31|FONTIDCOUNT=1|SIZE1=10|FONTNAME1=Arial|BORDERON=T|",
        "|RECORD=39|FILENAME=A4.SchDot|",
        "|RECORD=28|OWNERINDEX=1|LOCATION.X=30|LOCATION.Y=20|CORNER.X=220|CORNER.Y=110|FONTID=1|COLOR=128|AREACOLOR=65535|TEXTCOLOR=255|SHOWBORDER=T|ISSOLID=T|WORDWRAP=T|TEXT=A long licence text that wraps in its box|",
        "|RECORD=28|OWNERINDEX=1|LOCATION.X=30|LOCATION.Y=200|CORNER.X=90|CORNER.Y=230|FONTID=1|CLIPTORECT=T|TEXT=One line|",
    ];

    fn doc() -> SchDoc {
        let records = RECORDS.iter().map(|l| Record::new_text(l.trim_matches('|').split('|').map(|f| f.split_once('=').unwrap()).map(|(k, v)| (k.to_string(), v.as_bytes().to_vec())).collect())).collect();
        let data = RecordStream { records, trailing: vec![] }.encode().unwrap();
        SchDoc::from_compound(Compound { streams: vec![Stream { path: "/FileHeader".into(), data }], ..Compound::default() }).unwrap()
    }

    fn imported() -> (Project, Sheet) {
        let mut p = Project::new("scratch");
        let s = crate::sch::sheet(&mut p, &doc(), "Main.SchDoc", &mut vec![]);
        (p, s)
    }

    fn frames(s: &Sheet) -> Vec<&TextFrame> {
        s.items.iter().filter_map(|i| if let Kind::TextFrame(f) = &i.kind { Some(f) } else { None }).collect()
    }

    fn write(p: &Project, s: &Sheet) -> (Vec<Record>, Vec<String>) {
        let (mut d, mut report) = (doc(), Report::default());
        crate::writeback::sch::write_sheet(p, p, s, &mut d, &mut crate::writeback::new::added::Added::new(p, &[]), &mut report);
        (d.objects().to_vec(), report.warnings)
    }

    fn edit(s: &mut Sheet, change: impl Fn(&mut Item)) {
        s.items.iter_mut().for_each(|i| change(i));
    }

    #[test]
    fn a_frame_of_the_template_keeps_its_box_and_wraps_as_the_file_says() {
        let (_, s) = imported();
        let f = frames(&s);
        assert_eq!(f.len(), 2, "{:?}", s.items);
        assert_eq!((f[0].style.no_wrap, f[0].style.clip, f[0].border, f[0].fill), (false, false, true, true));
        assert_eq!((f[0].style.border_color, f[0].style.fill_color, f[0].color), (Some(0x80_0000), Some(0xFF_FF00), Some(0xFF_0000)));
        assert_eq!((f[1].style.no_wrap, f[1].style.clip), (true, true), "a flag Altium leaves out is off");
    }

    #[test]
    fn an_untouched_template_frame_writes_the_same_records_and_edited_text_changes_one() {
        let (p, mut s) = imported();
        assert_eq!(write(&p, &s), (doc().objects().to_vec(), vec![]));
        edit(&mut s, |i| if let Kind::TextFrame(f) = &mut i.kind && f.text == "One line" {
            f.text = "Another".into();
        });
        let (after, warnings) = write(&p, &s);
        let before = doc().objects().to_vec();
        let changed: Vec<usize> = (0..before.len()).filter(|&i| before[i] != after[i]).collect();
        assert_eq!((changed, after[3].get_str("TEXT").as_deref(), warnings), (vec![3], Some("Another"), vec![]));
    }
}
