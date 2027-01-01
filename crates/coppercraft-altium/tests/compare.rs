//! The round trip comparison must see every kind of loss. The files here are made up; the corpus
//! tests print counts only and skip when the corpus folder is absent.

use coppercraft_altium::compare::{self, Change, Comparison, Group};
use coppercraft_altium::ole::{Compound, Stream};
use coppercraft_altium::pcb::record::{Record as _, Records};
use coppercraft_altium::pcb::{Prim, PropRecord, Track, build};
use coppercraft_altium::sch::{Record, RecordStream};
use std::path::PathBuf;

/// A folder of its own for one test, removed at the end.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("cc-compare-{}-{name}", std::process::id()));
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::create_dir_all(dir.join("b")).unwrap();
        Folder(dir)
    }

    /// Write the two sides under one file name and compare them.
    fn compare(&self, name: &str, a: &Compound, b: &Compound) -> Comparison {
        let (x, y) = (self.0.join("a").join(name), self.0.join("b").join(name));
        a.write(&x).unwrap();
        b.write(&y).unwrap();
        compare::document(&x, &y).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn compound(streams: &[(&str, Vec<u8>)]) -> Compound {
    Compound { storages: vec![], streams: streams.iter().map(|(p, d)| Stream { path: (*p).into(), data: d.clone() }).collect() }
}

/// A sheet of records written as `KEY=VALUE|...`, after the record of the sheet itself.
fn sheet(records: &[&str]) -> Compound {
    let head = format!("HEADER=made up|WEIGHT={}|RECORD=31|SHEETSTYLE=1", records.len() + 1);
    let (head, page) = head.split_at(head.find("|RECORD").unwrap());
    let fields = |r: &str| r.split('|').map(|f| f.split_once('=').unwrap()).map(|(k, v)| (k.to_string(), v.as_bytes().to_vec())).collect();
    let records = [head, &page[1..]].into_iter().chain(records.iter().copied()).map(|r| Record::new_text(fields(r))).collect();
    compound(&[("/FileHeader", RecordStream { records, trailing: vec![] }.encode().unwrap())])
}

fn props(records: &[&[(&str, &str)]]) -> Vec<u8> {
    Records { items: records.iter().map(|r| PropRecord::from_pairs(r)).collect(), tail: vec![] }.encode()
}

fn track(x: i32, net: u16) -> Track {
    use coppercraft_altium::pcb::Primitive;
    let mut t = build::track();
    let ends: Vec<u8> = [x, 0, x + 1000, 0, 100].iter().flat_map(|v| v.to_le_bytes()).collect();
    t.patch(13, &ends);
    t.patch(3, &net.to_le_bytes());
    t
}

/// A board of nets and tracks, with the counts its files keep.
fn board(nets: &[&str], tracks: Vec<Track>) -> Compound {
    let nets: Vec<Vec<(&str, &str)>> = nets.iter().map(|n| vec![("NAME", *n), ("COLOR", "255")]).collect();
    let nets: Vec<&[(&str, &str)]> = nets.iter().map(Vec::as_slice).collect();
    let count = |n: usize| (n as u32).to_le_bytes().to_vec();
    compound(&[
        ("/Nets6/Header", count(nets.len())),
        ("/Nets6/Data", props(&nets)),
        ("/Tracks6/Header", count(tracks.len())),
        ("/Tracks6/Data", Records { items: tracks, tail: vec![] }.encode()),
    ])
}

/// The one loss there is.
fn only(c: &Comparison) -> Group {
    let found = c.losses();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].count, 1);
    found[0].clone()
}

const PART: &str = "RECORD=1|LIBREFERENCE=RES|LOCATION.X=100|LOCATION.Y=200|UNIQUEID=AAAAAAAA";
const VALUE: &str = "RECORD=41|OWNERINDEX=1|LOCATION.X=100|LOCATION.Y=210|COLOR=128|NAME=Value|TEXT=10k|UNIQUEID=BBBBBBBB";
const WIRE: &str = "RECORD=27|LINEWIDTH=1|LOCATIONCOUNT=2|X1=10|Y1=10|X2=50|Y2=10|UNIQUEID=CCCCCCCC";

#[test]
fn equal_files_have_no_differences() {
    let f = Folder::new("equal");
    let s = sheet(&[PART, VALUE, WIRE]);
    assert!(f.compare("a.SchDoc", &s, &s).groups().is_empty());
    let b = board(&["GND", "VCC"], vec![track(0, 0), track(5000, 1)]);
    assert!(f.compare("a.PcbDoc", &b, &b).groups().is_empty());
}

#[test]
fn a_dropped_attribute_is_missing() {
    let f = Folder::new("dropped");
    let c = f.compare("a.SchDoc", &sheet(&[PART, VALUE, WIRE]), &sheet(&[PART, &VALUE.replace("COLOR=128|", ""), WIRE]));
    let g = only(&c);
    assert_eq!((g.kind.as_str(), g.attr.as_str(), g.change), ("Component/Parameter", "COLOR", Change::Missing));
    assert_eq!(c.json()["groups"][0]["change"], "missing");
    assert!(c.text(false).contains("COLOR") && !c.text(false).contains("128"), "values show only when asked for");
}

#[test]
fn a_changed_value_is_changed() {
    let f = Folder::new("changed");
    let g = only(&f.compare("a.SchDoc", &sheet(&[PART, VALUE]), &sheet(&[PART, &VALUE.replace("10k", "22k")])));
    assert_eq!((g.attr.as_str(), g.change), ("TEXT", Change::Changed));
    // On a board: a width, a rounding, and a byte with no known meaning.
    use coppercraft_altium::pcb::Primitive;
    let edit = |at: usize, v: u8| {
        let mut t = track(0, 0);
        t.patch(at, &[v]);
        board(&["GND"], vec![t])
    };
    let plain = board(&["GND"], vec![track(0, 0)]);
    let find = |b: &Compound| only(&f.compare("a.PcbDoc", &plain, b));
    assert_eq!((find(&edit(29, 200)).attr.as_str(), find(&edit(29, 200)).change), ("width", Change::Changed));
    assert_eq!(find(&edit(29, 101)).change, Change::Rounded);
    assert_eq!(find(&edit(39, 7)).attr, "byte 39");
    assert_eq!(find(&edit(1, track(0, 0).main()[1] ^ 0x04)).attr, "flag 0x4 (not locked)");
}

#[test]
fn a_missing_record_is_missing() {
    let f = Folder::new("missing");
    let g = only(&f.compare("a.SchDoc", &sheet(&[PART, VALUE, WIRE]), &sheet(&[PART, VALUE])));
    assert_eq!((g.kind.as_str(), g.change), ("Wire", Change::MissingRecord));
    let (a, b) = (board(&["GND"], vec![track(0, 0), track(5000, 0)]), board(&["GND"], vec![track(5000, 0)]));
    assert_eq!(only(&f.compare("a.PcbDoc", &a, &b)).change, Change::MissingRecord);
    assert_eq!(only(&f.compare("a.PcbDoc", &b, &a)).change, Change::ExtraRecord);
}

#[test]
fn an_unknown_stream_is_reported() {
    let f = Folder::new("unknown");
    let with = |data: &[u8]| {
        let mut c = board(&["GND"], vec![track(0, 0)]);
        c.streams.push(Stream { path: "/Novelty/Data".into(), data: data.to_vec() });
        c
    };
    let c = f.compare("a.PcbDoc", &with(&[1, 2, 3, 4, 5]), &with(&[1, 2, 9, 4, 5]));
    assert_eq!((only(&c).kind.as_str(), only(&c).change), ("Stream /Novelty/Data", Change::Changed));
    assert_eq!(c.unparsed, ["Stream /Novelty/Data"]);
    let gone = f.compare("a.PcbDoc", &with(&[1, 2, 3, 4, 5]), &board(&["GND"], vec![track(0, 0)]));
    assert_eq!(only(&gone).change, Change::MissingRecord);
    // Bytes after the last whole record count too.
    let mut cut = board(&["GND"], vec![track(0, 0)]);
    cut.stream_mut("/Tracks6/Data").unwrap().extend([4, 9]);
    assert_eq!(only(&f.compare("a.PcbDoc", &cut, &board(&["GND"], vec![track(0, 0)]))).kind, "Stream /Tracks6/Data (after the last record)");
}

#[test]
fn an_unknown_record_kind_is_compared() {
    let f = Folder::new("kind");
    let odd = "RECORD=399|LOCATION.X=1|LOCATION.Y=2|SPARKLE=7";
    let g = only(&f.compare("a.SchDoc", &sheet(&[odd]), &sheet(&[&odd.replace("=7", "=8")])));
    assert_eq!((g.kind.as_str(), g.attr.as_str()), ("Record 399 (unknown)", "SPARKLE"));
    let prim = |v: u8| {
        let raw = [&[0x1E, 20, 0, 0, 0][..], &[v; 20]].concat();
        let mut c = board(&["GND"], vec![]);
        *c.stream_mut("/Tracks6/Data").unwrap() = Records { items: vec![Prim::from_raw(raw)], tail: vec![] }.encode();
        c
    };
    assert!(!f.compare("a.PcbDoc", &prim(1), &prim(2)).losses().is_empty());
}

#[test]
fn renumbered_and_reordered_records_are_explained() {
    let f = Folder::new("order");
    let a = board(&["GND", "VCC"], vec![track(0, 0), track(5000, 1)]);
    let b = board(&["VCC", "GND"], vec![track(5000, 0), track(0, 1)]);
    let c = f.compare("a.PcbDoc", &a, &b);
    assert!(c.losses().is_empty(), "{:?}", c.losses());
    assert!(c.groups().iter().any(|g| g.harmless == Some("record number")));
    // The same numbers on the other net are a real change.
    let swapped = board(&["VCC", "GND"], vec![track(0, 0), track(5000, 1)]);
    assert!(f.compare("a.PcbDoc", &a, &swapped).losses().iter().any(|g| g.attr == "net" && g.count == 2));
}

#[test]
fn only_listed_reasons_explain_a_difference() {
    let f = Folder::new("harmless");
    let c = f.compare("a.SchDoc", &sheet(&[PART, WIRE]), &sheet(&[&format!("{PART}|ISMIRRORED=F"), &WIRE.replace("LINEWIDTH", "LineWidth")]));
    assert!(c.losses().is_empty(), "{:?}", c.losses());
    let groups = c.groups();
    assert!(groups.iter().any(|g| g.harmless == Some("zero left out")), "{groups:?}");
    assert!(compare::reason("zero left out").is_some());
    assert!(groups.iter().all(|g| g.harmless.and_then(compare::reason).is_some()), "{groups:?}");
    // A value that is not zero is a loss, whichever side has it.
    let c = f.compare("a.SchDoc", &sheet(&[PART]), &sheet(&[&format!("{PART}|ISMIRRORED=T")]));
    assert_eq!(only(&c).change, Change::Extra);
}

#[test]
fn a_project_reports_documents_and_settings() {
    let f = Folder::new("project");
    let write = |side: &str, text: &str| {
        let p = f.0.join(side).join("p.PrjPcb");
        std::fs::write(&p, text).unwrap();
        p
    };
    let text = "[Design]\r\nVersion=1.0\r\nOutputPath=out\r\n[Document1]\r\nDocumentPath=one.SchDoc\r\n[Document2]\r\nDocumentPath=notes.txt\r\n";
    let a = write("a", text);
    let b = write("b", "[Design]\r\nVersion=1.0\r\n[Document1]\r\nDocumentPath=one.SchDoc\r\n");
    std::fs::write(f.0.join("a/notes.txt"), "hello").unwrap();
    for side in ["a", "b"] {
        sheet(&[PART]).write(&f.0.join(side).join("one.SchDoc")).unwrap();
    }
    let found = compare::project(&a, &b).unwrap().losses();
    let has = |kind: &str, attr: &str, change| found.iter().any(|g| (g.kind.as_str(), g.attr.as_str(), g.change) == (kind, attr, change));
    assert!(has("[Design]", "OutputPath", Change::Missing), "{found:?}");
    assert!(has("[Document#]", "", Change::MissingRecord) && has("File .txt", "", Change::MissingRecord), "{found:?}");
    assert_eq!(found.len(), 3, "{found:?}");
}

/// Every corpus file against itself has no difference, and against itself with one record taken
/// out has that one loss. Prints counts only.
#[test]
fn corpus_files_compare() {
    let f = Folder::new("corpus");
    let files = coppercraft_altium::corpus_files(&["SchDoc", "PcbDoc"]);
    if coppercraft_altium::corpus_dir().is_some() {
        assert!(!files.is_empty(), "corpus folder exists but contains no documents");
    }
    if files.is_empty() {
        coppercraft_skips::skip("corpus_files_compare", "COPPERCRAFT_CORPUS");
        return;
    }
    let (mut records, mut unparsed) = (0, 0);
    for (n, path) in files.iter().enumerate() {
        let same = compare::document(path, path).unwrap();
        assert!(same.groups().is_empty(), "file {n}: {} groups differ from themselves", same.groups().len());
        records += same.kinds.values().map(|t| t.before).sum::<usize>();
        unparsed += same.unparsed.len();
        let mut c = Compound::read(path).unwrap();
        if let Some(data) = c.stream_mut("/Tracks6/Data") {
            let mut r = Records::<Track>::decode(data);
            if r.items.pop().is_some() {
                *data = r.encode();
                let cut = f.0.join("cut.PcbDoc");
                c.write(&cut).unwrap();
                let missing: usize = compare::document(path, &cut).unwrap().losses().iter().filter(|g| g.change == Change::MissingRecord).map(|g| g.count).sum();
                assert_eq!(missing, 1, "file {n}");
            }
        }
    }
    println!("{} files, {records} records, {unparsed} streams compared as bytes", files.len());
}
