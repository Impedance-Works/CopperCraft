use super::*;
use std::io::Read;

pub(super) fn led_project() -> coppercraft_model::Project {
    let mut s = coppercraft_engine::session();
    s.run_script(&serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap()).unwrap();
    s.project
}

pub(super) fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("coppercraft-outjob-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// A sheet prints on its own paper with only what its template draws, also when that is nothing.
#[test]
fn a_sheet_without_a_frame_prints_on_its_own_paper() {
    let mut p = led_project();
    p.sheets[0].size = coppercraft_model::geom::pt(420_000_000, 297_000_000);
    for (template, block) in [("None", false), ("Column", true)] {
        p.sheets[0].template = template.into();
        let text = coppercraft_render::pdf::text(&pdfs::schematic(&p, "2026-12-02").unwrap());
        assert!(text.contains("/MediaBox [0 0 1190.55 841.89]"), "{template} is not on A3");
        assert_eq!(text.contains("(Designed with CopperCraft)"), block, "{template}");
        assert!(text.contains("(R1)") && !text.contains("(Schematic)"), "{template}");
    }
}

#[test]
fn round_trip_keeps_unknown_fields() {
    let mut job = OutJob::default_fab("LED Board");
    job.variant = Some("Lite".into());
    job.extra.insert("future".into(), serde_json::json!({"a": 1}));
    job.containers[0].outputs[0].extra.insert("note".into(), "x".into());
    job.containers[1].outputs.push(Output::new("Nets", Kind::Netlist(NetlistSettings::default())));
    job.containers[1].outputs.push(Output { enabled: false, ..Output::new("PDF", Kind::SchematicPdf(Some(Default::default()))) });
    job.containers[1].outputs.push(Output::new("?", Kind::Unsupported { type_name: "Foo".into() }));
    let text = job.to_text();
    assert!(text.contains("\"format\": \"ccoutjob 1\""));
    let back = OutJob::parse(&text).unwrap();
    assert_eq!(back, job);
    assert_eq!(back.to_text(), text);
    assert!(OutJob::parse("{\"format\":\"nope\",\"name\":\"x\",\"containers\":[]}").is_err());
}

#[test]
fn default_fab_runs_on_led_board() {
    let p = led_project();
    let root = scratch("fab");
    let job = OutJob::default_fab(&p.name);
    let rep = run(&job, &p, 0, &root, None).unwrap();
    assert_eq!(rep.outputs.len(), 9);
    assert!(job.to_text().to_ascii_lowercase().find("jlc").is_none(), "the default job names no fab");

    let zip_path = rep.outputs[0].path.clone();
    assert!(zip_path.extension().is_some_and(|e| e == "zip"));
    let mut z = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
    let names: Vec<String> = z.file_names().filter_map(|n| n.ok()).map(|n| n.into_owned()).collect();
    assert!(names.iter().any(|n| n.contains("F_Cu")), "{names:?}");
    assert!(names.iter().any(|n| n.ends_with("PTH.drl")), "{names:?}");
    assert!(names.iter().any(|n| n.ends_with(".gbrjob")), "{names:?}");
    assert!(names.iter().all(|n| !n.contains(' ')), "{names:?}");
    let pdf = |n: &str| -> Vec<u8> {
        let o = rep.outputs.iter().find(|o| o.output == n).unwrap();
        if o.path.extension().is_some_and(|e| e == "zip") {
            let mut z = zip::ZipArchive::new(std::fs::File::open(&o.path).unwrap()).unwrap();
            let mut b = vec![];
            z.by_name(&o.files[0]).unwrap().read_to_end(&mut b).unwrap();
            b
        } else {
            std::fs::read(o.path.join(&o.files[0])).unwrap()
        }
    };
    let pages = |b: &[u8]| String::from_utf8_lossy(b).matches("/Type /Page ").count();
    for (n, file, count) in [("Fab Drawing", "Fab-Drawing.pdf", 1), ("Assembly Drawing", "Assembly.pdf", 2), ("Schematic", "Schematic.pdf", 1)] {
        let o = rep.outputs.iter().find(|o| o.output == n).unwrap();
        assert!(o.files[0].ends_with(file), "{:?}", o.files);
        let b = pdf(n);
        assert!(b.starts_with(b"%PDF-1.5") && b.ends_with(b"%%EOF\n"), "{n}");
        assert_eq!(pages(&b), count, "{n}");
    }
    let fab = coppercraft_render::pdf::text(&pdf("Fab Drawing"));
    for t in ["(Drill table)", "(Stackup \\(top to bottom\\))", "(Dk)", "(Fabrication drawing)", "(Round)", "HASL"] {
        assert!(fab.contains(t), "{t}");
    }
    let asm = coppercraft_render::pdf::text(&pdf("Assembly Drawing"));
    assert!(asm.contains("(Bill of materials)") && asm.contains("(R1)") && asm.contains("(2 of 2)"), "assembly text");
    // The schematic is printed on the smallest ISO paper that holds the sheet, with its template's title block.
    let sch = coppercraft_render::pdf::text(&pdf("Schematic"));
    let media = "/MediaBox [0 0 841.89 595.28]";
    assert!(sch.contains(media) && sch.contains("(Designed with CopperCraft)") && sch.contains("(of 1)"), "schematic frame {media}");
    let mut readme = String::new();
    z.by_name("readme.txt").unwrap().read_to_string(&mut readme).unwrap();
    assert!(readme.contains("DRILL TABLE") && readme.contains("HASL") && readme.contains("F_Cu"), "{readme}");
    let mut s = String::new();
    z.by_name(names.iter().find(|n| n.contains("F_Cu")).unwrap()).unwrap().read_to_string(&mut s).unwrap();
    assert!(s.contains("%FSLAX"), "{s}");

    let bom_rep = &rep.outputs[5];
    let bom = std::fs::read_to_string(bom_rep.path.join(&bom_rep.files[0])).unwrap();
    let rows: Vec<&str> = bom.lines().skip(1).collect();
    assert_eq!(rows.len(), 4, "{bom}");
    for d in ["J1", "C1", "R1", "D1"] {
        assert!(rows.iter().any(|r| r.starts_with(d)), "{d} in {bom}");
    }
    assert!(bom.starts_with("Designator,Comment,Description,Footprint,Quantity,Manufacturer,MPN,Supplier,Supplier PN\n"));

    let pnp_rep = &rep.outputs[6];
    let pnp = std::fs::read_to_string(pnp_rep.path.join(&pnp_rep.files[0])).unwrap();
    let row = |d: &str| -> Vec<String> { pnp.lines().find(|l| l.starts_with(&format!("\"{d}\","))).unwrap().split(',').map(|f| f.trim_matches('"').to_string()).collect() };
    assert!(pnp.starts_with("\"CopperCraft Pick and Place Locations\"\n"), "{pnp}");
    assert!(pnp.contains("\"Units used: mm\"") && pnp.contains("\"Variant:    No variations\""), "{pnp}");
    assert!(pnp.contains("\"Designator\",\"Comment\",\"Layer\",\"Footprint\",\"Center-X(mm)\",\"Center-Y(mm)\",\"Rotation\",\"Description\"\n"), "{pnp}");
    assert_eq!(pnp.lines().filter(|l| l.starts_with("\"J1\",") || l.starts_with("\"C1\",") || l.starts_with("\"R1\",") || l.starts_with("\"D1\",")).count(), 4);
    let check = |d: &str, x: f64, y: f64, rot: f64| {
        let r = row(d);
        let n = |i: usize| r[i].trim_end_matches("mm").parse::<f64>().unwrap();
        assert!(r[4].ends_with("mm") && (n(4) - x).abs() < 1e-3 && (n(5) - y).abs() < 1e-3 && (n(6) - rot).abs() < 1e-3, "{d}: {r:?}");
        assert_eq!(r[2], "TopLayer");
    };
    check("J1", 4.0, 7.5, 0.0); // the middle of its two pins, not pin 1
    check("C1", 9.0, 4.0, 90.0);
    check("R1", 13.0, 10.0, 0.0);
    check("D1", 19.0, 10.0, 180.0);
    let _ = std::fs::remove_dir_all(&root);
}

/// A board with round holes, plated and non-plated slots, and a mounting hole: the readme and the
/// fabrication drawing show the same drill table rows and total.
#[test]
fn the_readme_and_fab_drawing_show_the_same_drill_table_with_slots() {
    use coppercraft_geom::{mm, pt};
    use coppercraft_model::pcb::{Hole, Kind, Layer, Pad, PadShape};
    let mut p = led_project();
    let hole = |x, diameter: f64, slot: Option<f64>, plated| Kind::Pad(Pad {
        name: "H".into(),
        at: pt(mm(x), mm(3.0)),
        angle: 0.0,
        layer: Layer::MultiLayer,
        shape: PadShape::Round,
        size: pt(mm(diameter.max(slot.unwrap_or(0.0))), mm(diameter)),
        bottom: None,
        mid: None,
        expansion: Default::default(),
        hole: Some(Hole { diameter: mm(diameter), slot: slot.map(mm), plated }),
        net: None,
    });
    let before = coppercraft_gerber::drills(&p.boards[0]).len();
    for kind in [
        hole(2.0, 1.11, None, true),
        hole(3.0, 1.11, None, true),
        hole(4.0, 2.22, None, false),
        hole(5.0, 1.33, Some(3.33), true),
        hole(6.0, 0.77, Some(2.77), false),
    ] {
        add(&mut p.boards[0].items, kind);
    }
    let b = &p.boards[0];
    let drills = coppercraft_gerber::drills(b);
    let rows = coppercraft_gerber::table::drill_rows(&drills);
    let total: usize = rows.last().unwrap()[3].parse().unwrap();
    assert_eq!((drills.len(), total), (before + 5, before + 5), "{rows:?}");
    let row = |size: &str| rows.iter().find(|r| r[0] == size).unwrap_or_else(|| panic!("{size} in {rows:?}"));
    let cells = |size: &str| row(size).iter().map(String::as_str).collect::<Vec<_>>();
    assert_eq!(cells("1.33 x 3.33"), ["1.33 x 3.33", "Slot", "Yes", "1"]);
    assert_eq!(cells("0.77 x 2.77"), ["0.77 x 2.77", "Slot", "No", "1"]);
    assert_eq!(cells("2.22"), ["2.22", "Round", "No", "1"]);
    assert_eq!(cells("1.11"), ["1.11", "Round", "Yes", "2"]);
    let readme = crate::fabnotes::readme(b, &[]);
    let table = readme.split_once("DRILL TABLE\n").unwrap().1.split_once("\nFILES").unwrap().0;
    let readme_total: usize = table.lines().find(|l| l.starts_with("Total")).unwrap().split_whitespace().last().unwrap().parse().unwrap();
    assert_eq!(readme_total, total, "{readme}");
    for (size, shape, plated) in [("1.33 x 3.33", "Slot", "Yes"), ("0.77 x 2.77", "Slot", "No"), ("2.22", "Round", "No"), ("1.11", "Round", "Yes")] {
        let line = table.lines().find(|l| l.starts_with(size)).unwrap_or_else(|| panic!("{size} in {table}"));
        assert!(line.contains(shape) && line.contains(plated), "{line}");
    }
    let drawing = coppercraft_render::pdf::text(&crate::pdfs::fab_drawing(&p, 0, "2026-12-25").unwrap());
    assert!(drawing.contains(&format!("({total}) Tj")), "total {total} in the fab drawing");
    for cell in ["1.33 x 3.33", "Slot", "0.77 x 2.77", "2.22", "Round", "No", "Yes"] {
        assert!(drawing.contains(&format!("({cell}) Tj")), "cell {cell} in the fab drawing");
    }
}

/// The pick and place header has the local date and time, and the same revision text as the fab drawing.
#[test]
fn pick_and_place_and_fab_drawing_share_the_revision_and_local_time() {
    use coppercraft_model::Param;
    let mut p = led_project();
    p.params.push(Param { name: "Revision".into(), value: "abc1234+".into() });
    let mut warnings = vec![];
    let before = coppercraft_model::date::today();
    let pnp = crate::outputs::pnp(&p, &p.boards[0], None, &PnpSettings::default(), &mut warnings).unwrap();
    let after = coppercraft_model::date::today();
    // Fixed time: 2026-12-25 00:00 UTC is 09:00 on the 25th at UTC+9.
    let (date, time) = crate::run::parts_at(1_798_156_800, 9 * 3600);
    let header = crate::outputs::pnp_header(&p, &crate::run::revision(&p), None, &date, &time, Units::Mm);
    assert!(header.contains("\"Date:       25/12/26\"") && header.contains("\"Time:       09:00\"") && header.contains("\"Revision:   abc1234+\""), "{header}");
    assert!(pnp.contains("\"Revision:   abc1234+\""), "{pnp}");
    let fab = coppercraft_render::pdf::text(&crate::pdfs::fab_drawing(&p, 0, "2026-12-25").unwrap());
    assert!(fab.contains("(abc1234+)"), "{fab}");
    let want = |d: &str| format!("{}/{}/{}", &d[8..10], &d[5..7], &d[2..4]);
    assert!(pnp.contains(&format!("\"Date:       {}\"", want(&before))) || pnp.contains(&format!("\"Date:       {}\"", want(&after))), "{pnp}");
    // Without a Revision parameter both show "-", never "Not in VersionControl".
    p.params.retain(|q| !q.name.eq_ignore_ascii_case("Revision"));
    let pnp = crate::outputs::pnp(&p, &p.boards[0], None, &PnpSettings::default(), &mut warnings).unwrap();
    assert!(pnp.contains("\"Revision:   -\"") && !pnp.contains("Not in VersionControl"), "{pnp}");
    let fab = coppercraft_render::pdf::text(&crate::pdfs::fab_drawing(&p, 0, "2026-12-25").unwrap());
    assert!(fab.contains("(-) Tj"), "{fab}");
}

#[test]
fn the_readme_lists_via_protection() {
    use coppercraft_geom::{mm, pt};
    use coppercraft_model::pcb::{Board, Item, Kind, Layer, Via, ViaMask, ViaProtection};
    let via = |x: f64, protection: Option<ViaProtection>| {
        Item { id: Default::default(), origin: None, net: None, kind: Kind::Via(Via { at: pt(mm(x), mm(2.0)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: ViaMask { protection, ..Default::default() } }) }
    };
    let notes = |protections: &[Option<ViaProtection>]| {
        let mut b = Board::default();
        b.items = protections.iter().enumerate().map(|(i, &p)| via(i as f64, p)).collect::<Vec<_>>().into_iter().map(Into::into).collect();
        crate::fabnotes::readme(&b, &[])
    };
    let typed = notes(&[Some(ViaProtection::VII), Some(ViaProtection::VII), Some(ViaProtection::Ib)]);
    assert!(typed.contains("Via protection (IPC-4761)\n"), "{typed}");
    assert!(typed.contains("Type Ib, tented, both sides: 1 via\n"), "{typed}");
    assert!(typed.contains("Type VII, filled and capped: 2 vias\n"), "{typed}");
    assert!(typed.find("Type Ib").unwrap() < typed.find("Type VII").unwrap(), "{typed}");
    let plain = notes(&[None, None]);
    assert!(!plain.contains("Via protection") && !plain.contains("IPC-4761") && !plain.contains("Type Ib") && !plain.contains("Type VII"), "{plain}");
}

#[test]
fn the_readme_and_fab_drawing_name_the_impedance_profiles_tracks_use() {
    use coppercraft_geom::{mm, pt, to_mm};
    use coppercraft_model::impedance::{self, ImpedanceProfile};
    use coppercraft_model::pcb::{Board, Edge, Item, Kind, Layer};
    use coppercraft_model::rules::{Rule, RuleKind};
    let r = [pt(0, 0), pt(mm(40.0), 0), pt(mm(40.0), mm(25.0)), pt(0, mm(25.0))];
    let outline = (0..4).map(|i| Edge::Line { a: r[i], b: r[(i + 1) % 4] }).collect();
    let mut b = Board::new(Default::default(), "T");
    b.outline = outline;
    b.impedance = vec![
        ImpedanceProfile { name: "90R USB".into(), differential: true, target: 90.0, gap: Some(mm(0.15)), ..Default::default() },
        ImpedanceProfile { name: "50R".into(), target: 50.0, ..Default::default() },
        ImpedanceProfile { name: "75R spare".into(), target: 75.0, ..Default::default() },
    ];
    for name in ["90R USB", "50R"] {
        let mut rule = Rule::new(RuleKind::Width, name, 1);
        rule.set("IMPEDANCEPROFILE", name);
        b.rules.push(rule);
    }
    b.items = vec![Item { id: Default::default(), origin: None, net: None, kind: Kind::Track { layer: Layer::Copper(0), a: pt(mm(1.0), mm(1.0)), b: pt(mm(5.0), mm(1.0)), width: mm(0.3) } }.into()];
    let width = |p: &ImpedanceProfile| {
        let s = impedance::solve(&b.stack, p).into_iter().flatten().next().unwrap();
        let w = format!("{:.3}", to_mm(s.width));
        w.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    let (w90, w50) = (width(&b.impedance[0]), width(&b.impedance[1]));
    let readme = crate::fabnotes::readme(&b, &[]);
    assert!(readme.contains("CONTROLLED IMPEDANCE\n"), "{readme}");
    assert!(readme.contains(&format!("90R USB: 90 ohm differential pair on Top Layer, width {w90} mm, gap 0.15 mm, reference Bottom Layer\n")), "{readme}");
    assert!(readme.contains(&format!("50R: 50 ohm single ended on Top Layer, width {w50} mm, reference Bottom Layer\n")), "{readme}");
    assert!(!readme.contains("75R spare"), "{readme}");
    let mut plain = Board::new(Default::default(), "Plain");
    plain.outline = b.outline.clone();
    assert!(!crate::fabnotes::readme(&plain, &[]).contains("CONTROLLED IMPEDANCE"));
    let mut p = coppercraft_model::Project::new("T");
    p.boards.push(b.into());
    let fab = coppercraft_render::pdf::text(&crate::pdfs::fab_drawing(&p, 0, "2026-01-01").unwrap());
    assert!(fab.contains("Controlled impedance 90R USB") && fab.contains("Controlled impedance 50R"), "{fab}");
    assert!(!fab.contains("75R spare"), "{fab}");
}

#[test]
fn an_altium_pair_rules_own_sizes_are_in_the_readme() {
    use coppercraft_geom::{mm, pt};
    use coppercraft_model::impedance::ImpedanceProfile;
    use coppercraft_model::pcb::{Board, Item, Kind, Layer};
    use coppercraft_model::rules::{Rule, RuleKind, format_length};
    let mut b = Board::new(Default::default(), "T");
    b.impedance = vec![ImpedanceProfile { name: "90R USB".into(), differential: true, target: 90.0, gap: Some(mm(0.2)), ..Default::default() }];
    let mut r = Rule::new(RuleKind::DiffPairsRouting, "90R USB", 1);
    r.set("IMPEDANCEPROFILE", "90R USB");
    r.set("IMPEDANCEPROFILEDRIVEN", "TRUE");
    r.set("IMPEDANCEPROFILEID", "{00000000-0000-0000-0000-000000000000}");
    r.set("IMPEDANCEPROFILEVALUE", "90.000000");
    r.set("TOPLAYER_PREFWIDTH", format_length(mm(0.5)));
    r.set("MOSTFREQGAP", format_length(mm(0.1)));
    b.rules.push(r);
    b.items = vec![Item { id: Default::default(), origin: None, net: None, kind: Kind::Track { layer: Layer::Copper(0), a: pt(mm(1.0), mm(1.0)), b: pt(mm(5.0), mm(1.0)), width: mm(0.3) } }.into()];
    let readme = crate::fabnotes::readme(&b, &[]);
    assert!(readme.contains("width 0.5 mm, gap 0.1 mm"), "{readme}");
}

#[test]
fn the_readme_leaves_out_a_lower_priority_impedance_rule() {
    use coppercraft_geom::{mm, pt};
    use coppercraft_model::impedance::ImpedanceProfile;
    use coppercraft_model::pcb::{Board, Item, Kind, Layer};
    use coppercraft_model::rules::{Rule, RuleKind};
    let mut b = Board::new(Default::default(), "T");
    b.impedance = vec![
        ImpedanceProfile { name: "50R".into(), target: 50.0, ..Default::default() },
        ImpedanceProfile { name: "90R USB".into(), differential: true, target: 90.0, gap: Some(mm(0.15)), ..Default::default() },
    ];
    let mut high = Rule::new(RuleKind::Width, "50R", 1);
    high.set("IMPEDANCEPROFILE", "50R");
    let mut low = Rule::new(RuleKind::Width, "90R USB", 2);
    low.set("IMPEDANCEPROFILE", "90R USB");
    b.rules.extend([high, low]);
    b.items = vec![Item { id: Default::default(), origin: None, net: None, kind: Kind::Track { layer: Layer::Copper(0), a: pt(mm(1.0), mm(1.0)), b: pt(mm(5.0), mm(1.0)), width: mm(0.3) } }.into()];
    let readme = crate::fabnotes::readme(&b, &[]);
    assert!(readme.contains("50R: 50 ohm single ended on Top Layer"), "{readme}");
    assert!(!readme.contains("90R USB"), "{readme}");
}

#[test]
fn a_bottom_side_track_is_named_on_the_bottom_layer() {
    use coppercraft_geom::{BoardPlacement, mm, pt};
    use coppercraft_model::impedance::ImpedanceProfile;
    use coppercraft_model::pcb::{Board, Component, Footprint, Item, Kind, Layer};
    use coppercraft_model::rules::{Rule, RuleKind};
    let mut b = Board::new(Default::default(), "T");
    b.impedance = vec![ImpedanceProfile { name: "50R".into(), target: 50.0, ..Default::default() }];
    let mut r = Rule::new(RuleKind::Width, "50R bottom", 1);
    r.set("IMPEDANCEPROFILE", "50R");
    r.set_scope1("OnLayer('Bottom Layer')");
    b.rules.push(r);
    let track = Item { id: Default::default(), origin: None, net: None, kind: Kind::Track { layer: Layer::Copper(0), a: pt(mm(1.0), mm(1.0)), b: pt(mm(5.0), mm(1.0)), width: mm(0.3) } };
    b.components = vec![Component {
        id: coppercraft_model::Id(500),
        origin: None,
        designator: "U1".into(),
        placement: BoardPlacement { at: pt(0, 0), rotation: 0.0, mirror: true },
        footprint: Footprint { items: vec![track], ..Default::default() },
        params: vec![],
        unique_id: String::new(),
        locked: false,
        part: String::new(),
    }.into()];
    let readme = crate::fabnotes::readme(&b, &[]);
    assert!(readme.contains("50R: 50 ohm single ended on Bottom Layer"), "{readme}");
    assert!(!readme.contains("single ended on Top Layer"), "{readme}");
}

#[test]
fn the_readme_keeps_a_layer_scoped_rule_off_other_layers_when_nothing_is_routed() {
    use coppercraft_model::impedance::ImpedanceProfile;
    use coppercraft_model::pcb::Board;
    use coppercraft_model::rules::{Rule, RuleKind};
    let mut b = Board::new(Default::default(), "T");
    b.impedance = vec![ImpedanceProfile { name: "50R".into(), target: 50.0, ..Default::default() }];
    let mut r = Rule::new(RuleKind::Width, "50R top", 1);
    r.set("IMPEDANCEPROFILE", "50R");
    r.set_scope1("OnLayer('Top Layer')");
    b.rules.push(r);
    let readme = crate::fabnotes::readme(&b, &[]);
    assert!(readme.contains("50R: 50 ohm single ended on Top Layer"), "{readme}");
    assert!(!readme.contains("on Bottom Layer"), "{readme}");
}

#[test]
fn a_sheet_of_a_paper_size_prints_on_it_at_one_to_one() {
    let fit = |w: f32, h: f32| crate::pdfs::paper_fit(w * 72.0 / 25.4, h * 72.0 / 25.4);
    for (w, h, paper) in [
        (297.0, 210.0, (841.89, 595.28)),
        (210.0, 297.0, (595.28, 841.89)),
        (420.0, 297.0, (1190.55, 841.89)),
        (279.4, 215.9, (792.0, 612.0)),
    ] {
        assert_eq!(fit(w, h), (paper, 1.0), "{w} x {h}");
    }
    // Altium's A4 sheet style (11500 x 7600 mil) is smaller than the paper: scaled into the margin.
    let (paper, scale) = fit(292.1, 193.04);
    assert_eq!(paper, (841.89, 595.28));
    assert!((scale - 1.0006).abs() < 1e-3, "{scale}");
}

#[test]
fn only_filters_and_placeholders_fail() {
    let p = led_project();
    let root = scratch("only");
    let mut job = OutJob::default_fab(&p.name);
    let rep = run(&job, &p, 0, &root, Some("Assembly")).unwrap();
    assert_eq!(rep.outputs.len(), 3);
    assert!(!root.join("Fab").exists());
    job.containers[1].outputs.push(Output::new("ODB", Kind::OdbPlusPlus));
    assert!(matches!(run(&job, &p, 0, &root, Some("Assembly")), Err(Error::Soon(k)) if k == "odb_plus_plus"));
    assert!(matches!(run(&job, &p, 3, &root, None), Err(Error::NoBoard(3))));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn gerber_layer_filter_and_mil_units() {
    let p = led_project();
    let root = scratch("filter");
    let mut job = OutJob::new("t");
    let g = GerberSettings { layers: vec!["F_Cu".into()], ..Default::default() };
    job.containers.push(Container {
        name: "A".into(),
        folder: "a".into(),
        zip: false,
        outputs: vec![Output::new("G", Kind::Gerber(g)), Output::new("P", Kind::PickAndPlace(PnpSettings { units: Units::Mil, file: "pnp.csv".into(), ..Default::default() }))],
        extra: Default::default(),
    });
    let rep = run(&job, &p, 0, &root, None).unwrap();
    assert_eq!(rep.outputs[0].files.len(), 1);
    let pnp = std::fs::read_to_string(root.join("a/pnp.csv")).unwrap();
    assert!(pnp.contains("\"Units used: mil\"") && pnp.contains("\"Center-X(mil)\",\"Center-Y(mil)\""), "{pnp}");
    assert!(pnp.contains("\"157.4803mil\""), "{pnp}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn an_output_builds_its_own_variant_over_the_jobs() {
    let mut p = led_project();
    let d = p.boards[0].components[0].designator.clone();
    p.variants.push(serde_json::from_value(serde_json::json!({"name": "Lite", "not_fitted": [d]})).unwrap());
    coppercraft_connect::variants::load(&mut p);
    let root = scratch("outvariant");
    let mut job = OutJob::new("t");
    let pnp = |file: &str| Kind::PickAndPlace(PnpSettings { file: file.into(), ..Default::default() });
    let lite = Output { variant: Some("Lite".into()), ..Output::new("Lite", pnp("pnp-{variant}.csv")) };
    job.containers.push(Container { name: "A".into(), folder: "a".into(), zip: false, outputs: vec![Output::new("Full", pnp("full.csv")), lite], extra: Default::default() });
    // The per-output variant is saved only when set, and survives a save and load.
    let text = job.to_text();
    assert_eq!(text.matches("\"variant\"").count(), 1, "{text}");
    assert_eq!(OutJob::parse(&text).unwrap(), job);
    run(&job, &p, 0, &root, None).unwrap();
    let has = |f: &str| std::fs::read_to_string(root.join("a").join(f)).unwrap().lines().any(|l| l.split(',').next().is_some_and(|f| f.trim_matches('"') == d));
    assert!(has("full.csv") && !has("pnp-Lite.csv"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn bom_warns_about_missing_mpn() {
    let mut p = led_project();
    let root = scratch("mpn");
    for c in &mut p.boards[0].components {
        if c.designator == "C1" {
            c.params.retain(|q| q.name != "MPN");
        }
    }
    for i in &mut p.sheets[0].items {
        if let coppercraft_model::sch::Kind::Component(c) = &mut i.kind && c.designator == "C1" {
            c.params.retain(|q| q.name != "MPN");
        }
    }
    let job = OutJob::default_fab(&p.name);
    let rep = run(&job, &p, 0, &root, Some("Assembly")).unwrap();
    let warnings: Vec<&str> = rep.warnings().collect();
    assert!(warnings.iter().all(|w| !w.is_empty()), "{warnings:?}");
    assert!(warnings.iter().any(|w| *w == "no MPN: C1"), "{warnings:?}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn only_boardless_bom_uses_schematic_parts() {
    let mut project = led_project();
    let root = scratch("bom-source");
    let designator = project.sch_components().next().unwrap().1.designator.clone();
    project.boards.push(coppercraft_model::pcb::Board { name: "Empty".into(), ..Default::default() }.into());
    let mut job = OutJob::default_fab(&project.name);
    let bom = job.containers.iter_mut().flat_map(|c| &mut c.outputs)
        .find(|o| matches!(o.kind, Kind::Bom(_))).unwrap();
    bom.kind = Kind::Bom(BomSettings { format: BomFormat::Csv, ..Default::default() });
    let read_bom = |project: &coppercraft_model::Project, board| {
        let report = run(&job, project, board, &root, Some("Bill of Materials")).unwrap();
        let output = &report.outputs[0];
        std::fs::read_to_string(output.path.join(&output.files[0])).unwrap()
    };
    assert_eq!(read_bom(&project, project.boards.len() - 1).lines().count(), 1);
    project.boards.clear();
    assert!(read_bom(&project, 0).lines().skip(1).any(|line| line.contains(&designator)));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn boardless_bom_resolves_a_renamed_value_with_variant_overrides() {
    use coppercraft_model::{Param, Variant};
    use serde_json::json;

    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [0, 0], "designator": "R1", "value": "10k"})).unwrap();
    s.run("sch.parameters.rename_column", json!({"name": "Value", "to": "Nominal"})).unwrap();
    s.project.variants.push(Variant {
        name: "Alt".into(),
        overrides: vec![("R1".into(), Param { name: "Nominal".into(), value: "20k".into() })],
        ..Variant::default()
    }.into());
    coppercraft_connect::variants::load(&mut s.project);
    let settings = BomSettings { format: BomFormat::Csv, columns: vec!["Designator".into(), "Value".into()], ..Default::default() };
    for (variant, expected) in [(None, "R1,10k"), (Some("Alt"), "R1,20k")] {
        let csv = crate::outputs::bom(&s.project, None, variant, &settings, &mut vec![]).unwrap();
        let csv = std::str::from_utf8(&csv).unwrap();
        assert!(csv.lines().any(|row| row == expected), "{csv}");
    }
}

#[test]
fn a_no_bom_part_is_left_out_of_the_bom_and_stays_in_pick_and_place() {
    use coppercraft_model::sch::{Kind as Item, PartType};
    use serde_json::json;

    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    for (d, y) in [("R1", "1000mil"), ("R2", "2000mil")] {
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", y], "designator": d, "value": "10k"})).unwrap();
    }
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
    s.run("pcb.update_from_schematic", json!({})).unwrap();
    for c in &mut s.project.boards[0].components { c.params.retain(|p| p.name != "MPN") }
    for i in &mut s.project.sheets[0].items {
        if let Item::Component(c) = &mut i.kind { c.params.retain(|p| p.name != "MPN") }
    }
    let id = s.project.sheets[0].items.iter().find(|i| matches!(&i.kind, Item::Component(c) if c.designator == "R2")).unwrap().id;
    let settings = BomSettings { format: BomFormat::Csv, columns: vec!["Designator".into(), "Quantity".into()], include_not_fitted: true, ..Default::default() };
    for kind in PartType::ALL {
        s.run("sch.set_property", json!({"sheet": 0, "id": id, "name": "type", "value": kind.label()})).unwrap();
        let listed = matches!(kind, PartType::Standard | PartType::Mechanical | PartType::NetTieInBom | PartType::Jumper);
        let board = &*s.project.boards[0];
        for from in [None, Some(board)] {
            let csv = String::from_utf8(crate::outputs::bom(&s.project, from, None, &settings, &mut vec![]).unwrap()).unwrap();
            assert!(csv.contains("R1") && csv.contains("R2") == listed, "{kind:?}: {csv}");
        }
        let (_, rows) = crate::pnp_table(&s.project, board, None, &Default::default(), &mut vec![]).unwrap();
        assert_eq!(rows.len(), 2, "{kind:?}");
        assert!(crate::Rows::build(&s.project, Some(board), None).unwrap().not_fitted().is_empty(), "{kind:?}");
        // Nobody orders it, so the design check does not ask for its part number.
        let check = s.run("design.check", json!({})).unwrap();
        let mpn = check["checks"].as_array().unwrap().iter().find(|c| c["name"] == "mpn").unwrap_or_else(|| panic!("{check}")).to_string();
        assert!(mpn.contains("R1") && mpn.contains("R2") == listed, "{kind:?}: {mpn}");
    }
}

const SAMPLE: &str = "[OutputJobFile]\nVersion=1.0\nName=Board Release\n\n\
[OutputGroup1]\nName=Fabrication Outputs\nDescription=\nTargetOutputMedium=Folder Structure\n\
OutputType1=Gerber\nOutputName1=Gerber Files\nOutputDocumentPath1=Board.PcbDoc\nOutputEnabled1=1\n\
Configuration1_Name1=OutputConfigurationParameter1\nConfiguration1_Item1=Record=GerberView|Units=Imperial|Format=2:5\n\
OutputType2=NC Drill\nOutputName2=NC Drill Files\nOutputEnabled2=1\n\
OutputType3=ODB\nOutputName3=ODB++ Files\nOutputEnabled3=0\n\
OutputType4=Test Point Report\nOutputName4=Test Points\nOutputEnabled4=1\n\n\
[OutputGroup2]\nName=Assembly Outputs\n\
OutputType1=BOM_PartType\nOutputName1=Bill of Materials\nOutputEnabled1=1\nOutputVariantName1=Lite\n\
OutputType2=Pick Place\nOutputName2=Pick Place Files\nOutputEnabled2=1\nOutputVariantName2=[No Variations]\n\
OutputType3=Assembly Drawings\nOutputName3=Assembly Drawings\nOutputEnabled3=1\n\
OutputType4=ExportSTEP\nOutputName4=STEP\nOutputEnabled4=1\n\
OutputType5=PDF\nOutputName5=Schematic Prints\nOutputEnabled5=1\n\
OutputType6=IPC2581\nOutputName6=IPC\nOutputEnabled6=1\n";

#[test]
fn altium_import_maps_types() {
    let (job, warnings) = import_altium(SAMPLE);
    assert_eq!(job.name, "Board Release");
    assert_eq!(job.containers.len(), 2);
    let a = &job.containers[0];
    assert_eq!(a.name, "Fabrication Outputs");
    assert!(matches!(a.outputs[0].kind, Kind::Gerber(_)) && a.outputs[0].enabled);
    assert!(a.outputs[0].extra.contains_key("altium_config"));
    assert!(matches!(a.outputs[1].kind, Kind::NcDrill(_)));
    assert!(matches!(a.outputs[2].kind, Kind::OdbPlusPlus) && !a.outputs[2].enabled);
    assert!(matches!(&a.outputs[3].kind, Kind::Unsupported { type_name } if type_name == "Test Point Report") && !a.outputs[3].enabled);
    let b = &job.containers[1];
    let kinds: Vec<&str> = b.outputs.iter().map(|o| o.kind.id()).collect();
    assert_eq!(kinds, ["bom", "pick_and_place", "assembly_pdf", "step", "schematic_pdf", "ipc2581"]);
    assert_eq!((b.outputs[0].variant.as_deref(), b.outputs[1].variant.as_deref()), (Some("Lite"), Some("")));
    assert!(warnings.iter().any(|w| w.contains("Test Point Report")));
    // The imported job survives a save and load.
    assert_eq!(OutJob::parse(&job.to_text()).unwrap(), job);
}

#[test]
fn altium_import_reads_the_variant_an_output_group_names() {
    let bom = |n: u32, extra: &str| format!("[OutputGroup{n}]\nName=G{n}\n{extra}OutputType1=BOM_PartType\nOutputName1=Bill of Materials\n");
    let outputs = |job: &OutJob| job.containers.iter().flat_map(|c| &c.outputs).map(|o| o.variant.clone().or(job.variant.clone())).collect::<Vec<_>>();
    let some = |v: &str| Some(v.to_string());

    // Named in the only group: it is the job's.
    let (job, warnings) = import_altium(&bom(1, "VariantName=Lite\n"));
    assert_eq!((job.variant.clone(), outputs(&job)), (some("Lite"), vec![some("Lite")]));
    assert!(warnings.is_empty(), "{warnings:?}");

    // Groups that differ keep their own, and one that names none stays on the base design.
    let text = bom(1, "VariantName=Lite\n") + &bom(2, "VariantName=Full\n") + &bom(3, "VariantName=[No Variations]\n") + &bom(4, "VariantName=Lite\nOutputVariantName1=Full\n");
    let (job, warnings) = import_altium(&text);
    assert_eq!((job.variant.clone(), outputs(&job)), (None, vec![some("Lite"), some("Full"), some(""), some("Full")]));
    assert!(warnings.iter().any(|w| w.contains("different variants")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.starts_with("G4 / Bill of Materials:") && w.contains("check it")), "{warnings:?}");

    // An output set to the base design in a group that names a variant is reported.
    let text = bom(1, "VariantName=Lite\nOutputVariantName1=[No Variations]\n") + &bom(2, "VariantName=Full\n");
    let (job, warnings) = import_altium(&text);
    assert_eq!(outputs(&job), vec![some(""), some("Full")]);
    assert!(warnings.iter().any(|w| w.starts_with("G1 / Bill of Materials:") && w.contains("check it")), "{warnings:?}");

    // An output set to the base design is held there over the file's variant, and called out.
    let (job, warnings) = import_altium(&("[OutputJobFile]\nVariantName=Full\n".to_string() + &bom(1, "VariantName=Lite\nOutputVariantName1=[No Variations]\n")));
    assert_eq!((job.variant.clone(), outputs(&job)), (some("Full"), vec![some("")]));
    assert!(warnings.iter().any(|w| w.contains("builds the base design")), "{warnings:?}");
    // One that names none anywhere builds the current variant, and [No Variations] the base design.
    assert_eq!(import_altium(&bom(1, "")).0.variant, None);
    assert_eq!(import_altium(&bom(1, "VariantName=[No Variations]\n")).0.variant, some(""));
}

#[test]
fn fab_templates_parse_and_run() {
    let p = led_project();
    for (name, text, bom, pnp) in [
        ("jlc", include_str!("../../../templates/outjobs/JLCPCB.ccoutjob"), "Comment,Designator,Footprint,LCSC Part #\n", "Designator,Mid X,Mid Y,Layer,Rotation\n"),
        ("pcbway", include_str!("../../../templates/outjobs/PCBWay.ccoutjob"), "Item #,Designator,Qty,Manufacturer,Mfg Part #,Description / Value,Package/Footprint\n", "Designator,Footprint,Mid X,Mid Y,Layer,Rotation,Comment\n"),
    ] {
        let job = OutJob::parse(text).unwrap();
        assert_eq!(job.to_text(), text, "{name} is in canonical form");
        assert!(job.stop_on_validation_errors);
        let root = scratch(name);
        // The engine supplies check reports. This test exercises the assembly CSV outputs.
        let rep = run(&job, &p, 0, &root, Some("Assembly")).unwrap();
        let read = |o: &crate::OutputReport| std::fs::read_to_string(o.path.join(&o.files[0])).unwrap();
        let b = read(&rep.outputs[0]);
        let c = read(&rep.outputs[1]);
        assert!(b.starts_with(bom) && b.lines().count() == 5, "{name}: {b}");
        assert!(c.starts_with(pnp) && c.lines().count() == 5, "{name}: {c}");
        assert!(c.contains("R1,"), "{c}");
        assert!(name != "pcbway" || b.lines().nth(2).unwrap().starts_with("2,"), "Item # numbers the lines: {b}");
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// A board-only project still runs the default job: the schematic PDF warns instead of failing,
/// and no empty Documentation folder is left behind.
#[test]
fn board_only_project_skips_the_schematic_pdf() {
    let mut p = led_project();
    p.sheets.clear();
    let root = scratch("nosheets");
    let rep = run(&OutJob::default_fab(&p.name), &p, 0, &root, None).unwrap();
    let sch = rep.outputs.iter().find(|o| o.output == "Schematic").unwrap();
    assert!(sch.files.is_empty() && sch.warnings.iter().any(|w| w.contains("sch.sheet.add")), "{:?}", sch.warnings);
    assert!(!sch.path.exists(), "{}", sch.path.display());
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn ipc2581_output_writes_one_xml() {
    let p = led_project();
    let root = scratch("ipc");
    let mut job = OutJob::new("t");
    job.containers.push(Container { name: "IPC".into(), folder: "ipc".into(), zip: false, outputs: vec![Output::new("IPC-2581", Kind::Ipc2581)], extra: Default::default() });
    let rep = run(&job, &p, 0, &root, None).unwrap();
    let file = std::fs::read_dir(root.join("ipc")).unwrap().next().unwrap().unwrap().path();
    assert!(file.to_string_lossy().ends_with("-IPC-2581C.xml"), "{file:?}");
    let x = std::fs::read_to_string(file).unwrap();
    let w: Vec<&str> = rep.warnings().collect();
    assert!(w.is_empty(), "{w:?}");
    assert!(x.starts_with("<?xml") && x.trim_end().ends_with("</IPC-2581>"));
    assert_eq!(x.matches("<Component ").count(), p.boards[0].components.len());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn gerber_settings_leave_out_layers() {
    let p = led_project();
    let count = |name: &str, g: GerberSettings| {
        let root = scratch(name);
        let mut job = OutJob::new("t");
        job.containers.push(Container { name: "A".into(), folder: "a".into(), zip: false, outputs: vec![Output::new("G", Kind::Gerber(g))], extra: Default::default() });
        let files: Vec<String> = run(&job, &p, 0, &root, None).unwrap().outputs[0].files.clone();
        let _ = std::fs::remove_dir_all(&root);
        files
    };
    let all = count("all", GerberSettings::default());
    let less = count("less", GerberSettings { exclude: vec!["F_Paste".into(), "B_Paste".into()], ..Default::default() });
    assert_eq!(less.len() + 2, all.len());
    assert!(!less.iter().any(|f| f.contains("Paste")) && all.iter().any(|f| f.ends_with("F_Paste.gbr")));
    // No mechanical layers asked for: none of their files.
    let none = count("nomech", GerberSettings { mechanical: Some(vec![]), ..Default::default() });
    assert!(!none.iter().any(|f| f.contains("Mechanical_") || f.contains("V_Score")));
}

/// A hierarchical schematic prints top sheet first, then the sheets below it in reading order,
/// each on its paper with its template and "Sheet N of M" counting pages, even a sheet saved
/// without a paper size.
#[test]
fn hierarchical_schematic_pdf_numbers_sheets_in_hierarchy_order() {
    use serde_json::json;
    let mut s = coppercraft_engine::session();
    s.run("project.new", json!({"name": "H"})).unwrap();
    for name in ["Power", "Top", "Mcu"] {
        s.run("sch.sheet.add", json!({"name": name, "template": "CopperCraft"})).unwrap();
    }
    s.run("sch.place.sheet_symbol", json!({"sheet": 1, "at": ["2000mil", "6000mil"], "child_sheet": "Mcu"})).unwrap();
    s.run("sch.place.sheet_symbol", json!({"sheet": 1, "at": ["2000mil", "3000mil"], "child_sheet": "Power"})).unwrap();
    let mut p = s.project;
    assert_eq!(coppercraft_model::frame::sheet_order(&p), vec![1, 2, 0]);
    assert_eq!(coppercraft_model::frame::Fields::of(&p, 0).get("SheetNumber"), Some("3"));
    assert_eq!(coppercraft_model::frame::Fields::of(&p, 1).get("SheetNumber"), Some("1"));
    p.sheets[0].size = coppercraft_model::geom::Point::default();
    let pdf = coppercraft_render::pdf::text(&crate::pdfs::schematic(&p, "2026-12-21").unwrap());
    let pages: Vec<&str> = pdf.split("endstream").filter(|c| c.contains(" / 3)")).collect();
    assert_eq!(pages.len(), 3);
    for (k, name) in ["Top", "Mcu", "Power"].iter().enumerate() {
        let page = pages[k];
        assert!(page.contains(&format!("{} / 3)", k + 1)) && page.contains(&format!("({name})")), "page {} is not {name}", k + 1);
        assert!(page.contains("(DRAWN BY)") && page.contains("(REVISION)"), "page {} lacks the sheet template", k + 1);
    }
    // Bookmarks follow the hierarchy (Mcu and Power sit under Top), and each sheet symbol is a link
    // to its sheet.
    assert!(pdf.contains("/PageMode /UseOutlines"));
    let title = |t: &str| pdf.find(&format!("/Title ({t})")).unwrap_or_else(|| panic!("no bookmark {t}"));
    assert!(title("Top") < title("Mcu") && title("Mcu") < title("Power"));
    assert!(pdf.contains("/Title (Top) /Parent") && pdf.contains("/Count 2"), "Top holds both child sheets");
    assert_eq!(pdf.matches("/Subtype /Link").count(), 2, "{pdf}");

    // Sibling sheets can have independent ports with the same name. Off-sheet connectors
    // join across the hierarchy even when no component pin is attached to that connection.
    // The symbols have no entries, which Automatic scope would read as Flat.
    s.project = p;
    s.project.params.push(coppercraft_model::Param { name: coppercraft_connect::SCOPE_PARAM.into(), value: "Hierarchical".into() });
    for sheet in [0, 2] {
        s.run("sch.place.port", json!({"sheet":sheet, "name":"RESET", "at":["500mil","500mil"]})).unwrap();
        s.run("sch.place.port", json!({"sheet":sheet, "name":"SYNC", "io":"off_sheet", "vertical":true, "at":["900mil","500mil"]})).unwrap();
    }
    let pdf = coppercraft_render::pdf::text(&crate::pdfs::schematic(&s.project, "2026-12-21").unwrap());
    assert_eq!(pdf.matches("/Subtype /Link").count(), 4, "expected two sheet links and two SYNC links");

    // Attach pins so SYNC gets both port navigation and a net hover trigger.
    for (sheet, designator) in [(0, "R1"), (2, "R2")] {
        s.run("sch.place.part", json!({"sheet":sheet, "part":"RES-0603", "at":["1100mil","500mil"], "designator":designator})).unwrap();
    }
    let settings = SchematicPdfSettings { include_hover_notes: true, ..Default::default() };
    let pdf = coppercraft_render::pdf::text(&crate::pdfs::schematic_with_settings(&s.project, "2026-12-21", settings).unwrap());
    let annotations = |subtype: &str| -> Vec<[f32; 4]> {
        pdf.lines().filter(|line| line.contains(subtype)).map(|line| {
            let bounds = line.split_once("/Rect [").unwrap().1.split_once(']').unwrap().0;
            let values: Vec<f32> = bounds.split_whitespace().map(|point| point.parse().unwrap()).collect();
            values.try_into().unwrap()
        }).collect()
    };
    let links = annotations("/Subtype /Link");
    let named_notes = annotations("/T (Net SYNC)");
    assert_eq!(links.len(), 4);
    assert_eq!(named_notes.len(), 4);
    // Each of the last two links is a SYNC port on its own page. The accompanying
    // port and pin hover regions must both leave the link clickable.
    for (link, notes) in links[2..].iter().zip(named_notes.chunks_exact(2)) {
        for note in notes {
            assert!(link[2] < note[0] || note[2] < link[0] || link[3] < note[1] || note[3] < link[1]);
        }
    }
}

#[test]
fn netlist_formats_list_every_part_and_net() {
    let p = led_project();
    // The logo is only a print: it has no pins to list.
    let parts: Vec<String> = p.sch_components().map(|(_, k)| k.designator.clone()).filter(|d| d != "LOGO1").collect();
    assert!(!parts.is_empty());
    for f in NetlistFormat::ALL {
        let mut w = vec![];
        let s = outputs::netlist(&p, &NetlistSettings { format: f, ..Default::default() }, &mut w);
        for d in &parts {
            assert!(s.contains(d.as_str()), "{f:?} lacks {d}");
        }
    }
    let mut w = vec![];
    let protel = outputs::netlist(&p, &NetlistSettings { format: NetlistFormat::Protel2, ..Default::default() }, &mut w);
    assert!(protel.starts_with("[\n") && protel.contains("\n]\n(\n") && protel.trim_end().ends_with(')'), "{protel}");
    let kicad = outputs::netlist(&p, &NetlistSettings { format: NetlistFormat::KiCad, ..Default::default() }, &mut w);
    assert!(kicad.starts_with("(export (version D)") && kicad.contains("(node (ref \""), "{kicad}");
    assert!(outputs::netlist(&p, &NetlistSettings { format: NetlistFormat::Pads, ..Default::default() }, &mut w).starts_with("*PADS-PCB*\n*PART*\n"));
    assert!(outputs::netlist(&p, &NetlistSettings { format: NetlistFormat::Telesis, ..Default::default() }, &mut w).contains("$NETS\n"));
    let mut by_ext = NetlistFormat::ALL.map(|f| f.extension());
    by_ext.sort_unstable();
    assert_eq!(by_ext, ["NET", "asc", "net", "tel", "txt"]);
}

/// PADS and Telesis end the designator at the dot, so R1.1.2 would be read as pin "1.2" of R1.
#[test]
fn pads_and_telesis_netlists_write_channel_parts_without_a_dot() {
    let mut p = led_project();
    let mut names = p.sheets.iter_mut().flat_map(|s| &mut s.items).filter_map(|i| if let coppercraft_model::sch::Kind::Component(c) = &mut i.kind { Some(&mut c.designator) } else { None });
    // R1_1 is taken by another part, so channel R1.1 needs a different name.
    *names.next().unwrap() = "R1.1".into();
    *names.next().unwrap() = "R1_1".into();
    for f in [NetlistFormat::Pads, NetlistFormat::Telesis] {
        let mut w = vec![];
        let s = outputs::netlist(&p, &NetlistSettings { format: f, ..Default::default() }, &mut w);
        assert!(!s.contains("R1.1."), "{s}");
        // Each has its own row and its own pins.
        for d in ["R1_1", "R1_1_"] {
            assert!(s.lines().any(|l| l.starts_with(&format!("{d} ")) || l.ends_with(&format!("; {d}"))), "no part {d} in {s}");
            assert!(s.contains(&format!("{d}.1")), "no pin of {d} in {s}");
        }
        assert!(w.iter().any(|w| w.contains("R1.1 is R1_1_")), "{w:?}");
    }
    let mut w = vec![];
    let s = outputs::netlist(&p, &NetlistSettings { format: NetlistFormat::KiCad, ..Default::default() }, &mut w);
    assert!(s.contains("(node (ref \"R1.1\")") && w.iter().all(|w| !w.contains("R1.1 is")), "{s}");
}

/// A project with no board yet still gets its bill of materials and netlist from the schematic,
/// and its board outputs say they need a board instead of failing the run.
#[test]
fn a_project_without_a_board_makes_its_schematic_outputs() {
    let mut p = led_project();
    // The logo is not something to buy.
    let parts = p.sch_components().filter(|(_, k)| k.designator != "LOGO1").count();
    p.boards.clear();
    let root = scratch("noboard");
    let mut job = OutJob::new("t");
    job.containers.push(Container {
        name: "A".into(),
        folder: "a".into(),
        zip: false,
        outputs: vec![Output::new("BOM", Kind::Bom(BomSettings { group: false, ..Default::default() })), Output::new("Nets", Kind::Netlist(NetlistSettings { format: NetlistFormat::KiCad, ..Default::default() })), Output::new("G", Kind::Gerber(GerberSettings::default()))],
        extra: Default::default(),
    });
    let rep = run(&job, &p, 0, &root, None).unwrap();
    let bom = rep.outputs.iter().find(|o| o.output == "BOM").unwrap();
    let text = std::fs::read_to_string(bom.path.join(&bom.files[0])).unwrap();
    assert_eq!(text.lines().count(), parts + 1, "{text}");
    assert!(rep.outputs.iter().find(|o| o.output == "Nets").unwrap().files[0].ends_with(".net"));
    let g = rep.outputs.iter().find(|o| o.output == "G").unwrap();
    assert!(g.files.is_empty() && g.warnings.iter().any(|w| w.contains("needs a board")), "{g:?}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn schematic_pdf_carries_component_and_net_hover_notes() {
    let mut project = led_project();
    for item in &mut project.sheets[0].items {
        if let coppercraft_model::sch::Kind::Component(c) = &mut item.kind {
            c.params.push(coppercraft_model::Param { name: "_DesignatorOffset".into(), value: "0,635000".into() });
        }
    }
    let default_pdf = coppercraft_render::pdf::text(&crate::pdfs::schematic(&project, "2026-12-21").unwrap());
    assert!(!default_pdf.contains("/Subtype /Square"));
    assert!(default_pdf.contains(r"/Title (Components \(") && default_pdf.contains(r"/Title (Nets \("));

    let settings = SchematicPdfSettings { include_hover_notes: true, ..Default::default() };
    let pdf = coppercraft_render::pdf::text(&crate::pdfs::schematic_with_settings(&project, "2026-12-21", settings).unwrap());
    assert!(pdf.contains("/Subtype /Square"), "no hover notes");
    assert!(pdf.contains("Footprint: ") || pdf.contains("Library reference: "), "component notes lack the library data");
    assert!(!pdf.contains("_DesignatorOffset"), "CopperCraft's own parameters are not for the reader");
    assert!(pdf.contains("/T (Net "), "no net notes");
    // Notes must not draw: no border, no colour, no appearance stream.
    assert!(pdf.contains("/C [] /BS << /W 0 >>") && !pdf.contains("/AP"), "a note would change the rendered page");
    // The bookmark tree has Components and Nets under each sheet.
    assert!(pdf.contains(r"/Title (Components \(") && pdf.contains(r"/Title (Nets \("));
}

#[test]
fn hover_notes_on_a_repeated_sheet_name_the_net_of_every_channel() {
    use serde_json::json;
    let mut s = coppercraft_engine::session();
    for (id, p) in [
        ("sch.sheet.add", json!({"name": "Main"})),
        ("sch.sheet.add", json!({"name": "Channel"})),
        ("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["2000mil", "2000mil"], "designator": "R1"})),
        ("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["3000mil", "2000mil"], "designator": "R2"})),
        ("sch.place.wire", json!({"sheet": 1, "points": [["2200mil", "2000mil"], ["2800mil", "2000mil"]]})),
        ("sch.place.net_label", json!({"sheet": 1, "at": ["2500mil", "2000mil"], "text": "MID"})),
        ("sch.place.power_port", json!({"sheet": 1, "at": ["3200mil", "2000mil"], "net": "GND"})),
        ("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", "5000mil"], "name": "Repeat(Ch, 1, 2)", "file": "Channel", "entries": []})),
        // Automatic would join the labels of all channels, as the symbol has no entries.
        ("sch.set_net_scope", json!({"scope": "Hierarchical"})),
    ] {
        s.run(id, p).unwrap();
    }
    let settings = SchematicPdfSettings { include_hover_notes: true, ..Default::default() };
    let pdf = coppercraft_render::pdf::text(&crate::pdfs::schematic_with_settings(&s.project, "2026-12-25", settings).unwrap());
    let count = |t: &str| pdf.matches(t).count();
    // The wire, the label and a pin of R1 and of R2, each with one note for both channels.
    assert_eq!((count("/T (Nets MID.1, MID.2)"), count("/T (Net MID.")), (4, 0));
    assert!(pdf.contains("MID.1: R1.1-2, R2.1-1") && pdf.contains("MID.2: R1.2-2, R2.2-1"));
    // A net that all channels share is named once: the pin of R2 and the port.
    assert_eq!(count("/T (Net GND)"), 2);
    // Both are among the bookmarks.
    assert!(pdf.contains("/Title (MID.1)") && pdf.contains("/Title (MID.2)"));
}

#[test]
fn legacy_schematic_output_loads_with_hover_notes_disabled() {
    let source = r#"{
        "format": "ccoutjob 1", "name": "Legacy job",
        "containers": [{
            "name": "Documentation", "folder": "Docs",
            "outputs": [{"name": "Schematic", "kind": "schematic_pdf"}]
        }]
    }"#;
    let job = OutJob::parse(source).unwrap();
    let output = &job.containers[0].outputs[0];
    assert_eq!(output.kind, Kind::SchematicPdf(Some(SchematicPdfSettings::default())));
    assert_eq!(serde_json::to_value(&output.kind).unwrap()["settings"]["include_hover_notes"], false);
    assert!(!job.to_text().contains("\"settings\""));

    let mut enabled = job;
    enabled.containers[0].outputs[0].kind = Kind::SchematicPdf(Some(SchematicPdfSettings { include_hover_notes: true, ..Default::default() }));
    let text = enabled.to_text();
    assert!(text.contains("\"include_hover_notes\": true"));
    assert_eq!(OutJob::parse(&text).unwrap(), enabled);
}

#[test]
fn schematic_pdf_uses_the_face_recorded_on_text() {
    let mut session = coppercraft_engine::session();
    session.run("sch.sheet.add", serde_json::json!({"name": "Named faces"})).unwrap();
    session.run("sch.place.text", serde_json::json!({
        "sheet": 0, "at": ["1000mil", "2000mil"], "text": "Measured 10 kΩ\nAt 25°C",
        "font": "Liberation Serif", "bold": true, "italic": true
    })).unwrap();
    let bytes = crate::pdfs::schematic(&session.project, "2026-12-21").unwrap();
    let pdf = coppercraft_render::pdf::text(&bytes);
    assert!(pdf.contains("/LiberationSerif-BoldItalic"));
    assert!(pdf.contains("(Measured 10 kΩ) Tj"));
    assert!(pdf.contains("(At 25°C) Tj"));
}

#[test]
fn the_schematic_pdf_follows_its_job_options_and_variant() {
    use crate::ColourSet;
    let mut p = led_project();
    let d = p.sch_components().next().unwrap().1.designator.clone();
    p.variants.push(serde_json::from_value(serde_json::json!({"name": "Lite", "not_fitted": [d]})).unwrap());
    coppercraft_connect::variants::load(&mut p);
    let text = |settings, variant| coppercraft_render::pdf::text(&crate::pdfs::schematic_variant(&p, "2026-12-21", settings, variant).unwrap());
    let base = text(SchematicPdfSettings::default(), None);
    assert!(base.contains("/Type /OCG /Name (Components)") && base.contains("/Type /OCG /Name (Wires)"), "layers");
    assert!(!base.contains("/Name (Not fitted)"));
    assert!(text(SchematicPdfSettings::default(), Some("Lite")).contains("/Type /OCG /Name (Not fitted)"), "the variant crosses out {d}");
    assert!(crate::pdfs::schematic_variant(&p, "2026-12-21", Default::default(), Some("Nope")).is_err());
    // An empty name is the base design even when a variant is active.
    let mut active = p.clone();
    active.variants[0].active = true;
    let on = |v| coppercraft_render::pdf::text(&crate::pdfs::schematic_variant(&active, "2026-12-21", Default::default(), v).unwrap());
    assert!(!on(Some("")).contains("/Name (Not fitted)"));
    assert!(on(None).contains("/Name (Not fitted)"));
    assert!(base.contains("/Outlines"));
    assert!(!text(SchematicPdfSettings { include_bookmarks: false, ..Default::default() }, None).contains("/Outlines"));
    // Mono and grey pages hold no coloured fills or strokes.
    for colour_set in [ColourSet::Gray, ColourSet::Mono] {
        let t = text(SchematicPdfSettings { colour_set, ..Default::default() }, None);
        for line in t.lines().filter(|l| l.ends_with(" rg") || l.contains(" RG ") || l.contains(" rg ")) {
            let nums: Vec<f32> = line.split_whitespace().filter_map(|w| w.parse().ok()).take(3).collect();
            if let [r, g, b] = nums[..] {
                assert!(r == g && g == b, "{colour_set:?} wrote a colour: {line}");
            }
        }
    }
}

#[test]
fn schematic_pdf_page_setup_sets_paper_orientation_margins_and_colour() {
    use crate::{ColourSet, Orientation, Paper, ScaleMode};
    let project = led_project();
    let boxes = |s: SchematicPdfSettings| -> Vec<Vec<f32>> {
        let pdf = coppercraft_render::pdf::text(&crate::pdfs::schematic_with_settings(&project, "2026-12-21", s).unwrap());
        pdf.lines().filter_map(|l| l.split_once("/MediaBox [")).map(|(_, r)| r.split_once(']').unwrap().0.split_whitespace().map(|v| v.parse().unwrap()).collect()).collect()
    };
    let a4 = boxes(SchematicPdfSettings { paper: Paper::A4, orientation: Orientation::Portrait, margin_mm: 10.0, ..Default::default() });
    assert!(!a4.is_empty());
    for b in &a4 {
        assert!((b[2] - 595.28).abs() < 1.0 && (b[3] - 841.89).abs() < 1.0, "A4 portrait, got {b:?}");
    }
    let wide = boxes(SchematicPdfSettings { paper: Paper::A3, orientation: Orientation::Landscape, scale_mode: ScaleMode::Percent, scale_percent: 50.0, ..Default::default() });
    assert!(wide.iter().all(|b| b[2] > b[3] && (b[2] - 1190.55).abs() < 1.0), "{wide:?}");
    // Colour sets rewrite fills and strokes; the default leaves them.
    let streams = |c: ColourSet| coppercraft_render::pdf::text(&crate::pdfs::schematic_with_settings(&project, "2026-12-21", SchematicPdfSettings { colour_set: c, ..Default::default() }).unwrap());
    let (colour, mono) = (streams(ColourSet::Colour), streams(ColourSet::Mono));
    assert_ne!(colour, mono);
}

#[test]
fn the_bom_writes_tab_separated_text_and_html() {
    use serde_json::json;
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [0, 0], "designator": "R1", "value": "10k"})).unwrap();
    for (format, needle) in [(BomFormat::Tsv, "R1\t10k"), (BomFormat::Html, "<td>R1</td><td>10k</td>")] {
        let settings = BomSettings { format, columns: vec!["Designator".into(), "Value".into()], ..Default::default() };
        let bytes = crate::outputs::bom(&s.project, None, None, &settings, &mut vec![]).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains(needle), "{text}");
    }
}

fn ipc(p: &coppercraft_model::Project) -> (String, Vec<String>) {
    let mut warnings = vec![];
    let x = crate::ipc2581::write(p, 0, None, "2026-12-23T00:00:00", &mut warnings).unwrap();
    (x, warnings)
}

fn add<T: From<coppercraft_model::pcb::Item>>(items: &mut Vec<T>, kind: coppercraft_model::pcb::Kind) {
    items.push(coppercraft_model::pcb::Item { id: coppercraft_model::Id(u64::MAX - items.len() as u64), origin: None, net: None, kind }.into());
}

/// A cutout held by a footprint is cut from the board on the fabrication and assembly drawings,
/// as one drawn on the board is.
#[test]
fn a_footprint_cutout_is_drawn_on_the_fab_and_assembly_pdfs() {
    use coppercraft_geom::{Polygon, mm, pt};
    use coppercraft_model::pcb::{Edge, Kind, Layer, RegionKind};
    let plain = led_project();
    let local = vec![pt(mm(-0.2), mm(-0.2)), pt(mm(0.2), mm(-0.2)), pt(mm(0.2), mm(0.2)), pt(mm(-0.2), mm(0.2))];
    let xf = plain.boards[0].components[0].placement.xf();
    let placed: Vec<_> = local.iter().map(|q| xf.apply(*q)).collect();
    let mut in_part = plain.clone();
    add(&mut in_part.boards[0].components[0].footprint.items, Kind::Region { layer: Layer::MultiLayer, polygon: Polygon::new(local), kind: RegionKind::BoardCutout });
    let mut on_board = plain.clone();
    on_board.boards[0].cutouts.push((0..4).map(|i| Edge::Line { a: placed[i], b: placed[(i + 1) % 4] }).collect());
    let fab = |p: &coppercraft_model::Project| crate::pdfs::fab_drawing(p, 0, "2026-12-23").unwrap();
    let assembly = |p: &coppercraft_model::Project| crate::pdfs::assembly(p, 0, None, "2026-12-23", &mut vec![]).unwrap();
    let strokes = |pdf: &[u8]| coppercraft_render::pdf::text(pdf).matches(" S Q\n").count();
    for (name, draw) in [("fab drawing", &fab as &dyn Fn(&coppercraft_model::Project) -> Vec<u8>), ("assembly drawing", &assembly)] {
        let (none, part, board) = (strokes(&draw(&plain)), strokes(&draw(&in_part)), strokes(&draw(&on_board)));
        assert!(part > none, "{name}: the footprint's cutout is not drawn ({part} strokes, {none} without it)");
        assert_eq!(part, board, "{name}: drawn as a cutout on the board is");
    }
}

#[test]
fn ipc2581_has_cutouts_drawn_as_regions() {
    use coppercraft_geom::{Polygon, mm, pt};
    use coppercraft_model::pcb::{Kind, Layer, RegionKind};
    let mut p = led_project();
    let cutout = || Kind::Region { layer: Layer::MultiLayer, polygon: Polygon::new(vec![pt(mm(1.0), mm(1.0)), pt(mm(2.0), mm(1.0)), pt(mm(2.0), mm(2.0))]), kind: RegionKind::BoardCutout };
    assert_eq!(ipc(&p).0.matches("<Cutout>").count(), 0);
    let b = &mut *p.boards[0];
    add(&mut b.items, cutout());
    add(&mut b.components[0].footprint.items, cutout());
    let (x, warnings) = ipc(&p);
    assert_eq!(x.matches("<Cutout>").count(), 2, "{warnings:?}");
}

#[test]
fn a_dnp_part_is_not_fitted_in_ipc2581_step_and_assembly_pdf() {
    let mut dnp = led_project();
    let b = &mut *dnp.boards[0];
    let d1 = b.components.iter_mut().find(|c| c.designator == "D1").unwrap();
    d1.params.push(coppercraft_model::Param { name: "DNP".into(), value: "yes".into() });
    let x = ipc(&dnp).0;
    let r = x.split("<RefDes ").find(|t| t.starts_with("name=\"D1\"")).unwrap();
    assert!(r.contains("populate=\"false\""), "{r:.200}");
    let step = crate::step::write(&dnp, 0, None, "x", &mut vec![]).unwrap();
    assert!(!step.contains("'D1'"));
    // The assembly drawing draws it as a variant that leaves it off does.
    let mut lite = led_project();
    lite.variants.push(serde_json::from_value(serde_json::json!({"name": "Lite", "not_fitted": ["D1"]})).unwrap());
    coppercraft_connect::variants::load(&mut lite);
    let pdf = |p: &coppercraft_model::Project, v| coppercraft_render::pdf::text(&crate::pdfs::assembly(p, 0, v, "2026-12-23", &mut vec![]).unwrap());
    assert!(pdf(&dnp, None) == pdf(&lite, Some("Lite")));
}

#[test]
fn a_no_bom_part_stays_on_the_ipc2581_board_but_not_in_its_bom() {
    use coppercraft_model::sch::{Kind, PartType};
    let mut p = led_project();
    let d1 = p.sheets.iter_mut().flat_map(|s| &mut s.items).find_map(|i| match &mut i.kind { Kind::Component(c) if c.designator == "D1" => Some(c), _ => None }).unwrap();
    d1.attrs.kind = PartType::StandardNoBom;
    let (with, without) = (ipc(&led_project()).0, ipc(&p).0);
    let count = |x: &str, s: &str| x.matches(s).count();
    assert_eq!((count(&with, "<RefDes name=\"D1\""), count(&without, "<RefDes name=\"D1\"")), (1, 0));
    assert_eq!(count(&with, "<RefDes "), count(&without, "<RefDes ") + 1);
    assert_eq!(count(&with, "<Component "), count(&without, "<Component "));
    assert!(without.contains("refDes=\"D1\""));
}

#[test]
fn the_schematic_pdf_shows_the_values_and_alternates_of_the_variant() {
    let mut p = led_project();
    let set = |name: &str, value: &str| ("R1".to_string(), coppercraft_model::Param { name: name.into(), value: value.into() });
    let variant = |name: &str, overrides| coppercraft_model::Variant { name: name.into(), overrides, ..Default::default() }.into();
    p.variants = vec![variant("Lite", vec![set("Value", "4k7")]), variant("Other", vec![set("LibReference", "RES-ALT"), set("Value", "9k1")]), variant("Order", vec![set("MPN", "INVENTED-1")])];
    coppercraft_connect::variants::load(&mut p);
    let text = |v| coppercraft_render::pdf::text(&crate::pdfs::schematic_variant(&p, "2026-12-24", Default::default(), Some(v)).unwrap());
    let marked = |t: &str| t.contains("/Type /OCG /Name (Variant)");
    let (base, lite, other) = (text(""), text("Lite"), text("Other"));
    assert!(!base.contains("(4k7) Tj") && !marked(&base));
    assert!(lite.contains("(4k7) Tj") && marked(&lite) && !lite.contains("(alternate) Tj"));
    assert!(other.contains("(9k1) Tj") && other.contains("(alternate) Tj"));
    assert!(!marked(&text("Order")), "nothing that is drawn changed");
}

#[test]
fn ipc2581_of_a_v_scored_panel_says_to_send_the_score_gerber() {
    use coppercraft_geom::{mm, pt};
    use coppercraft_model::pcb::{Kind, Layer};
    let mut p = led_project();
    assert!(!ipc(&p).1.iter().any(|w| w.contains("V-score")));
    let b = &mut *p.boards[0];
    add(&mut b.items, Kind::Track { layer: Layer::VSCORE, a: pt(0, 0), b: pt(mm(10.0), 0), width: mm(0.1) });
    let w = ipc(&p).1;
    assert!(w.iter().any(|w| w.contains("V-score") && w.contains("V_Score.gbr")), "{w:?}");
}

#[test]
fn the_schematic_pdf_crosses_out_dnp_parts_and_names_the_channel_of_a_repeated_one() {
    let mut s = coppercraft_engine::session();
    for (id, p) in [
        ("sch.sheet.add", serde_json::json!({"name": "Main"})),
        ("sch.sheet.add", serde_json::json!({"name": "Channel"})),
        ("sch.place.part", serde_json::json!({"sheet": 1, "part": "RES-0603", "at": [0, 0], "designator": "R1"})),
        ("sch.place.sheet_symbol", serde_json::json!({"sheet": 0, "at": ["4000mil", "5000mil"], "name": "Repeat(Ch, 1, 2)", "file": "Channel", "entries": []})),
        ("pcb.board.add", serde_json::json!({"name": "B"})),
        ("pcb.update_from_schematic", serde_json::json!({"board": 0})),
    ] {
        s.run(id, p).unwrap();
    }
    let mut p = s.project;
    let pdf = |p: &coppercraft_model::Project| coppercraft_render::pdf::text(&crate::pdfs::schematic_variant(p, "2026-12-23", Default::default(), None).unwrap());
    let crossed = |t: &str| t.contains("1.000 0.000 0.000 RG");
    assert!(!crossed(&pdf(&p)));
    let dnp = || coppercraft_model::Param { name: "DNP".into(), value: "yes".into() };
    // One channel left off: the one drawing stands for both, so it is named, not crossed out.
    let b = &mut *p.boards[0];
    b.components.iter_mut().find(|c| c.designator == "R1.2").unwrap().params.push(dnp());
    let t = pdf(&p);
    assert!(t.contains("not fitted: R1.2") && !crossed(&t));
    // Both left off: crossed out.
    let b = &mut *p.boards[0];
    b.components.iter_mut().find(|c| c.designator == "R1.1").unwrap().params.push(dnp());
    let t = pdf(&p);
    assert!(crossed(&t) && !t.contains("not fitted: "));
    // A variant entry from before the sheet was repeated counts for both, with no board yet.
    p.boards.clear();
    assert!(!crossed(&pdf(&p)));
    p.variants.push(coppercraft_model::Variant { name: "Lite".into(), not_fitted: vec!["R1".into()], active: true, ..Default::default() }.into());
    coppercraft_connect::variants::load(&mut p);
    let t = pdf(&p);
    assert!(crossed(&t) && !t.contains("not fitted: "));
}

#[test]
fn a_bom_without_a_board_gives_an_alternate_part_only_its_own_order_numbers() {
    use serde_json::json;
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [0, 0], "designator": "R1", "value": "10k"})).unwrap();
    s.run("sch.set_param", json!({"designator": "R1", "name": "MPN", "value": "OWN-1"})).unwrap();
    s.run("sch.set_param", json!({"designator": "R1", "name": "LCSC", "value": "C98220"})).unwrap();
    s.run("project.variant.add", json!({"name": "Lite"})).unwrap();
    s.run("project.variant.alternate", json!({"variant": "Lite", "designator": "R1", "part": "CAP-0603"})).unwrap();
    let set = BomSettings { columns: ["Designator", "Value", "MPN", "LCSC"].map(String::from).to_vec(), ..BomSettings::default() };
    let bom = |v| String::from_utf8(crate::outputs::bom(&s.project, None, v, &set, &mut vec![]).unwrap()).unwrap();
    assert!(bom(None).contains("R1,10k,OWN-1,C98220"), "{}", bom(None));
    assert!(bom(Some("Lite")).contains("R1,100n,,"), "{}", bom(Some("Lite")));
    // A Comment the variant changes on the part itself is its value.
    s.run("project.variant.alternate", json!({"variant": "Lite", "designator": "R1", "part": ""})).unwrap();
    s.run("project.variant.set_param", json!({"variant": "Lite", "designator": "R1", "name": "Comment", "value": "4k7"})).unwrap();
    let lite = String::from_utf8(crate::outputs::bom(&s.project, None, Some("Lite"), &set, &mut vec![]).unwrap()).unwrap();
    assert!(lite.contains("R1,4k7,OWN-1,C98220"), "{lite}");
}

/// With and without a board: no Value shows the Comment, `=Name` followed. With no Comment
/// either, or one that leads nowhere, the board's BOM is blank (and warns) and the other names the library part.
#[test]
fn a_part_with_only_a_comment_shows_it_with_and_without_a_board() {
    use serde_json::json;
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    for (i, d) in ["R1", "R2", "R3", "R4"].iter().enumerate() {
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{i}000mil"), 0], "designator": d, "value": "1k"})).unwrap();
        s.run("sch.set_param", json!({"designator": d, "name": "MPN", "value": "OWN"})).unwrap();
    }
    for i in &mut s.project.sheets[0].items {
        if let coppercraft_model::sch::Kind::Component(c) = &mut i.kind {
            c.params.retain(|p| !["Value", "Comment"].contains(&p.name.as_str()));
            let comment = match c.designator.as_str() { "R1" => "10k", "R2" => "=MPN", "R3" => "=Value", _ => continue };
            c.params.push(coppercraft_model::Param { name: "Comment".into(), value: comment.into() });
        }
    }
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.update_from_schematic", json!({})).unwrap();
    let set = BomSettings { columns: ["Designator", "Value"].map(String::from).to_vec(), group: false, ..BomSettings::default() };
    let bom = |board| {
        let mut warnings = vec![];
        (String::from_utf8(crate::outputs::bom(&s.project, board, None, &set, &mut warnings).unwrap()).unwrap(), warnings)
    };
    let lib = s.project.sch_components().next().unwrap().1.lib_ref.clone();
    assert_eq!(bom(None).0, format!("Designator,Value\nR1,10k\nR2,OWN\nR3,{lib}\nR4,{lib}\n"));
    let (text, warnings) = bom(Some(&*s.project.boards[0]));
    assert_eq!(text, "Designator,Value\nR1,10k\nR2,OWN\nR3,\nR4,\n");
    assert!(warnings.iter().any(|w| w.starts_with("no Comment for R3; R4:")), "{warnings:?}");
}

#[test]
fn each_board_of_a_project_gets_its_own_output_folders() {
    let mut p = led_project();
    let mut job = OutJob::new("t");
    job.containers.push(Container { name: "A".into(), folder: "Fab/{project}".into(), zip: false, outputs: vec![Output::new("Notes", Kind::FabNotes(Default::default()))], extra: Default::default() });
    let dir = scratch("board-folders");
    let folder = |p: &coppercraft_model::Project, i| run(&job, p, i, &dir, None).unwrap().outputs[0].path.strip_prefix(&dir).unwrap().to_string_lossy().into_owned();
    let alone = folder(&p, 0);
    let mut second = (*p.boards[0]).clone();
    second.name = "Second".into();
    p.boards.push(second.into());
    let (a, b) = (folder(&p, 0), folder(&p, 1));
    assert_eq!(a, format!("{alone}-LED_Board"));
    assert_eq!(b, format!("{alone}-Second"));
    p.boards[1].name = p.boards[0].name.clone();
    assert_ne!(folder(&p, 0), folder(&p, 1));
}

#[test]
fn gerber_settings_keep_absolute_through_a_save() {
    let g = GerberSettings { absolute: true, ..Default::default() };
    let text = serde_json::to_string(&g).unwrap();
    assert!(serde_json::from_str::<GerberSettings>(&text).unwrap().absolute, "{text}");
    // The default (the user origin) writes nothing, so older jobs read back unchanged.
    let text = serde_json::to_string(&GerberSettings::default()).unwrap();
    assert!(!text.contains("absolute") && !serde_json::from_str::<GerberSettings>(&text).unwrap().absolute);
}

#[test]
fn pick_and_place_is_measured_from_the_user_origin_like_the_gerbers() {
    let mut p = led_project();
    let s = PnpSettings::default();
    let x = |p: &coppercraft_model::Project| {
        let (head, rows) = crate::outputs::pnp_table(p, &p.boards[0], None, &s, &mut vec![]).unwrap();
        let i = head.iter().position(|h| h.to_ascii_lowercase().contains('x')).expect("an X column");
        rows[0][i].trim_end_matches(char::is_alphabetic).parse::<f64>().unwrap()
    };
    let before = x(&p);
    p.boards[0].options.get_or_insert_with(Default::default).origin = coppercraft_model::geom::Point { x: 5_000_000, y: 2_000_000 };
    assert!((before - x(&p) - 5.0).abs() < 1e-6, "{before} {}", x(&p));
}

/// One job's Gerbers and pick and place file share an origin: absolute Gerbers take the pick and
/// place file with them, and a job that cannot agree says so.
#[test]
fn pick_and_place_follows_the_jobs_gerbers_to_absolute_zero() {
    let mut p = led_project();
    let root = scratch("pnporigin");
    // The first part's X column, and the pick and place output's warnings about origins.
    let mut go = |origin: i64, gerbers: &[bool], own: bool| {
        p.boards[0].options.get_or_insert_with(Default::default).origin = coppercraft_model::geom::Point { x: origin, y: 0 };
        let mut outputs: Vec<Output> = gerbers.iter().enumerate().map(|(i, &absolute)| Output::new(&format!("G{i}"), Kind::Gerber(GerberSettings { absolute, stem: format!("g{i}"), ..Default::default() }))).collect();
        outputs.push(Output::new("P", Kind::PickAndPlace(PnpSettings { columns: vec!["X".into()], file: "pnp.csv".into(), absolute: own, ..Default::default() })));
        let mut job = OutJob::new("t");
        job.containers.push(Container { name: "A".into(), folder: "a".into(), zip: false, outputs, extra: Default::default() });
        // Running the one output alone gives the same file.
        run(&job, &p, 0, &root, Some("P")).unwrap();
        let alone = std::fs::read_to_string(root.join("a/pnp.csv")).unwrap();
        let rep = run(&job, &p, 0, &root, None).unwrap();
        let text = std::fs::read_to_string(root.join("a/pnp.csv")).unwrap();
        assert_eq!(alone, text);
        let warned: Vec<String> = rep.outputs.last().unwrap().warnings.iter().filter(|w| w.contains("origin")).cloned().collect();
        (text.lines().nth(1).unwrap().parse::<f64>().unwrap(), warned)
    };
    let zero = go(0, &[false], false).0;
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let five = 5_000_000;
    let (x, warned) = go(five, &[false], false);
    assert!(near(x, zero - 5.0) && warned.is_empty(), "{x} {warned:?}");
    let (x, warned) = go(five, &[true], false);
    assert!(near(x, zero) && warned.is_empty(), "absolute Gerbers: {x}, not {zero} {warned:?}");
    let (x, warned) = go(five, &[], true);
    assert!(near(x, zero) && warned.is_empty(), "{x} {warned:?}");
    for (gerbers, own) in [(&[true, false][..], false), (&[false][..], true)] {
        let (_, warned) = go(five, gerbers, own);
        assert!(warned.len() == 1 && warned[0].contains("(5.000, 0.000) mm") && warned[0].contains("absolute"), "{warned:?}");
        assert!(go(0, gerbers, own).1.is_empty(), "the two origins are the same point");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// Runs `outputs` (container, name, kind) for the LED board into folders `a`, `b`, ... and gives the folder.
fn run_outputs(name: &str, containers: Vec<Vec<(&str, Kind)>>, only: Option<&str>) -> Result<(std::path::PathBuf, Report)> {
    run_outputs_of(&led_project(), name, containers, only)
}

fn run_outputs_of(project: &coppercraft_model::Project, name: &str, containers: Vec<Vec<(&str, Kind)>>, only: Option<&str>) -> Result<(std::path::PathBuf, Report)> {
    let root = scratch(name);
    let mut job = OutJob::new("t");
    for (folder, outputs) in ["a", "b"].iter().zip(containers) {
        job.containers.push(Container { name: folder.to_string(), folder: folder.to_string(), zip: false, outputs: outputs.into_iter().map(|(n, k)| Output::new(n, k)).collect(), extra: Default::default() });
    }
    let report = run(&job, project, 0, &root, only)?;
    Ok((root, report))
}

/// The Gerber job file and the readme list the files the job's Gerber and drill outputs write, and
/// no layer that was left out (#690).
#[test]
fn the_job_file_and_readme_list_only_the_layers_written() {
    let g = |stem: &str, layers: &[&str], exclude: &[&str]| GerberSettings { stem: stem.into(), layers: layers.iter().map(|l| l.to_string()).collect(), exclude: exclude.iter().map(|l| l.to_string()).collect(), ..Default::default() };
    let rest = || vec![("Job", Kind::GerberJob(GerberSettings::default())), ("Notes", Kind::FabNotes(Default::default()))];
    let cases = [
        ("some", vec![("G", Kind::Gerber(g("", &["F_Cu", "Edge_Cuts"], &[]))), ("D", Kind::NcDrill(GerberSettings::default()))]),
        ("without", vec![("G", Kind::Gerber(g("", &[], &["F_Paste", "B_Paste"]))), ("D", Kind::NcDrill(GerberSettings::default()))]),
        ("two", vec![("G", Kind::Gerber(g("cu", &["F_Cu", "B_Cu"], &[]))), ("H", Kind::Gerber(g("edge", &["Edge_Cuts"], &[]))), ("D", Kind::NcDrill(g("holes", &[], &[])))]),
        ("no drill", vec![("G", Kind::Gerber(GerberSettings::default()))]),
    ];
    for (name, outputs) in cases {
        let mut listed = vec![];
        // Making one output alone lists the same files.
        for only in [Some("Notes"), Some("Job"), None] {
            let (root, report) = run_outputs("listed", vec![outputs.iter().cloned().chain(rest()).collect()], only).unwrap();
            let text = |o: &OutputReport| std::fs::read_to_string(root.join("a").join(&o.files[0])).unwrap();
            let mut written: Vec<String> = report.outputs.iter().flat_map(|o| o.files.clone()).collect();
            written.sort();
            for o in &report.outputs {
                let mut names: Vec<String> = match o.output.as_str() {
                    "Job" => {
                        let v: serde_json::Value = serde_json::from_str(&text(o)).unwrap();
                        v["FilesAttributes"].as_array().unwrap().iter().map(|f| f["Path"].as_str().unwrap().to_string()).chain(o.files.clone()).chain(["readme.txt".into()]).collect()
                    }
                    "Notes" => text(o).split("\nFILES\n").nth(1).unwrap().lines().map(|l| l.split_whitespace().next().unwrap().to_string()).collect(),
                    _ => continue,
                };
                names.sort();
                listed.push(names);
            }
            if only.is_none() {
                for names in &listed {
                    assert_eq!(names, &written, "{name}");
                }
                let notes = text(report.outputs.last().unwrap());
                assert!(notes.contains("DRILL TABLE\nSize (mm)  Shape  Plated  Count") && notes.contains("Round"), "{name}: the drill table is for the whole board\n{notes}");
            }
            let _ = std::fs::remove_dir_all(&root);
        }
        assert_eq!(listed.len(), 4);
    }
}

/// The IPC-2581 file has the mask and paste openings the job's Gerbers have (#690), also from a
/// container of its own. They count for the pads no rule of the board speaks for, as in the Gerbers.
#[test]
fn ipc2581_follows_the_mask_and_paste_of_the_jobs_gerbers() {
    let undated = |x: &str| x.lines().filter(|l| !l.contains("HistoryRecord") && !l.contains("datetime=")).collect::<Vec<_>>().join("\n");
    let ruled = led_project();
    let mut bare = ruled.clone();
    bare.boards[0].rules.retain(|r| !matches!(r.kind(), coppercraft_model::pcb::RuleKind::SolderMaskExpansion | coppercraft_model::pcb::RuleKind::PasteMaskExpansion));
    assert!(bare.boards[0].rules.len() < ruled.boards[0].rules.len());
    let make_of = |project: &coppercraft_model::Project, mask_expansion_mm: f64, paste_expansion_mm: f64, other: Option<f64>| {
        let g = |mask_expansion_mm| Kind::Gerber(GerberSettings { mask_expansion_mm, paste_expansion_mm, ..Default::default() });
        let gerbers = [("G", g(mask_expansion_mm))].into_iter().chain(other.map(|m| ("H", g(m)))).collect();
        let (root, report) = run_outputs_of(project, "ipcmask", vec![gerbers, vec![("I", Kind::Ipc2581)]], Some("I")).unwrap();
        let x = std::fs::read_to_string(root.join("b").join(&report.outputs[0].files[0])).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        (undated(&x), report.outputs[0].warnings.clone())
    };
    let make = |mask, paste, other| make_of(&bare, mask, paste, other);
    assert_eq!(make_of(&ruled, 0.3, -0.1, None).0, undated(&ipc(&ruled).0), "the board's rules come first");
    let (plain, wide, paste) = (make(0.05, 0.0, None), make(0.3, 0.0, None), make(0.05, -0.1, None));
    assert_eq!(plain.0, undated(&ipc(&bare).0));
    assert_ne!(wide.0, plain.0, "the 0.3 mm mask setting is not in the file");
    assert_ne!(paste.0, plain.0, "the paste setting is not in the file");
    assert!(wide.1.is_empty(), "{:?}", wide.1);
    let two = make(0.3, 0.0, Some(0.1));
    assert_eq!(two.0, wide.0);
    assert!(two.1.len() == 1 && two.1[0].contains('G') && two.1[0].contains('H'), "{:?}", two.1);
}

/// A layer name no Gerber has is refused before anything is written, and one this board does not
/// plot is said (#690).
#[test]
fn an_unknown_gerber_layer_is_refused_with_the_names() {
    let g = |layers: &[&str], exclude: &[&str]| vec![vec![("G", Kind::Gerber(GerberSettings { layers: layers.iter().map(|l| l.to_string()).collect(), exclude: exclude.iter().map(|l| l.to_string()).collect(), ..Default::default() }))]];
    let refused_root = scratch("unknown");
    for (layers, exclude, bad) in [(&["F_Cu", "Top Layer"][..], &[][..], "Top Layer"), (&[], &["F_Pastes"], "F_Pastes"), (&["In0_Cu"], &[], "In0_Cu"), (&["Mechanical_9"], &[], "Mechanical_9")] {
        let err = run_outputs("unknown", g(layers, exclude), None).unwrap_err().to_string();
        assert!(err.contains(bad) && err.contains("Edge_Cuts") && err.contains("V_Score"), "{err}");
        assert!(!refused_root.join("a").exists(), "{bad}");
    }
    let (root, report) = run_outputs("unknown", g(&["f_cu", "In1_Cu"], &["Mechanical_1"]), None).unwrap();
    let o = &report.outputs[0];
    assert!(o.files.len() == 1 && o.files[0].ends_with("-F_Cu.gbr"), "{:?}", o.files);
    assert!(o.warnings.len() == 1 && o.warnings[0].contains("In1_Cu"), "{:?}", o.warnings);
    let _ = std::fs::remove_dir_all(&root);
}

/// An arc whose ends are the same point would be read as a full circle.
#[test]
fn ipc2581_draws_an_arc_too_short_to_have_two_ends_as_a_dot() {
    use coppercraft_geom::{Arc, mm, pt};
    use coppercraft_model::pcb::{Kind, Layer};
    let arcs = |sweep| {
        let mut p = led_project();
        add(&mut p.boards[0].items, Kind::Arc { layer: Layer::Copper(0), arc: Arc { centre: pt(mm(5.0), mm(5.0)), radius: mm(5.0), start: 0.0, sweep }, width: mm(0.25) });
        let x = ipc(&p).0;
        (x.matches("<Arc ").count(), x.contains("startX=\"10.0\" startY=\"5.0\" endX=\"10.0\" endY=\"5.0\""))
    };
    let none = ipc(&led_project()).0.matches("<Arc ").count();
    assert_eq!((arcs(0.000_002), arcs(90.0).0), ((none, true), none + 1));
}
