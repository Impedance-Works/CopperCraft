//! KiCad projects read by us, compared with what KiCad makes of the same files.

mod common;
#[path = "common/raster.rs"]
mod raster;

use common::*;
use coppercraft_kicad::sexpr::Node;
use coppercraft_kicad::project::import_project;
use coppercraft_model::geom::{Point, Polygon, Rect, pt};
use coppercraft_model::pcb::{Board, Kind, Layer, RuleKind};
use coppercraft_shapes::Place;
use raster::{Raster, differences, layers, raster};
use std::collections::HashMap;
use std::path::Path;

/// How many times wider than high KiCad sets the letters of each text in an outline font. Our texts
/// have a height and no width, so ours are not wider for it.
fn wide_texts(n: &Node, out: &mut HashMap<String, f64>) {
    let text = match n.head() {
        Some("gr_text") => n.arg(0),
        Some("fp_text" | "property") => n.arg(1),
        _ => None,
    };
    let size = n.find("effects").and_then(|e| e.find("font")).filter(|f| f.find("face").is_some()).and_then(|f| f.find("size"));
    let num = |s: &Node, i| s.arg(i).and_then(|v| v.parse::<f64>().ok());
    if let (Some(text), Some(Some(high)), Some(Some(wide))) = (text, size.map(|s| num(s, 0)), size.map(|s| num(s, 1))) {
        for line in text.split('\n') {
            let most = out.entry(line.to_string()).or_insert(1.0);
            *most = most.max(wide / high);
        }
    }
    if let Node::List(all) = n {
        all.iter().for_each(|c| wide_texts(c, out));
    }
}

/// The boxes of the texts on each layer that is plotted, with room for KiCad's letters, whose shapes
/// and widths are not ours, and for those `wide_texts` finds, what KiCad's size adds along the text.
/// Where texts stand has a test of its own.
fn texts(board: &Board, wide: &HashMap<String, f64>) -> Vec<(Layer, Polygon)> {
    let free = board.items.iter().map(|i| (&**i, Place::FREE));
    let parts = board.components.iter().flat_map(|c| c.footprint.items.iter().map(move |i| (i, Place::of(c))));
    free.chain(parts).filter_map(|(i, place)| {
        let Kind::Text(t) = &i.kind else { return None };
        let layer = if place.mirror() { t.layer.other_side(board.flip()) } else { t.layer };
        let t = place.text(t);
        let w = coppercraft_model::stroke_font::width(&t.text, t.height);
        let more = (w as f64 * (wide.get(&t.text).unwrap_or(&1.0) - 1.0)) as i64;
        let (x0, x1) = (-t.height - w / 2 - more, w + w / 2 + t.height + more);
        let side = if t.mirror { -1 } else { 1 };
        let ring = [(x0, -t.height), (x1, -t.height), (x1, 2 * t.height), (x0, 2 * t.height)];
        Some((layer, Polygon::new(ring.iter().map(|(x, y)| t.at + pt(side * x, *y).rotated(t.angle)).collect())))
    }).collect()
}

/// Whether `p` is in a text's box on the layer the file called `what` is of.
fn in_text(texts: &[(Layer, Polygon)], what: &str, p: Point) -> bool {
    texts.iter().any(|(l, ring)| {
        let on = match l {
            Layer::TopOverlay => "Legend Top",
            Layer::BottomOverlay => "Legend Bottom",
            Layer::TopSolder => "Mask Top",
            Layer::BottomSolder => "Mask Bottom",
            Layer::Copper(0) => "Copper Top",
            Layer::Copper(_) => "Copper",
            _ => return false,
        };
        what.starts_with(on) && ring.contains(p)
    })
}

type Holes = Vec<(bool, i64, Vec<(i64, i64)>)>;

/// Every hole drilled by the files in `dir`: whether it is plated, its size, and its ends to a micron.
fn holes(dir: &Path) -> Holes {
    use coppercraft_gerber::read::{Geom, Kind};
    let near = |v: i64| (v as f64 / 1000.0).round() as i64;
    let mut out: Holes = vec![];
    for l in coppercraft_gerber::read::read_path(dir).unwrap().iter().filter(|l| l.kind == Kind::Drill) {
        let plated = !l.name.to_uppercase().contains("NPTH");
        out.extend(l.objs.iter().map(|o| {
            let (d, pts) = match &o.geom {
                Geom::Disc { at, d } => (*d, vec![*at]),
                Geom::Stroke { width, pts } => (*width, pts.clone()),
                Geom::Poly(_) => panic!("a drill file has an area"),
            };
            let mut ends: Vec<_> = pts.iter().map(|p| (near(p.x), near(p.y))).collect();
            ends.sort_unstable();
            ends.dedup();
            (plated, near(d), ends)
        }));
    }
    out.sort();
    // Two holes in one place are drilled once by some and twice by others.
    out.dedup();
    out
}

/// How many holes of `a` have none like them in `b`, two microns apart at most.
fn missing(a: &Holes, b: &Holes) -> (usize, String) {
    let close = |p: &(i64, i64), q: &(i64, i64)| (p.0 - q.0).abs() <= 2 && (p.1 - q.1).abs() <= 2;
    let same = |h: &&(bool, i64, Vec<(i64, i64)>)| b.iter().any(|o| o.0 == h.0 && (o.1 - h.1).abs() <= 1 && o.2.len() == h.2.len() && o.2.iter().zip(&h.2).all(|(p, q)| close(p, q)));
    let none: Vec<_> = a.iter().filter(|h| !same(h)).collect();
    (none.len(), none.iter().take(4).map(|h| format!("{h:?}")).collect::<Vec<_>>().join("; "))
}

/// What two plots of a layer do not have in common.
struct Apart {
    what: String,
    n: usize,
    some: String,
    /// Where, and whether KiCad has something there.
    at: Vec<(Point, bool)>,
}

/// A layer as KiCad and as we plot it.
struct Pair {
    area: Rect,
    kicad: Raster,
    ours: Raster,
}

const PIXEL: i64 = 40_000;

impl Pair {
    fn of(k: &coppercraft_gerber::read::Layer, o: &coppercraft_gerber::read::Layer) -> Option<Pair> {
        let area = match (k.objs.is_empty(), o.objs.is_empty()) {
            (true, true) => return None,
            (true, _) => o.extent(),
            (_, true) => k.extent(),
            _ => {
                let (mut area, other) = (k.extent(), o.extent());
                area.add(other.min);
                area.add(other.max);
                area
            }
        };
        Some(Pair { area, kicad: raster(k, area, PIXEL), ours: raster(o, area, PIXEL) })
    }

    fn on(&self, r: &Raster, p: Point) -> bool {
        let (x, y) = ((p.x - self.area.min.x) / PIXEL, (p.y - self.area.min.y) / PIXEL);
        x >= 0 && y >= 0 && (x as usize) < r.width && r.bits.get(y as usize * r.width + x as usize) == Some(&true)
    }

    /// Whether `p` is mask that only KiCad takes away, for being narrower than `least` between our
    /// openings: no disc that wide fits between them and covers `p`. A pixel is let go for rounding.
    fn sliver(&self, p: Point, least: i64) -> bool {
        let disc = |r: i64| (-r..=r).flat_map(move |y| (-r..=r).map(move |x| (x, y))).filter(move |(x, y)| x * x + y * y <= r * r);
        let r = least / 2 / PIXEL;
        let to = |p: Point, (x, y)| p + pt(x * PIXEL, y * PIXEL);
        self.on(&self.kicad, p) && !self.on(&self.ours, p) && disc(r).all(|c| disc(r + 1).any(|o| self.on(&self.ours, to(to(p, c), o))))
    }
}

/// Pixels of 0.04 mm that differ on each layer between KiCad's Gerbers of `board` and ours, and
/// the holes only one of the two drills.
fn plotted_apart(cli: &Path, board: &Path, dir: &Path) -> Vec<Apart> {
    let (theirs, ours) = (dir.join("kicad"), dir.join("ours"));
    std::fs::create_dir_all(&theirs).unwrap();
    // The folder's name needs its last slash for the drill files.
    let to = format!("{}/", theirs.display());
    for args in [&["gerbers", "--subtract-soldermask"][..], &["drill", "--excellon-separate-th"]] {
        let o = run(cli, &[&["pcb", "export"], args, &["-o", &to, board.to_str().unwrap()]].concat());
        assert!(o.status.success(), "{}", out_text(&o));
    }
    let imported = import_project(board).unwrap();
    coppercraft_gerber::export(&imported.project.boards[0], &ours, &coppercraft_gerber::Options { absolute: true, ..Default::default() }).unwrap();
    let (drilled, drills) = (holes(&theirs), holes(&ours));
    let (mut theirs, ours) = (layers(&theirs), layers(&ours));
    // Only the middle of an outline's line counts, and ours are 0.1 mm wide: a line of 1 um would miss every pixel.
    for o in theirs.iter_mut().filter(|(_, l)| l.kind == coppercraft_gerber::read::Kind::Profile).flat_map(|(_, l)| &mut l.objs) {
        if let coppercraft_gerber::read::Geom::Stroke { width, .. } = &mut o.geom {
            *width = (*width).max(100_000);
        }
    }
    let mut wide = HashMap::new();
    wide_texts(&coppercraft_kicad::sexpr::parse(&std::fs::read_to_string(board).unwrap()).unwrap(), &mut wide);
    let letters = texts(&imported.project.boards[0], &wide);
    let mut out = vec![];
    for (what, (n, some)) in [("holes we lack", missing(&drilled, &drills)), ("holes KiCad lacks", missing(&drills, &drilled))] {
        out.push(Apart { what: format!("{what} of {}", drilled.len()), n, some, at: vec![] });
    }
    let ours_of = |what: &str| ours.iter().find(|((w, _), _)| w == what).map(|(_, l)| l);
    // Only a board that says so has them, and then we warn of it.
    let sliver = imported.warnings.iter().any(|w| w.contains("solder mask narrower than")).then(|| {
        let rule = imported.project.boards[0].rules.iter().find(|r| r.kind() == RuleKind::MinimumSolderMaskSliver).unwrap();
        rule.length("MINSOLDERMASKWIDTH").unwrap()
    });
    let masks: Vec<_> = theirs.iter().filter(|((w, _), _)| sliver.is_some() && w.starts_with("Mask")).filter_map(|((w, _), k)| Some((w, Pair::of(k, ours_of(w)?)?))).collect();
    for ((what, file), k) in &theirs {
        let Some(o) = ours_of(what) else {
            out.push(Apart { what: what.clone(), n: usize::MAX, some: format!("we have no {file}"), at: vec![] });
            continue;
        };
        let Some(pair) = Pair::of(k, o) else { continue };
        let min = pair.area.min;
        let mut at: Vec<_> = differences(&pair.kicad, &pair.ours).iter().map(|(x, y)| (pt(min.x + *x as i64 * PIXEL, min.y + *y as i64 * PIXEL), pair.kicad.bits[y * pair.kicad.width + x])).collect();
        at.retain(|(p, _)| !in_text(&letters, what, *p));
        // Slivers of mask that KiCad takes away, and the silk of ours that stands on them.
        if let Some(least) = sliver {
            let side = what.rsplit(' ').next().unwrap();
            at.retain(|(p, kicad)| !masks.iter().any(|(w, m)| w.ends_with(side) && *kicad == what.starts_with("Mask") && (what.starts_with("Mask") || what.starts_with("Legend")) && m.sliver(*p, least.0)));
        }
        let say = |(p, k): &(Point, bool)| format!("{:.2},{:.2} {}", p.x as f64 / 1e6, -p.y as f64 / 1e6, if *k { "KiCad" } else { "ours" });
        let some: Vec<String> = at.iter().step_by((at.len() / 6).max(1)).take(6).map(say).collect();
        out.push(Apart { what: what.clone(), n: at.len(), some: some.join("; "), at });
    }
    out
}

/// A clear line cuts what was drawn before it, also an area, and nothing drawn after it.
#[test]
fn pictures_of_plots_are_painted_in_the_order_of_the_file() {
    let square = |x: i64| format!("G36*\nX{x}Y0D02*\nG01*\nX{}Y0D01*\nX{}Y1000000D01*\nX{x}Y1000000D01*\nX{x}Y0D01*\nG37*\n", x + 1_000_000, x + 1_000_000);
    let text = format!("%FSLAX46Y46*%\n%MOMM*%\n%TF.FileFunction,Legend,Top*%\n%ADD10C,0.200000*%\n{}%LPC*%\nD10*\nX500000Y0D02*\nG01*\nX500000Y1000000D01*\nX2500000Y1000000D01*\n%LPD*%\n{}M02*\n", square(0), square(2_000_000));
    let layer = coppercraft_gerber::read::read_text("t.gto", &text);
    let picture = raster(&layer, Rect { min: pt(0, 0), max: pt(3_000_000, 1_000_000) }, PIXEL);
    let dark = |x: i64, y: i64| picture.bits[(y / PIXEL) as usize * picture.width + (x / PIXEL) as usize];
    assert!(dark(200_000, 500_000) && !dark(500_000, 500_000), "the line cuts the area before it");
    assert!(dark(2_500_000, 980_000), "and not the area after it");
}

#[test]
fn the_corpus_plots_as_kicad_plots_it() {
    let boards = corpus();
    let (Some(cli), false) = (kicad_cli(), boards.is_empty()) else {
        eprintln!("SKIPPED: needs kicad-cli and COPPERCRAFT_KICAD_CORPUS");
        return;
    };
    let (mut compared, mut upgraded, mut skipped, mut failed) = (0, 0, 0, vec![]);
    for b in &boards {
        let dir = temp_dir("corpus");
        let copy = dir.join(b.file_name().unwrap());
        std::fs::copy(b, &copy).unwrap();
        for x in ["kicad_pro", "kicad_dru"].iter().filter(|x| b.with_extension(x).exists()) {
            std::fs::copy(b.with_extension(x), copy.with_extension(x)).unwrap();
        }
        let b = &copy;
        let mut start = std::time::Instant::now();
        let read = import_project(b);
        // A file of a few bytes for a board that is not drawn yet.
        if read.as_ref().is_err_and(|e| e.contains("has no copper layers")) {
            skipped += 1;
            std::fs::remove_dir_all(&dir).ok();
            continue;
        }
        let r = read.unwrap_or_else(|e| {
            assert!(e.contains("KiCad 7 or older"), "{e}");
            upgraded += 1;
            let o = run(&cli, &["pcb", "upgrade", b.to_str().unwrap()]);
            assert!(o.status.success(), "{}", out_text(&o));
            start = std::time::Instant::now();
            import_project(b).unwrap()
        });
        // KiCad draws letters again with the fonts of this computer, and we take the shapes in the
        // file: saved by KiCad here, the file has the same ones.
        if r.warnings.iter().any(|w| w.contains("shapes KiCad stored")) {
            let o = run(&cli, &["pcb", "upgrade", "--force", b.to_str().unwrap()]);
            assert!(o.status.success(), "{}", out_text(&o));
        }
        compared += 1;
        let took = start.elapsed();
        let name = b.file_name().unwrap().to_string_lossy().into_owned();
        let p = &r.project.boards[0];
        println!("== {name}: {} parts, {} items, {} nets, {} rules in {took:?}", p.components.len(), p.items.len(), p.nets.len(), p.rules.len());
        r.warnings.iter().for_each(|w| println!("  warning: {w}"));
        r.info.iter().for_each(|w| println!("  info: {w}"));
        let cut_text = r.warnings.iter().any(|w| w.contains("text on Edge.Cuts is left out"));
        for Apart { what, n, some, at } in plotted_apart(&cli, b, &dir) {
            let area = |kicad: bool| at.iter().filter(|a| a.1 == kicad).count() as f64 * (PIXEL as f64 / 1e6).powi(2);
            println!("  {what}: {n}, only KiCad {:.3} mm2, only ours {:.3} mm2 {some}", area(true), area(false));
            if n > 0 && !(cut_text && what == "Profile Both") {
                failed.push(format!("{name} {what}: {n}"));
            }
        }
        if std::env::var_os("COPPERCRAFT_KEEP").is_some() { println!("kept {}", dir.display()) } else { std::fs::remove_dir_all(&dir).ok(); }
    }
    println!("boards compared {compared}, {upgraded} of them brought up to date by KiCad first; {skipped} without copper layers skipped");
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A text of the fixture below: where it is, and what it says of itself.
fn text_node(kind: &str, at: (f64, f64), angle: f64, layer: &str, justify: &str, text: &str, n: usize) -> String {
    let justify = if justify.is_empty() { String::new() } else { format!("(justify {justify})") };
    format!("({kind} \"{text}\" (at {} {} {angle}) (layer \"{layer}\") (uuid \"00000000-0000-4000-8000-{n:012}\") (effects (font (size 1 1) (thickness 0.15)) {justify}))\n", at.0, at.1)
}

const HEAD: &str = "(kicad_pcb (version 20260206) (generator \"test\") (generator_version \"10.0\") (general (thickness 1.6)) (paper \"A4\")\n(layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (5 \"F.SilkS\" user) (7 \"B.SilkS\" user) (25 \"Edge.Cuts\" user))\n";

/// The box of the ink of `l` within `reach` of `c`.
fn ink(l: &coppercraft_gerber::read::Layer, c: Point, reach: i64) -> Option<Rect> {
    use coppercraft_gerber::read::Geom;
    let points = l.objs.iter().flat_map(|o| match &o.geom {
        Geom::Stroke { pts, .. } | Geom::Poly(pts) => pts.clone(),
        Geom::Disc { at, .. } => vec![*at],
    });
    points.filter(|p| (p.x - c.x).abs() < reach && (p.y - c.y).abs() < reach).map(|p| Rect { min: p, max: p }).reduce(|mut a, b| {
        a.add(b.min);
        a.add(b.max);
        a
    })
}

#[test]
fn texts_stand_where_kicad_puts_them() {
    let Some(cli) = kicad_cli() else {
        eprintln!("SKIPPED: needs kicad-cli");
        return;
    };
    let (mut body, mut cells) = (String::new(), vec![]);
    let mut n = 0;
    for part in [None, Some(("F.Cu", 0.0)), Some(("F.Cu", 90.0)), Some(("B.Cu", 30.0)), Some(("B.Cu", 180.0))] {
        for justify in ["", "left", "right top", "left bottom", "mirror", "left bottom mirror"] {
            for angle in [0.0, 90.0, 200.0] {
                for text in ["HHHHHH", "HHHHHH\\nHHH\\nH"] {
                    n += 1;
                    let at = (20.0 + 20.0 * (n % 20) as f64, 20.0 + 20.0 * (n / 20) as f64);
                    let layer = if part.is_some_and(|p| p.0 == "B.Cu") { "B.SilkS" } else { "F.SilkS" };
                    cells.push((pt((at.0 * 1e6) as i64, (-at.1 * 1e6) as i64), layer, format!("{part:?} {justify:?} {angle} {text}")));
                    body += &match part {
                        None => text_node("gr_text", at, angle, layer, justify, text, n),
                        Some((side, turn)) => {
                            // Away from the part's own point, to show the turn.
                            let text = text_node("fp_text user", (0.0, 0.0), angle, layer, justify, text, n);
                            format!("(footprint \"t:t\" (layer \"{side}\") (uuid \"00000000-0000-4000-9000-{n:012}\") (at {} {} {turn}) (attr smd) {text})\n", at.0, at.1)
                        }
                    };
                }
            }
        }
    }
    let dir = temp_dir("texts");
    let file = dir.join("texts.kicad_pcb");
    std::fs::write(&file, format!("{HEAD}{body})\n")).unwrap();
    let o = run(&cli, &["pcb", "export", "gerbers", "-o", dir.join("kicad").to_str().unwrap(), file.to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    let imported = import_project(&file).unwrap();
    coppercraft_gerber::export(&imported.project.boards[0], &dir.join("ours"), &coppercraft_gerber::Options { absolute: true, ..Default::default() }).unwrap();
    let (theirs, ours) = (layers(&dir.join("kicad")), layers(&dir.join("ours")));
    let mut bad = vec![];
    for (c, layer, what) in &cells {
        let of = |ls: &[((String, String), coppercraft_gerber::read::Layer)]| {
            let name = if *layer == "F.SilkS" { "Legend Top" } else { "Legend Bottom" };
            ink(&ls.iter().find(|l| l.0.0 == name).unwrap().1, *c, 9_900_000)
        };
        let (Some(k), Some(o)) = (of(&theirs), of(&ours)) else {
            bad.push(format!("{what}: not drawn"));
            continue;
        };
        let d = [o.min.x - k.min.x, o.min.y - k.min.y, o.max.x - k.max.x, o.max.y - k.max.y].map(|v| v as f64 / 1e6);
        let size = |r: &Rect| (r.max.x - r.min.x) as f64 / 1e6;
        // Our H is a little narrower, which six of them add up.
        if d.iter().any(|v| v.abs() > 0.4) {
            bad.push(format!("{what}: off by {d:.2?}, width {:.2} KiCad {:.2}", size(&o), size(&k)));
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    assert!(bad.is_empty(), "{} of {} texts are elsewhere: {bad:#?}", bad.len(), cells.len());
}

/// One pad of the fixture below, as KiCad writes it.
fn pad_node(shape: &str, more: &str, layers: &str, hole: bool, angle: f64, n: usize) -> String {
    let (kind, drill) = if hole { ("thru_hole", "(drill oval 0.6 0.9 (offset 0.2 0.1))") } else { ("smd", "") };
    format!("(pad \"{n}\" {kind} {shape} (at 1 0.5 {angle}) (size 1.6 2.4) {drill} (layers {layers}) {more} (uuid \"00000000-0000-4000-8000-{n:012}\"))")
}

#[test]
fn pads_of_every_shape_plot_as_kicad_plots_them() {
    let Some(cli) = kicad_cli() else {
        eprintln!("SKIPPED: needs kicad-cli");
        return;
    };
    let custom = "(options (clearance outline) (anchor circle)) (primitives (gr_poly (pts (xy 0 0) (xy 2 0.4) (xy 1.5 1.8)) (width 0.2) (fill yes)) (gr_line (start 0 0) (end -2 -1) (width 0.3)) (gr_circle (center 0 -2) (end 0.5 -2) (width 0.2) (fill none)) (gr_arc (start 1 -2) (mid 1.7 -1.7) (end 2 -1) (width 0.25)))";
    let shapes = [
        ("circle", ""), ("rect", ""), ("oval", ""), ("roundrect", "(roundrect_rratio 0.2)"),
        ("roundrect", "(roundrect_rratio 0) (chamfer_ratio 0.3) (chamfer top_left)"),
        ("roundrect", "(roundrect_rratio 0.15) (chamfer_ratio 0.25) (chamfer bottom_left top_right)"),
        ("trapezoid", "(rect_delta 0 0.6)"), ("trapezoid", "(rect_delta 0.8 0)"), ("trapezoid", "(rect_delta -0.8 0)"),
        ("custom", custom),
    ];
    let parts = [
        ("\"F.Cu\" \"F.Mask\" \"F.Paste\"", false), ("\"B.Cu\" \"B.Mask\" \"B.Paste\"", false), ("\"F.Cu\"", false), ("\"F.Paste\"", false), ("\"F.Mask\"", false),
        ("\"*.Cu\" \"*.Mask\"", true), ("\"*.Cu\" \"F.Mask\" \"F.Paste\"", true),
        ("\"F.Cu\" \"*.Mask\"", false), ("\"B.Cu\" \"F.Mask\" \"*.Paste\"", false),
    ];
    let margins = ["", "(solder_mask_margin 0.1) (solder_paste_margin -0.08)", "(solder_paste_margin_ratio -0.1)", "(solder_mask_margin -0.05) (solder_paste_margin 0.1) (solder_paste_margin_ratio 0.05)"];
    let (mut body, mut n) = (String::new(), 0);
    for (shape, more) in shapes {
        for (layers, hole) in parts {
            for (mi, margin) in margins.iter().enumerate() {
                n += 1;
                // Sides, turns and who gives the margin take turns, so that every pair of them meets.
                let (side, turn, angle) = (["F.Cu", "B.Cu"][n % 2], [0.0, 90.0, 37.0][n % 3], [0.0, 15.0, 180.0, 270.0][(n / 3) % 4]);
                let (own, parts) = if (n + mi) % 2 == 0 { (*margin, "") } else { ("", *margin) };
                let pad = pad_node(shape, &format!("{more} {own}"), layers, hole, angle, n);
                body += &format!("(footprint \"t:t\" (layer \"{side}\") (uuid \"00000000-0000-4000-9000-{n:012}\") (at {} {} {turn}) (property \"Reference\" \"P{n}\" (at 0 0) (layer \"F.Fab\") (hide yes) (uuid \"00000000-0000-4000-a000-{n:012}\")) {parts} (attr smd) {pad})\n", 20 + 9 * (n % 20), 20 + 9 * (n / 20));
            }
        }
    }
    let dir = temp_dir("pads");
    let file = dir.join("pads.kicad_pcb");
    let head = HEAD.replace("(5 \"F.SilkS\"", "(1 \"F.Mask\" user) (3 \"B.Mask\" user) (13 \"F.Paste\" user) (15 \"B.Paste\" user) (35 \"F.Fab\" user) (5 \"F.SilkS\"");
    std::fs::write(&file, format!("{head}(setup (pad_to_mask_clearance 0.04) (pad_to_paste_clearance -0.03))\n{body})\n")).unwrap();
    let mut bad = std::collections::BTreeMap::<(usize, String), [usize; 2]>::new();
    for a in plotted_apart(&cli, &file, &dir) {
        assert!(a.at.len() == a.n, "{}: {} {}", a.what, a.n, a.some);
        for (p, kicad) in a.at {
            let cell = |v: i64| ((v.abs() as f64 / 1e6 - 20.0) / 9.0).round() as usize;
            bad.entry((cell(p.y) * 20 + cell(p.x), a.what.clone())).or_default()[usize::from(kicad)] += 1;
            if std::env::var_os("COPPERCRAFT_KEEP").is_some() {
                println!("at {} {:.2},{:.2}", a.what, p.x as f64 / 1e6, -p.y as f64 / 1e6);
            }
        }
    }
    let bad: Vec<String> = bad.iter().map(|((n, layer), [ours, kicad])| format!("{layer}: only ours {ours}, only KiCad's {kicad}: {}", body.lines().nth(n - 1).unwrap_or("").replace("uuid", ""))).collect();
    let kept = std::env::var_os("COPPERCRAFT_KEEP").is_some();
    if kept {
        println!("kept {}", dir.display());
    } else {
        std::fs::remove_dir_all(&dir).ok();
    }
    assert!(bad.is_empty(), "{} differences in {n} pads:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn letters_of_outline_fonts_plot_as_kicad_plots_them() {
    let Some(cli) = kicad_cli() else {
        eprintln!("SKIPPED: needs kicad-cli");
        return;
    };
    let text = |kind: &str, layer: &str, justify: &str, at: &str, n: usize| format!("({kind} \"Bog 8\" (at {at}) (layer \"{layer}\") (uuid \"00000000-0000-4000-8000-{n:012}\") (effects (font (face \"No Such Font\") (size 3 3) (thickness 0.3)) {justify}))\n");
    let part = |side: &str, at: &str, n: usize, text: String| format!("(footprint \"t:t\" (layer \"{side}\") (uuid \"00000000-0000-4000-9000-{n:012}\") (at {at}) (attr smd) {text})\n");
    let body = [
        text("gr_text", "F.Mask", "", "20 20", 1), text("gr_text", "B.Mask", "(justify mirror)", "20 20 30", 2), text("gr_text", "F.Cu", "(justify left bottom)", "20 40 90", 3),
        part("F.Cu", "50 20 37", 4, text("fp_text user", "F.Mask", "", "1 2 37", 5)), part("B.Cu", "50 40 90", 6, text("fp_text user", "B.Mask", "(justify mirror)", "1 2 90", 7)),
        part("B.Cu", "80 20 0", 8, text("fp_text user", "B.Cu", "(justify mirror)", "0 0 0", 9)),
        // Silk, where we set our own letters: much wider than high, so KiCad's end far past them.
        text("gr_text", "F.SilkS", "(justify left bottom)", "20 60", 10).replace("(size 3 3)", "(size 2 6)"),
    ].concat();
    let dir = temp_dir("letters");
    let file = dir.join("letters.kicad_pcb");
    let head = HEAD.replace("(5 \"F.SilkS\"", "(1 \"F.Mask\" user) (3 \"B.Mask\" user) (5 \"F.SilkS\"");
    std::fs::write(&file, format!("{head}{body})\n")).unwrap();
    // KiCad puts the shapes in the file as it saves it.
    let o = run(&cli, &["pcb", "upgrade", "--force", file.to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    assert!(import_project(&file).unwrap().warnings.iter().any(|w| w.contains("shapes KiCad stored")));
    let apart = plotted_apart(&cli, &file, &dir);
    std::fs::remove_dir_all(&dir).ok();
    for layer in ["Mask Top", "Mask Bottom", "Copper Top", "Copper Bottom", "Legend Top"] {
        let a = apart.iter().find(|a| a.what == layer).unwrap_or_else(|| panic!("no {layer}"));
        assert_eq!(a.n, 0, "{layer}: {}", a.some);
    }
}

/// Zones with smoothed corners, poured again here, have the area KiCad gives them.
#[test]
fn smoothed_zones_pour_as_kicad_pours_them() {
    let Some(cli) = kicad_cli() else {
        eprintln!("SKIPPED: needs kicad-cli");
        return;
    };
    let shapes = [
        vec![(0, 0), (10, 0), (10, 10), (0, 10)], vec![(0, 0), (10, 0), (2, 3)], vec![(0, 0), (10, 0), (10, 4), (4, 4), (4, 10), (0, 10)],
        vec![(0, 0), (10, 0), (10, 10), (5, 10), (5, 9), (0, 9)], vec![(0, 2), (5, 0), (10, 2), (10, 10), (0, 10)],
        // Gets a hole.
        vec![(0, 0), (10, 0), (10, 10), (0, 10)],
    ];
    let (mut body, mut n) = (String::new(), 0);
    for (row, how) in ["(smoothing chamfer) (radius 1.5)", "(smoothing fillet) (radius 1.5)", "(smoothing fillet) (radius 20)", ""].iter().enumerate() {
        for (column, shape) in shapes.iter().enumerate() {
            n += 1;
            let ring = |shape: &[(usize, usize)]| {
                let pts: String = shape.iter().map(|(x, y)| format!("(xy {} {}) ", 5 + 15 * column + x, 5 + 15 * row + y)).collect();
                format!("(polygon (pts {pts}))")
            };
            let hole = if column == 5 { ring(&[(2, 2), (8, 2), (8, 5), (5, 5), (5, 8), (2, 8)]) } else { String::new() };
            let rings = ring(shape) + &hole;
            body += &format!("(zone (net \"N{n}\") (layer \"F.Cu\") (uuid \"00000000-0000-4000-8000-{n:012}\") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5) {how} (island_removal_mode 1)) {rings})\n");
        }
    }
    // Two that touch and two that overlap, on one net: sharp where they meet.
    for (k, (at, end)) in [(5, 15), (15, 25), (35, 46), (44, 55)].iter().enumerate() {
        n += 1;
        body += &format!("(zone (net \"PAIR{}\") (layer \"F.Cu\") (uuid \"00000000-0000-4000-8000-{n:012}\") (hatch edge 0.5) (priority {}) (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5) (smoothing fillet) (radius 1.5) (island_removal_mode 1)) (polygon (pts (xy {at} 65) (xy {end} 65) (xy {end} 75) (xy {at} 75))))\n", k / 2, k + 1);
    }
    let dir = temp_dir("smooth");
    let file = dir.join("smooth.kicad_pcb");
    std::fs::write(&file, format!("{HEAD}(gr_rect (start 0 0) (end 100 90) (stroke (width 0.05) (type solid)) (fill no) (layer \"Edge.Cuts\") (uuid \"00000000-0000-4000-9000-000000000001\"))\n{body})\n")).unwrap();
    let o = run(&cli, &["pcb", "drc", "--refill-zones", "--save-board", "-o", dir.join("drc.txt").to_str().unwrap(), file.to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    let mut board = (*import_project(&file).unwrap().project.boards[0]).clone();
    std::fs::remove_dir_all(&dir).ok();
    let areas = |b: &Board| b.items.iter().filter_map(|i| if let Kind::Pour(p) = &i.kind { Some(p.fill.iter().map(|f| f.area().abs()).sum::<f64>() / 1e12) } else { None }).collect::<Vec<_>>();
    let mut kicad = areas(&board);
    // Where two of one net overlap, KiCad gives the 2 by 10 mm to one of them and we to both.
    kicad[26] += 20.0;
    coppercraft_pour::repour_all(&mut board).unwrap();
    let ours = areas(&board);
    assert_eq!((kicad.len(), ours.len()), (28, 28));
    let bad: Vec<_> = kicad.iter().zip(&ours).enumerate().filter(|(_, (k, o))| **k < 1.0 || (**k - **o).abs() > 0.03).collect();
    assert!(bad.is_empty(), "zone, (KiCad, ours) in mm2: {bad:?}");
}

/// What a pad says for itself is a rule in front of the custom ones, and a limit of 0 is a limit.
#[test]
fn pads_and_settings_become_rules() {
    let pad = |name: &str, x: f64, more: &str| format!("(pad \"{name}\" smd rect (at {x} 0) (size 1 1) (layers \"F.Cu\" \"F.Mask\") (net \"N\") {more} (uuid \"00000000-0000-4000-8000-00000000000{name}\"))");
    let part = format!("(footprint \"X\" (layer \"F.Cu\") (uuid \"00000000-0000-4000-8000-000000000009\") (at 10 10) (property \"Reference\" \"U1\" (at 0 0 0) (layer \"F.SilkS\") (uuid \"00000000-0000-4000-8000-000000000008\")) (clearance 0.3) {}{}{})",
        pad("1", 0.0, ""), pad("2", 3.0, "(clearance 0.7) (zone_connect 2)"), pad("3", 6.0, ""));
    let dir = temp_dir("own-rules");
    let file = dir.join("own.kicad_pcb");
    std::fs::write(&file, format!("{HEAD}{part})\n")).unwrap();
    std::fs::write(dir.join("own.kicad_pro"), r#"{"board": {"design_settings": {"rules": {"min_copper_edge_clearance": 0.0, "min_hole_to_hole": 0.25}}}}"#).unwrap();
    std::fs::write(dir.join("own.kicad_dru"), "(version 1) (rule all (constraint clearance (min 1mm)))").unwrap();
    let board = (*import_project(&file).unwrap().project.boards[0]).clone();
    std::fs::remove_dir_all(&dir).ok();
    let class = |name: &str| board.pad_classes.iter().find(|c| c.name == name).map(|c| c.pads.join(" ")).unwrap_or_default();
    assert_eq!((class("PadClearance_0.7mm"), class("PadClearance_0.3mm"), class("PadConnect_1")), ("U1-2".into(), "U1-1 U1-3".into(), "U1-2".into()));
    let mut gaps: Vec<_> = board.rules.iter().filter(|r| r.kind() == RuleKind::Clearance).map(|r| (r.priority(), r.name().to_string())).collect();
    gaps.sort();
    let gaps: Vec<_> = gaps.iter().map(|g| g.1.as_str()).collect();
    assert_eq!(gaps, ["PadClearance_0.7mm", "PadClearance_0.3mm", "all", "Clearance"]);
    let edge = board.rules.iter().find(|r| r.kind() == RuleKind::BoardOutlineClearance).unwrap();
    assert_eq!(edge.length("GAP").unwrap().0, 0);
    let join = board.rules.iter().find(|r| r.name() == "PadConnect_1").unwrap();
    assert_eq!((join.get("CONNECTSTYLE"), join.get("OVERPOUR")), (Some("Direct"), Some("TRUE")));
}

/// A board of four copper layers, the second one renamed, with `items`, its settings and its custom rules.
fn made(name: &str, items: &str, rules: &str, severities: &str, custom: &str) -> Board {
    let dir = temp_dir(name);
    let file = dir.join("b.kicad_pcb");
    let head = HEAD.replace("(2 \"B.Cu\" signal)", "(4 \"In1.Cu\" signal \"Power\") (6 \"In2.Cu\" signal) (2 \"B.Cu\" signal)").replace("(0 \"F.Cu\" signal)", "(0 \"F.Cu\" signal \"Parts\")");
    std::fs::write(&file, format!("{head}(gr_rect (start -20 -20) (end 60 60) (stroke (width 0.1) (type solid)) (fill no) (layer \"Edge.Cuts\") (uuid \"00000000-0000-4000-8000-0000000000ff\"))\n{items})\n")).unwrap();
    let settings = format!(r#"{{"board": {{"design_settings": {{"rules": {{{rules}}}, "rule_severities": {{{severities}}}}}}}, "net_settings": {{"classes": [{{"name": "Default", "clearance": 0.2, "track_width": 0.2, "via_diameter": 0.6, "via_drill": 0.3}}]}}}}"#);
    std::fs::write(dir.join("b.kicad_pro"), settings).unwrap();
    std::fs::write(dir.join("b.kicad_dru"), format!("(version 1) {custom}")).unwrap();
    let board = (*import_project(&file).unwrap().project.boards[0]).clone();
    std::fs::remove_dir_all(&dir).ok();
    board
}

fn track(layer: &str, y: f64, width: f64, net: &str) -> String {
    format!("(segment (start 0 {y}) (end 5 {y}) (width {width}) (layer \"{layer}\") (net \"{net}\"))")
}

fn via(x: f64, size: f64, net: &str) -> String {
    format!("(via (at {x} 20) (size {size}) (drill 0.3) (layers \"F.Cu\" \"B.Cu\") (net \"{net}\"))")
}

fn found(b: &Board, kind: coppercraft_drc::Kind) -> usize {
    coppercraft_drc::check(b).iter().filter(|v| v.kind == kind).count()
}

/// Vias 0.1 mm apart, and tracks 0.3 mm apart on an inner layer and on the top one.
#[test]
fn a_custom_rule_holds_on_its_layers_only() {
    use coppercraft_drc::Kind::Clearance;
    let items = [via(0.0, 0.6, "A"), via(0.7, 0.6, "B"), track("In1.Cu", 0.0, 0.2, "A"), track("In1.Cu", 0.5, 0.2, "B"), track("F.Cu", 0.0, 0.2, "A"), track("F.Cu", 0.5, 0.2, "B")].concat();
    let count = |custom: &str| found(&made("layers", &items, "", "", custom), Clearance);
    assert_eq!(count(""), 1);
    for layer in ["inner", "outer", "\"F.Cu\"", "\"In1.Cu\"", "\"Power\""] {
        let rule = |gap: &str| count(&format!("(rule r (layer {layer}) (constraint clearance (min {gap})))"));
        assert_eq!((rule("0.05mm"), rule("0.5mm")), (1, 2), "{layer}");
    }
    assert_eq!(count("(rule r (constraint clearance (min 0.05mm)))"), 0);
}

#[test]
fn a_custom_rule_with_no_least_size_keeps_the_boards() {
    use coppercraft_drc::Kind;
    let items = [track("F.Cu", 0.0, 0.1, "A"), track("F.Cu", 5.0, 0.6, "A"), via(0.0, 0.4, "A")].concat();
    let board = |severities: &str| made("limits", &items, r#""min_track_width": 0.15, "min_via_diameter": 0.5, "min_through_hole_diameter": 0.35"#, severities,
        "(rule w (constraint track_width (max 0.5mm))) (rule v (constraint via_diameter (max 2mm))) (rule h (constraint hole_size (max 2mm)))");
    let b = board("");
    assert_eq!((found(&b, Kind::Width), found(&b, Kind::ViaSize), found(&b, Kind::Hole)), (2, 1, 1));
    // KiCad 10 checks the diameter of vias also where that is set to Ignore.
    assert_eq!(found(&board(r#""via_diameter": "ignore""#), Kind::ViaSize), 1);
}

#[test]
fn a_custom_rule_allows_smaller_holes_than_the_board() {
    use coppercraft_drc::Kind;
    let holes = |custom: &str, severities: &str| {
        let b = made("holes", &via(0.0, 0.6, "A").replace("(drill 0.3)", "(drill 0.25)"), r#""min_through_hole_diameter": 0.3"#, severities, custom);
        (found(&b, Kind::ViaSize), found(&b, Kind::Hole))
    };
    assert_eq!(holes("", ""), (0, 1));
    assert_eq!(holes("(rule r (constraint hole_size (min 0.2mm)))", ""), (0, 0));
    assert_eq!(holes("(rule r (constraint hole_size (min 0.28mm)))", ""), (0, 1));
    assert_eq!(holes("", r#""drill_out_of_range": "ignore""#), (0, 0));
}

/// Rules for a net each, and rules of the same kind that all hold for one net, above three net classes.
#[test]
fn many_custom_rules_stay_few() {
    use coppercraft_drc::Kind;
    let class = |name: &str, width: f64, via: f64| format!(r#"{{"name": "{name}", "track_width": {width}, "via_diameter": {via}, "via_drill": 0.3}}"#);
    let classes = [class("Default", 0.2, 0.6), class("P", 0.5, 0.8), class("Q", 0.6, 0.9), class("R", 0.7, 1.0)].join(", ");
    let project = format!(r#"{{"board": {{"design_settings": {{"rules": {{"min_track_width": 0.1, "min_via_diameter": 0.4}}}}}}, "net_settings": {{"classes": [{classes}],
        "netclass_patterns": [{{"netclass": "P", "pattern": "n0"}}, {{"netclass": "Q", "pattern": "n1"}}, {{"netclass": "R", "pattern": "n2"}}]}}}}"#);
    let open = |custom: &str| {
        let dir = temp_dir("many");
        let items = [track("F.Cu", 0.0, 0.15, "n0"), track("F.Cu", 5.0, 0.15, "n30"), track("F.Cu", 10.0, 0.15, "other"), via(0.0, 0.45, "n1"), via(5.0, 0.45, "other")].concat();
        std::fs::write(dir.join("b.kicad_pcb"), format!("{HEAD}{items})\n")).unwrap();
        std::fs::write(dir.join("b.kicad_pro"), &project).unwrap();
        std::fs::write(dir.join("b.kicad_dru"), format!("(version 1)\n{custom}")).unwrap();
        let start = std::time::Instant::now();
        let r = import_project(&dir.join("b.kicad_pcb")).unwrap();
        println!("{} rules in {:?}", r.project.boards[0].rules.len(), start.elapsed());
        std::fs::remove_dir_all(&dir).ok();
        r
    };
    let rules = |n: usize, net: &dyn Fn(usize) -> String, limits: &dyn Fn(usize) -> String| (0..n).map(|i| format!("(rule r{i} {} (condition \"{}\"))\n", limits(i), net(i))).collect::<String>();
    let own = |i: usize| format!("A.NetName == 'n{i}'");
    let least = |_: usize| "(constraint track_width (min 0.2mm)) (constraint via_diameter (min 0.5mm) (opt 0.6mm))".to_string();
    let r = open(&rules(40, &own, &least));
    let b = &r.project.boards[0];
    assert!(b.rules.len() < 400, "{}", b.rules.len());
    assert_eq!((found(b, Kind::Width), found(b, Kind::ViaSize)), (2, 1));
    assert!(!r.warnings.iter().any(|w| w.contains("is not checked here")), "{:?}", r.warnings);
    // The same limits for things that can be the same, and at last one that differs.
    let like = |i: usize| format!("A.NetName == 'n*{}'", "?".repeat(i % 7));
    let r = open(&rules(40, &like, &least));
    assert!(r.project.boards[0].rules.len() < 400, "{}", r.project.boards[0].rules.len());
    // Each says something else of what the others leave out: there is no short way to say it.
    let each = |i: usize| format!("(constraint via_diameter ({} {}mm))", ["min", "opt", "max"][i % 3], [0.4, 0.6, 1.5][i % 3] + i as f64 / 100.0);
    let r = open(&rules(40, &like, &each));
    assert!(r.project.boards[0].rules.len() < 4100, "{}", r.project.boards[0].rules.len());
    assert!(r.warnings.iter().any(|w| w.contains("b.kicad_dru is not checked here, because") && w.contains("more than 4000 rules")), "{:?}", r.warnings);
}

/// A net class with a pair width other than its track width: pairs are routed at the first.
#[test]
fn a_pair_is_routed_at_the_pair_width_of_its_class() {
    let dir = temp_dir("pair-width");
    let pad = |name: &str, (x, y): (f64, f64), net: &str, n: u32| format!("(pad \"{name}\" thru_hole circle (at {x} {y}) (size 0.8 0.8) (drill 0.4) (layers \"*.Cu\") (net \"{net}\") (uuid \"00000000-0000-4000-8000-0000000000{n}\"))");
    let part = |name: &str, x: f64, side: f64, n: u32| format!("(footprint \"X\" (layer \"F.Cu\") (uuid \"00000000-0000-4000-8000-0000000000{n}\") (at {x} 10) (property \"Reference\" \"{name}\" (at 0 0 0) (layer \"F.SilkS\") (uuid \"00000000-0000-4000-8000-0000000000{}\")) {}{})", n + 1, pad("1", (side, -0.75), "USB_P", n + 2), pad("2", (side, 0.75), "USB_N", n + 3));
    let head = HEAD.replace("(2 \"B.Cu\" signal)", "(4 \"In1.Cu\" signal) (6 \"In2.Cu\" signal) (2 \"B.Cu\" signal)");
    std::fs::write(dir.join("b.kicad_pcb"), format!("{head}{}{})\n", part("J1", 10.0, 2.0, 10), part("U1", 40.0, -2.0, 20))).unwrap();
    std::fs::write(dir.join("b.kicad_pro"), r#"{"net_settings": {"classes": [{"name": "Default", "clearance": 0.1, "track_width": 0.2, "diff_pair_width": 0.3, "diff_pair_gap": 0.2},
        {"name": "Usb", "track_width": 0.25, "diff_pair_width": 0.18, "diff_pair_gap": 0.125}], "netclass_patterns": [{"netclass": "Usb", "pattern": "USB_*"}]}}"#).unwrap();
    let project = import_project(&dir.join("b.kicad_pcb")).unwrap().project;
    std::fs::remove_dir_all(&dir).ok();
    for layer in 0..4 {
        let mut s = coppercraft_engine::session();
        s.project = project.clone();
        s.run("pcb.route.diff_pair", serde_json::json!({"from": "J1", "to": "U1", "nets": ["USB_P", "USB_N"], "layer": layer})).unwrap();
        let b = &s.project.boards[0];
        let widths: Vec<i64> = b.items.iter().filter_map(|i| match &i.kind { Kind::Track { width, .. } => Some(*width), _ => None }).collect();
        assert!(!widths.is_empty() && widths.iter().all(|w| *w == 180_000), "layer {layer}: {widths:?}");
        assert_eq!((found(b, coppercraft_drc::Kind::DiffPair), found(b, coppercraft_drc::Kind::Width)), (0, 0), "layer {layer}");
    }
}

/// Two pads of the name 1, of which one has a clearance, and a pad that asks a solid zone for a relief.
#[test]
fn pads_keep_their_clearance_and_the_reliefs_of_a_solid_zone() {
    let pad = |name: &str, x: f64, more: &str, n: u32| format!("(pad \"{name}\" smd rect (at {x} 0) (size 1 1) (layers \"F.Cu\" \"F.Mask\") (net \"N\") {more} (uuid \"00000000-0000-4000-8000-00000000000{n}\"))");
    let part = format!("(footprint \"X\" (layer \"F.Cu\") (uuid \"00000000-0000-4000-8000-000000000009\") (at 10 10) (property \"Reference\" \"U1\" (at 0 0 0) (layer \"F.SilkS\") (uuid \"00000000-0000-4000-8000-000000000008\")) {}{}{})",
        pad("1", 0.0, "(clearance 0.7)", 1), pad("1", 3.0, "", 2), pad("2", 6.0, "(zone_connect 1)", 3));
    let zone = "(zone (net \"N\") (layer \"F.Cu\") (uuid \"00000000-0000-4000-8000-000000000007\") (connect_pads yes (clearance 0.2)) (min_thickness 0.25) (fill yes (thermal_gap 0.6) (thermal_bridge_width 0.5)) (polygon (pts (xy 0 0) (xy 30 0) (xy 30 30) (xy 0 30))))";
    let b = made("reliefs", &format!("{part}{zone}"), "", "", "");
    assert_eq!(b.pad_classes.iter().find(|c| c.name == "PadClearance_0.7mm").map(|c| c.pads.join(" ")), Some("U1-1".into()));
    let join = b.rules.iter().find(|r| r.name() == "PadConnect_1").unwrap();
    let size = |k: &str| join.length(k).map(|l| l.0);
    assert_eq!((join.get("CONNECTSTYLE"), size("AIRGAPWIDTH"), size("RELIEFCONDUCTORWIDTH")), (Some("Relief"), Some(600_000), Some(500_000)));
}
