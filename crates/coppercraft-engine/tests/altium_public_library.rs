//! A public Altium library goes in, out and in again and gives the same parts (#352).
//!
//! The library is Lime Microsystems' LimeMicroAltiumLib from the LimeSDR-USB v1.4 board (CC-BY
//! 3.0), one of the public boards `scripts/bench/fetch.sh limesdr-usb` puts in
//! `~/.cache/coppercraft-bench` (or `$COPPERCRAFT_BENCH`). The test is skipped when it is absent.

use coppercraft_engine::Session;
use coppercraft_model::pcb::{Footprint, Kind};
use coppercraft_parts::Part;
use serde_json::{Value, json};
use std::path::PathBuf;

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v.clone()).unwrap_or_else(|e| panic!("{id} {v}: {e}"))
}

/// The SchLib and PcbLib of the public library, when the bench boards were fetched.
fn public_library() -> Option<[PathBuf; 2]> {
    let cache = std::env::var_os("COPPERCRAFT_BENCH").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache/coppercraft-bench")))?;
    let dir = cache.join("limesdr-usb/hardware/plug/1v4/Libraries");
    let files = [dir.join("LimeMicroAltiumLib_schLib.SchLib"), dir.join("LimeMicroAltiumLib_pcbLib.PcbLib")];
    files.iter().all(|f| f.is_file()).then_some(files)
}

/// A pin as the schematic sees it.
fn pins(p: &Part) -> Vec<(u32, String, String, i64, i64, i64, String)> {
    let mut v: Vec<_> = (1..=p.unit_count()).flat_map(|u| p.unit(u).pins.iter().map(move |q| (u, q.number.clone(), q.name.clone(), q.at.x, q.at.y, q.length, format!("{:?}", q.electrical))).collect::<Vec<_>>()).collect();
    v.sort();
    v
}

/// A pad as the board sees it, to the micron: name, place, size, hole, layer.
fn pads(f: &Footprint) -> Vec<(String, i64, i64, i64, i64, i64, String)> {
    let um = |v: i64| (v as f64 / 1000.0).round() as i64;
    let mut v: Vec<_> = f.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some((p.name.clone(), um(p.at.x), um(p.at.y), um(p.size.x), um(p.size.y), um(p.hole.as_ref().map_or(0, |h| h.diameter)), format!("{:?}", p.layer))) } else { None }).collect();
    v.sort();
    v
}

/// How many items of each kind a footprint draws, pads apart.
fn drawing(f: &Footprint) -> std::collections::BTreeMap<&'static str, usize> {
    let mut m = std::collections::BTreeMap::new();
    for i in &f.items {
        let k = match &i.kind {
            Kind::Pad(_) => continue,
            Kind::Track { .. } => "tracks",
            Kind::Arc { .. } => "arcs",
            Kind::Fill { .. } => "fills",
            Kind::Region { .. } => "regions",
            Kind::Text(_) => "texts",
            Kind::Via(_) => "vias",
            Kind::Pour(_) => "pours",
            Kind::Dimension(_) => "dimensions",
        };
        *m.entry(k).or_default() += 1;
    }
    m.insert("bodies", f.bodies.len());
    m
}

#[test]
fn a_public_altium_library_imports_exports_and_reimports_the_same_parts() {
    let Some(files) = public_library() else {
        coppercraft_skips::skip("a_public_altium_library_imports_exports_and_reimports_the_same_parts", "the public Altium library (scripts/bench/fetch.sh limesdr-usb)");
        return;
    };
    let d = std::env::temp_dir().join(format!("coppercraft-public-lib-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let mut s = coppercraft_engine::session();
    let (one, two) = (d.join("one/Lime.cclib"), d.join("two/Lime.cclib"));
    std::fs::create_dir_all(d.join("one")).unwrap();
    std::fs::create_dir_all(d.join("two")).unwrap();

    let first = run(&mut s, "library.import.altium", json!({"files": files, "out": one}));
    let out = run(&mut s, "library.export.altium", json!({"library": one, "dir": d.join("altium")}));
    assert_eq!(out["files"], json!(["Lime.SchLib", "Lime.PcbLib"]), "{}", out["files"]);
    let second = run(&mut s, "library.import.altium", json!({"files": [d.join("altium/Lime.SchLib"), d.join("altium/Lime.PcbLib")], "out": two}));
    let (a, b) = (coppercraft_parts::cclib::load(&one).unwrap(), coppercraft_parts::cclib::load(&two).unwrap());
    let symbol_only = a.iter().filter(|p| p.symbol_only()).count();
    let with_model = a.iter().filter(|p| !p.model3d.is_empty()).count();
    eprintln!("parts {} (symbol-only {symbol_only}, with a 3D model {with_model}), skipped {}, models {} out and {} back", a.len(), first["skipped_count"], out["models"], second["models"]);
    // Its SchLib holds 165 symbols; the skipped ones name a footprint the PcbLib lacks or that has no pad for their pins.
    assert_eq!(a.len() as u64 + first["skipped_count"].as_u64().unwrap(), 165, "every symbol is a part or a named skip");
    assert!(a.len() > 150 && symbol_only > 20 && with_model > 50, "the library is the one expected");
    assert_eq!(second["skipped_count"], 0, "{}", second["skipped"]);
    assert_eq!(a.iter().map(|p| &p.id).collect::<Vec<_>>(), b.iter().map(|p| &p.id).collect::<Vec<_>>(), "the same part ids come back");
    assert_eq!(out["models"], first["models"], "every model read is written");
    assert_eq!(second["models"], first["models"], "every model written is read back");

    let mut wrong = vec![];
    for (p, q) in a.iter().zip(&b) {
        let mut diff = |what: &str, same: bool| {
            if !same {
                wrong.push(format!("{}: {what}", p.id));
            }
        };
        diff("description", p.description == q.description);
        diff("maker and part number", (&p.mpn, &p.manufacturer) == (&q.mpn, &q.manufacturer));
        diff("datasheet", p.datasheet == q.datasheet);
        diff("designator prefix", p.prefix == q.prefix);
        diff("parameters", p.params == q.params);
        diff("pins", pins(p) == pins(q));
        diff("symbol-only", p.symbol_only() == q.symbol_only());
        diff("footprint name", p.footprint.name == q.footprint.name);
        diff("pads", pads(&p.footprint) == pads(&q.footprint));
        diff("footprint drawing", drawing(&p.footprint) == drawing(&q.footprint));
        diff("body heights", p.footprint.bodies.iter().map(|b| (b.standoff, b.height)).collect::<Vec<_>>() == q.footprint.bodies.iter().map(|b| (b.standoff, b.height)).collect::<Vec<_>>());
        // A part links one STEP file, so only the body that carries it keeps a placement (#458).
        let placed = |f: &Footprint| f.bodies.iter().find_map(|b| b.placement);
        diff("3D model placement", placed(&p.footprint) == placed(&q.footprint));
        diff("3D model link", p.model3d.is_empty() == q.model3d.is_empty());
        if !p.model3d.is_empty() && !q.model3d.is_empty() {
            diff("3D model bytes", std::fs::read(d.join("one").join(&p.model3d)).unwrap() == std::fs::read(d.join("two").join(&q.model3d)).unwrap());
        }
    }
    let kinds: std::collections::BTreeMap<&str, usize> = wrong.iter().fold(Default::default(), |mut m, w| {
        *m.entry(w.split_once(": ").map_or("", |x| x.1)).or_default() += 1;
        m
    });
    assert!(wrong.is_empty(), "{} differences {kinds:?}; the first: {:?}", wrong.len(), &wrong[..wrong.len().min(12)]);
    std::fs::remove_dir_all(&d).ok();
}
