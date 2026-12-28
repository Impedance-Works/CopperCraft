//! Length tuning patterns of a KiCad board. The board is made here, in KiCad's words.

mod common;

use common::temp_dir;
use coppercraft_kicad::project::{Imported, import_project};
use coppercraft_model::geom::{Coord, Point, mm};
use coppercraft_model::pcb::{Board, Kind};
use coppercraft_model::tuning::{Tuning, TuningCorners, TuningSize, ends};
use serde_json::json;

const WIDTH: f64 = 0.2;
/// From leg to leg, and the radius of the corners: 80 percent of the most there is room for.
const LEG: f64 = 1.0;
const RADIUS: f64 = 0.4;

type P = (f64, f64);

/// The board's text, and the number of the last uuid.
struct Draw(String, u32);

impl Draw {
    fn uuid(&mut self) -> String {
        self.1 += 1;
        format!("00000000-0000-4000-8000-{:012}", self.1)
    }

    fn track(&mut self, net: &str, a: P, b: P) -> String {
        let u = self.uuid();
        self.0 += &format!("(segment (start {} {}) (end {} {}) (width {WIDTH}) (layer \"F.Cu\") (net \"{net}\") (uuid \"{u}\"))\n", a.0, a.1, b.0, b.1);
        u
    }

    /// A line through `points` with round corners; the uuids of its copper.
    fn path(&mut self, net: &str, points: &[P]) -> Vec<String> {
        let (mut out, mut at) = (vec![], points[0]);
        let way = |a: P, b: P| {
            let l = (b.0 - a.0).hypot(b.1 - a.1);
            ((b.0 - a.0) / l, (b.1 - a.1) / l)
        };
        for w in points.windows(3) {
            let (i, o, c) = (way(w[0], w[1]), way(w[1], w[2]), w[1]);
            let (a, b) = ((c.0 - i.0 * RADIUS, c.1 - i.1 * RADIUS), (c.0 + o.0 * RADIUS, c.1 + o.1 * RADIUS));
            let k = RADIUS * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
            let mid = (c.0 + (o.0 - i.0) * k, c.1 + (o.1 - i.1) * k);
            out.push(self.track(net, at, a));
            let u = self.uuid();
            self.0 += &format!("(arc (start {} {}) (mid {} {}) (end {} {}) (width {WIDTH}) (layer \"F.Cu\") (net \"{net}\") (uuid \"{u}\"))\n", a.0, a.1, mid.0, mid.1, b.0, b.1);
            out.push(u);
            at = b;
        }
        out.push(self.track(net, at, *points.last().unwrap()));
        out
    }

    /// Two bumps `height` high on the line from (10, `y`) to (20, `y`), each leg `inset` nearer
    /// to the other, with plain track to 5 and 25.
    fn bumps(&mut self, net: &str, y: f64, height: f64, inset: f64) -> Vec<String> {
        self.track(net, (5.0, y), (10.0, y));
        self.track(net, (20.0, y), (25.0, y));
        let mut points = vec![(10.0, y)];
        for x in [12.0, 12.0 + 2.0 * LEG] {
            let (a, b) = (x + inset, x + LEG - inset);
            points.extend([(a, y), (a, y - height), (b, y - height), (b, y)]);
        }
        points.push((20.0, y));
        self.path(net, &points)
    }

    fn pattern(&mut self, mode: &str, lines: &[f64], members: &[String], more: &str) {
        let u = self.uuid();
        let line = |y: &f64| format!("(pts (xy 10 {y}) (xy 20 {y}))");
        let coupled = lines.get(1).map_or(String::new(), |y| format!("(base_line_coupled {})", line(y)));
        let members: String = members.iter().map(|m| format!(" \"{m}\"")).collect();
        self.0 += &format!(
            "(generated (uuid \"{u}\") (type tuning_pattern) (name \"Bumps\") (layer \"F.Cu\") (base_line {}) {coupled} (corner_radius_percent 80) (origin (xy 10 {y})) (end (xy 20 {y})) (min_spacing {LEG}) (rounded yes) (tuning_mode {mode}) {more} (members{members}))\n",
            line(&lines[0]), y = lines[0],
        );
    }

    fn import(self, test: &str) -> Imported {
        let dir = temp_dir(test);
        let file = dir.join("bumps.kicad_pcb");
        let edge = "(gr_rect (start 0 0) (end 40 40) (stroke (width 0.05) (type solid)) (fill no) (layer \"Edge.Cuts\") (uuid \"00000000-0000-4000-9000-000000000001\"))";
        std::fs::write(&file, format!("(kicad_pcb (version 20260206) (generator \"pcbnew\") (generator_version \"10.0\") (general (thickness 1.6)) (paper \"A4\") (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n{edge}\n{})\n", self.0)).unwrap();
        let read = import_project(&file).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        read
    }
}

const SINGLE: &str = "(max_amplitude 2) (single_sided no) (target_length 31) (target_length_min 30.9) (target_length_max 31.2) (last_status too_short)";

fn single() -> Draw {
    let mut d = Draw(String::new(), 0);
    let m = d.bumps("CLK", 10.0, 2.0, 0.0);
    d.pattern("single", &[10.0], &m, SINGLE);
    d
}

fn left_plain(r: &Imported) -> usize {
    r.warnings.iter().filter(|w| w.contains("a tuning pattern is plain tracks here")).count()
}

/// The copper of the board, whichever way each piece was drawn.
fn copper(b: &Board) -> Vec<String> {
    let mut v: Vec<String> = b.items.iter().filter(|i| ends(&i.kind).is_some()).map(|i| format!("{:?} {:?}", i.net, i.kind)).collect();
    v.sort();
    v
}

/// Each lane's copper runs from one end of its straight run to the other.
fn whole(b: &Board, t: &Tuning) {
    for l in &t.lanes {
        let at: Vec<_> = l.members.iter().map(|id| ends(&b.items.iter().find(|i| i.id == *id).unwrap().kind).unwrap()).collect();
        let near = |e: &(Point, Point), p| e.0.distance(p) < 1000.0 || e.1.distance(p) < 1000.0;
        assert!(near(&at[0], l.base[0].a) && near(at.last().unwrap(), l.base.last().unwrap().b));
        assert!(at.windows(2).all(|w| near(&w[1], w[0].0) || near(&w[1], w[0].1)));
    }
}

#[test]
fn a_single_pattern_is_read_with_its_settings() {
    let r = single().import("tuning-single");
    let b = &r.project.boards[0];
    assert_eq!((b.tunings.len(), left_plain(&r)), (1, 0), "{:?}", r.warnings);
    let (t, s) = (&b.tunings[0], &b.tunings[0].settings);
    assert_eq!((t.lanes.len(), t.lanes[0].members.len(), t.lanes[0].base.len()), (1, 17, 1));
    assert_eq!((s.size, s.corners, s.miter, s.single_side), (TuningSize::Manual, TuningCorners::MiteredArcs, 40.0, false));
    assert_eq!((s.amplitude, s.space), (mm(2.0), mm(LEG - WIDTH)));
    assert_eq!((s.target, s.tolerance), (Some(mm(31.0)), mm(0.1)));
    whole(b, t);

    // A target it is said to have reached, but the whole net is longer: it is for a part of it.
    let mut d = single();
    d.0 = d.0.replace("(target_length 31)", "(target_length 20)").replace("too_short", "tuned");
    let r = d.import("tuning-part");
    let b = &r.project.boards[0];
    let t = &b.tunings[0];
    assert_eq!(t.settings.target, Some(coppercraft_drc::net_length(b, b.lane_on(&t.lanes[0]).unwrap().0.unwrap())));
}

#[test]
fn a_pair_is_one_pattern_and_skew_bumps_are_on_one_net() {
    let mut d = Draw(String::new(), 0);
    // The nets of the pair are 0.4 mm apart; the upper one is on the inside of each bump.
    let mut m = d.bumps("D+", 20.0, 2.2, 0.2);
    m.extend(d.bumps("D-", 20.4, 2.2, -0.2));
    d.pattern("diff_pair", &[20.0, 20.4], &m, "(max_amplitude 2) (single_sided yes) (target_length 1000000) (last_status tuned)");
    let m = d.bumps("E+", 30.0, 1.5, 0.0);
    d.track("E-", (5.0, 30.4), (25.0, 30.4));
    d.pattern("diff_pair_skew", &[30.0, 30.4], &m, "(max_amplitude 2) (single_sided no) (target_length 1000000) (target_skew 0) (last_status tuned)");
    let r = d.import("tuning-pair");
    let b = &r.project.boards[0];
    assert_eq!((b.tunings.len(), left_plain(&r)), (2, 0), "{:?}", r.warnings);
    let (pair, skew) = (&b.tunings[0], &b.tunings[1]);
    assert_eq!((pair.lanes.len(), skew.lanes.len()), (2, 1));
    assert_eq!((pair.settings.amplitude, pair.settings.space), (mm(2.2), mm(LEG - WIDTH - 0.4)));
    assert_eq!((skew.settings.amplitude, skew.settings.single_side), (mm(2.0), true));
    for t in [pair, skew] {
        whole(b, t);
        // It reached its target, so that is the length it has.
        let longest = t.lanes.iter().map(|l| coppercraft_drc::net_length(b, b.lane_on(l).unwrap().0.unwrap())).max();
        assert_eq!(t.settings.target, longest);
    }
}

/// KiCad joins the end of a pattern to the straight track after it.
#[test]
fn the_last_track_may_go_on_past_the_pattern() {
    let mut d = single();
    let far = "00000000-0000-4000-8000-000000000002";
    let at = d.0.lines().position(|l| l.contains(far)).unwrap();
    let mut lines: Vec<String> = d.0.lines().map(Into::into).collect();
    lines.remove(at);
    d.0 = lines.join("\n").replace("(end 20 10) (width", "(end 25 10) (width");
    let r = d.import("tuning-on");
    let b = &r.project.boards[0];
    assert_eq!((b.tunings.len(), left_plain(&r)), (1, 0), "{:?}", r.warnings);
    let l = &b.tunings[0].lanes[0];
    assert_eq!((l.members.len(), l.base.len(), l.base[0].a.x.min(l.base[0].b.x), l.base[0].a.x.max(l.base[0].b.x)), (17, 1, mm(10.0), mm(25.0)));
    whole(b, &b.tunings[0]);
}

/// What the file says and the copper does not bear out, or says in unknown words, is not used.
#[test]
fn a_pattern_that_does_not_fit_its_tracks_stays_plain_tracks() {
    let plain = |test: &str, change: &dyn Fn(String) -> String| {
        let mut d = single();
        d.0 = change(d.0);
        let r = d.import(&format!("tuning-plain-{test}"));
        let b = &r.project.boards[0];
        assert_eq!((b.tunings.len(), left_plain(&r)), (0, 1), "{test}: {:?}", r.warnings);
        assert_eq!(b.items.iter().filter(|i| ends(&i.kind).is_some()).count(), 19, "{test}");
    };
    let last = "00000000-0000-4000-8000-000000000019";
    plain("gone", &|t| t.replace(&format!("\"{last}\"))\n(generated"), "\"00000000-0000-4000-8000-000000000099\"))\n(generated"));
    plain("moved", &|t| t.replace("(base_line (pts (xy 10 10) (xy 20 10)))", "(base_line (pts (xy 10 10.5) (xy 20 10.5)))"));
    plain("higher", &|t| t.replace("(max_amplitude 2)", "(max_amplitude 1.5)"));
    plain("mode", &|t| t.replace("(tuning_mode single)", "(tuning_mode spiral)"));
    plain("nets", &|t| t.replace("(tuning_mode single)", "(tuning_mode diff_pair)"));
    plain("spacing", &|t| t.replace("(min_spacing 1)", "(min_spacing 0.1)"));
    plain("apart", &|t| t.replace("(start 5 10) (end 10 10)", "(start 5 10) (end 9 10)").replace("(members ", "(members \"00000000-0000-4000-8000-000000000001\" "));
}

#[test]
fn the_copper_is_the_same_with_and_without_the_pattern() {
    let mut without = single();
    without.0.truncate(without.0.find("(generated").unwrap());
    let (with, without) = (single().import("tuning-with"), without.import("tuning-without"));
    let boards = [&with, &without].map(|r| &r.project.boards[0]);
    assert_eq!((boards[0].tunings.len(), boards[1].tunings.len()), (1, 0));
    assert_eq!(boards[0].items, boards[1].items);
}

/// A pattern read from KiCad can be changed and deleted, and is written as the copper it is.
#[test]
fn it_can_be_changed_and_written_again() {
    let mut s = coppercraft_engine::session();
    s.project = single().import("tuning-edit").project;
    let id = s.project.boards[0].tunings[0].id.0;
    let length = |s: &coppercraft_engine::Session| -> Coord {
        let b = &s.project.boards[0];
        coppercraft_drc::net_length(b, b.items.iter().find(|i| matches!(i.kind, Kind::Track { .. })).unwrap().net.unwrap())
    };
    s.run("pcb.tuning.set", json!({"id": id, "amplitude": "1.5mm", "target": "28mm", "tolerance": "0.05mm"})).unwrap();
    assert!((length(&s) - mm(28.0)).abs() <= mm(0.05), "{}", length(&s));
    whole(&s.project.boards[0], &s.project.boards[0].tunings[0]);

    let dir = temp_dir("tuning-out");
    let file = coppercraft_kicad::write_project(&s.project, &dir, "out").unwrap().boards[0].clone();
    let text = std::fs::read_to_string(&file).unwrap();
    let back = import_project(&file).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    assert!(!text.contains("(generated"));
    assert_eq!(copper(&back.project.boards[0]).len(), copper(&s.project.boards[0]).len());
    let long = |b: &Board| coppercraft_drc::net_length(b, b.items.iter().find(|i| matches!(i.kind, Kind::Track { .. })).unwrap().net.unwrap());
    assert!((long(&back.project.boards[0]) - length(&s)).abs() < 1000);

    s.run("pcb.tuning.delete", json!({"id": id})).unwrap();
    assert!((length(&s) - mm(20.0)).abs() < 1000);
}

/// Lengths no board has are not settings: they went over the end of the numbers.
#[test]
fn a_damaged_length_is_not_a_setting() {
    for (from, to) in [("(min_spacing 1)", "(min_spacing -1e300)"), ("(min_spacing 1)", "(min_spacing 1e300)"), ("(max_amplitude 2)", "(max_amplitude 1e300)"), ("(max_amplitude 2)", "(max_amplitude -1e300)")] {
        let mut d = single();
        d.0 = d.0.replace(from, to);
        let r = d.import("tuning-damaged");
        let b = &r.project.boards[0];
        assert_eq!(b.items.iter().filter(|i| ends(&i.kind).is_some()).count(), 19, "{to}");
        for t in &b.tunings {
            assert!((1..mm(100.0)).contains(&t.settings.space) && (1..mm(100.0)).contains(&t.settings.amplitude), "{to}: {:?}", t.settings);
        }
    }
}
