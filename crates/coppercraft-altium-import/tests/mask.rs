//! Solder mask openings as Altium has them. Hand-made files only.

use coppercraft_altium::ole::{Compound, Stream};
use coppercraft_altium::pcb::{OutlineVertex, PcbDoc, Primitive, PropRecord, Records, RuleRecord, build};
use coppercraft_altium_import::{board_read_otherwise, import, writeback};
use coppercraft_model::{Id, Project};
use coppercraft_model::geom::pt;
use coppercraft_model::pcb::{Board, Item, Kind, Layer, Pad, Rule, RuleKind, Sides, Via, ViaMask};
use std::path::{Path, PathBuf};

const NONE: Sides = Sides { top: false, bottom: false };
const TOP: Sides = Sides { top: true, bottom: false };
const BOTTOM: Sides = Sides { top: false, bottom: true };
const BOTH: Sides = Sides { top: true, bottom: true };

fn folder(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(name).tempdir().unwrap()
}

fn two_layers() -> PcbDoc {
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "32"), ("LAYER32NEXT", "0")]));
    doc
}

fn part(doc: &mut PcbDoc, side: &str) {
    doc.components_mut().push(PropRecord::from_pairs(&[("LAYER", side), ("X", "1000mil"), ("Y", "1000mil"), ("ROTATION", "0"), ("PATTERN", "X"), ("SOURCEDESIGNATOR", "U1")]));
}

fn save(doc: &PcbDoc, dir: &Path) -> (PathBuf, Vec<u8>) {
    let src = dir.join("Board.PcbDoc");
    doc.to_compound().write(&src).unwrap();
    (src.clone(), std::fs::read(&src).unwrap())
}

fn render(p: &Project, src: &Path) -> Vec<u8> {
    writeback::render(p, src).unwrap().0.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1
}

fn read(bytes: &[u8], dir: &Path) -> (PcbDoc, Project) {
    let out = dir.join("out.PcbDoc");
    std::fs::write(&out, bytes).unwrap();
    (PcbDoc::read(&out).unwrap(), import(&out).unwrap().project)
}

fn vias(p: &Project) -> Vec<Via> {
    let b = &p.boards[0];
    b.items.iter().map(|i| &i.kind).chain(b.components.iter().flat_map(|c| c.footprint.items.iter().map(|i| &i.kind))).filter_map(|k| if let Kind::Via(v) = k { Some(v.clone()) } else { None }).collect()
}

fn pads(p: &Project) -> Vec<Pad> {
    let b = &p.boards[0];
    b.items.iter().map(|i| &i.kind).chain(b.components.iter().flat_map(|c| c.footprint.items.iter().map(|i| &i.kind))).filter_map(|k| if let Kind::Pad(v) = k { Some(v.clone()) } else { None }).collect()
}

#[test]
fn via_and_pad_tenting_is_read_and_written_back() {
    let tmp = folder("tent");
    let dir = tmp.path().to_path_buf();
    let mut doc = two_layers();
    part(&mut doc, "BOTTOM");
    // Bare on both sides; covered on top; covered; bare with its own 2 mil; covered on top, in a
    // part on the bottom.
    for (k, (top, bottom, own, part)) in [(false, false, None, None), (true, false, None, None), (true, true, None, None), (false, false, Some(20_000), None), (true, false, None, Some(0))].into_iter().enumerate() {
        let mut v = build::via();
        v.set_layers(1, 32);
        v.set_x(1_000_000 * k as i32); v.set_diameter(200_000); v.set_hole(100_000);
        v.set_tented(top, bottom);
        v.set_mask_expansion(own);
        v.set_component(part);
        doc.vias_mut().push(v);
    }
    // A through pad covered below, and an SMD pad on top flagged on the side it is not on.
    for (name, layer, part) in [("1", 74, None), ("2", 1, None), ("3", 74, Some(0))] {
        let mut p = build::pad(name);
        p.set_layer_id(layer);
        p.set_shapes(1, 1, 1);
        p.set_top_size_x(800_000); p.set_mid_size_x(800_000); p.set_bottom_size_x(800_000);
        p.set_top_size_y(800_000); p.set_mid_size_y(800_000); p.set_bottom_size_y(800_000);
        p.set_tented(false, true);
        p.set_component(part);
        doc.pads_mut().push(p);
    }
    let (src, original) = save(&doc, &dir);
    let p = import(&src).unwrap().project;
    let mask = |open, expansion| ViaMask { open, expansion, protection: None };
    // The part's via is seen from the part's side.
    assert_eq!(vias(&p).iter().map(|v| v.mask).collect::<Vec<_>>(), [mask(BOTH, None), mask(BOTTOM, None), mask(NONE, None), mask(BOTH, Some(50_800)), mask(TOP, None)]);
    assert_eq!(pads(&p).iter().map(|p| p.expansion.tented).collect::<Vec<_>>(), [BOTTOM, NONE, TOP]);

    assert!(render(&p, &src) == original, "an untouched board changed");
    // Read before openings were (revision 8), a board says nothing about them, so the file's stay.
    let mut old = p.clone();
    old.boards[0].imported = 8;
    for it in &mut old.boards[0].items {
        let mut i = (**it).clone();
        match &mut i.kind {
            Kind::Via(v) => v.mask = Default::default(),
            Kind::Pad(p) => p.expansion = Default::default(),
            _ => {}
        }
        *it = i.into();
    }
    assert!(render(&old, &src) == original, "an older import covered the file's vias");
    assert!(coppercraft_gerber::fab_warnings(&old.boards[0]).iter().any(|w| w.contains("solder mask")), "said before making fab files");
    assert!(coppercraft_gerber::fab_warnings(&p.boards[0]).is_empty());

    // Changed openings go into the records, and a new via is covered, whatever the file's are.
    let mut q = p.clone();
    let b = &mut q.boards[0];
    let edit = |b: &mut coppercraft_model::pcb::Board, k: usize, m: ViaMask| {
        let mut i = (*b.items[k]).clone();
        if let Kind::Via(v) = &mut i.kind {
            v.mask = m;
        }
        b.items[k] = i.into();
    };
    edit(b, 0, mask(TOP, Some(101_600)));
    edit(b, 3, mask(BOTH, None));
    let mut new = (*b.items[0]).clone();
    (new.id, new.origin) = (coppercraft_model::Id(9_999), None);
    if let Kind::Via(v) = &mut new.kind {
        (v.at, v.mask) = (pt(0, 25_400_000), Default::default());
    }
    b.items.push(new.into());
    let (out, again) = read(&render(&q, &src), &dir);
    let flags = |k: usize| (out.vias()[k].tented(), out.vias()[k].mask_from_rule(), out.vias()[k].mask_expansion().0);
    assert_eq!((flags(0), flags(1).0), (((false, true), Some(false), 40_000), (true, false)));
    assert_eq!((flags(3).0, flags(3).1, out.vias()[5].tented()), ((false, false), Some(true), (true, true)));
    // Altium covers a new via only when its mask is its own, not the rules' (#1061).
    assert_eq!(flags(5).1, Some(false));
    assert_eq!(vias(&again).iter().filter(|v| v.mask.open == NONE).count(), 2);

    // Written from nothing, the same board reads back the same.
    let (new, fresh) = read(&writeback::render_new(&p).unwrap().0.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1, &dir);
    // One covered on a side says so in Altium only with an expansion of its own: the 4 mil the rules give it.
    let own = |v: &Via| v.mask.expansion.or((v.mask.open != BOTH).then_some(101_600));
    let sorted = |p: &Project| { let mut v: Vec<_> = vias(p).iter().map(|v| (v.at.x, v.at.y, format!("{:?} {:?}", v.mask.open, own(v)))).collect(); v.sort(); v };
    assert!(new.vias().iter().all(|v| v.mask_from_rule() == Some(v.tented() == (false, false) && v.x() != 3_000_000)), "covered from the rules");
    assert_eq!(sorted(&fresh), sorted(&p));
    assert_eq!(pads(&fresh).iter().map(|p| p.expansion.tented).collect::<Vec<_>>(), [BOTTOM, NONE, TOP]);
}

/// Altium flashes what it last worked out from a rule, and keeps doing so when the rule is
/// switched off.
#[test]
fn a_switched_off_rule_leaves_the_expansion_altium_last_worked_out() {
    let tmp = folder("off");
    let dir = tmp.path().to_path_buf();
    let mut doc = two_layers();
    let rule = |kind: &str, on: &str| RuleRecord::from_pairs(&[("RULEKIND", kind), ("NAME", kind), ("ENABLED", on), ("PRIORITY", "1"), ("SCOPE1EXPRESSION", "All"), ("SCOPE2EXPRESSION", "All"), ("EXPANSION", "9mil")]);
    doc.rules_mut().push(rule("SolderMaskExpansion", "FALSE"));
    doc.rules_mut().push(rule("PasteMaskExpansion", "FALSE"));
    // From the rules, last 4 mil of mask and -1 mil of paste; its own 2 mil.
    for (name, mode, value) in [("1", 1, 40_000_i32), ("2", 2, 20_000)] {
        let mut p = build::pad(name);
        p.set_layer_id(1);
        p.set_shapes(1, 1, 1);
        p.set_top_size_x(800_000); p.set_top_size_y(800_000);
        p.patch(102, &[mode]);
        p.patch(90, &value.to_le_bytes());
        p.patch(86, &(-10_000_i32).to_le_bytes());
        doc.pads_mut().push(p);
    }
    let mut v = build::via();
    v.set_layers(1, 32);
    v.set_x(5_000_000); v.set_diameter(200_000); v.set_hole(100_000);
    v.patch(54, &30_000_i32.to_le_bytes());
    doc.vias_mut().push(v);
    let (src, original) = save(&doc, &dir);
    let got = import(&src).unwrap();
    let p = &got.project;
    assert_eq!(pads(p).iter().map(|p| (p.expansion.mask, p.expansion.paste)).collect::<Vec<_>>(), [(Some(101_600), Some(-25_400)), (Some(50_800), Some(-25_400))]);
    assert_eq!(vias(p)[0].mask.expansion, Some(76_200));
    let said: Vec<_> = got.warnings.iter().filter(|w| w.contains("switched off")).collect();
    assert!(said.len() == 1 && said[0].contains("SolderMaskExpansion, PasteMaskExpansion"), "{said:?}");
    assert!(render(p, &src) == original, "an untouched board changed");

    // A rule that is on is followed, as before.
    doc.rules_mut().push(rule("SolderMaskExpansion", "TRUE"));
    let (src, _) = save(&doc, &dir);
    let p = import(&src).unwrap().project;
    assert_eq!((pads(&p)[0].expansion.mask, vias(&p)[0].mask.expansion), (None, None));
}

/// A rule can cover vias that have no flag of their own for it (#934).
#[test]
fn a_solder_mask_rule_covers_the_vias_that_follow_it() {
    let tmp = folder("rule");
    let dir = tmp.path().to_path_buf();
    let board = |sides: &[(&str, &str)]| {
        let mut doc = two_layers();
        part(&mut doc, "BOTTOM");
        // Follows the rules; a mask of its own; follows them, in a part on the bottom.
        for (k, own, part) in [(0, None, None), (1, Some(20_000), None), (2, None, Some(0))] {
            let mut v = build::via();
            v.set_layers(1, 32);
            v.set_x(1_000_000 * k); v.set_diameter(200_000); v.set_hole(100_000);
            v.set_mask_expansion(own);
            v.set_component(part);
            doc.vias_mut().push(v);
        }
        let all = [("RULEKIND", "SolderMaskExpansion"), ("NAME", "Cover"), ("ENABLED", "TRUE"), ("PRIORITY", "1"), ("SCOPE1EXPRESSION", "IsVia"), ("SCOPE2EXPRESSION", "All"), ("EXPANSION", "4mil")];
        doc.rules_mut().push(RuleRecord::from_pairs(&[&all[..], sides].concat()));
        doc
    };
    let open = |p: &Project| vias(p).iter().map(|v| v.mask.open).collect::<Vec<_>>();
    let said = |w: &[String]| w.iter().any(|w| w.contains("(Tented)"));

    // Covered on top only: the bottom part sees that from its own side.
    let (src, original) = save(&board(&[("ISTENTINGTOP", "TRUE"), ("ISTENTINGBOTTOM", "FALSE")]), &dir);
    let got = import(&src).unwrap();
    assert_eq!(open(&got.project), [BOTTOM, BOTH, TOP]);
    assert!(said(&got.warnings) && render(&got.project, &src) == original, "an untouched board changed");

    // Sides linked, as Altium writes it with no bottom key.
    let (src, original) = save(&board(&[("ISTENTINGTOP", "TRUE")]), &dir);
    let p = import(&src).unwrap().project;
    assert_eq!(open(&p), [NONE, BOTH, NONE]);
    assert!(render(&p, &src) == original, "an untouched board changed");
    // A board read before this left them open, and its file stays as it is.
    let mut old = p.clone();
    old.boards[0].imported = 11;
    assert!(board_read_otherwise(11, &p).is_some_and(|w| w.contains("solder mask rule")));
    let bare = |i: &mut coppercraft_model::pcb::Item, s: Sides| if let Kind::Via(v) = &mut i.kind { v.mask.open = s };
    let set = |p: &mut Project, k: usize, s: Sides| {
        let mut i = (*p.boards[0].items[k]).clone();
        bare(&mut i, s);
        p.boards[0].items[k] = i.into();
    };
    set(&mut old, 0, BOTH);
    let mut c = (*old.boards[0].components[0]).clone();
    c.footprint.items.iter_mut().for_each(|i| bare(i, BOTH));
    old.boards[0].components[0] = c.into();
    assert!(render(&old, &src) == original, "an older import changed the file's vias");

    // One opened here on top has a mask of its own, so the rule does not cover it again.
    let mut q = p.clone();
    set(&mut q, 0, TOP);
    let (out, again) = read(&render(&q, &src), &dir);
    assert_eq!((out.vias()[0].tented(), out.vias()[0].mask_from_rule()), ((false, true), Some(false)));
    assert_eq!(open(&again), [TOP, BOTH, NONE]);
    // The same written from nothing.
    let (_, fresh) = read(&writeback::render_new(&q).unwrap().0.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1, &dir);
    let sorted = |p: &Project| { let mut v: Vec<_> = vias(p).iter().map(|v| (v.at.x, v.at.y, format!("{:?}", v.mask.open))).collect(); v.sort(); v };
    assert_eq!(sorted(&fresh), sorted(&q));

    // A rule that covers nothing leaves them open, and says nothing.
    let (src, _) = save(&board(&[("ISTENTINGTOP", "FALSE")]), &dir);
    let got = import(&src).unwrap();
    assert!(open(&got.project) == [BOTH; 3] && !said(&got.warnings) && board_read_otherwise(11, &got.project).is_none());
}

/// Every area on a paste or mask layer: its layer as its part sees it, its box in mil, its record.
fn areas(p: &Project) -> Vec<(Layer, [i64; 4], u32)> {
    let b = &p.boards[0];
    b.items.iter().map(|i| &**i).chain(b.components.iter().flat_map(|c| &c.footprint.items)).filter_map(|i| {
        let Kind::Region { layer: layer @ (Layer::TopSolder | Layer::BottomSolder | Layer::TopPaste | Layer::BottomPaste), polygon, .. } = &i.kind else { return None };
        let of = |f: fn(&coppercraft_model::geom::Point) -> i64| { let v = || polygon.outline.iter().map(f); [v().min().unwrap(), v().max().unwrap()].map(|v| (v as f64 / 25_400.0).round() as i64) };
        let ([x1, x2], [y1, y2]) = (of(|p| p.x), of(|p| p.y));
        Some((*layer, [x1, y1, x2, y2], i.origin.as_ref().map_or(99, |o| o.index)))
    }).collect()
}

/// Altium opens the mask (and paste) over a region or fill from its Solder Mask Expansion
/// setting, kept in a stream of its own.
#[test]
fn copper_left_bare_opens_the_mask_and_is_written_back() {
    let tmp = folder("bare");
    let dir = tmp.path().to_path_buf();
    let mut doc = two_layers();
    part(&mut doc, "BOTTOM");
    for (kind, by) in [("SolderMaskExpansion", "2mil"), ("PasteMaskExpansion", "-1mil")] {
        doc.rules_mut().push(RuleRecord::from_pairs(&[("RULEKIND", kind), ("NAME", kind), ("ENABLED", "TRUE"), ("PRIORITY", "1"), ("SCOPE1EXPRESSION", "All"), ("SCOPE2EXPRESSION", "All"), ("EXPANSION", by)]));
    }
    let ring = [(0, 0), (40, 0), (40, 30), (0, 30)].map(|(x, y)| OutlineVertex { x: x * 10_000, y: y * 10_000, arc: None });
    for _ in 0..2 {
        doc.regions_mut().push(build::region(1, &PropRecord::from_pairs(&[("V7_LAYER", "TOP"), ("KIND", "0")]), &ring, false));
    }
    // A keepout is no copper: Altium plots nothing of it, so there is nothing to tell.
    let mut keepout = doc.regions()[0].clone();
    keepout.set_keepout(true);
    doc.regions_mut().push(keepout);
    let mut f = build::fill();
    f.set_x1(10_000_000); f.set_y1(10_000_000); f.set_x2(10_400_000); f.set_y2(10_300_000);
    f.set_layer_id(32);
    f.set_component(Some(0));
    doc.fills_mut().push(f);
    doc.tracks_mut().push(build::track());
    let rec = |of: &str, k: &str, mask: &str, paste: &str| PropRecord::from_pairs(&[("PRIMITIVEINDEX", k), ("PRIMITIVEOBJECTID", of), ("TYPE", "Mask"), ("PASTEMASKEXPANSIONMODE", paste), ("SOLDERMASKEXPANSIONMODE", mask), ("SOLDERMASKEXPANSION_MANUAL", "4mil")]);
    let recs = [rec("Region", "1", "Manual", "None"), rec("Fill", "0", "Rule", "Rule"), rec("Region", "0", "None", "None"), rec("Track", "0", "Rule", "None"), rec("Region", "2", "Manual", "None")];
    let mut file = doc.to_compound();
    for (name, data) in [("Header", vec![4, 0, 0, 0]), ("Data", Records { items: recs.to_vec(), tail: vec![] }.encode())] {
        file.streams.push(Stream { path: format!("/ExtendedPrimitiveInformation/{name}"), data });
    }
    let doc = PcbDoc::from_compound(file);
    let (src, original) = save(&doc, &dir);
    let got = import(&src).unwrap();
    let p = &got.project;
    // The part is on the bottom: its own top.
    assert_eq!(areas(p), [(Layer::TopSolder, [-4, -4, 44, 34], 0), (Layer::TopSolder, [-2, -32, 42, 2], 2), (Layer::TopPaste, [1, -29, 39, -1], 3)]);
    assert!(got.warnings.iter().any(|w| w.contains("over 1 track(s), which")), "{:?}", got.warnings);
    assert!(render(p, &src) == original, "an untouched board changed");

    // An opening deleted here is closed in the file; the copper stays.
    let mut q = p.clone();
    q.boards[0].items.retain(|i| !matches!(i.kind, Kind::Region { layer: Layer::TopSolder, .. }));
    let (out, again) = read(&render(&q, &src), &dir);
    assert_eq!((areas(&again).len(), out.regions().len(), out.fills().len()), (2, 3, 1));

    // Moved with its copper it needs no edit of its own, and nothing is said. Moved alone it does.
    let shift = |solder: bool, copper: bool| {
        let mut q = p.clone();
        for it in &mut q.boards[0].items {
            let mut i = (**it).clone();
            if let Kind::Region { layer, polygon, .. } = &mut i.kind
                && if *layer == Layer::TopSolder { solder } else { copper && i.origin.as_ref().is_some_and(|o| o.index == 1) }
            {
                polygon.outline.iter_mut().for_each(|p| *p = *p + pt(254_000, 0));
            }
            *it = i.into();
        }
        let (files, report) = writeback::render(&q, &src).unwrap();
        let bytes = files.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1;
        (areas(&read(&bytes, &dir).1)[0].1, report.warnings.iter().any(|w| w.contains("opening Altium makes over")))
    };
    assert_eq!((shift(true, true), shift(true, false)), (([6, -4, 54, 34], false), ([-4, -4, 44, 34], true)));

    // Its part takes it along.
    let mut q = p.clone();
    q.boards[0].components[0].placement.at.x += 2_540_000;
    assert_eq!(areas(&read(&render(&q, &src), &dir).1), areas(p));

    // Written from nothing, the openings are areas on the mask and paste layers.
    let (_, fresh) = read(&writeback::render_new(p).unwrap().0.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1, &dir);
    let boxes = |p: &Project| { let mut v: Vec<_> = areas(p).into_iter().map(|(l, b, _)| (format!("{l:?}"), b)).collect(); v.sort(); v };
    assert_eq!(boxes(&fresh), boxes(p));
}

/// A region the file keeps only in ShapeBasedRegions6 opens the mask like one in Regions6.
#[test]
fn copper_left_bare_in_a_shape_based_region_opens_the_mask() {
    let tmp = folder("shape-bare");
    let dir = tmp.path().to_path_buf();
    let mut doc = two_layers();
    let ring = [(0, 0), (40, 0), (40, 30), (0, 30)].map(|(x, y)| OutlineVertex { x: x * 10_000, y: y * 10_000, arc: None });
    doc.shape_regions_mut().push(build::region(1, &PropRecord::from_pairs(&[("V7_LAYER", "TOP"), ("KIND", "0")]), &ring, true));
    let rec = PropRecord::from_pairs(&[("PRIMITIVEINDEX", "0"), ("PRIMITIVEOBJECTID", "Region"), ("TYPE", "Mask"), ("PASTEMASKEXPANSIONMODE", "None"), ("SOLDERMASKEXPANSIONMODE", "Manual"), ("SOLDERMASKEXPANSION_MANUAL", "4mil")]);
    let mut file = doc.to_compound();
    for (name, data) in [("Header", vec![1, 0, 0, 0]), ("Data", Records { items: vec![rec], tail: vec![] }.encode())] {
        file.streams.push(Stream { path: format!("/ExtendedPrimitiveInformation/{name}"), data });
    }
    let (src, original) = save(&PcbDoc::from_compound(file), &dir);
    let got = import(&src).unwrap();
    let p = &got.project;
    assert_eq!(areas(p), [(Layer::TopSolder, [-4, -4, 44, 34], 0)]);
    assert!(!got.warnings.iter().any(|w| w.contains("not imported")), "{:?}", got.warnings);
    assert!(render(p, &src) == original, "an untouched board changed");
}

/// A via of the file covered in an edit is one Altium covers too.
#[test]
fn a_via_covered_by_an_edit_has_its_own_mask() {
    let tmp = folder("cover");
    let dir = tmp.path().to_path_buf();
    let mut doc = two_layers();
    let mut v = build::via();
    v.set_layers(1, 32);
    v.set_diameter(200_000); v.set_hole(100_000);
    v.set_mask_expansion(None);
    v.patch(54, &30_000_i32.to_le_bytes());
    doc.vias_mut().push(v);
    let (src, _) = save(&doc, &dir);
    let mut p = import(&src).unwrap().project;
    let mut i = (*p.boards[0].items[0]).clone();
    if let Kind::Via(v) = &mut i.kind {
        v.mask.open = NONE;
    }
    p.boards[0].items[0] = i.into();
    let (out, _) = read(&render(&p, &src), &dir);
    let v = &out.vias()[0];
    assert_eq!((v.tented(), v.mask_from_rule(), v.mask_expansion().0), ((true, true), Some(false), 30_000));
}

/// Altium stores an empty text as a length of 2 with no bytes after it, and stops reading the
/// texts at one that has them (#1083).
#[test]
fn an_empty_text_is_stored_as_altium_does() {
    let tmp = folder("empty");
    let dir = tmp.path().to_path_buf();
    let (src, _) = save(&two_layers(), &dir);
    let mut p = import(&src).unwrap().project;
    for (k, text) in ["A", "", "\u{e9}", ""].into_iter().enumerate() {
        let text = coppercraft_model::pcb::Text { layer: Layer::TopOverlay, at: pt(0, 0), text: text.into(), height: 1_000_000, width: None, stroke: 100_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
        p.boards[0].items.push(coppercraft_model::pcb::Item { id: coppercraft_model::Id(9_000 + k as u64), origin: None, net: None, kind: Kind::Text(text) }.into());
    }
    let bytes = writeback::render_new(&p).unwrap().0.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1;
    let raw = coppercraft_altium::ole::Compound::from_bytes(&bytes).unwrap().stream("/WideStrings6/Data").unwrap().to_vec();
    assert_eq!(raw, [&[0, 0, 0, 0, 4, 0, 0, 0, b'A', 0, 0, 0][..], &[1, 0, 0, 0, 2, 0, 0, 0], &[2, 0, 0, 0, 4, 0, 0, 0, 0xE9, 0, 0, 0], &[3, 0, 0, 0, 2, 0, 0, 0]].concat());
    let (doc, _) = read(&bytes, &dir);
    assert_eq!(doc.texts().iter().map(|t| doc.text_string(t)).collect::<Vec<_>>(), ["A", "", "\u{e9}", ""]);
}

/// A track the file says more of than a track here holds is named, so that nothing makes it one with
/// another.
#[test]
fn tracks_with_settings_of_their_own_are_named() {
    let tmp = folder("own");
    let dir = tmp.path().to_path_buf();
    let mut doc = two_layers();
    // Plain, its own opening, none, as the rule says, locked, in a union, and on a drawing layer.
    for k in 0..7 {
        let mut t = build::track();
        t.set_layer_id(if k == 6 { 57 } else { 1 });
        t.set_x1(0); t.set_x2(1_000_000); t.set_y1(500_000 * k); t.set_y2(500_000 * k); t.set_width(100_000);
        if k == 4 || k == 6 {
            t.set_flags(t.flags() & !4);
        }
        if k == 5 {
            assert!(t.set_union_index(7));
        }
        doc.tracks_mut().push(t);
    }
    let rec = |k: &str, mask: &str| PropRecord::from_pairs(&[("PRIMITIVEINDEX", k), ("PRIMITIVEOBJECTID", "Track"), ("TYPE", "Mask"), ("PASTEMASKEXPANSIONMODE", "None"), ("SOLDERMASKEXPANSIONMODE", mask), ("SOLDERMASKEXPANSION_MANUAL", "4mil")]);
    let mut file = doc.to_compound();
    for (name, data) in [("Header", vec![3, 0, 0, 0]), ("Data", Records { items: vec![rec("1", "Manual"), rec("2", "None"), rec("3", "Rule")], tail: vec![] }.encode())] {
        file.streams.push(Stream { path: format!("/ExtendedPrimitiveInformation/{name}"), data });
    }
    let (src, original) = save(&PcbDoc::from_compound(file), &dir);
    let p = import(&src).unwrap().project;
    let b = &p.boards[0];
    let of: Vec<u32> = b.own_settings.iter().map(|o| b.items.iter().find(|i| i.id == o.id).unwrap().origin.as_ref().unwrap().index).collect();
    assert_eq!(of, [1, 3, 4, 5]);
    assert!(render(&p, &src) == original, "an untouched board changed");
}


/// A via's mask expansion that its rule gives, written as its own so Altium covers it, follows the
/// rule again when the new file is read.
#[test]
fn a_vias_mask_from_a_rule_does_not_become_manual_in_a_new_file() {
    let tmp = folder("via-rule");
    let dir = tmp.path().to_path_buf();
    let mut rule = Rule::new(RuleKind::SolderMaskExpansion, "Mask", 1);
    rule.set("EXPANSION", "4mil");
    let via = Via { at: pt(0, 0), diameter: 406_400, hole: 203_200, from: Layer::Copper(0), to: Layer::Copper(1), mask: ViaMask { open: NONE, expansion: None, protection: None } };
    let b = Board { name: "B".into(), file: "B.PcbDoc".into(), rules: vec![rule], items: vec![Item { id: Id(1), origin: None, net: None, kind: Kind::Via(via.clone()) }.into()], ..Default::default() };
    let mut p = Project::new("P");
    p.boards.push(b.into());
    let bytes = writeback::render_new(&p).unwrap().0.into_iter().find(|f| f.0 == "B.PcbDoc").unwrap().1;
    let (doc, back) = read(&bytes, &dir);
    assert_eq!(doc.vias()[0].mask_from_rule(), Some(false), "Altium covers it only with its own expansion");
    assert_eq!(vias(&back)[0], via);
}
