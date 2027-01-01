//! The text frames of a sheet's template, which an older import made into plain text.

use super::*;
use coppercraft_altium::sch::{Record, SchDoc};
use coppercraft_model::sch::{Justify, Kind, Text};

/// Give the exported sheet a template with two frames, as Altium's own sheets have.
fn with_template(file: &Path) {
    let mut doc = SchDoc::read(file).unwrap();
    let at = doc.objects().len();
    let frame = |y: i64, text: &str, flags: &str| format!("|RECORD=28|OWNERINDEX={at}|LOCATION.X=30|LOCATION.Y={y}|CORNER.X=220|CORNER.Y={}|FONTID=1|COLOR=128|AREACOLOR=65535|TEXTCOLOR=255|SHOWBORDER=T|ISSOLID=T|{flags}|TEXT={text}|", y + 80);
    for line in ["|RECORD=39|FILENAME=A4.SchDot|".to_string(), frame(20, "Licence", "WORDWRAP=T|CLIPTORECT=T"), frame(200, "Notice", "WORDWRAP=F"), frame(400, "=NoSuchName", "WORDWRAP=T")] {
        let fields = line.trim_matches('|').split('|').map(|f| f.split_once('=').unwrap()).map(|(k, v)| (k.to_string(), v.as_bytes().to_vec())).collect();
        doc.header.records.push(Record::new_text(fields));
    }
    doc.write(file).unwrap();
}

fn items(s: &Session) -> Vec<coppercraft_model::sch::Item> {
    s.project.sheets[0].items.iter().map(|i| (**i).clone()).collect()
}

/// Turn the project back into what the older import made of it.
fn as_older(s: &mut Session) {
    let sheet = &mut s.project.sheets[0];
    sheet.imported = 6;
    for item in &mut sheet.items {
        let Kind::TextFrame(f) = &item.kind else { continue };
        let (f, at) = (f.clone(), coppercraft_model::geom::pt(f.a.x.min(f.b.x), f.a.y.max(f.b.y)));
        let item = &mut **item;
        (item.style.color, item.style.fill) = (f.color, f.style.fill_color);
        item.kind = Kind::Text(Text { at, text: if f.text == "=NoSuchName" { "*".into() } else { f.text }, size: f.size, angle: 0.0, justify: Justify::TopLeft, font: f.font });
    }
}

fn texts(s: &Session) -> Vec<(bool, String)> {
    s.project.sheets[0].items.iter().filter_map(|i| match &i.kind {
        Kind::TextFrame(f) => Some((true, f.text.clone())),
        Kind::Text(t) => Some((false, t.text.clone())),
        _ => None,
    }).collect()
}

#[test]
fn an_older_project_gets_the_boxes_back_on_open_without_writing() {
    let b = Bench::new("template-frames");
    let original = b.prj.with_file_name("Main.SchDoc");
    with_template(&original);
    let mut s = b.open();
    let now = items(&s);
    as_older(&mut s);
    s.run("project.save", json!({})).unwrap();
    let file = b.root.join("cc/L.ccprj");
    let saved = || std::fs::read_dir(file.parent().unwrap()).unwrap().flatten().filter(|f| f.path().is_file()).map(|f| (f.file_name(), std::fs::read(f.path()).unwrap())).collect::<std::collections::BTreeMap<_, _>>();
    let before = saved();
    let mut s = b.session();
    s.run("project.open", json!({"path": file})).unwrap();
    assert_eq!(items(&s), now);
    assert!(!s.dirty, "opening counts as no change");
    assert_eq!(saved(), before, "opening writes nothing");

    // An export over the originals writes nothing for them.
    let out = b.root.join("out");
    s.run("export.altium", json!({"dir": out})).unwrap();
    let exported = out.join("Main.SchDoc");
    assert_eq!(SchDoc::read(&exported).unwrap().objects(), SchDoc::read(&original).unwrap().objects());

    // A change made in Altium is read with no change listed here.
    b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
    let r = changes(&mut s);
    assert_eq!((&r["can_keep"], &r["here"]), (&json!(true), &json!([])), "{r:#}");
}

#[test]
fn a_sheet_imported_alone_gets_its_boxes_back_on_open() {
    let b = Bench::new("template-frames-alone");
    let original = b.prj.with_file_name("Main.SchDoc");
    with_template(&original);
    let mut s = b.session();
    s.run("project.import_altium", json!({"path": original})).unwrap();
    let now = items(&s);
    as_older(&mut s);
    let file = b.root.join("alone/L.ccprj");
    s.run("project.save", json!({"path": file, "overwrite": true})).unwrap();
    let mut s = b.session();
    s.run("project.open", json!({"path": file})).unwrap();
    assert_eq!(items(&s), now);
}

#[test]
fn a_text_edited_since_the_older_import_stays_as_it_is() {
    let b = Bench::new("template-frames-edited");
    with_template(&b.prj.with_file_name("Main.SchDoc"));
    let mut s = b.open();
    as_older(&mut s);
    let sheet = &mut s.project.sheets[0];
    for item in &mut sheet.items {
        if let Kind::Text(t) = &mut item.kind && t.text == "Notice" {
            t.text = "My notice".into();
        }
    }
    s.run("project.save", json!({})).unwrap();
    let mut s = b.session();
    s.run("project.open", json!({"path": b.root.join("cc/L.ccprj")})).unwrap();
    assert_eq!(texts(&s), [(true, "Licence".to_string()), (false, "My notice".to_string()), (true, "=NoSuchName".to_string())]);
}

#[test]
fn a_repaired_box_set_back_to_the_default_is_written() {
    let b = Bench::new("template-frames-default");
    let original = b.prj.with_file_name("Main.SchDoc");
    with_template(&original);
    let mut s = b.open();
    as_older(&mut s);
    s.run("project.save", json!({})).unwrap();
    let mut s = b.session();
    s.run("project.open", json!({"path": b.root.join("cc/L.ccprj")})).unwrap();
    for item in &mut s.project.sheets[0].items {
        if let Kind::TextFrame(f) = &mut item.kind {
            (f.style.no_wrap, f.style.clip) = (false, false);
        }
    }
    let out = b.root.join("out");
    s.run("export.altium", json!({"dir": out})).unwrap();
    let doc = SchDoc::read(&out.join("Main.SchDoc")).unwrap();
    let flags = |text: &str| {
        let r = doc.objects().iter().find(|r| r.get_str("TEXT").as_deref() == Some(text)).unwrap();
        (r.get_str("WORDWRAP").as_deref() == Some("T"), r.get_str("CLIPTORECT").as_deref() == Some("T"))
    };
    assert_eq!((flags("Licence"), flags("Notice")), ((true, false), (true, false)));

    // Reading the Altium files again lists it as a change made here.
    b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
    let r = changes(&mut s);
    assert!(r["here"].as_array().is_some_and(|a| !a.is_empty()), "{r:#}");
}
