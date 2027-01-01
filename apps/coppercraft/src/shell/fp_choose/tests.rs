use super::*;
use coppercraft_engine::commands::footprint::Alone;
use coppercraft_model::Id;
use coppercraft_model::geom::pt;
use coppercraft_parts::{Part, cclib};
use egui::{Event, Rect, Shape, vec2};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const MM: i64 = 1_000_000;

/// An invented footprint: two columns of `n` pads, `long` mm long.
fn land(name: &str, n: usize, long: f64) -> pcb::Footprint {
    let pad = |i: usize| pcb::Pad {
        name: (i + 1).to_string(), at: pt(if i < n / 2 { -3 * MM } else { 3 * MM }, -((i % n.div_ceil(2)) as i64) * MM), angle: 0.0, layer: pcb::Layer::Copper(0), shape: pcb::PadShape::Rect,
        size: pt((long * 1e6) as i64, MM / 2), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None,
    };
    let items = (0..n).map(|i| pcb::Item { id: Id(i as u64 + 1), origin: None, net: None, kind: pcb::Kind::Pad(pad(i)) }).collect();
    pcb::Footprint { name: name.into(), description: "Invented".into(), items, bodies: vec![] }
}

fn part(id: &str, footprint: pcb::Footprint, pins: usize) -> Part {
    let mut p = coppercraft_parts::starter().iter().find(|p| p.id == "RES-0603").unwrap().clone();
    let pin = p.symbol.pins[0].clone();
    p.symbol.pins = (1..=pins).map(|n| coppercraft_model::sch::Pin { number: n.to_string(), ..pin.clone() }).collect();
    (p.id, p.mpn, p.footprint, p.verified) = (id.into(), String::new(), footprint, None);
    p
}

/// A saved project: AMP and REG link to DUAL-8 there, NEW to nothing. The library `team` has
/// another DUAL-8, with shorter pads, that TEAM-AMP links to.
struct Bench { s: Shell, ctx: egui::Context, dir: PathBuf }

impl Drop for Bench {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
}

impl Bench {
    fn new(name: &str) -> Bench {
        let dir = std::env::temp_dir().join(format!("coppercraft-fpchoose-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        cclib::write(&dir.join("t.cclib"), &[part("AMP", land("DUAL-8", 8, 2.0), 8), part("REG", land("DUAL-8", 8, 2.0), 8), part("NEW", Default::default(), 8)], &[land("DUAL-8-WIDE", 8, 3.0)]).unwrap();
        cclib::write(&dir.join("team.cclib"), &[part("TEAM-AMP", land("DUAL-8", 8, 1.5), 8)], &[]).unwrap();
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        let mut run = |id: &str, v: Value| s.session.run(id, v).unwrap();
        run("sch.sheet.add", json!({"name": "Main"}));
        run("project.save", json!({"path": dir.join("t.ccprj")}));
        run("library.add", json!({"path": dir.join("team.cclib")}));
        run("sch.place.part", json!({"sheet": 0, "part": "AMP", "at": [0, 0], "designator": "U1"}));
        Bench { s, ctx, dir }
    }

    fn lib(&self) -> cclib::Contents {
        cclib::read(&self.dir.join("t.cclib")).unwrap()
    }

    /// One frame of the window, and the words on it.
    fn frame(&mut self, events: Vec<Event>) -> Vec<String> {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1500.0, 950.0))), focused: true, events, ..Default::default() };
        let mut out = self.ctx.clone().run_ui(input, |ui| self.s.footprint_window(ui.ctx()));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|x| if let Shape::Text(t) = &x.shape { Some(t.galley.job.text.clone()) } else { None }).collect()
    }

    /// Frames until the search has answered, and the words on the last.
    fn settle(&mut self) -> Vec<String> {
        let began = Instant::now();
        loop {
            let texts = self.frame(vec![]);
            if self.s.align.footprint.as_ref().is_none_or(|c| c.job.is_none()) { return texts }
            assert!(began.elapsed() < Duration::from_secs(30), "the search never ends");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn open(&mut self, target: Target) -> Vec<String> {
        self.s.choose_footprint(target);
        self.settle();
        self.settle()
    }

    fn window(&self) -> &Chooser {
        self.s.align.footprint.as_ref().expect("the window is open")
    }

    /// The rows listed, as NAME@LIBRARY.
    fn rows(&self) -> Vec<String> {
        let c = self.window();
        c.found.shown.iter().map(|&i| &c.list.as_ref().unwrap().rows[i as usize]).map(|r| format!("{}@{}", r.name, r.library)).collect()
    }

    fn pick(&mut self, row: &str) -> Vec<String> {
        assert!(self.s.footprint_dev(&format!("fpc:sel={row}")));
        self.settle()
    }

    /// Press the main button.
    fn ok(&mut self) {
        assert!(self.s.footprint_dev("fpc:ok"));
        self.frame(vec![]);
    }
}

fn says(texts: &[String], what: &str) {
    assert!(texts.iter().any(|t| t.contains(what)), "no {what:?} in {texts:?}");
}

fn new() -> Target {
    Target::Part("NEW".into())
}

#[test]
fn the_list_starts_with_what_fits_and_two_of_one_name_are_two_rows() {
    let mut b = Bench::new("rows");
    let texts = b.open(new());
    assert_eq!(b.window().only(), Only::Fits);
    let rows = b.rows();
    assert!(rows.contains(&"DUAL-8@Project".into()) && rows.contains(&"DUAL-8@team".into()), "{rows:?}");
    let two_pad = coppercraft_parts::starter().iter().find(|p| p.id == "RES-0603").unwrap().footprint.name.clone();
    assert!(!rows.iter().any(|r| r.starts_with(&format!("{two_pad}@"))), "a two-pad footprint has no place there: {rows:?}");
    let c = b.window();
    let list = c.list.as_ref().unwrap();
    assert!(!c.found.shown.is_empty() && c.found.shown.iter().all(|&i| { let r = &list.rows[i as usize]; r.fits && r.pads >= 8 }), "only footprints that fit are listed: {rows:?}");
    says(&texts, "for NEW, 8 pins");
    let texts = b.pick("DUAL-8@Project");
    says(&texts, "All 8 pins have a pad, and every pad has a pin.");
    says(&texts, "Two footprints are called DUAL-8. This one has longer pads.");
    says(&texts, "Also used by AMP and REG.");
    says(&texts, "8.00 mm");
    says(&texts, "The part will link to it. Nothing is copied.");
    // Every library is searched, by name and by the parts that use it.
    b.s.align.footprint.as_mut().unwrap().search = "reg".into();
    b.settle();
    assert_eq!(b.rows()[0], "DUAL-8@Project");
    // All: those that fit still come first.
    b.s.align.footprint.as_mut().unwrap().only = Some(Only::All);
    b.s.align.footprint.as_mut().unwrap().search.clear();
    b.settle();
    let c = b.window();
    let fits: Vec<bool> = c.found.shown.iter().map(|&i| c.list.as_ref().unwrap().rows[i as usize].fits).collect();
    assert!(fits.is_sorted_by(|a, b| a >= b) && fits.contains(&false));
}

#[test]
fn choosing_links_the_part_and_copies_nothing() {
    let mut b = Bench::new("link");
    b.open(new());
    b.pick("DUAL-8@Project");
    b.ok();
    assert!(b.s.align.footprint.is_none(), "it closes");
    let lib = b.lib();
    assert_eq!(lib.parts.iter().filter(|p| p.footprint == land("DUAL-8", 8, 2.0)).count(), 3);
    assert_eq!(lib.footprints.len(), 1);
    // The window opens again at what the part has.
    b.open(new());
    assert_eq!(b.window().detail.as_ref().map(|d| (d.footprint.name.as_str(), d.library.as_str())), Some(("DUAL-8", "Project")));
}

#[test]
fn a_built_in_footprint_is_copied_into_the_project_library() {
    let mut b = Bench::new("builtin");
    b.open(Target::Component("U1".into()));
    let mut builtin = b.rows().into_iter().filter(|r| r.ends_with("@Built-in"));
    let (first, second) = (builtin.next().unwrap(), builtin.next().unwrap());
    let name = |row: &str| row.split('@').next().unwrap().to_string();
    b.pick(&first);
    b.ok();
    b.s.session.run("project.save", json!({})).unwrap();
    assert!(b.s.session.project.sch_components().any(|(_, c)| c.designator == "U1" && c.footprints[0] == name(&first)));
    assert!(b.lib().all_footprints().any(|f| f.name == name(&first)), "a placed component's, with the project");
    b.open(new());
    says(&b.pick(&second), "A copy goes into the part's library");
    b.ok();
    assert_eq!(b.lib().parts.iter().find(|p| p.id == "NEW").unwrap().footprint.name, name(&second));
}

#[test]
fn one_that_would_replace_another_of_its_name_cannot_be_linked() {
    let mut b = Bench::new("clash");
    for target in [new(), Target::Component("U1".into())] {
        b.open(target);
        let texts = b.pick("DUAL-8@team");
        says(&texts, "This one has shorter pads.");
        says(&texts, "library has another DUAL-8.");
        b.ok();
        assert!(!b.window().action().1);
    }
    assert!(b.lib().parts.iter().find(|p| p.id == "NEW").unwrap().symbol_only());
}

#[test]
fn how_two_footprints_differ() {
    let a = land("X", 8, 2.0);
    let differs = |b: &pcb::Footprint| land::differs(&a, b);
    assert_eq!(differs(&a), None);
    assert_eq!(differs(&land("X", 8, 1.0)).as_deref(), Some("longer pads"));
    assert_eq!(differs(&land("X", 8, 3.0)).as_deref(), Some("shorter pads"));
    assert_eq!(differs(&land("X", 6, 2.0)).as_deref(), Some("2 more pads"));
    let edited = |f: &dyn Fn(&mut pcb::Pad)| {
        let mut b = a.clone();
        for i in &mut b.items { if let pcb::Kind::Pad(p) = &mut i.kind { f(p) } }
        b
    };
    assert_eq!(differs(&edited(&|p| p.at.x += p.at.x / 10)).as_deref(), Some("pads closer together"));
    assert_eq!(differs(&edited(&|p| { p.size.x += MM; p.at.x += p.at.x / 10 })).as_deref(), Some("shorter pads, closer together"));
    assert_eq!(differs(&edited(&|p| p.name.push('A'))).as_deref(), Some("other pad numbers"));
    // Moved as a whole: the same pads.
    assert_eq!(differs(&edited(&|p| p.at.x += MM)), None);
}

/// 15,000 invented footprints: a third linked to by parts, the rest in a library with none.
/// Prints how long opening takes and the longest frame while typing. Only release numbers mean
/// much, and a busy machine is slow at times, so the limits here are loose.
#[test]
fn fifteen_thousand_footprints_do_not_hold_up_the_window() {
    let mut b = Bench::new("many");
    let packages = ["QFN", "SOIC", "TSSOP", "DFN", "BGA", "CONN", "SOT", "LQFP"];
    let name = |i: usize| format!("{}-{}_{}x{}mm_V{i}", packages[i % 8], 2 + i % 63, 1 + i % 13, 1 + i % 17);
    for i in 0..5_000 {
        b.s.session.library.parts.push(part(&format!("PART-{i}"), land(&name(i), 2 + i % 63, 1.0 + (i % 5) as f64 / 10.0), 2));
    }
    b.s.session.footprints.extend((5_000..15_000).map(|i| Alone::new("team", Some(b.dir.join("team.cclib")), land(&name(i), 2 + i % 63, 1.0))));

    let began = Instant::now();
    b.s.choose_footprint(new());
    b.frame(vec![]);
    let first = began.elapsed();
    b.settle();
    let open = began.elapsed();
    assert!(b.window().found.all > 15_000);

    let (mut longest, mut answers) = (Duration::ZERO, Duration::ZERO);
    for key in "soic-8 v1".chars() {
        let typed = Instant::now();
        b.frame(vec![Event::Text(key.into())]);
        longest = longest.max(typed.elapsed());
        while b.window().job.is_some() || b.window().found.answers("", Only::Fits) {
            let began = Instant::now();
            b.frame(vec![]);
            longest = longest.max(began.elapsed());
        }
        answers = answers.max(typed.elapsed());
    }
    assert_eq!(b.window().search, "soic-8 v1");
    assert!(!b.rows().is_empty() && b.rows().iter().all(|r| r.to_lowercase().contains("soic")));
    println!("15,000 footprints: first frame {first:.1?}, listed {open:.1?}; typing: longest frame {longest:.1?}, slowest answer {answers:.1?}");
    let limit = Duration::from_millis(if cfg!(debug_assertions) { 3_000 } else { 200 });
    assert!(open < limit && longest < limit, "open {open:?}, frame {longest:?}");
}

#[test]
fn none_of_these_opens_a_new_footprint_and_no_part_changes() {
    let mut b = Bench::new("make");
    for sizes in [false, true] {
        b.s.pn.pe.wizard = None;
        b.s.make_footprint(&new(), sizes);
        assert!(b.s.session.editing.iter().any(|p| coppercraft_engine::commands::footprint::is_footprint(&p.id)), "a footprint of its own is open");
        assert_eq!(b.s.pn.pe.wizard.is_some(), sizes);
    }
    assert!(b.lib().parts.iter().find(|p| p.id == "NEW").unwrap().symbol_only());
}
