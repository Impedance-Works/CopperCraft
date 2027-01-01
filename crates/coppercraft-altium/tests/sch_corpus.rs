//! SchDoc codec checks against the real corpus (skipped when the corpus folder is absent).
use coppercraft_altium::ole::Compound;
use coppercraft_altium::sch::{RecordStream, RecordType, SchDoc};

fn files() -> Vec<std::path::PathBuf> {
    let files = coppercraft_altium::corpus_files(&["SchDoc"]);
    if coppercraft_altium::corpus_dir().is_some() {
        assert!(!files.is_empty(), "corpus folder exists but holds no SchDoc files");
    }
    files
}

#[test]
fn record_streams_round_trip() {
    let files = files();
    if files.is_empty() {
        coppercraft_skips::skip("record_streams_round_trip", "COPPERCRAFT_CORPUS");
        return;
    }
    for f in files {
        let c = Compound::read(&f).unwrap();
        for name in ["/FileHeader", "/Additional"] {
            let bytes = c.stream(name).unwrap();
            let rs = RecordStream::decode(bytes);
            assert!(rs.trailing.is_empty(), "{f:?} {name} has trailing bytes");
            assert_eq!(rs.encode().unwrap(), bytes, "{f:?} {name}");
        }
    }
}

#[test]
fn whole_file_round_trip() {
    let files = files();
    if files.is_empty() {
        coppercraft_skips::skip("whole_file_round_trip", "COPPERCRAFT_CORPUS");
        return;
    }
    for f in files {
        let doc = SchDoc::read(&f).unwrap();
        let bytes = doc.to_compound().unwrap().to_bytes().unwrap();
        let again = Compound::from_bytes(&bytes).unwrap();
        assert_eq!(again.streams, Compound::read(&f).unwrap().streams, "{f:?}");
    }
}

#[test]
fn edit_designator_changes_one_record() {
    let files = files();
    if files.is_empty() {
        coppercraft_skips::skip("edit_designator_changes_one_record", "COPPERCRAFT_CORPUS");
        return;
    }
    for f in files {
        let mut doc = SchDoc::read(&f).unwrap();
        let Some(comp) = doc.summary().components.first().map(|c| c.index) else { continue };
        let before = doc.header.clone();
        assert!(doc.set_designator(comp, "ZZ99"));
        let bytes = doc.to_compound().unwrap().to_bytes().unwrap();
        let again = SchDoc::from_compound(Compound::from_bytes(&bytes).unwrap()).unwrap();
        let d = doc.designator_record(comp).unwrap() + 1;
        assert_eq!(again.header.records.len(), before.records.len());
        for (i, (a, b)) in again.header.records.iter().zip(&before.records).enumerate() {
            if i == d {
                assert_eq!(a.get_str("TEXT").unwrap(), "ZZ99");
                assert_ne!(a.payload(), b.payload());
            } else {
                assert_eq!(a, b, "record {i} changed");
            }
        }
        assert_eq!(again.summary().components[0].designator, "ZZ99");
    }
}

#[test]
fn ownership_and_geometry_sanity() {
    let files = files();
    if files.is_empty() {
        coppercraft_skips::skip("ownership_and_geometry_sanity", "COPPERCRAFT_CORPUS");
        return;
    }
    for f in files {
        let doc = SchDoc::read(&f).unwrap();
        let objs = doc.objects();
        for (i, r) in objs.iter().enumerate() {
            if let Some(o) = r.owner_index() {
                assert!(o < objs.len(), "{f:?} record {i} owner {o} out of range");
                if r.kind() == Some(RecordType::Pin) {
                    assert_eq!(objs[o].kind(), Some(RecordType::Component), "{f:?} pin {i} owner kind");
                }
            }
            if r.kind() == Some(RecordType::Wire) {
                assert!(r.vertices().len() >= 2, "{f:?} wire {i}");
            }
        }
    }
}
