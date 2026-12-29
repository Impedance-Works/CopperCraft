//! KiCad's Gerbers of a board file compared with ours.

use super::common::{out_text, run};
use super::raster::{Raster, differences, layers, raster};
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::sexpr::Node;
use coppercraft_model::geom::{Point, Polygon, Rect, distance_to_segment, pt};
use coppercraft_model::pcb::{Board, Edge, Kind, Layer, RuleKind};
use coppercraft_shapes::{Copper, Place};
use std::collections::{BTreeSet, HashMap};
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
        let on = match *l {
            Layer::TopOverlay => "Legend Top",
            Layer::BottomOverlay => "Legend Bottom",
            Layer::TopSolder => "Mask Top",
            Layer::BottomSolder => "Mask Bottom",
            Layer::Copper(0) => "Copper Top",
            Layer::Copper(_) => "Copper",
            Layer::OUTLINE_MARKS => "Profile",
            _ => return false,
        };
        what.starts_with(on) && ring.contains(p)
    })
}

/// Whether `p` is on the board's edge itself or that of a cutout. A text's box hides no difference
/// there, so an edge lost under a mark in the profile is still seen.
fn on_edge(board: &Board, p: Point) -> bool {
    let near = |a, b| distance_to_segment(p, a, b) <= 150_000.0;
    board.outline.iter().chain(board.cutouts.iter().flatten()).any(|e| match e {
        Edge::Line { a, b } => near(*a, *b),
        Edge::Arc { arc } => {
            let at = |i: u32| Point::polar(arc.centre, arc.radius, arc.start + arc.sweep * f64::from(i) / 72.0);
            (0..72).any(|i| near(at(i), at(i + 1)))
        }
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
pub struct Apart {
    pub what: String,
    pub n: usize,
    pub some: String,
    /// Where, and whether KiCad has something there.
    #[allow(dead_code)]
    pub at: Vec<(Point, bool)>,
}

/// A layer as KiCad and as we plot it.
struct Pair {
    area: Rect,
    kicad: Raster,
    ours: Raster,
}

pub const PIXEL: i64 = 40_000;

/// The names KiCad plots a board's `count` copper layers under, top to bottom.
pub fn kicad_copper_layers(count: usize) -> Vec<String> {
    (0..count).map(|i| if i == 0 { "F.Cu".to_string() } else if i + 1 == count { "B.Cu".to_string() } else { format!("In{i}.Cu") }).collect()
}

impl Pair {
    fn of(k: &coppercraft_gerber::read::Layer, o: &coppercraft_gerber::read::Layer) -> Pair {
        let area = match (k.objs.is_empty(), o.objs.is_empty()) {
            (true, true) => Rect::new(Point::ZERO, Point::ZERO),
            (true, _) => o.extent(),
            (_, true) => k.extent(),
            _ => {
                let (mut area, other) = (k.extent(), o.extent());
                area.add(other.min);
                area.add(other.max);
                area
            }
        };
        Pair { area, kicad: raster(k, area, PIXEL), ours: raster(o, area, PIXEL) }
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
/// the holes only one of the two drills. Ours are of the `design`, or else of what we read from `board`.
pub fn plotted_apart(cli: &Path, board: &Path, design: Option<&Board>, dir: &Path) -> Vec<Apart> {
    let (theirs, ours) = (dir.join("kicad"), dir.join("ours"));
    std::fs::create_dir_all(&theirs).unwrap();
    let imported = import_project(board).unwrap();
    let design = design.unwrap_or(&imported.project.boards[0]);
    let mut plot_layers = kicad_copper_layers(Copper::of(design).count());
    plot_layers.extend(["F.Mask", "B.Mask", "F.Paste", "B.Paste", "F.SilkS", "B.SilkS", "Edge.Cuts"].iter().map(|l| l.to_string()));
    let layers_arg = plot_layers.join(",");
    // The folder's name needs its last slash for the drill files.
    let to = format!("{}/", theirs.display());
    let gerbers = ["pcb", "export", "gerbers", "--layers", &layers_arg, "--no-protel-ext", "--subtract-soldermask", "-o", &to, board.to_str().unwrap()];
    let o = run(cli, &gerbers);
    assert!(o.status.success(), "{}", out_text(&o));
    let o = run(cli, &["pcb", "export", "drill", "--excellon-separate-th", "-o", &to, board.to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    coppercraft_gerber::export(design, &ours, &coppercraft_gerber::Options { absolute: true, ..Default::default() }).unwrap();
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
    let letters = texts(design, &wide);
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
    let masks: Vec<_> = theirs.iter().filter(|((w, _), _)| sliver.is_some() && w.starts_with("Mask")).filter_map(|((w, _), k)| Some((w, Pair::of(k, ours_of(w)?)))).collect();
    let mut seen = BTreeSet::new();
    for ((what, file), k) in &theirs {
        seen.insert(what.clone());
        let Some(o) = ours_of(what) else {
            out.push(Apart { what: what.clone(), n: usize::MAX, some: format!("we have no {file}"), at: vec![] });
            continue;
        };
        let pair = Pair::of(k, o);
        let min = pair.area.min;
        let mut at: Vec<_> = differences(&pair.kicad, &pair.ours).iter().map(|(x, y)| (pt(min.x + *x as i64 * PIXEL, min.y + *y as i64 * PIXEL), pair.kicad.bits[y * pair.kicad.width + x])).collect();
        at.retain(|(p, _)| !in_text(&letters, what, *p) || what.starts_with("Profile") && on_edge(design, *p));
        // Slivers of mask that KiCad takes away, and the silk of ours that stands on them.
        if let Some(least) = sliver {
            let side = what.rsplit(' ').next().unwrap();
            at.retain(|(p, kicad)| !masks.iter().any(|(w, m)| w.ends_with(side) && *kicad == what.starts_with("Mask") && (what.starts_with("Mask") || what.starts_with("Legend")) && m.sliver(*p, least.0)));
        }
        let say = |(p, k): &(Point, bool)| format!("{:.2},{:.2} {}", p.x as f64 / 1e6, -p.y as f64 / 1e6, if *k { "KiCad" } else { "ours" });
        let some: Vec<String> = at.iter().step_by((at.len() / 6).max(1)).take(6).map(say).collect();
        out.push(Apart { what: what.clone(), n: at.len(), some: some.join("; "), at });
    }
    for ((what, file), _) in &ours {
        if !seen.contains(what) {
            out.push(Apart { what: what.clone(), n: usize::MAX, some: format!("KiCad has no {file}"), at: vec![] });
        }
    }
    out
}
