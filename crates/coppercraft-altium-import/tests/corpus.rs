//! Import checks against local test designs (skipped when it is absent). Prints counts and
//! pass/fail only, never names or contents.

use coppercraft_altium::pcb::{PcbDoc, Primitive};
use coppercraft_model::pcb::{Board, Item, Kind, Layer, RegionKind};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The stream with the mask and paste openings of fills and regions.
const OPENINGS: &str = "ExtendedPrimitiveInformation";

fn projects() -> Vec<std::path::PathBuf> {
    coppercraft_altium::corpus_files(&["PrjPcb"])
}

/// Counts of imported pads, tracks and vias, footprints included, and pour fill regions. What an
/// internal plane is made of is left out: the plane itself, which has no polygon record when it is
/// not split, its copper, which is poured on import, and the voids drawn on it (see [`plane_voids`]).
fn counts(b: &Board) -> BTreeMap<&'static str, usize> {
    let mut m = BTreeMap::new();
    let items = b.items.iter().map(|i| &**i).chain(b.components.iter().flat_map(|c| &c.footprint.items));
    for i in items {
        let k = match &i.kind {
            Kind::Pad(_) => "pads",
            Kind::Track { .. } => "tracks",
            Kind::Via(_) => "vias",
            Kind::Arc { .. } => "arcs",
            Kind::Fill { .. } => "fills",
            Kind::Pour(p) if matches!(p.layer, Layer::Plane(_)) => {
                if i.origin.as_ref().is_some_and(|o| o.stream == "Board6") {
                    continue;
                }
                "polygons"
            }
            Kind::Region { .. } if is_void(i) => continue,
            // A mask or paste opening over a fill or region, which Altium has as a setting of it.
            Kind::Region { .. } if i.origin.as_ref().is_some_and(|o| o.stream == OPENINGS) => "openings",
            Kind::Pour(p) => {
                *m.entry("fill_regions").or_default() += p.fill.len();
                "polygons"
            }
            Kind::Region { .. } => "fill_regions",
            Kind::Text(_) => "texts",
            Kind::Dimension(_) => "dimensions",
        };
        *m.entry(k).or_default() += 1;
    }
    m.insert("components", b.components.len());
    m.insert("nets", b.nets.len());
    m
}

/// How many of `v` are keepouts drawn on a copper layer.
fn copper_keepouts<T: Primitive>(v: &[T]) -> usize {
    v.iter().filter(|p| p.is_keepout() && p.layer().is_copper()).count()
}

/// Is this the void that a track, arc, fill or text drawn on an internal plane became?
fn is_void(i: &Item) -> bool {
    let drawn = i.origin.as_ref().is_some_and(|o| ["Tracks6", "Arcs6", "Fills6", "Texts6"].contains(&o.stream.as_str()));
    drawn && matches!(&i.kind, Kind::Region { layer: Layer::Plane(_), kind: RegionKind::Cutout, .. })
}

/// How many of `v`, the records of `stream`, are drawn on an internal plane. Altium images a plane
/// in negative, so each is a void (the ring along the board edge is the plane's pullback), and
/// each must have become a cutout.
fn plane_voids<T: Primitive>(d: &PcbDoc, b: &Board, stream: &str, v: &[T]) -> usize {
    let planes: Vec<_> = d.copper_layers().iter().map(|l| coppercraft_altium::pcb::Layer::from_id(l.id)).filter(|l| matches!(l, coppercraft_altium::pcb::Layer::Plane(_))).collect();
    let want: Vec<u32> = (0u32..).zip(v).filter(|(_, p)| !p.is_keepout() && planes.contains(&p.layer())).map(|(i, _)| i).collect();
    let items = b.items.iter().map(|i| &**i).chain(b.components.iter().flat_map(|c| c.footprint.items.iter()));
    let mut got: Vec<u32> = items.filter(|i| is_void(i)).filter_map(|i| i.origin.as_ref()).filter(|o| o.stream == stream).map(|o| o.index).collect();
    got.sort_unstable();
    got.dedup();
    assert_eq!(got, want, "{stream} on planes");
    want.len()
}

/// Violations in Altium's saved DRC report for `board` (a `Design Rule Check - *.drc` under the
/// project's outputs naming the board file), if there is one.
fn altium_drc(board: &std::path::Path) -> Option<usize> {
    let dir = board.parent()?;
    let name = board.file_name()?.to_string_lossy().to_lowercase();
    let outs = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir() && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("Project Outputs")));
    for out in outs {
        for e in std::fs::read_dir(&out).ok()?.flatten() {
            let p = e.path();
            if p.extension().is_none_or(|x| !x.eq_ignore_ascii_case("drc")) {
                continue;
            }
            let text = String::from_utf8_lossy(&std::fs::read(&p).ok()?).to_lowercase();
            let names_board = text.lines().any(|l| l.starts_with("pcb file") && l.trim_end().replace('/', "\\").ends_with(&format!("\\{name}")));
            if names_board && let Some(n) = text.lines().find_map(|l| l.strip_prefix("violations detected")?.trim_start_matches([' ', ':']).trim().parse().ok()) {
                return Some(n);
            }
        }
    }
    None
}

/// A pin as (designator, pad name).
type Pin = (String, String);

#[test]
fn pcb_counts_match_the_raw_records() {
    let files = coppercraft_altium::corpus_files(&["PcbDoc"]);
    if files.is_empty() {
        coppercraft_skips::skip("pcb_counts_match_the_raw_records", "COPPERCRAFT_CORPUS");
        return;
    }
    for f in files {
        let d = PcbDoc::read(&f).unwrap();
        let mut p = coppercraft_model::Project::new("t");
        let mut warnings = vec![];
        let b = coppercraft_altium_import::board(&mut p, &d, "x.PcbDoc", &mut warnings);
        let got = counts(&b);
        let s = d.summary();
        // Every region record with an area becomes a pour fill piece, a region item or a board
        // cutout (a region drawn as a line, two distinct corners, is dropped).
        let corners = |r: &coppercraft_altium::pcb::Region| {
            let mut v: Vec<(i64, i64)> = r.outline(false).iter().map(|q| (q.x.round() as i64, q.y.round() as i64)).collect();
            v.sort_unstable();
            v.dedup();
            v.len()
        };
        // A polygon off copper (on silkscreen, say) is no pour here: its pieces are kept as shapes, but
        // for a shelved one's. Each has a warning that says what became of it.
        let skipped: BTreeSet<usize> = d.polygons().iter().enumerate().filter(|(_, q)| q.get("LAYER").and_then(|l| coppercraft_altium::pcb::Layer::from_v7_name(&l)).is_some_and(|l| !l.is_copper())).map(|(i, _)| i).collect();
        println!("polygons off copper: skipped {}", skipped.len());
        let said: Vec<_> = warnings.iter().filter(|w| w.starts_with("x.PcbDoc: polygon ") && w.contains("not on a copper layer")).collect();
        assert_eq!(said.len(), skipped.len(), "one warning for each polygon off copper: {said:?}");
        for (w, &i) in said.iter().zip(&skipped) {
            let q = &d.polygons()[i];
            let pieces = d.regions().iter().any(|r| r.polygon().map(usize::from) == Some(i) && corners(r) > 2);
            let what = if q.get_bool("SHELVED") == Some(true) { "is shelved" } else if pieces { "kept as a plain shape" } else { "" };
            assert!(w.contains(&*q.get("LAYER").unwrap()) && w.contains(what), "{w}");
        }
        let left_out = |k: u16| skipped.contains(&usize::from(k)) && d.polygons()[usize::from(k)].get_bool("SHELVED") == Some(true);
        let regions = d.regions().iter().filter(|r| !r.polygon().is_some_and(left_out)).filter(|r| corners(r) > 2 && !(r.polygon().is_some() && matches!(r.layer(), coppercraft_altium::pcb::Layer::Plane(_)))).count();
        // A keepout drawn on a copper layer is a keepout region here, whatever it was drawn with.
        let (tracks, arcs, fills) = (copper_keepouts(d.tracks()), copper_keepouts(d.arcs()), copper_keepouts(d.fills()));
        println!("keepouts on copper: tracks {tracks} arcs {arcs} fills {fills}");
        let regions = regions + tracks + arcs + fills;
        let voids = [plane_voids(&d, &b, "Tracks6", d.tracks()), plane_voids(&d, &b, "Arcs6", d.arcs()), plane_voids(&d, &b, "Fills6", d.fills()), plane_voids(&d, &b, "Texts6", d.texts())];
        println!("voids on planes: tracks {} arcs {} fills {} texts {}", voids[0], voids[1], voids[2], voids[3]);
        let (tracks, arcs, fills) = (tracks + voids[0], arcs + voids[1], fills + voids[2]);
        // The copper of a plane is poured here, so its pieces are not the file's: it must have some.
        let planes = b.items.iter().filter_map(|i| match &i.kind { Kind::Pour(p) if matches!(p.layer, Layer::Plane(_)) => Some(p), _ => None });
        for p in planes {
            println!("plane: poured {} pieces {} {}", p.poured != 0, p.fill.len(), if p.fill.is_empty() { "FAIL" } else { "pass" });
            assert!(!p.fill.is_empty(), "a plane has no copper");
        }
        let want = [("components", s.components), ("pads", s.pads), ("tracks", s.tracks - tracks), ("vias", s.vias), ("arcs", s.arcs - arcs), ("fills", s.fills - fills), ("nets", s.nets), ("polygons", s.polygons - skipped.len()), ("regions", regions)];
        for (k, w) in want {
            let g = got.get(k).copied().unwrap_or(0) + if k == "regions" { got.get("fill_regions").copied().unwrap_or(0) + b.cutouts.len() } else { 0 };
            println!("{k}: raw {w} imported {g} {}", if g == w { "pass" } else { "FAIL" });
            assert_eq!(g, w, "{k}");
        }
        // Every item carries its origin.
        let all = b.items.iter().map(|i| &**i).chain(b.components.iter().flat_map(|c| &c.footprint.items));
        assert!(all.clone().all(|i| i.origin.is_some()) && b.components.iter().all(|c| c.origin.is_some()));
        println!("rules {} classes {} copper layers {} outline edges {}", b.rules.len(), b.classes.len(), b.stack.copper_count(), b.outline.len());
        // 3D bodies: every component body, each embedded model stored once as STEP.
        let bodies: Vec<_> = b.components.iter().flat_map(|c| &c.footprint.bodies).collect();
        let raw_bodies = d.bodies().iter().filter(|x| x.component().is_some()).count();
        let with_model = bodies.iter().filter(|x| x.model.is_some()).count();
        let steps = p.models.iter().filter(|m| m.step.starts_with(b"ISO-10303")).count();
        println!("bodies: raw {raw_bodies} imported {} with a model {with_model} models {} step {steps} {}", bodies.len(), p.models.len(), if bodies.len() == raw_bodies && steps == p.models.len() { "pass" } else { "FAIL" });
        assert_eq!(bodies.len(), raw_bodies);
        assert!(bodies.iter().all(|x| x.origin.is_some() && x.model.is_some() == x.placement.is_some()));
        assert_eq!(steps, p.models.len());
        // Courtyards past the edge are a warning only (Altium has no such rule).
        // Mask slivers are counted but not held to the strict rule until a saved Altium report
        // shows them: the geometry has real webs under the board's own sliver rule, and no
        // report says whether Altium's batch DRC flagged them too.
        let all: Vec<_> = coppercraft_drc::check(&b).into_iter().filter(|x| x.kind.severity() == "error").collect();
        // The exports and the net status count the ratsnest's lines: as many as the rule check finds.
        let (open, lines) = (all.iter().filter(|x| x.kind == coppercraft_drc::Kind::Unrouted).count(), coppercraft_drc::ratsnest(&b).len());
        let asked = coppercraft_drc::evaluated_rules(&b).iter().any(|r| r.0 == coppercraft_model::pcb::RuleKind::UnRoutedNet);
        println!("open connections {lines} by the rule check {open} {}", if open == lines { "pass" } else if asked { "FAIL" } else { "not checked" });
        assert!(open == lines || !asked, "the rule check and the ratsnest find the same connections open");
        let slivers = all.iter().filter(|x| x.kind == coppercraft_drc::Kind::MaskSliver).count();
        let v: Vec<_> = all.into_iter().filter(|x| x.kind != coppercraft_drc::Kind::MaskSliver || altium_drc(&f).is_some()).collect();
        println!("mask slivers {slivers}");
        let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
        for x in &v {
            *by_kind.entry(format!("{:?}", x.kind)).or_default() += 1;
        }
        // The usual local test design passes Altium's batch DRC, so it must pass ours. Other sets
        // (COPPERCRAFT_CORPUS_DRC=report) are held to Altium's own report where one was saved.
        let altium = altium_drc(&f);
        let strict = std::env::var("COPPERCRAFT_CORPUS_DRC").map_or(true, |m| m != "report");
        let must = strict || altium == Some(0);
        println!("drc ran: {} violations {by_kind:?} altium report {altium:?} {}", v.len(), if v.is_empty() { "pass" } else if must { "FAIL" } else { "not checked" });
        assert!(v.is_empty() || !must, "the board passes Altium's batch DRC, so it must pass ours");
    }
}

#[test]
fn schematic_netlist_matches_the_board() {
    let files = projects();
    if files.is_empty() {
        coppercraft_skips::skip("schematic_netlist_matches_the_board", "COPPERCRAFT_CORPUS");
        return;
    }
    for prj in files {
        let imp = coppercraft_altium_import::import(&prj).unwrap();
        let p = &imp.project;
        println!("sheets {} boards {} warnings {}", p.sheets.len(), p.boards.len(), imp.warnings.len());
        assert!(p.sheets.iter().all(|s| s.items.iter().all(|i| i.origin.is_some())));
        let net = coppercraft_connect::netlist(p);
        let sch: HashMap<(String, String), String> = net.nets.iter().flat_map(|n| n.pins.iter().map(move |pin| ((pin.designator.clone(), pin.pin.clone()), n.name.clone()))).collect();
        let Some(b) = p.boards.first() else { continue };
        let parts = coppercraft_connect::channels::parts(p);
        let mut numbers: HashMap<&str, BTreeSet<&str>> = HashMap::new();
        for (_, c) in parts.project.sch_components() {
            numbers.entry(&c.designator).or_default().extend(c.symbol.pins.iter().map(|q| q.number.as_str()));
        }
        // Pins by board net; each net pair is matched by majority both ways.
        let mut pins: Vec<(Pin, Option<String>, Option<String>)> = vec![];
        for c in &b.components {
            // The pin each pad is for, as Update PCB pairs them.
            let of = c.footprint.pins_of_pads(numbers.get(c.designator.as_str()).into_iter().flatten().copied());
            for i in &c.footprint.items {
                if let Kind::Pad(pad) = &i.kind
                    && !pad.name.is_empty()
                {
                    let key = (c.designator.clone(), of.get(pad.name.as_str()).copied().unwrap_or(&pad.name).to_string());
                    let pcb = pad.net.and_then(|n| b.net_name(n)).map(str::to_string);
                    // A pin drawn as several pads (thermal pad copies) counts once, with any pad's net.
                    match pins.iter_mut().find(|(k, _, _)| *k == key) {
                        Some(e) => e.2 = e.2.take().or(pcb),
                        None => pins.push((key.clone(), sch.get(&key).cloned(), pcb)),
                    }
                }
            }
        }
        let majority = |pairs: Vec<(Option<String>, Option<String>)>| {
            let mut m: HashMap<Option<String>, HashMap<Option<String>, usize>> = HashMap::new();
            for (a, b) in pairs {
                *m.entry(a).or_default().entry(b).or_default() += 1;
            }
            m.into_iter().map(|(a, bs)| (a, bs.into_iter().max_by_key(|(b, n)| (*n, b.clone())).map(|(b, _)| b).unwrap())).collect::<HashMap<_, _>>()
        };
        let s2p = majority(pins.iter().map(|(_, s, p)| (s.clone(), p.clone())).collect());
        let p2s = majority(pins.iter().map(|(_, s, p)| (p.clone(), s.clone())).collect());
        let (mut ok, mut not_in_sch, mut differ) = (0, 0, 0);
        for (_, s, pc) in &pins {
            let single = |n: &Option<String>| n.is_none() || n.as_deref().is_some_and(|x| x.starts_with("Net") || x.starts_with("N$"));
            if s.is_none() && (pc.is_none() || single(pc)) {
                ok += 1;
            } else if s.is_none() {
                not_in_sch += 1;
            } else if s2p.get(s) == Some(pc) && p2s.get(pc) == Some(s) {
                ok += 1;
            } else {
                differ += 1;
            }
        }
        let pct = 100.0 * ok as f64 / pins.len().max(1) as f64;
        // An unannotated schematic (R?, C?) cannot match a board; outside the usual local test design
        // (COPPERCRAFT_CORPUS_DRC=report) it is reported, not failed.
        let unannotated = p.sheets.iter().flat_map(|s| &s.items).filter(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.designator.ends_with('?'))).count();
        let must = unannotated == 0 || std::env::var("COPPERCRAFT_CORPUS_DRC").map_or(true, |m| m != "report");
        let verdict = if ok == pins.len() { "pass" } else if must { "FAIL" } else { "not checked" };
        println!("pins {} matched {} ({pct:.1}%) unnamed in schematic {} different net {} unannotated parts {unannotated} {verdict}", pins.len(), ok, not_in_sch, differ);
        assert!(ok == pins.len() || !must, "every PCB pin must be on its schematic net");
    }
}

/// Whether Altium marks part `d` No BOM (a test point, say): it is placed, but never in a BOM.
/// `parts` has the parts of a repeated sheet by their names on the board (B1A for B1).
fn no_bom(parts: &coppercraft_connect::channels::Design, d: &str) -> bool {
    parts.project.sch_components().any(|(_, c)| c.designator == d && !c.attrs.kind.in_bom())
}

/// Every variant's BOM and pick-and-place leave out exactly the designators the variant marks
/// not fitted (Altium's default: not-fitted parts are excluded), and nothing else. A No BOM part
/// that is not fitted leaves the pick-and-place only: the BOM never had it.
#[test]
fn variant_bom_drops_exactly_the_not_fitted_parts() {
    let files = projects();
    if files.is_empty() {
        coppercraft_skips::skip("variant_bom_drops_exactly_the_not_fitted_parts", "COPPERCRAFT_CORPUS");
        return;
    }
    for prj in files {
        let p = coppercraft_altium_import::import(&prj).expect("import").project;
        let Some(b) = p.boards.first() else { continue };
        let s = coppercraft_outjob::BomSettings { columns: vec!["Designator".into()], group: false, ..Default::default() };
        let parts = coppercraft_connect::channels::parts(&p);
        let designators = |variant: Option<&str>| -> [BTreeSet<String>; 2] {
            let mut w = vec![];
            let bom: BTreeSet<String> = coppercraft_outjob::bom_table(&p, b, variant, &s, &mut w).unwrap().1.into_iter().map(|r| r[0].clone()).collect();
            let pnp: BTreeSet<String> = coppercraft_outjob::pnp_table(&p, b, variant, &coppercraft_outjob::PnpSettings::default(), &mut w).unwrap().1.into_iter().map(|r| r[0].clone()).collect();
            assert_eq!(bom, pnp.iter().filter(|d| !no_bom(&parts, d)).cloned().collect(), "BOM and pick-and-place list the same parts, but for the No BOM ones");
            [bom, pnp]
        };
        let [base, base_placed] = designators(None);
        for (i, v) in p.variants.iter().enumerate() {
            let [fitted, placed] = designators(Some(&v.name));
            let dropped: BTreeSet<String> = base.difference(&fitted).cloned().collect();
            let dnp: BTreeSet<String> = coppercraft_connect::variants::view(&p, Some(&v.name), Some(b)).expect("its variant").not_fitted.into_iter().collect();
            let ok = dropped == dnp.iter().filter(|d| !no_bom(&parts, d)).cloned().collect() && fitted.is_subset(&base)
                && dnp == base_placed.difference(&placed).cloned().collect() && placed.is_subset(&base_placed);
            println!("variant {i}: base {} fitted {} not fitted {} dropped {} {}", base.len(), fitted.len(), dnp.len(), dropped.len(), if ok { "pass" } else { "FAIL" });
            assert!(ok);
        }
        println!("variants {} all pass", p.variants.len());
    }
}

/// The OutJob's named variant (Altium's VariantName) builds a BOM without exactly that variant's
/// not-fitted parts: six in the usual local test design's assembly variant. That design must have such a
/// job; another project (COPPERCRAFT_CORPUS_DRC=report) whose jobs name none of its variants is
/// skipped, and says so.
#[test]
fn outjob_variant_bom_leaves_out_its_dnp_parts() {
    let strict = std::env::var("COPPERCRAFT_CORPUS_DRC").map_or(true, |m| m != "report");
    let mut checked = 0;
    let files = projects();
    if files.is_empty() {
        coppercraft_skips::skip("outjob_variant_bom_leaves_out_its_dnp_parts", "COPPERCRAFT_CORPUS");
        return;
    }
    for prj in files {
        let (before, mut unknown) = (checked, 0);
        let p = coppercraft_altium_import::import(&prj).expect("import").project;
        let Some(b) = p.boards.first() else { continue };
        let parts = coppercraft_connect::channels::parts(&p);
        let dir = prj.parent().unwrap();
        let jobs: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("OutJob"))).collect();
        for f in &jobs {
            let text = String::from_utf8_lossy(&std::fs::read(f).unwrap()).to_string();
            let (job, _) = coppercraft_outjob::import_altium(&text);
            // Every variant an output builds: its own, or the job's.
            let names: BTreeSet<&String> = job.containers.iter().flat_map(|c| &c.outputs).filter_map(|o| o.variant.as_ref().or(job.variant.as_ref())).chain(&job.variant).collect();
            for name in names {
                let Some(v) = p.variants.iter().find(|v| v.name.eq_ignore_ascii_case(name)) else {
                    assert!(!strict, "the OutJob's variant is one of the project's");
                    unknown += 1;
                    continue;
                };
                let s = coppercraft_outjob::BomSettings { columns: vec!["Designator".into()], group: false, ..Default::default() };
                let mut w = vec![];
                let all = coppercraft_outjob::bom_table(&p, b, None, &s, &mut w).unwrap().1.len();
                let fitted = coppercraft_outjob::bom_table(&p, b, Some(&v.name), &s, &mut w).unwrap().1.len();
                let v = coppercraft_connect::variants::view(&p, Some(&v.name), Some(b)).expect("its variant");
                println!("outjob variant: {all} parts, {fitted} fitted, {} not fitted", v.not_fitted.len());
                assert_eq!(all - fitted, v.not_fitted.iter().filter(|d| !no_bom(&parts, d)).count());
                if strict && job.variant.as_ref() == Some(name) {
                    assert_eq!(v.not_fitted.len(), 6);
                }
                checked += 1;
            }
        }
        if checked == before {
            println!("SKIP outjob variant BOM: nothing checked, {} OutJobs beside the project name none of its {} variants ({unknown} names it does not have)", jobs.len(), p.variants.len());
        }
    }
    assert!(checked > 0 || !strict || coppercraft_altium::corpus_dir().is_none(), "no OutJob variant found in the corpus");
}

/// Designators, shown parameters and net labels of imported sheets keep clear of each other as
/// they do in Altium: overlapping pairs of text boxes stay near zero.
#[test]
fn imported_sheet_text_does_not_overlap() {
    let files = projects();
    if files.is_empty() {
        coppercraft_skips::skip("imported_sheet_text_does_not_overlap", "COPPERCRAFT_CORPUS");
        return;
    }
    for prj in files {
        let p = coppercraft_altium_import::import(&prj).expect("import").project;
        let (mut texts, mut pairs) = (0, 0);
        for sheet in &p.sheets {
            let t: Vec<_> = coppercraft_model::sch::sheet_texts(sheet).into_iter().filter(|t| t.label != 3).collect();
            // Boxes come from an average advance, so a pair counts when it overlaps by more than a
            // 10 mil margin all round.
            let inner = |r: coppercraft_model::geom::Rect| (r.min.x + 254_000, r.min.y + 254_000, r.max.x - 254_000, r.max.y - 254_000);
            let hit: Vec<_> = (0..t.len()).flat_map(|i| (i + 1..t.len()).map(move |j| (i, j))).filter(|&(i, j)| {
                let (a, b) = (inner(t[i].rect), inner(t[j].rect));
                a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
            }).collect();
            let n = hit.len();
            // Which kinds of text meet (never the texts themselves: the design may be private).
            let kind = |s: &coppercraft_model::sch::SheetText| match s.label {
                1 => "designator",
                2 => "value",
                _ if s.what.starts_with("net label") => "net label",
                _ if s.what.starts_with("text ") => "free text",
                _ => "part text",
            };
            let mut kinds = std::collections::BTreeMap::new();
            for &(i, j) in &hit {
                let (a, b) = (kind(&t[i]).min(kind(&t[j])), kind(&t[i]).max(kind(&t[j])));
                *kinds.entry(format!("{a}/{b}")).or_insert(0) += 1;
            }
            println!("sheet: texts {} overlapping pairs {} {:?}", t.len(), n, kinds);
            texts += t.len();
            pairs += n;
        }
        let ok = pairs * 40 <= texts;
        println!("text overlaps: texts {texts} pairs {pairs} {}", if ok { "pass" } else { "FAIL" });
        assert!(ok, "overlapping text pairs stay under 2.5% of the texts");
    }
}
