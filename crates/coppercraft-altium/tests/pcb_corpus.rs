//! PcbDoc codec against the real corpus files. These tests skip only when the corpus folder is
//! absent; if the folder exists but holds no PcbDoc they fail.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::*;
use std::path::PathBuf;

fn corpus() -> Vec<PathBuf> {
    let files = coppercraft_altium::corpus_files(&["PcbDoc"]);
    if coppercraft_altium::corpus_dir().is_some() {
        assert!(!files.is_empty(), "corpus folder exists but contains no PcbDoc");
    }
    files
}

/// 100 inches in Altium units.
const LIMIT: i64 = 100 * 1000 * 10_000;

fn in_range(v: i32) -> bool {
    i64::from(v).abs() <= LIMIT
}

#[test]
fn every_data_stream_round_trips() {
    let files = corpus();
    if files.is_empty() {
        coppercraft_skips::skip("every_data_stream_round_trips", "COPPERCRAFT_CORPUS");
        return;
    }
    for path in files {
        let c = Compound::read(&path).unwrap();
        let mut n = 0;
        for s in c.streams.iter().filter(|s| s.path.ends_with("/Data")) {
            let name = s.path.trim_start_matches('/').trim_end_matches("/Data");
            let d = Data::decode(name, &s.data);
            assert!(d.encode() == s.data, "{path:?} {name} does not round trip");
            n += 1;
        }
        assert!(n > 20, "{path:?}: only {n} Data streams");
    }
}

#[test]
fn whole_file_round_trips() {
    let files = corpus();
    if files.is_empty() {
        coppercraft_skips::skip("whole_file_round_trips", "COPPERCRAFT_CORPUS");
        return;
    }
    for path in files {
        let doc = PcbDoc::read(&path).unwrap();
        let c = doc.to_compound();
        assert_eq!(c.streams.len(), doc.compound.streams.len());
        for (a, b) in c.streams.iter().zip(&doc.compound.streams) {
            assert_eq!(a.path, b.path);
            assert!(a.data == b.data, "{path:?} {} changed by to_compound", a.path);
        }
        let again = PcbDoc::from_bytes(&doc.to_bytes().unwrap()).unwrap();
        assert_eq!(again.compound.streams.len(), doc.compound.streams.len());
        for (a, b) in again.compound.streams.iter().zip(&doc.compound.streams) {
            assert_eq!(a.path, b.path);
            assert!(a.data == b.data, "{path:?} {} changed through file write", a.path);
        }
    }
}

#[test]
fn counts_match_headers_and_streams_fully_framed() {
    let files = corpus();
    if files.is_empty() {
        coppercraft_skips::skip("counts_match_headers_and_streams_fully_framed", "COPPERCRAFT_CORPUS");
        return;
    }
    for path in files {
        let doc = PcbDoc::read(&path).unwrap();
        for (name, d) in &doc.streams {
            let header = doc.compound.stream(&format!("/{name}/Header")).unwrap_or_else(|| panic!("{name}: no Header"));
            let count = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
            if name == "EmbeddedFonts6" {
                assert!(matches!(d, Data::Opaque(_)));
                continue;
            }
            assert_eq!(d.tail_len(), 0, "{path:?} {name}: {} unframed bytes", d.tail_len());
            // PadViaLibrary files write a header count of 0 for their one record
            if !name.starts_with("PadViaLibrary") {
                assert_eq!(d.record_count(), count, "{path:?} {name}: header says {count}");
            }
        }
        let s = doc.summary();
        assert!(s.tracks > 0 && s.pads > 0 && s.vias > 0 && s.components > 0 && s.nets > 0);
        assert_eq!(s.components, s.components_with_designator);
        assert!(s.copper_layers >= 2);
        assert!(s.outline_vertices >= 3);
    }
}

#[test]
fn indices_and_geometry_are_sane() {
    let files = corpus();
    if files.is_empty() {
        coppercraft_skips::skip("indices_and_geometry_are_sane", "COPPERCRAFT_CORPUS");
        return;
    }
    for path in files {
        let doc = PcbDoc::read(&path).unwrap();
        let (nets, comps) = (doc.nets().len(), doc.components().len());
        let net_ok = |n: Option<u16>| n.is_none_or(|n| (n as usize) < nets);
        let comp_ok = |c: Option<u16>| c.is_none_or(|c| (c as usize) < comps);
        for t in doc.tracks() {
            assert!(net_ok(t.net()) && comp_ok(t.component()));
            assert!([t.x1(), t.y1(), t.x2(), t.y2()].into_iter().all(in_range));
            assert!(t.width() > 0 && t.layer() != Layer::Unknown(t.layer_id()));
        }
        for v in doc.vias() {
            assert!(net_ok(v.net()) && comp_ok(v.component()));
            assert!(in_range(v.x()) && in_range(v.y()));
            assert!(v.diameter() > v.hole() && v.hole() > 0);
            assert!(v.from_layer_id() >= 1 && v.to_layer_id() >= 1);
        }
        for p in doc.pads() {
            assert!(net_ok(p.net()), "pad net");
            assert!(comp_ok(p.component()), "pad component");
            assert!(in_range(p.x()) && in_range(p.y()));
            assert!(p.top_size_x() >= 0 && p.hole() >= 0);
            if let Some(s) = p.size_and_shape() {
                assert!(s.hole_shape() <= 2);
            }
        }
        for a in doc.arcs() {
            assert!(a.radius() > 0, "arc radius");
            assert!(net_ok(a.net()) && comp_ok(a.component()));
            assert!(in_range(a.cx()) && in_range(a.cy()));
            assert!((0.0..=360.0).contains(&a.start_angle()) && (0.0..=360.0).contains(&a.end_angle()));
        }
        for f in doc.fills() {
            assert!([f.x1(), f.y1(), f.x2(), f.y2()].into_iter().all(in_range));
        }
        for t in doc.texts() {
            assert!(in_range(t.x()) && in_range(t.y()) && t.height() > 0);
            assert!(doc.text_string(t).len() <= 255 * 4);
        }
        for (regions, shape) in [(doc.regions(), false), (doc.shape_regions(), true)] {
            for r in regions {
                let o = r.outline(shape);
                assert_eq!(o.len(), r.vertex_count());
                assert!(o.iter().all(|v| v.x.abs() <= LIMIT as f64 && v.y.abs() <= LIMIT as f64));
                assert!(r.holes(shape).is_some(), "region holes must frame cleanly");
                assert!(r.props().get("V7_LAYER").is_some());
            }
        }
        for r in doc.shape_regions() {
            let sv = r.shape_outline();
            assert_eq!(sv.len(), r.vertex_count() + 1);
            assert_eq!((sv[0].x, sv[0].y), (sv[sv.len() - 1].x, sv[sv.len() - 1].y), "closed outline");
        }
        for b in doc.bodies() {
            assert_eq!(b.outline(false).len(), b.vertex_count());
            assert!(b.model_id().is_some() || b.props().get("MODELID").is_none());
        }
        // every embedded model decompresses to STEP text
        for (i, m) in doc.models().iter().enumerate() {
            assert!(m.id().is_some());
            let step = doc.model_step(i).unwrap_or_else(|| panic!("Models/{i} does not inflate"));
            assert!(step.starts_with(b"ISO-10303-21"), "Models/{i} is not STEP");
        }
        // every body that embeds its model finds it in Models/Data
        let ids: Vec<_> = doc.models().iter().filter_map(Model::id).collect();
        let mut embedded = 0;
        for b in doc.bodies() {
            if b.props().get_bool("MODEL.EMBED") != Some(true) {
                continue;
            }
            if let Some(id) = b.model_id().filter(|i| !i.is_empty()) {
                embedded += 1;
                assert!(ids.contains(&id), "body model {id} missing");
            }
        }
        assert!(embedded > 0);
    }
}

#[test]
fn layer_names_agree_with_board_stack() {
    let files = corpus();
    if files.is_empty() {
        coppercraft_skips::skip("layer_names_agree_with_board_stack", "COPPERCRAFT_CORPUS");
        return;
    }
    for path in files {
        let doc = PcbDoc::read(&path).unwrap();
        let stack = doc.stack_layers();
        assert!(!stack.is_empty());
        for l in &stack {
            // Copper layers are often renamed.
            if l.id != 0 && !Layer::from_id(l.id).is_copper() {
                assert_eq!(Layer::from_id(l.id).name(), l.name, "V7 id mapping disagrees with the board's own name");
            }
        }
        let copper = doc.copper_layers();
        assert_eq!(copper.first().map(|l| l.id), Some(1));
        assert_eq!(copper.last().map(|l| l.id), Some(32));
    }
}

#[test]
fn editing_one_track_changes_only_that_record() {
    let files = corpus();
    if files.is_empty() {
        coppercraft_skips::skip("editing_one_track_changes_only_that_record", "COPPERCRAFT_CORPUS");
        return;
    }
    for path in files {
        let mut doc = PcbDoc::read(&path).unwrap();
        let before = doc.tracks().to_vec();
        let i = before.len() / 2;
        let old_x = before[i].x1();
        doc.tracks_mut()[i].set_x1(old_x + 12_345);

        let bytes = doc.to_bytes().unwrap();
        let back = PcbDoc::from_bytes(&bytes).unwrap();
        assert_eq!(back.tracks().len(), before.len());
        assert_eq!(back.tracks()[i].x1(), old_x + 12_345);
        for (k, (a, b)) in back.tracks().iter().zip(&before).enumerate() {
            if k != i {
                assert_eq!(a, b, "track {k} changed");
            }
        }
        // the edited record differs from the original in exactly the four x1 bytes
        let (a, b) = (back.tracks()[i].raw(), before[i].raw());
        assert_eq!(a.len(), b.len());
        // raw = type byte + u32 length, then the subrecord: x1 sits at subrecord offset 13
        let diff: Vec<usize> = (0..a.len()).filter(|&k| a[k] != b[k]).collect();
        assert!(!diff.is_empty() && diff.iter().all(|k| (18..22).contains(k)), "x1 patch touched {diff:?}");
        // every stream other than Tracks6/Data is byte identical
        for s in &doc.compound.streams {
            if s.path != "/Tracks6/Data" {
                assert!(back.compound.stream(&s.path).unwrap() == s.data.as_slice(), "{} changed", s.path);
            }
        }
    }
}

#[test]
fn editing_props_and_adding_a_record_updates_header() {
    let files = corpus();
    if files.is_empty() {
        coppercraft_skips::skip("editing_props_and_adding_a_record_updates_header", "COPPERCRAFT_CORPUS");
        return;
    }
    for path in files {
        let mut doc = PcbDoc::read(&path).unwrap();
        let n = doc.components().len();
        let old = doc.components()[0].get("PATTERN");
        doc.components_mut()[0].set("PATTERN", "EDITED_FOOTPRINT");
        let extra = doc.components()[1].clone();
        doc.components_mut().push(extra);
        let back = PcbDoc::from_bytes(&doc.to_bytes().unwrap()).unwrap();
        assert_eq!(back.components().len(), n + 1);
        assert_eq!(back.components()[0].get("PATTERN").as_deref(), Some("EDITED_FOOTPRINT"));
        assert_ne!(old.as_deref(), Some("EDITED_FOOTPRINT"));
        let h = back.compound.stream("/Components6/Header").unwrap();
        assert_eq!(u32::from_le_bytes(h[..4].try_into().unwrap()) as usize, n + 1);
        // other pairs of the edited record are untouched
        let pristine = PcbDoc::read(&path).unwrap();
        let mut p1 = pristine.components()[0].pairs();
        let mut p2 = back.components()[0].pairs();
        p1.retain(|(k, _)| k != "PATTERN");
        p2.retain(|(k, _)| k != "PATTERN");
        assert_eq!(p1, p2);
    }
}

#[test]
fn moving_a_pad_and_via_reads_back() {
    let paths = corpus();
    if paths.is_empty() {
        coppercraft_skips::skip("moving_a_pad_and_via_reads_back", "COPPERCRAFT_CORPUS");
        return;
    }
    for path in paths {
        let mut doc = PcbDoc::read(&path).unwrap();
        let (px, vy) = (doc.pads()[3].x(), doc.vias()[2].y());
        doc.pads_mut()[3].set_x(px + 100);
        doc.vias_mut()[2].set_y(vy - 100);
        let back = PcbDoc::from_bytes(&doc.to_bytes().unwrap()).unwrap();
        assert_eq!(back.pads()[3].x(), px + 100);
        assert_eq!(back.vias()[2].y(), vy - 100);
        assert_eq!(back.pads()[3].name(), doc.pads()[3].name());
    }
}
