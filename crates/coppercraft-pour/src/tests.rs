use super::*;
use coppercraft_geom::{pt, segment_distance};
use coppercraft_model::pcb::{Item, NetId, Pour, RegionKind, Text, TextFont};
use crate::flat::Geo;

mod inner;
mod joined;
mod nested;
mod scoped;

fn led() -> Board {
    let mut s = coppercraft_engine::session();
    s.run_script(&serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap()).unwrap();
    (*s.project.boards[0]).clone()
}

fn next_id(b: &Board) -> Id {
    Id(b.items.iter().map(|i| i.id.0).chain(b.components.iter().map(|c| c.id.0)).max().unwrap_or(0) + 1)
}

fn add_pour(b: &mut Board, layer: Layer, net: Option<NetId>, a: Point, c: Point) -> Id {
    let id = next_id(b);
    let outline = vec![a, pt(c.x, a.y), c, pt(a.x, c.y)];
    b.items.push(Item { id, origin: None, net: None, kind: Kind::Pour(Pour { name: "P".into(), layer, outline, net, order: 0, remove_islands: true, settings: Default::default(), fill: Default::default(), poured: 0 }) }.into());
    id
}

fn track(b: &mut Board, layer: Layer, net: Option<NetId>, a: Point, c: Point, width: Coord) {
    let id = next_id(b);
    b.items.push(Item { id, origin: None, net, kind: Kind::Track { layer, a, b: c, width } }.into());
}

fn stored(b: &Board, id: Id) -> &[Polygon] {
    match &b.items.iter().find(|i| i.id == id).unwrap().kind {
        Kind::Pour(p) => &p.fill,
        _ => unreachable!(),
    }
}

fn pour_mut(b: &mut Board, id: Id) -> &mut Pour {
    match &mut b.items.iter_mut().find(|i| i.id == id).unwrap().kind { Kind::Pour(p) => p, _ => unreachable!() }
}

fn rng(mut seed: u64) -> impl FnMut(u64) -> f64 {
    move |to: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % to) as f64
    }
}

fn inside(fill: &[Polygon], p: Point) -> bool {
    fill.iter().any(|g| g.contains(p))
}

fn edges(fill: &[Polygon]) -> Vec<(Point, Point)> {
    let mut v = vec![];
    for g in fill {
        for r in std::iter::once(&g.outline).chain(&g.holes) {
            for i in 0..r.len() {
                v.push((r[i], r[(i + 1) % r.len()]));
            }
        }
    }
    v
}

/// Edge-to-edge gap between the fill and a copper object, or a negative value when they overlap.
fn gap(fill: &[Polygon], c: &Cu) -> f64 {
    let fe = edges(fill);
    let (segs, r, probe): (Vec<(Point, Point)>, f64, Point) = match &c.geo {
        Geo::Cap(a, b, r) => (vec![(*a, *b)], *r, *a),
        Geo::Poly(rings) => {
            let o = &rings[0];
            ((0..o.len()).map(|i| (o[i], o[(i + 1) % o.len()])).collect(), 0.0, o[0])
        }
    };
    if inside(fill, probe) {
        return -1.0;
    }
    let mut best = f64::INFINITY;
    for &(a, b) in &segs {
        for &(c, d) in &fe {
            best = best.min(segment_distance(a, b, c, d));
        }
    }
    best - r
}

fn area(fill: &[Polygon]) -> f64 {
    fill.iter().map(Polygon::area).sum()
}

#[test]
fn gnd_pour_on_led_board() {
    let mut b = led();
    let gnd = b.net("GND").unwrap();
    let vin = b.net("VIN").unwrap();
    let layers = Copper::of(&b).0;
    let bottom = *layers.last().unwrap();
    let id = add_pour(&mut b, bottom, Some(gnd), pt(mm(-1.0), mm(-1.0)), pt(mm(26.0), mm(16.0)));
    // A VIN ring on the bottom fences in a patch of fill with no GND copper: an island.
    let (x0, y0, x1, y1) = (mm(14.0), mm(11.0), mm(18.0), mm(14.0));
    let corners = [pt(x0, y0), pt(x1, y0), pt(x1, y1), pt(x0, y1)];
    for i in 0..4 {
        track(&mut b, bottom, Some(vin), corners[i], corners[(i + 1) % 4], mm(0.3));
    }
    let island = pt(mm(16.0), mm(12.5));

    let s = Settings::from_board(&b);
    repour_all_with(&mut b, &s).unwrap();
    let fill = stored(&b, id).to_vec();
    assert!(!fill.is_empty());
    assert!(!inside(&fill, island), "the fenced-in island is removed");

    // No fill within clearance of other-net copper, and none outside the board edge clearance.
    let pos = layers.len() - 1;
    let cu: Vec<Cu> = flat::flatten(&b, s.tolerance).into_iter().filter(|c| c.layer == pos && !matches!(b.items.get(c.item.unwrap_or(usize::MAX)).map(|i| &i.kind), Some(Kind::Pour(_)))).collect();
    let mut others = 0;
    for c in cu.iter().filter(|c| c.net != Some(gnd) || matches!(c.role, Role::Hole(false))) {
        others += 1;
        let g = gap(&fill, c);
        assert!(g >= s.clearance as f64 - 1.0, "fill {g} nm from other-net copper");
    }
    assert!(others >= 4, "VIN ring and J1's other pad are obstacles");
    for (a, c) in edges(&fill) {
        for p in [a, c] {
            assert!(p.x >= s.edge_clearance - 1 && p.x <= mm(25.0) - s.edge_clearance + 1, "{p:?}");
            assert!(p.y >= s.edge_clearance - 1 && p.y <= mm(15.0) - s.edge_clearance + 1, "{p:?}");
        }
    }

    // GND pads on the bottom get spokes across an air gap; the diagonals stay clear.
    let Connect::Relief { air_gap, .. } = s.pads else { panic!("default is relief") };
    let pads: Vec<&Cu> = cu.iter().filter(|c| c.role == Role::Pad && c.net == Some(gnd)).collect();
    assert!(!pads.is_empty(), "the LED board has a GND through-hole pad");
    for p in &pads {
        let mut spokes = 0;
        for k in 0..4 {
            let a = (p.angle + 90.0 * k as f64).to_radians();
            let d = (a.cos(), a.sin());
            let at = p.geo.reach(p.at, d) + air_gap as f64 / 2.0;
            if inside(&fill, pt(p.at.x + (d.0 * at) as Coord, p.at.y + (d.1 * at) as Coord)) {
                spokes += 1;
            }
            let a = a + std::f64::consts::FRAC_PI_4;
            let d = (a.cos(), a.sin());
            let at = p.geo.reach(p.at, d) + air_gap as f64 / 2.0;
            assert!(!inside(&fill, pt(p.at.x + (d.0 * at) as Coord, p.at.y + (d.1 * at) as Coord)), "air gap on the diagonal");
        }
        assert!(spokes >= 2, "pad at {:?} has {spokes} spokes", p.at);
    }

    // Roughly the board less its obstacles.
    let board_area = to_mm2(mm(25.0) as f64 * mm(15.0) as f64);
    let a = to_mm2(area(&fill));
    assert!(a > 0.75 * board_area && a < board_area, "fill {a:.1} mm2 of {board_area:.1} mm2");

    // The board still passes DRC with the fill in place.
    let v = coppercraft_drc::check(&b);
    let bad: Vec<_> = v.iter().filter(|v| matches!(v.kind, coppercraft_drc::Kind::Clearance | coppercraft_drc::Kind::Short | coppercraft_drc::Kind::EdgeClearance)).map(|v| &v.message).collect();
    assert!(bad.is_empty(), "{bad:#?}");

    // The gerber copper carries the fill as regions.
    let files = coppercraft_gerber::render(&b, &coppercraft_gerber::Options::default());
    let bcu = files.iter().find(|f| f.0.ends_with("B_Cu.gbr")).unwrap();
    assert!(bcu.1.contains("G36"));

    // With island removal off, the fenced patch is filled.
    let mut b2 = b.clone();
    let keep = Settings { remove_islands: false, ..s.clone() };
    repour(&mut b2, id, &keep).unwrap();
    assert!(inside(stored(&b2, id), island));
}

fn to_mm2(nm2: f64) -> f64 {
    nm2 / 1e12
}

fn plain() -> Board {
    Board { nets: vec![coppercraft_model::pcb::Net { name: "A".into() }, coppercraft_model::pcb::Net { name: "B".into() }], ..Default::default() }
}

#[test]
fn a_keepout_for_some_kinds_only_cuts_the_copper_it_forbids() {
    use coppercraft_model::pcb::{KeepOutKinds, KeptOut};
    let fills = |kinds: Option<Vec<KeptOut>>| {
        let mut b = plain();
        let id = add_pour(&mut b, Layer::Copper(0), Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
        track(&mut b, Layer::Copper(0), Some(NetId(0)), pt(mm(1.0), mm(1.0)), pt(mm(9.0), mm(1.0)), mm(0.2));
        let area = next_id(&b);
        let ring = vec![pt(mm(4.0), mm(4.0)), pt(mm(6.0), mm(4.0)), pt(mm(6.0), mm(6.0)), pt(mm(4.0), mm(6.0))];
        b.items.push(Item { id: area, origin: None, net: None, kind: Kind::Region { layer: Layer::Copper(0), polygon: coppercraft_geom::Polygon::new(ring), kind: RegionKind::KeepOut } }.into());
        b.keepout_kinds = kinds.map(|kinds| vec![KeepOutKinds { id: area, kinds, owner: coppercraft_model::pcb::KeepOutOwner::Board }]).unwrap_or_default();
        repour_all(&mut b).unwrap();
        inside(stored(&b, id), pt(mm(5.0), mm(5.0)))
    };
    assert!(fills(Some(vec![KeptOut::Via])), "a keepout for vias only lets the pour through");
    assert!(!fills(Some(vec![KeptOut::Copper])), "a keepout for pours keeps the pour out");
    assert!(!fills(None), "a keepout for everything keeps the pour out");
}

// A placed footprint keeps its library's item ids, so its keepout can have the id of a board keepout
// whose kinds an import recorded.
#[test]
fn a_footprint_keepout_does_not_take_the_kinds_of_a_board_keepout_with_its_id() {
    use coppercraft_model::pcb::{Component, Footprint, KeepOutKinds, KeptOut};
    let square = |x: f64| coppercraft_geom::Polygon::new(vec![pt(mm(x), mm(4.0)), pt(mm(x + 2.0), mm(4.0)), pt(mm(x + 2.0), mm(6.0)), pt(mm(x), mm(6.0))]);
    let keepout = |x| Kind::Region { layer: Layer::Copper(0), polygon: square(x), kind: RegionKind::KeepOut };
    let mut b = plain();
    let pour = add_pour(&mut b, Layer::Copper(0), Some(NetId(0)), pt(0, 0), pt(mm(20.0), mm(10.0)));
    track(&mut b, Layer::Copper(0), Some(NetId(0)), pt(mm(1.0), mm(1.0)), pt(mm(19.0), mm(1.0)), mm(0.2));
    let id = next_id(&b);
    b.items.push(Item { id, origin: None, net: None, kind: keepout(3.0) }.into());
    b.keepout_kinds = vec![KeepOutKinds { id, kinds: vec![KeptOut::Via], owner: coppercraft_model::pcb::KeepOutOwner::Board }];
    let footprint = Footprint { items: vec![Item { id, origin: None, net: None, kind: keepout(0.0) }], ..Default::default() };
    b.components.push(Component { id: Id(id.0 + 1), origin: None, designator: "U1".into(), placement: coppercraft_model::geom::BoardPlacement { at: pt(mm(12.0), 0), ..Default::default() }, footprint, params: vec![], unique_id: String::new(), locked: false, part: String::new() }.into());
    repour_all(&mut b).unwrap();
    assert!(!inside(stored(&b, pour), pt(mm(13.0), mm(5.0))), "the part's keepout keeps the pour out");
    // The other way round: the part's is looser, and the board's is for everything.
    b.keepout_kinds[0].owner = coppercraft_model::pcb::KeepOutOwner::Component(Id(id.0 + 1));
    repour_all(&mut b).unwrap();
    assert!(inside(stored(&b, pour), pt(mm(13.0), mm(5.0))), "the part's keepout lets the pour in");
    assert!(!inside(stored(&b, pour), pt(mm(4.0), mm(5.0))), "the board's keeps it out");
}

#[test]
fn narrow_sliver_is_removed() {
    // A pour 10 x 10 mm on net A with a B track running 0.4 mm inside its top edge: the strip
    // left above the track's clearance is 0.4 - 0.1 - 0.254 = 0.046 mm, under the minimum width.
    let mut b = plain();
    let id = add_pour(&mut b, Layer::Copper(0), Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    track(&mut b, Layer::Copper(0), Some(NetId(1)), pt(mm(-1.0), mm(9.6)), pt(mm(11.0), mm(9.6)), mm(0.2));
    track(&mut b, Layer::Copper(0), Some(NetId(0)), pt(mm(5.0), mm(2.0)), pt(mm(5.0), mm(3.0)), mm(0.2));
    let s = Settings::default();
    let fill = pour(&b, id, &s).unwrap();
    assert_eq!(fill.len(), 1, "only the main body is left");
    assert!(!inside(&fill, pt(mm(5.0), mm(9.98))));
    assert!(inside(&fill, pt(mm(5.0), mm(5.0))));
    let raw = pour(&b, id, &Settings { min_width: 0, remove_islands: false, ..s }).unwrap();
    assert!(inside(&raw, pt(mm(5.0), mm(9.98))), "without neck removal the sliver stays");
}

#[test]
fn earlier_pour_is_an_obstacle_and_errors_name_the_fix() {
    let mut b = plain();
    let first = add_pour(&mut b, Layer::Copper(0), Some(NetId(1)), pt(0, 0), pt(mm(5.0), mm(5.0)));
    let second = add_pour(&mut b, Layer::Copper(0), Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    if let Kind::Pour(p) = &mut b.items[1].kind {
        p.order = 1;
        p.remove_islands = false;
    }
    if let Kind::Pour(p) = &mut b.items[0].kind {
        p.remove_islands = false;
    }
    repour_all(&mut b).unwrap();
    let (f1, f2) = (stored(&b, first).to_vec(), stored(&b, second).to_vec());
    assert!(inside(&f1, pt(mm(2.0), mm(2.0))) && !inside(&f2, pt(mm(2.0), mm(2.0))));
    assert!(inside(&f2, pt(mm(8.0), mm(8.0))));
    assert!(!inside(&f2, pt(mm(5.1), mm(2.0))), "clearance around the first pour");
    assert_eq!(pour(&b, Id(999), &Settings::default()), Err(Error::NoPour(Id(999))));
    let message = Error::NoPour(Id(999)).to_string();
    assert!(message.contains("999") && message.contains("list the board items"), "{message}");
}

/// Set `COPPERCRAFT_POUR_SVG=path` to draw the LED board's bottom GND pour for a visual check.
#[test]
fn svg_dump() {
    let Ok(path) = std::env::var("COPPERCRAFT_POUR_SVG") else {
        coppercraft_skips::skip("svg_dump", "COPPERCRAFT_POUR_SVG");
        return;
    };
    let mut b = led();
    let gnd = b.net("GND");
    let bottom = *Copper::of(&b).0.last().unwrap();
    let id = add_pour(&mut b, bottom, gnd, pt(mm(-1.0), mm(-1.0)), pt(mm(26.0), mm(16.0)));
    repour_all(&mut b).unwrap();
    let cu = flat::flatten(&b, 5000);
    let y = |v: Coord| (mm(15.0) - v) as f64 / 1e4;
    let mut svg = String::from("<svg xmlns='http://www.w3.org/2000/svg' viewBox='-10 -10 2520 1520' width='1260' height='760'><rect x='-10' y='-10' width='2520' height='1520' fill='#111'/>");
    for g in stored(&b, id) {
        svg += "<path fill='#3a6' fill-rule='evenodd' d='";
        for r in std::iter::once(&g.outline).chain(&g.holes) {
            for (i, p) in r.iter().enumerate() {
                svg += &format!("{}{:.1},{:.1} ", if i == 0 { "M" } else { "L" }, p.x as f64 / 1e4, y(p.y));
            }
            svg += "Z ";
        }
        svg += "'/>";
    }
    for c in cu.iter().filter(|c| c.layer == 1 && c.item.is_none_or(|i| !matches!(b.items[i].kind, Kind::Pour(_)))) {
        let col = if c.net == gnd { "#fc4" } else { "#e44" };
        match &c.geo {
            Geo::Cap(a, e, r) => svg += &format!("<line x1='{:.1}' y1='{:.1}' x2='{:.1}' y2='{:.1}' stroke='{col}' stroke-width='{:.1}' stroke-linecap='round' opacity='0.8'/>", a.x as f64 / 1e4, y(a.y), e.x as f64 / 1e4, y(e.y), 2.0 * r / 1e4),
            Geo::Poly(rs) => svg += &format!("<polygon fill='{col}' opacity='0.8' points='{}'/>", rs[0].iter().map(|p| format!("{:.1},{:.1}", p.x as f64 / 1e4, y(p.y))).collect::<Vec<_>>().join(" ")),
        }
    }
    svg += "</svg>";
    std::fs::write(path, svg).unwrap();
}

#[test]
fn the_box_round_outline_text_on_copper_covers_what_is_drawn() {
    let mut b = led();
    let height = 2_000_000;
    for text in ["1.1", "111"] {
        b.items.clear();
        b.components.clear();
        let font = TextFont::TrueType { family: "JetBrains Mono".into(), bold: false, italic: false };
        let id = next_id(&b);
        b.items.push(Item { id, origin: None, net: None, kind: Kind::Text(Text { layer: Layer::Copper(0), at: pt(0, 0), text: text.into(), height, width: None, stroke: 0, angle: 0.0, mirror: false, font, text_box: None }) }.into());
        let cu = crate::flat::flatten(&b, 100);
        let (lo, hi) = cu.iter().map(|c| c.geo.bounds()).reduce(|a, c| (pt(a.0.x.min(c.0.x), a.0.y.min(c.0.y)), pt(a.1.x.max(c.1.x), a.1.y.max(c.1.y)))).unwrap();
        let drawn = coppercraft_shapes::ttf::outlines(text, "JetBrains Mono", false, false, height, false);
        assert!(!drawn.is_empty());
        for p in drawn.iter().flat_map(|g| &g.outline) {
            assert!(p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y, "{text}: {p:?} is outside {lo:?} {hi:?}");
        }
    }
}

/// The tail of a small letter is copper too, so a pour keeps clear of it.
#[test]
fn the_box_round_stroke_text_on_copper_covers_its_tails() {
    let mut b = led();
    b.items.clear();
    b.components.clear();
    let (id, height, stroke) = (next_id(&b), 2_000_000, 200_000);
    b.items.push(Item { id, origin: None, net: None, kind: Kind::Text(Text { layer: Layer::Copper(0), at: pt(0, 0), text: "Hygj".into(), height, width: None, stroke, angle: 0.0, mirror: false, font: TextFont::Stroke, text_box: None }) }.into());
    let low = crate::flat::flatten(&b, 100).iter().map(|c| c.geo.bounds().0.y).min().unwrap();
    let drawn = coppercraft_model::stroke_font::strokes("Hygj", height, false).iter().map(|(a, b)| a.y.min(b.y)).min().unwrap() - stroke / 2;
    assert!(drawn < -height / 4 && low <= drawn, "{low} {drawn}");
}

/// The stroke font Altium writes is wider than CopperCraft's own: the pour keeps the gap it asks
/// from the text the new Altium file shows, and leaves copper far from it.
#[test]
fn a_pour_clears_the_stroke_text_a_new_altium_file_writes() {
    let mut b = plain();
    let id = add_pour(&mut b, Layer::Copper(0), Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    pour_mut(&mut b, id).remove_islands = false;
    let text = Text { layer: Layer::Copper(0), at: pt(mm(1.0), mm(4.0)), text: "1111".into(), height: mm(1.0), width: None, stroke: mm(0.15), angle: 0.0, mirror: false, font: TextFont::Stroke, text_box: None };
    let tid = next_id(&b);
    b.items.push(Item { id: tid, origin: None, net: None, kind: Kind::Text(text.clone()) }.into());
    repour_all(&mut b).unwrap();
    let fill = stored(&b, id);
    let s = Settings::default();
    let written = Text { font: TextFont::StrokeAltium, width: None, ..text };
    let mut gap = f64::INFINITY;
    for (a, c) in coppercraft_shapes::font::board_text(&written) {
        for p in [a, c, pt((a.x + c.x) / 2, (a.y + c.y) / 2)] {
            assert!(!inside(fill, p), "the written text at {p:?} lies in the pour");
        }
        for (u, v) in edges(fill) {
            gap = gap.min(segment_distance(a, c, u, v) - text.stroke as f64 / 2.0);
        }
    }
    assert!(gap >= s.clearance as f64, "the written text is only {gap} nm from the pour, under its clearance {}", s.clearance);
    assert!(inside(fill, pt(mm(7.0), mm(2.0))), "copper far from the text stays");
}

/// Two copper layers of tracks, vias and pads, with four overlapping pours on each.
fn busy() -> (Board, Vec<Id>) {
    let mut b = plain();
    b.nets = ["GND", "VIN", "SIG"].map(|n| coppercraft_model::pcb::Net { name: n.into() }).into();
    let net = |i: i64| Some(NetId((i % 3) as u32));
    for i in 0..12 {
        for layer in [Layer::Copper(0), Layer::Copper(1)] {
            track(&mut b, layer, net(i), pt(mm(3.0) + mm(3.0) * i, mm(4.0)), pt(mm(5.0) + mm(2.0) * i, mm(30.0)), mm(0.3));
        }
        let id = next_id(&b);
        b.items.push(Item { id, origin: None, net: net(i + 1), kind: Kind::Via(coppercraft_model::pcb::Via { at: pt(mm(4.0) + mm(3.0) * i, mm(33.0)), diameter: mm(0.8), hole: mm(0.4), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }) }.into());
    }
    let mut ids = vec![];
    for n in 0..8i64 {
        let x = mm(8.0) * (n / 2);
        let id = add_pour(&mut b, Layer::Copper((n % 2) as u8), net(n / 2), pt(mm(1.0) + x, mm(1.0)), pt(mm(14.0) + x, mm(36.0)));
        // Not the item order, so pouring in the wrong order would show.
        pour_mut(&mut b, id).order = 7 - n as u32;
        ids.push(id);
    }
    (b, ids)
}

/// Every pour's hash and fill.
fn poured(b: &Board) -> Vec<(Id, u64, Vec<Polygon>)> {
    b.items.iter().filter_map(|i| match &i.kind { Kind::Pour(p) => Some((i.id, p.poured, p.fill.to_vec())), _ => None }).collect()
}

#[test]
fn pouring_together_gives_what_pouring_one_at_a_time_gives_at_any_thread_count() {
    let (b, _) = busy();
    let s = Settings::from_board(&b);
    let mut one = b.clone();
    for id in pour_ids(&b) {
        // By the slow way round: a fresh fill, stored, then hashed from the whole board.
        let fill = pour(&one, id, &s).unwrap();
        assert!(!fill.is_empty());
        pour_mut(&mut one, id).fill = fill.into();
        restamp(&mut one, &[id]);
    }
    for threads in [1, 2, 7] {
        let mut many = b.clone();
        assert_eq!(repour_on(&mut many, &pour_ids(&b), &s, false, Some(threads)).unwrap(), pour_ids(&b));
        assert!(poured(&many) == poured(&one), "{threads} threads gave other fills");
        assert_eq!(stale(&many), []);
        // Over fills that are already there, too.
        repour_on(&mut many, &pour_ids(&b), &s, false, Some(threads)).unwrap();
        assert!(poured(&many) == poured(&one), "{threads} threads gave other fills the second time");
    }
}

#[test]
fn repouring_what_changed_gives_what_repouring_all_gives() {
    let (mut b, ids) = busy();
    let s = Settings::from_board(&b);
    repour_all(&mut b).unwrap();
    assert_eq!(repour_changed(&mut b, &ids, &s).unwrap(), []);
    track(&mut b, Layer::Copper(0), Some(NetId(2)), pt(mm(2.0), mm(15.0)), pt(mm(20.0), mm(15.0)), mm(0.5));
    let mut all = b.clone();
    repour_all(&mut all).unwrap();
    let done = repour_changed(&mut b, &ids, &s).unwrap();
    assert!(!done.is_empty() && done.iter().all(|id| ids.iter().position(|i| i == id).unwrap() % 2 == 0), "only the edited layer's pours: {done:?}");
    assert!(poured(&b) == poured(&all));
}

#[test]
fn a_repour_that_fails_changes_nothing() {
    let (mut b, ids) = busy();
    let s = Settings::from_board(&b);
    let was = b.clone();
    assert_eq!(repour_many(&mut b, &[ids[0], Id(9999)], &s), Err(Error::NoPour(Id(9999))));
    assert!(poured(&b) == poured(&was));
}

#[test]
fn the_island_check_agrees_with_a_full_overlap() {
    use i_overlay::i_float::int::point::IntPoint;
    let sq = |x: i64, y: i64, r: i64, ccw: bool| {
        let mut c: Contour = [(-r, -r), (r, -r), (r, r), (-r, r)].map(|(a, b)| IntPoint::new(x + a, y + b)).into();
        if !ccw {
            c.reverse();
        }
        c
    };
    // A frame, a square on its own, and one that only touches; the frame's middle is its hole.
    let own = vec![sq(0, 0, 1000, true), sq(0, 0, 800, false), sq(5000, 0, 100, true)];
    let all = geo::union(&own);
    let pieces = geo::Pieces::new(own);
    for (what, shape, want) in [
        ("in the hole", vec![sq(0, 0, 300, true)], false),
        ("across the frame", vec![sq(900, 0, 300, true)], true),
        ("inside the frame's copper", vec![sq(900, 0, 50, true)], true),
        ("round the square", vec![sq(5000, 0, 500, true)], true),
        ("round the square, with a hole for it", vec![sq(5000, 0, 500, true), sq(5000, 0, 200, false)], false),
        ("touching the square's edge", vec![sq(5200, 0, 100, true)], false),
        ("inside the square", vec![sq(5010, 10, 20, true)], true),
        ("far away", vec![sq(9000, 9000, 100, true)], false),
    ] {
        assert_eq!(pieces.overlap(&shape), want, "{what}");
        assert_eq!(geo::overlaps(&shape, &all), want, "{what}, in full");
    }
}

/// Every kind of edit that can change a fill, copper on the pour's layer or not: refilling only
/// what changed gives the fills and hashes of refilling everything.
#[test]
fn every_edit_that_changes_a_fill_refills_it() {
    use coppercraft_geom::BoardPlacement;
    use coppercraft_model::pcb::{Footprint, NetClass, Pad, PadShape};
    let (mut b, ids) = busy();
    let c = [pt(0, 0), pt(mm(42.0), 0), pt(mm(42.0), mm(38.0)), pt(0, mm(38.0))];
    let ring = |c: [Point; 4]| (0..4).map(|i| coppercraft_model::pcb::Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect::<Vec<_>>();
    b.outline = ring(c);
    let square = |x: f64, y: f64| [pt(mm(x), mm(y)), pt(mm(x + 2.0), mm(y)), pt(mm(x + 2.0), mm(y + 2.0)), pt(mm(x), mm(y + 2.0))];
    let through = |net| Kind::Pad(Pad { name: "1".into(), at: pt(0, 0), angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Round, size: pt(mm(1.6), mm(1.6)), bottom: None, mid: None, expansion: Default::default(), hole: Some(coppercraft_model::pcb::Hole { diameter: mm(0.8), slot: None, plated: true }), net: Some(net) });
    let id = next_id(&b);
    // On GND inside the GND pours, so it has thermal reliefs.
    let footprint = Footprint { name: "F".into(), description: String::new(), items: vec![Item { id: Id(1), origin: None, net: Some(NetId(0)), kind: through(NetId(0)) }], bodies: vec![] };
    b.components.push(Component { id, origin: None, designator: "J1".into(), placement: BoardPlacement { at: pt(mm(9.0), mm(20.0)), rotation: 0.0, mirror: false }, footprint, params: vec![], unique_id: "u".into(), part: String::new(), locked: false }.into());
    b.classes = vec![NetClass { name: "Power".into(), nets: vec!["VIN".into()] }];
    let mut r = Rule::new(RuleKind::PolygonConnect, "Power joins directly", 1);
    r.set_scope1("InNetClass('Power')");
    r.set("CONNECTSTYLE", "Direct");
    b.rules.push(r);
    repour_all(&mut b).unwrap();
    assert_eq!(stale(&b), []);

    fn via(b: &mut Board) -> &mut Item {
        b.items.iter_mut().find(|i| matches!(i.kind, Kind::Via(_))).unwrap()
    }
    let first = ids[0];
    let edits: Vec<(&str, Box<dyn Fn(&mut Board)>)> = vec![
        ("clearance rule", Box::new(|b| {
            let mut r = Rule::new(RuleKind::Clearance, "Wide", 1);
            r.set("GAP", "0.5mm");
            b.rules.push(r);
        })),
        ("connect rule", Box::new(|b| b.rules[0].set("CONNECTSTYLE", "NoConnect"))),
        ("connect rule's scope", Box::new(|b| b.rules[0].set_scope1("InComponent('J1')"))),
        ("net class", Box::new(|b| b.classes[0].nets.push("GND".into()))),
        ("net of a via", Box::new(|b| { let it = via(b); it.net = Some(NetId((it.net.unwrap().0 + 1) % 3)); })),
        ("net of a pour", Box::new(move |b| pour_mut(b, first).net = Some(NetId(2)))),
        ("via moved", Box::new(|b| if let Kind::Via(v) = &mut via(b).kind { v.at.y -= mm(3.0) })),
        ("through pad moved with its part", Box::new(|b| b.components[0].placement.at.y += mm(2.0))),
        ("pad on another net", Box::new(|b| {
            let it = &mut b.components[0].footprint.items[0];
            it.net = Some(NetId(1));
            if let Kind::Pad(p) = &mut it.kind { p.net = Some(NetId(1)) }
        })),
        ("board outline", Box::new(move |b| b.outline = ring([pt(mm(3.0), mm(3.0)), c[1], c[2], c[3]]))),
        ("board cutout", Box::new(move |b| b.cutouts.push(ring(square(5.0, 10.0))))),
        ("cutout in a footprint", Box::new(move |b| {
            let kind = Kind::Region { layer: Layer::Copper(0), polygon: Polygon { outline: square(2.0, 3.0).into(), holes: vec![] }, kind: RegionKind::BoardCutout };
            b.components[0].footprint.items.push(Item { id: Id(2), origin: None, net: None, kind });
        })),
        ("pour priority", Box::new(move |b| pour_mut(b, first).order = 0)),
        ("pour clearance", Box::new(move |b| pour_mut(b, first).settings.clearance = Some(mm(0.6)))),
        ("pour edge clearance", Box::new(move |b| pour_mut(b, first).settings.edge_clearance = Some(mm(2.0)))),
        ("pour minimum width", Box::new(move |b| pour_mut(b, first).settings.min_width = Some(mm(2.0)))),
        ("pour pads", Box::new(move |b| pour_mut(b, first).settings.pads = Some(PourConnect::None))),
        ("pour vias", Box::new(move |b| pour_mut(b, first).settings.vias = Some(PourConnect::None))),
        ("pour islands", Box::new(move |b| pour_mut(b, first).remove_islands = false)),
        ("pour outline", Box::new(move |b| pour_mut(b, first).outline[0].x += mm(1.0))),
    ];
    for (what, edit) in edits {
        let mut some = b.clone();
        edit(&mut some);
        let mut all = some.clone();
        repour_all(&mut all).unwrap();
        let s = Settings::from_board(&some);
        let done = repour_changed(&mut some, &ids, &s).unwrap();
        assert!(!done.is_empty(), "{what}: nothing was refilled");
        assert!(poured(&some) == poured(&all), "{what}: an old fill is left");
        assert_eq!(stale(&some), [], "{what}");
    }
}

/// A BoardOutlineClearance rule holds for pours by polygon class: a pour left out of its scope
/// runs to the board edge, and changing the rule or the class makes the pours out of date.
#[test]
fn an_edge_rule_scoped_by_polygon_class_shapes_the_pour() {
    let mut b = plain();
    let ring = [pt(0, 0), pt(mm(10.0), 0), pt(mm(10.0), mm(10.0)), pt(0, mm(10.0))];
    b.outline = (0..4).map(|i| Edge::Line { a: ring[i], b: ring[(i + 1) % 4] }).collect();
    let edge = add_pour(&mut b, Layer::Copper(0), Some(NetId(0)), pt(0, mm(2.0)), pt(mm(5.0), mm(4.0)));
    let inner = add_pour(&mut b, Layer::Copper(0), Some(NetId(0)), pt(0, mm(6.0)), pt(mm(5.0), mm(8.0)));
    for (id, name) in [(edge, "Edge_1"), (inner, "Inner")] {
        let p = pour_mut(&mut b, id);
        (p.name, p.remove_islands) = (name.into(), false);
    }
    let mut r = Rule::new(RuleKind::BoardOutlineClearance, "Edge", 1);
    r.set("GAP", "0.5mm");
    r.set_scope1("not InPolygonClass('ToEdge')");
    b.rules = vec![r];
    b.polygon_classes = vec![coppercraft_model::pcb::PolygonClass { name: "ToEdge".into(), polygons: vec!["Edge_1".into()] }];
    repour_all(&mut b).unwrap();
    let filled = |b: &Board, id: Id, x: f64, y: f64| inside(stored(b, id), pt(mm(x), mm(y)));
    assert!(filled(&b, edge, 0.05, 3.0), "a pour out of the edge rule's scope runs to the board edge");
    assert!(!filled(&b, inner, 0.4, 7.0) && filled(&b, inner, 0.6, 7.0), "a pour in its scope keeps the rule's gap");
    assert!(stale(&b).is_empty());
    b.rules[0].set("GAP", "1mm");
    assert_eq!(stale(&b), [inner], "the wider rule puts only the pour it covers out of date");
    repour_all(&mut b).unwrap();
    assert!(!filled(&b, inner, 0.9, 7.0) && filled(&b, inner, 1.1, 7.0));
    b.polygon_classes[0].polygons = vec!["Inner".into()];
    assert_eq!(stale(&b), [edge, inner], "moving the class puts both pours out of date");
}

/// A BoardOutlineClearance rule saved at Altium's resolution is 1 nm off the default 0.3 mm: it
/// keeps a pour current and its fill unchanged until the rule asks for something else.
#[test]
fn an_edge_rule_that_says_the_default_gap_keeps_pours_current() {
    let mut b = plain();
    let ring = [pt(0, 0), pt(mm(10.0), 0), pt(mm(10.0), mm(10.0)), pt(0, mm(10.0))];
    b.outline = (0..4).map(|i| Edge::Line { a: ring[i], b: ring[(i + 1) % 4] }).collect();
    let id = add_pour(&mut b, Layer::Copper(0), Some(NetId(0)), pt(0, 0), pt(mm(5.0), mm(5.0)));
    pour_mut(&mut b, id).remove_islands = false;
    repour_all(&mut b).unwrap();
    let fill = stored(&b, id).to_vec();
    let mut r = Rule::new(RuleKind::BoardOutlineClearance, "Edge", 1);
    r.set("GAP", "11.811mil");
    assert_eq!(r.length("GAP").unwrap().0, 299_999);
    b.rules.push(r);
    assert_eq!(stale(&b), [], "the default gap under Altium's name for it keeps the pour current");
    repour_all(&mut b).unwrap();
    assert!(stored(&b, id) == &fill[..], "and repouring leaves the fill as it was");
    b.rules[0].set("GAP", "0.5mm");
    assert_eq!(stale(&b), [id], "a different gap still puts the pour out of date");
}

/// A pour that refills takes the pours after it on its layer along, when its new fill is near them.
#[test]
fn a_refilled_pour_refills_the_lower_ones_beside_it() {
    let mut b = plain();
    let wide = add_pour(&mut b, Layer::Copper(0), Some(NetId(0)), pt(0, 0), pt(mm(20.0), mm(20.0)));
    let island = add_pour(&mut b, Layer::Copper(0), Some(NetId(1)), pt(mm(5.0), mm(5.0)), pt(mm(15.0), mm(15.0)));
    for (id, order) in [(wide, 1), (island, 0)] {
        let p = pour_mut(&mut b, id);
        (p.order, p.remove_islands) = (order, false);
    }
    repour_all(&mut b).unwrap();
    assert!(!inside(stored(&b, wide), pt(mm(6.0), mm(10.0))));
    // Only the upper pour's own outline changes; the lower one must fill the room it leaves.
    let p = pour_mut(&mut b, island);
    p.outline[0].x = mm(10.0);
    p.outline[3].x = mm(10.0);
    let s = Settings::from_board(&b);
    assert_eq!(repour_changed(&mut b, &[wide, island], &s).unwrap(), [island, wide]);
    assert!(inside(stored(&b, wide), pt(mm(6.0), mm(10.0))));
    assert_eq!(stale(&b), []);
}

/// A fill that came with the design stays as drawn while nothing near it changes, and DRC
/// reports it as soon as new copper runs into it.
#[test]
fn an_imported_fill_is_kept_until_copper_runs_into_it() {
    let mut b = plain();
    b.rules.push(Rule::new(RuleKind::ModifiedPolygon, "Unpoured", 1));
    let ids: Vec<Id> = (0..2).map(|l| add_pour(&mut b, Layer::Copper(l), Some(NetId(0)), pt(0, 0), pt(mm(20.0), mm(20.0)))).collect();
    // Drawn elsewhere: not what this crate would pour.
    let drawn = Polygon { outline: vec![pt(mm(1.0), mm(1.0)), pt(mm(19.0), mm(1.0)), pt(mm(10.0), mm(19.0))], holes: vec![] };
    for it in &mut b.items {
        if let Kind::Pour(p) = &mut it.kind { p.fill = vec![drawn.clone()].into() }
    }
    adopt(&mut b);
    let s = Settings::from_board(&b);
    assert_eq!(repour_changed(&mut b, &ids, &s).unwrap(), []);
    track(&mut b, Layer::Copper(0), Some(NetId(1)), pt(mm(5.0), mm(5.0)), pt(mm(15.0), mm(5.0)), mm(0.3));
    let told: Vec<_> = coppercraft_drc::check(&b).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::UnpouredPolygon).collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(stale(&b), [ids[0]]);
    assert_eq!(repour_changed(&mut b, &ids, &s).unwrap(), [ids[0]]);
    assert!(*stored(&b, ids[1]) == [drawn.clone()], "the other layer's fill stays as drawn");
    // Repour All does refill it.
    repour_all(&mut b).unwrap();
    assert!(*stored(&b, ids[1]) != [drawn]);
}

/// A polygon reshaped in Altium and saved without a repour keeps copper outside its new outline.
/// What runs into that copper makes the pour stale; what keeps clear of it, or is on its net,
/// does not.
#[test]
fn copper_on_an_old_fill_outside_the_outline_makes_the_pour_stale() {
    let mut b = plain();
    let id = add_pour(&mut b, Layer::Copper(0), Some(NetId(0)), pt(0, 0), pt(mm(5.0), mm(5.0)));
    let old = Polygon { outline: vec![pt(0, 0), pt(mm(15.0), 0), pt(mm(15.0), mm(5.0)), pt(0, mm(5.0))], holes: vec![] };
    for it in &mut b.items {
        if let Kind::Pour(p) = &mut it.kind { p.fill = vec![old.clone()].into() }
    }
    adopt(&mut b);
    assert_eq!(stale(&b), []);
    for (what, net, y, want) in [("on it", 1, 2.0, true), ("too near it", 1, 5.2, true), ("clear of it", 1, 6.0, false), ("on its net", 0, 2.0, false)] {
        let mut b = b.clone();
        track(&mut b, Layer::Copper(0), Some(NetId(net)), pt(mm(10.0), mm(y)), pt(mm(12.0), mm(y)), mm(0.2));
        assert_eq!(stale(&b), if want { vec![id] } else { vec![] }, "{what}");
        let mut other = b.clone();
        other.items.iter_mut().for_each(|i| if let Kind::Track { layer, .. } = &mut i.kind { *layer = Layer::Copper(1) });
        assert_eq!(stale(&other), [], "{what}, on the other layer");
    }
}

/// Altium boards hold leftover polygons with no corners, or all of them on one line. No copper can
/// ever fill one, so it is not waiting for a repour. A figure of eight can be filled, though the
/// signed area of its outline is 0.
#[test]
fn a_pour_whose_outline_encloses_nothing_is_not_stale() {
    let at = |x, y| pt(mm(x), mm(y));
    let line = vec![at(2.0, 2.0), at(5.0, 5.0), at(9.0, 9.0)];
    let eight = vec![at(2.0, 2.0), at(12.0, 12.0), at(12.0, 2.0), at(2.0, 12.0)];
    for (outline, waits) in [(vec![], false), (vec![at(2.0, 2.0); 3], false), (line, false), (eight, true)] {
        let mut b = plain();
        b.rules.push(Rule::new(RuleKind::ModifiedPolygon, "Unpoured", 1));
        let id = add_pour(&mut b, Layer::Copper(0), Some(NetId(0)), pt(0, 0), at(1.0, 1.0));
        for it in &mut b.items {
            if let Kind::Pour(p) = &mut it.kind { p.outline.clone_from(&outline) }
        }
        assert_eq!(stale(&b), if waits { vec![id] } else { vec![] }, "{outline:?}");
        assert_eq!(coppercraft_drc::check(&b).iter().any(|v| v.kind == coppercraft_drc::Kind::UnpouredPolygon), waits, "{outline:?}");
        repour_all(&mut b).unwrap();
        assert_eq!(stale(&b), []);
    }
}

/// A plane has no pads: a via of another net clears an antipad of the hole plus the clearance on
/// each side, with no copper ring left inside it, and a via of the plane's net joins through a
/// thermal relief whose air gap starts 20 mil from the hole. The board has no PlaneClearance or
/// PlaneConnect rules, so this is also Altium's fallback: 20 mil expansion, 10 mil air gap.
#[test]
fn a_plane_clears_whole_antipads_and_relieves_its_own_holes() {
    let mut b = plane_board();
    let id = add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    if let Kind::Pour(p) = &mut b.items[0].kind {
        p.remove_islands = false;
    }
    add_via(&mut b, 3.0, 1);
    add_via(&mut b, 7.0, 0);
    let s = Settings { min_width: 0, ..Settings::default() };
    let fill = pour(&b, id, &s).unwrap();
    // Antipad radius 0.15 + 0.254 = 0.404 mm: no via ring at 0.2 mm, copper again at 0.45 mm.
    assert!(!inside(&fill, pt(mm(3.0), mm(5.0))) && !inside(&fill, pt(mm(3.2), mm(5.0))), "no pad ring on a plane");
    assert!(!inside(&fill, pt(mm(3.38), mm(5.0))));
    assert!(inside(&fill, pt(mm(3.45), mm(5.0))), "the antipad is measured from the hole");
    // Relief: copper to 0.15 + 0.508 = 0.658 mm, then a 0.254 mm air gap, spokes at 45 degrees.
    assert!(inside(&fill, pt(mm(7.0) + mm(0.5), mm(5.0))), "the hole's own copper stays");
    assert!(!inside(&fill, pt(mm(7.0) + mm(0.78), mm(5.0))), "the air gap");
    assert!(inside(&fill, pt(mm(7.0) + mm(0.55), mm(5.0) + mm(0.55))), "a spoke");
    assert!(inside(&fill, pt(mm(7.0) + mm(1.0), mm(5.0))));
}

/// Two reliefs close together: each one's air gap cuts through the other's copper, as Altium's
/// negative plane images them.
#[test]
fn a_relief_gap_cuts_a_neighbouring_relief() {
    let mut b = plane_board();
    let id = add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    add_via(&mut b, 4.0, 0);
    add_via(&mut b, 5.0, 0);
    let fill = pour(&b, id, &Settings { min_width: 0, ..Settings::default() }).unwrap();
    // 0.85 mm from the first via is in its air gap (0.658 to 0.912 mm), and 0.15 mm from the second.
    assert!(!inside(&fill, pt(mm(4.85), mm(5.0))), "the first via's gap clears the second's copper");
    assert!(inside(&fill, pt(mm(5.0) + mm(0.5), mm(5.0))), "the second via keeps its own copper away from the first");
}

/// Altium splits a plane with polygons on its layer: a hole in a split joins by the split's net,
/// even when the plane itself has none.
#[test]
fn a_hole_in_a_split_of_a_plane_joins_by_the_split_net() {
    let mut b = plane_board();
    let id = add_pour(&mut b, Layer::Plane(0), None, pt(0, 0), pt(mm(10.0), mm(10.0)));
    let split = add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), pt(mm(5.0), 0), pt(mm(10.0), mm(10.0)));
    add_via(&mut b, 3.0, 0);
    add_via(&mut b, 7.0, 0);
    let s = Settings { min_width: 0, ..Settings::default() };
    let (plane, split) = (pour(&b, id, &s).unwrap(), pour(&b, split, &s).unwrap());
    // Cleared to 0.404 mm (a relief would leave copper out to 0.658 mm).
    assert!(!inside(&plane, pt(mm(3.0) + mm(0.3), mm(5.0))) && inside(&plane, pt(mm(3.0) + mm(0.5), mm(5.0))), "outside the split the netless plane clears the via");
    assert!(inside(&split, pt(mm(7.0) + mm(0.5), mm(5.0))) && !inside(&split, pt(mm(7.0) + mm(0.78), mm(5.0))), "inside it the via is relieved");
    assert!(!inside(&plane, pt(mm(7.0) + mm(0.5), mm(5.0))), "the split is not the plane's to fill");
}

/// A plane's antipads come from the PlaneClearance rule, so changing the rule makes the plane out
/// of date, and a repour clears the wider antipad.
#[test]
fn a_plane_clearance_rule_change_makes_the_plane_stale() {
    let mut b = plane_board();
    let id = add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    add_via(&mut b, 5.0, 1);
    repour_all(&mut b).unwrap();
    assert!(stale(&b).is_empty());
    // 0.15 + 0.254 mm with no rule: copper at 0.5 mm from the hole's centre.
    assert!(stored(&b, id).iter().any(|p| p.contains(pt(mm(5.5), mm(5.0)))));
    let mut r = Rule::new(RuleKind::PlaneClearance, "Wide antipads", 1);
    r.set("CLEARANCE", "0.5mm");
    b.rules.push(r);
    assert_eq!(stale(&b), [id]);
    repour_all(&mut b).unwrap();
    assert!(!stored(&b, id).iter().any(|p| p.contains(pt(mm(5.5), mm(5.0)))), "0.15 + 0.5 mm is cleared now");
    assert!(stale(&b).is_empty());
}

/// DRC measures a plane the way it is made: a via of another net is only its barrel there, so
/// the antipad that clears the hole is not reported against a pad ring the plane does not have.
#[test]
fn a_via_through_a_plane_of_another_net_passes_clearance() {
    let mut b = plane_board();
    add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
    add_via(&mut b, 3.0, 1);
    repour_all(&mut b).unwrap();
    let found: Vec<_> = coppercraft_drc::check(&b).into_iter().filter(|v| matches!(v.kind, coppercraft_drc::Kind::Clearance | coppercraft_drc::Kind::Short)).collect();
    assert!(found.is_empty(), "{found:?}");
}

/// A plane ring goes by the plane's own clearance and connection: PlaneClearance (20 mil) from the
/// hole's edge, not Clearance (10 mil) to the ring, and PlaneConnect's style for a hole of the
/// plane's net, including one it leaves clear. A relief that covers the ring keeps it.
#[test]
fn plane_rings_follow_the_planes_clearance_and_connection_rules() {
    let rule = |kind: RuleKind, key: &str, value: &str| {
        let mut r = Rule::new(kind, "R", 1);
        r.set(key, value);
        r
    };
    let off = |rules: Vec<Rule>, net: u32| {
        let mut b = plane_board();
        b.rules = rules;
        let pour_id = add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
        if let Kind::Pour(p) = &mut b.items.iter_mut().find(|i| i.id == pour_id).unwrap().kind {
            p.remove_islands = false;
        }
        let via = next_id(&b);
        add_via(&mut b, 5.0, net);
        repour_all(&mut b).unwrap();
        let item = b.items.iter().find(|i| i.id == via).unwrap();
        let Kind::Via(v) = &item.kind else { unreachable!() };
        rings_on_planes(&b).off.get(&(item.id, v.at)).cloned().unwrap_or_default()
    };
    // The via's 0.6 mm pad stands 0.3 mm from its centre around a 0.3 mm hole, and the plane's
    // 20 mil (0.508 mm) antipad from the hole puts its fill 0.358 mm away: more than the 10 mil
    // (0.254 mm) Clearance and less than the 20 mil PlaneClearance.
    let both = || vec![rule(RuleKind::Clearance, "GAP", "10mil"), rule(RuleKind::PlaneClearance, "CLEARANCE", "20mil")];
    assert_eq!(off(both(), 1), [Layer::Plane(0)], "another net's ring is inside the plane's antipad");
    let mut no_connect = both();
    no_connect.push(rule(RuleKind::PlaneConnect, "PLANECONNECTSTYLE", "NoConnect"));
    assert_eq!(off(no_connect, 0), [Layer::Plane(0)], "a same-net hole the plane does not join");
    let relief = |expansion: &str| {
        let mut r = rule(RuleKind::PlaneConnect, "PLANECONNECTSTYLE", "Relief");
        r.set("RELIEFEXPANSION", expansion);
        r
    };
    assert_eq!(off(vec![relief("20mil")], 0), [], "a relief that covers the ring keeps it");
    assert_eq!(off(vec![relief("5mil")], 0), [Layer::Plane(0)], "a ring past the relief's copper comes off");
}

/// Whoever waits hears each pour by name, and saying "stop" leaves the board as it was.
#[test]
fn a_repour_tells_how_far_it_is_and_can_be_stopped() {
    use coppercraft_model::progress::watch;
    use std::sync::{Arc, Mutex};
    let mut b = plain();
    let ids = [0.0, 6.0].map(|x| add_pour(&mut b, Layer::Copper(0), Some(NetId(0)), pt(mm(x), 0), pt(mm(x + 4.0), mm(10.0))));
    let (before, s) = (b.clone(), Settings::default());
    // On one thread, as two pours that begin together are both told as the first.
    let one = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    let stopped = one.install(|| watch(Arc::new(|_, done, _| done == 0), || repour_many(&mut b, &ids, &s)));
    assert!(matches!(stopped, Err(Error::Stopped)));
    assert!(b == before, "a stopped repour changed the board");
    let heard = Arc::new(Mutex::new(vec![]));
    let to = heard.clone();
    watch(Arc::new(move |step, done, total| { to.lock().unwrap().push((step.to_string(), done, total)); true }), || repour_many(&mut b, &ids, &s)).unwrap();
    let heard = heard.lock().unwrap();
    let told: Vec<(usize, usize)> = heard.iter().map(|h| (h.1, h.2)).collect();
    assert_eq!(told.first(), Some(&(0, 2)), "{told:?}");
    assert!(told.windows(2).all(|w| w[0].0 < w[1].0), "{told:?}");
    assert!(told.iter().all(|&(done, total)| done < total && total == 2), "{told:?}");
    assert!(heard.iter().all(|h| h.0.starts_with("Pouring ")), "{heard:?}");
}

/// Many pours starting together still report counts that strictly rise.
#[test]
fn a_repour_of_many_pours_tells_counts_that_rise() {
    use coppercraft_model::progress::watch;
    use std::sync::{Arc, Mutex};
    let mut b = plain();
    let ids: Vec<Id> = (0..12).map(|i| {
        let x = mm(5.0) * i;
        add_pour(&mut b, Layer::Copper(0), Some(NetId(0)), pt(x, 0), pt(x + mm(1.0), mm(10.0)))
    }).collect();
    let heard = Arc::new(Mutex::new(vec![]));
    let to = heard.clone();
    watch(Arc::new(move |_, done, total| { to.lock().unwrap().push((done, total)); true }), || repour_many(&mut b, &ids, &Settings::default())).unwrap();
    let heard = heard.lock().unwrap();
    assert_eq!(heard.first(), Some(&(0, 12)), "{heard:?}");
    assert!(heard.windows(2).all(|w| w[0].0 < w[1].0), "{heard:?}");
    assert!(heard.iter().all(|&(done, total)| done < total && total == 12), "{heard:?}");
}

/// A 10 mm board with an internal plane between two signal layers, as an Altium import has it.
fn plane_board() -> Board {
    use coppercraft_model::pcb::{LayerStack, StackKind, StackLayer};
    let sl = |layer, kind| StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let mut b = plain();
    b.stack = LayerStack { layers: vec![sl(Layer::Copper(0), StackKind::Signal), sl(Layer::Plane(0), StackKind::Plane), sl(Layer::Copper(2), StackKind::Signal)] };
    b
}

fn add_via(b: &mut Board, x: f64, net: u32) {
    let v = coppercraft_model::pcb::Via { at: pt(mm(x), mm(5.0)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(2), mask: Default::default() };
    let id = next_id(b);
    b.items.push(Item { id, origin: None, net: Some(NetId(net)), kind: Kind::Via(v) }.into());
}

/// Copper of either net stays whole on a layer a blind via does not reach.
#[test]
fn a_blind_via_cuts_only_the_layers_it_is_drilled_through() {
    // A drill of the pour's own net is never cut out of it, so only another net tells the two apart.
    for (net, to, whole) in [(0, 1, true), (1, 1, true), (1, 2, false)] {
        let mut b = plane_board();
        // Top, an inner signal layer, the plane, bottom: the plane is third.
        let mut inner = b.stack.layers[0].clone();
        inner.layer = Some(Layer::Copper(1));
        b.stack.layers.insert(1, inner);
        let plane = add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
        let bottom = add_pour(&mut b, Layer::Copper(2), Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
        add_via(&mut b, 5.0, net);
        let mut at = pt(0, 0);
        if let Kind::Via(v) = &mut b.items.last_mut().unwrap().kind {
            at = v.at;
            v.to = if to == 1 { Layer::Copper(1) } else { Layer::Copper(2) };
        }
        // Nothing joins the pours, so none of their copper may go as an island.
        for it in b.items.iter_mut() {
            if let Kind::Pour(p) = &mut it.kind {
                p.remove_islands = false;
            }
        }
        repour_all(&mut b).unwrap();
        for id in [plane, bottom] {
            // The centre of the drill: bare where the via is drilled, copper where it is not.
            assert_eq!(inside(stored(&b, id), at), whole, "net {net}, to {to}, {id:?}");
        }
    }
}

/// A split of a plane belongs to its own net whichever pour fills first: the plane around it stays
/// out of the split and never touches the split net's holes, by relief or directly.
#[test]
fn a_split_keeps_the_plane_around_it_off_its_holes_in_either_pour_order() {
    for (plane_first, direct, x) in [(true, false, 7.0), (true, true, 7.0), (false, false, 7.0), (false, true, 7.0), (true, false, 5.1), (true, true, 5.1), (false, true, 5.1)] {
        let mut b = plane_board();
        let plane = add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
        let split = add_pour(&mut b, Layer::Plane(0), Some(NetId(1)), pt(mm(5.0), 0), pt(mm(10.0), mm(10.0)));
        for it in b.items.iter_mut() {
            let first = (it.id == plane) == plane_first;
            if let Kind::Pour(p) = &mut it.kind {
                p.order = u32::from(!first) as _;
                p.remove_islands = false;
                p.settings.vias = direct.then_some(PourConnect::Direct);
            }
        }
        add_via(&mut b, x, 1);
        repour_all(&mut b).unwrap();
        let case = format!("plane first {plane_first}, direct {direct}, via at {x} mm");
        let at = |id, x: f64| inside(stored(&b, id), pt(mm(x), mm(5.0)));
        assert!(!at(plane, x + 0.2) && !at(plane, x - 0.2), "plane copper at the split's hole: {case}");
        assert!(at(plane, 2.0) && !at(plane, 9.0) && at(split, 9.0) && at(split, x + 0.2), "each net fills its own side: {case}");
        let shorts: Vec<_> = coppercraft_drc::check(&b).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::Short).map(|v| v.message).collect();
        assert!(shorts.is_empty(), "{case}: {shorts:?}");
        assert!(blocked(&b).is_empty(), "a plane gives a split its area whatever the order: {case}");
        assert!(stale(&b).is_empty(), "{case}");
    }
}

/// A plane with no net of its own is only the ground its splits are cut from: filled first, it
/// must not cover them and join their nets together (#815).
#[test]
fn a_plane_with_no_net_never_joins_its_splits_in_either_pour_order() {
    for plane_first in [true, false] {
        let mut b = plane_board();
        let plane = add_pour(&mut b, Layer::Plane(0), None, pt(0, 0), pt(mm(10.0), mm(10.0)));
        let left = add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), pt(0, 0), pt(mm(4.0), mm(10.0)));
        let right = add_pour(&mut b, Layer::Plane(0), Some(NetId(1)), pt(mm(5.0), 0), pt(mm(10.0), mm(10.0)));
        for it in b.items.iter_mut() {
            let first = (it.id == plane) == plane_first;
            if let Kind::Pour(p) = &mut it.kind {
                p.order = u32::from(!first) as _;
            }
        }
        add_via(&mut b, 2.0, 0);
        add_via(&mut b, 7.0, 1);
        repour_all(&mut b).unwrap();
        let at = |id, x: f64| inside(stored(&b, id), pt(mm(x), mm(2.0)));
        assert!(at(left, 2.0) && at(right, 7.0) && !at(plane, 2.0) && !at(plane, 7.0) && at(plane, 4.5), "plane first {plane_first}: {:.2} mm2", area(stored(&b, plane)) / 1e12);
        let found: Vec<_> = coppercraft_drc::check(&b).into_iter().filter(|v| matches!(v.kind, coppercraft_drc::Kind::Clearance | coppercraft_drc::Kind::Short)).map(|v| v.message).collect();
        assert!(found.is_empty(), "plane first {plane_first}: {found:?}");
        assert!(stale(&b).is_empty());
    }
}

/// A net split takes its area from a smaller split of no net, and two same-net splits do not
/// overlap, whichever pour fills first.
#[test]
fn plane_splits_that_overlap_do_not_share_copper() {
    for net_first in [true, false] {
        let mut b = plane_board();
        let net = add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), pt(0, 0), pt(mm(8.0), mm(8.0)));
        let none = add_pour(&mut b, Layer::Plane(0), None, pt(mm(4.0), mm(4.0)), pt(mm(10.0), mm(10.0)));
        for it in b.items.iter_mut() {
            let id = it.id;
            if let Kind::Pour(p) = &mut it.kind {
                p.remove_islands = false;
                p.order = u32::from((id == net) != net_first);
            }
        }
        repour_all(&mut b).unwrap();
        assert!(inside(stored(&b, net), pt(mm(5.0), mm(5.0))) && !inside(stored(&b, none), pt(mm(5.0), mm(5.0))), "net owns the overlap, net first {net_first}");
        assert!(inside(stored(&b, none), pt(mm(9.0), mm(9.0))), "the rest of the no-net split stays, net first {net_first}");
        let found: Vec<_> = coppercraft_drc::check(&b).into_iter().filter(|v| matches!(v.kind, coppercraft_drc::Kind::Clearance | coppercraft_drc::Kind::Short)).map(|v| v.message).collect();
        assert!(found.is_empty(), "net first {net_first}: {found:?}");
        assert!(stale(&b).is_empty());
    }
    for first in [true, false] {
        let mut b = plane_board();
        let one = add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), pt(0, 0), pt(mm(8.0), mm(8.0)));
        let other = add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), pt(mm(4.0), mm(4.0)), pt(mm(10.0), mm(10.0)));
        for it in b.items.iter_mut() {
            let id = it.id;
            if let Kind::Pour(p) = &mut it.kind {
                p.remove_islands = false;
                p.order = u32::from((id == one) != first);
            }
        }
        repour_all(&mut b).unwrap();
        assert!(!(inside(stored(&b, one), pt(mm(5.0), mm(5.0))) && inside(stored(&b, other), pt(mm(5.0), mm(5.0)))), "same-net splits overlap, first {first}");
        assert!(inside(stored(&b, one), pt(mm(2.0), mm(2.0))) && inside(stored(&b, other), pt(mm(9.0), mm(9.0))), "first {first}");
        assert!(stale(&b).is_empty());
    }
}

/// A pour placed by copper number (`Copper(2)`) on a stack that lists that position as an internal
/// plane splits the plane like one stored on the plane itself, whichever pour fills first (#816).
#[test]
fn a_split_stored_by_copper_number_still_splits_the_plane() {
    use coppercraft_model::pcb::{LayerStack, StackKind, StackLayer};
    let sl = |layer, kind| StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
    for (whole, half) in [(Layer::Plane(1), Layer::Copper(2)), (Layer::Copper(2), Layer::Plane(1)), (Layer::Copper(2), Layer::Copper(2)), (Layer::Plane(1), Layer::Plane(1))] {
        let mut b = plain();
        b.stack = LayerStack { layers: vec![sl(Layer::Copper(0), StackKind::Signal), sl(Layer::Plane(0), StackKind::Plane), sl(Layer::Plane(1), StackKind::Plane), sl(Layer::Copper(3), StackKind::Signal)] };
        let plane = add_pour(&mut b, whole, Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
        let split = add_pour(&mut b, half, Some(NetId(1)), pt(mm(5.0), 0), pt(mm(10.0), mm(10.0)));
        for (x, net) in [(2.0, 0), (6.5, 1), (8.5, 1)] {
            let v = coppercraft_model::pcb::Via { at: pt(mm(x), mm(5.0)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(3), mask: Default::default() };
            let id = next_id(&b);
            b.items.push(Item { id, origin: None, net: Some(NetId(net)), kind: Kind::Via(v) }.into());
        }
        repour_all(&mut b).unwrap();
        let at = |id, x: f64| inside(stored(&b, id), pt(mm(x), mm(2.0)));
        assert!(at(split, 7.0) && !at(plane, 7.0) && at(plane, 2.0) && !at(split, 2.0), "{whole:?} and {half:?}: split {:.2} mm2", area(stored(&b, split)) / 1e12);
        // Neither layer id gets the plane's holes a positive pour's spokes: 0.45 mm is relief copper.
        assert!(inside(stored(&b, split), pt(mm(6.95), mm(5.0))), "{whole:?} and {half:?}: a plane has no pads");
        let found: Vec<_> = coppercraft_drc::check(&b).into_iter().filter(|v| matches!(v.kind, coppercraft_drc::Kind::Clearance | coppercraft_drc::Kind::Short | coppercraft_drc::Kind::Unrouted)).map(|v| v.message).collect();
        assert!(found.is_empty(), "{whole:?} and {half:?}: {found:?}");
        assert!(stale(&b).is_empty(), "{whole:?} and {half:?}");
    }
}

/// Newer Altium files give a PlaneConnect rule one set of values for pads and one for vias. Vias
/// close together that should join directly were cut off from the plane by reliefs.
#[test]
fn a_plane_rule_joins_pads_and_vias_apart() {
    use coppercraft_model::pcb::{Pad, PadShape};
    let on_plane = |own: &[(&str, &str)]| {
        let mut b = plane_board();
        let id = add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
        add_via(&mut b, 7.0, 0);
        let hole = Some(coppercraft_model::pcb::Hole { diameter: mm(0.3), slot: None, plated: true });
        let pad = Pad { name: "1".into(), at: pt(mm(3.0), mm(5.0)), angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Round, size: pt(mm(0.6), mm(0.6)), bottom: None, mid: None, expansion: Default::default(), hole, net: Some(NetId(0)) };
        let pad_id = next_id(&b);
        b.items.push(Item { id: pad_id, origin: None, net: Some(NetId(0)), kind: Kind::Pad(pad) }.into());
        let mut r = Rule::new(RuleKind::PlaneConnect, "PlaneConnect", 1);
        for (k, v) in own {
            r.set(k, *v);
        }
        b.rules.push(r);
        repour_all(&mut b).unwrap();
        // The default relief's air gap is 0.658 to 0.912 mm from the hole's centre.
        [3.0, 7.0].map(|x| inside(stored(&b, id), pt(mm(x + 0.78), mm(5.0))))
    };
    assert_eq!(on_plane(&[("PAD.PLANECONNECTSTYLE", "Relief"), ("VIA.PLANECONNECTSTYLE", "Direct")]), [false, true], "relieved pad, direct via");
    assert_eq!(on_plane(&[("PAD.PLANECONNECTSTYLE", "Direct"), ("VIA.PLANECONNECTSTYLE", "Relief")]), [true, false], "direct pad, relieved via");
    assert_eq!(on_plane(&[("PLANECONNECTSTYLE", "Direct")]), [true, true], "one value for both");
    assert_eq!(on_plane(&[("VIA.PLANECONNECTSTYLE", "Relief"), ("VIA.RELIEFEXPANSION", "40mil"), ("PAD.PLANECONNECTSTYLE", "Relief")]), [false, true], "the via's own expansion");
}

/// A plane filled before the values for pads and vias apart were read says it is out of date, so
/// no fab file is made from it. The stamp is the one that version gave this board.
#[test]
fn a_plane_filled_before_pads_and_vias_were_read_apart_is_stale() {
    let filled = |style: &str| {
        let mut b = plane_board();
        let id = add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
        add_via(&mut b, 5.0, 0);
        let mut r = Rule::new(RuleKind::PlaneConnect, "PlaneConnect", 1);
        r.set("PAD.PLANECONNECTSTYLE", "Relief");
        r.set("VIA.PLANECONNECTSTYLE", style);
        b.rules.push(r);
        repour_all(&mut b).unwrap();
        (b, id)
    };
    let (mut b, id) = filled("Direct");
    assert_eq!(stale(&b), []);
    // It relieved every hole, as a rule with Relief for both does now.
    let (relieved, other) = filled("Relief");
    let p = pour_mut(&mut b, id);
    p.fill = stored(&relieved, other).to_vec().into();
    p.poured = 11_065_861_993_524_963_119;
    assert_eq!(stale(&b), [id]);
    repour_all(&mut b).unwrap();
    assert_eq!(stale(&b), []);
}

/// Newer Altium files give a PolygonConnect rule a set of values each for through-hole pads, SMD
/// pads and vias. The own value of each goes before one for all.
#[test]
fn a_polygon_rule_joins_through_hole_pads_smd_pads_and_vias_apart() {
    use coppercraft_model::pcb::{Hole, Pad, PadShape};
    // Whether there is copper `off` from the edge of a through-hole pad, an SMD pad and a via, between their spokes.
    let joined = |scope: &str, off: f64, values: &[(&str, &str)]| {
        let mut b = plane_board();
        let id = add_pour(&mut b, Layer::Copper(0), Some(NetId(0)), pt(0, 0), pt(mm(12.0), mm(10.0)));
        for (x, layer, hole) in [(3.0, Layer::MultiLayer, Some(Hole { diameter: mm(0.3), slot: None, plated: true })), (6.0, Layer::Copper(0), None)] {
            let pad = Pad { name: "1".into(), at: pt(mm(x), mm(5.0)), angle: 0.0, layer, shape: PadShape::Round, size: pt(mm(0.6), mm(0.6)), bottom: None, mid: None, expansion: Default::default(), hole, net: Some(NetId(0)) };
            let id = next_id(&b);
            b.items.push(Item { id, origin: None, net: Some(NetId(0)), kind: Kind::Pad(pad) }.into());
        }
        add_via(&mut b, 9.0, 0);
        let mut r = Rule::new(RuleKind::PolygonConnect, "PolygonConnect", 1);
        r.set_scope1(scope);
        for (k, v) in values {
            r.set(k, *v);
        }
        b.rules.push(r);
        repour_all(&mut b).unwrap();
        assert_eq!(stale(&b), []);
        let d = (0.3 + off) * std::f64::consts::FRAC_1_SQRT_2;
        [3.0, 6.0, 9.0].map(|x| inside(stored(&b, id), pt(mm(x + d), mm(5.0 + d))))
    };
    let style = |th, smd, via| [("THPAD.CONNECTSTYLE", th), ("SMDPAD.CONNECTSTYLE", smd), ("VIA.CONNECTSTYLE", via)];
    for scope in ["All", "InNet('A')"] {
        assert_eq!(joined(scope, 0.1, &style("Relief", "Direct", "Direct")), [false, true, true], "{scope}");
        assert_eq!(joined(scope, 0.1, &style("Direct", "Relief", "Direct")), [true, false, true], "{scope}");
        assert_eq!(joined(scope, 0.1, &style("Direct", "Direct", "Relief")), [true, true, false], "{scope}");
        // Each has its own air gap, wide enough here that the default reach would miss it.
        let gaps = [&style("Relief", "Relief", "Relief")[..], &[("AIRGAPWIDTH", "0.2mm"), ("SMDPAD.AIRGAPWIDTH", "0.6mm"), ("VIA.AIRGAPWIDTH", "0.9mm")]].concat();
        assert_eq!(joined(scope, 0.4, &gaps), [true, false, false], "{scope}");
        assert_eq!(joined(scope, 0.75, &gaps), [true, true, false], "{scope}");
        assert_eq!(joined(scope, 0.1, &[("CONNECTSTYLE", "Direct"), ("SMDPAD.CONNECTSTYLE", "Relief")]), [true, false, true], "{scope}: its own value goes first");
    }
    assert_eq!(joined("All", 0.1, &[("CONNECTSTYLE", "Relief")]), [false, false, true], "one value for the whole board leaves vias direct");
}

/// A rule with `OVERPOUR` is a pad's own word, as in KiCad: it goes before the pour's setting,
/// which decides what the rule leaves open.
#[test]
fn a_rule_over_the_pour_goes_before_its_own_setting() {
    let relief = PourConnect::Relief { spokes: 4, angle: 0.0, width: mm(0.3), air_gap: mm(0.3) };
    let pour = |pads| coppercraft_model::pcb::PourSettings { pads: Some(pads), ..Default::default() };
    let joins = |values: &[(&str, &str)], pads| {
        let mut r = Rule::new(RuleKind::PolygonConnect, "Pad", 1);
        values.iter().for_each(|(k, v)| r.set(k, *v));
        matches!(polygon_connection(&Settings::default().with_pour(&pour(pads)), &pour(pads), Some(&r), coppercraft_model::rules::values::Joins::Pad), Connect::Direct)
    };
    assert!(!joins(&[("CONNECTSTYLE", "Direct")], relief));
    assert!(joins(&[("CONNECTSTYLE", "Direct"), ("OVERPOUR", "TRUE")], relief));
    assert!(!joins(&[("CONNECTSTYLE", "Relief"), ("OVERPOUR", "TRUE")], PourConnect::Direct));
    assert!(joins(&[("AIRGAPWIDTH", "0.5mm"), ("OVERPOUR", "TRUE")], PourConnect::Direct));
}

/// A plane rule for a net class reaches a hole through its net's class, so putting the net in
/// the class makes the plane out of date. A class no plane rule names does not.
#[test]
fn a_net_class_change_makes_the_plane_stale() {
    let class = |name: &str| coppercraft_model::pcb::NetClass { name: name.into(), nets: vec![plain().nets[1].name.clone()] };
    for (kind, key, value) in [(RuleKind::PlaneClearance, "CLEARANCE", "1mm"), (RuleKind::PlaneConnect, "PLANECONNECTSTYLE", "NoConnect")] {
        let mut b = plane_board();
        let connect = kind == RuleKind::PlaneConnect;
        let id = add_pour(&mut b, Layer::Plane(0), Some(NetId(u32::from(connect))), pt(0, 0), pt(mm(10.0), mm(10.0)));
        add_via(&mut b, 5.0, 1);
        let mut r = Rule::new(kind.clone(), "HV", 1);
        r.set(key, value);
        r.set("SCOPE1EXPRESSION", "InNetClass('HV')");
        b.rules.push(r);
        repour_all(&mut b).unwrap();
        // 0.6 mm from the hole's centre: past the default antipad, and in a relief's own copper.
        // 0.35 mm: in the default antipad, and in a relief's own copper.
        let probe = pt(mm(5.0) + if connect { mm(0.35) } else { mm(0.6) }, mm(5.0));
        assert!(inside(stored(&b, id), probe), "{kind:?}");
        b.classes.push(class("Signals"));
        assert!(stale(&b).is_empty(), "{kind:?}: no plane rule names this class");
        b.classes.push(class("HV"));
        assert_eq!(stale(&b), [id], "{kind:?}");
        repour_all(&mut b).unwrap();
        assert!(!inside(stored(&b, id), probe), "{kind:?}: the class rule applies now");
        assert!(stale(&b).is_empty(), "{kind:?}");
    }
}

#[test]
fn copper_out_of_reach_of_a_box_is_left_out_and_nothing_in_the_box_changes() {
    let square = |x: Coord, y: Coord, r: Coord| vec![pt(x - r, y - r), pt(x + r, y - r), pt(x + r, y + r), pt(x - r, y + r)];
    let mut rings = vec![square(0, 0, mm(20.0))];
    rings.extend((0..81).map(|i| square(mm(4.0) * (i % 9 - 4), mm(4.0) * (i / 9 - 4), mm(1.0))));
    let plane = flat::Geo::Poly(rings);
    let near = geo::bounds(&geo::ring(&square(mm(4.5), mm(4.5), mm(3.0)), true));
    let (mut all, mut some) = (vec![], vec![]);
    plane.grown(mm(0.25) as f64, 1000.0, &mut all);
    plane.grown_near(mm(0.25) as f64, 1000.0, &near, &mut some);
    assert!(some.len() * 5 < all.len(), "{} of {}", some.len(), all.len());
    let in_box = |c: &[Contour]| geo::op(&vec![vec![near.contour()]], &geo::union(c), OverlayRule::Difference);
    let holes = in_box(&all);
    assert!(!holes.is_empty());
    assert_eq!(holes, in_box(&some));
    let (mut gone, far) = (vec![], flat::Geo::Cap(pt(mm(9.0), 0), pt(mm(9.0), mm(1.0)), mm(0.5) as f64));
    far.grown_near(mm(0.25) as f64, 1000.0, &near, &mut gone);
    assert!(gone.is_empty());
    far.grown_near(mm(1.5) as f64, 1000.0, &near, &mut gone);
    assert!(!gone.is_empty(), "grown this far it reaches the box");
}

/// Moving or deleting a split fills only the planes it reaches. A via's own relief can reach further
/// than a pad's, and counts; a direct via stays direct.
#[test]
fn a_partial_refill_keeps_to_the_values_for_vias() {
    for via in [&[("VIA.PLANECONNECTSTYLE", "Direct")][..], &[("VIA.PLANECONNECTSTYLE", "Relief"), ("VIA.RELIEFEXPANSION", "4mm")]] {
        let mut b = plane_board();
        let left = add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), pt(0, 0), pt(mm(5.0), mm(10.0)));
        let split = add_pour(&mut b, Layer::Plane(0), Some(NetId(1)), pt(mm(7.0), 0), pt(mm(9.5), mm(10.0)));
        add_via(&mut b, 2.0, 0);
        add_via(&mut b, 7.3, 0);
        let mut r = Rule::new(RuleKind::PlaneConnect, "PlaneConnect", 1);
        r.set("PAD.PLANECONNECTSTYLE", "Relief");
        via.iter().for_each(|(k, v)| r.set(k, *v));
        b.rules.push(r);
        repour_all(&mut b).unwrap();
        assert!(inside(stored(&b, left), pt(mm(2.78), mm(5.0))), "{via:?}: copper where a pad's relief would have its gap");
        for net in [Some(NetId(0)), Some(NetId(1)), None] {
            let was = b.clone();
            match net {
                Some(_) => b.items.iter_mut().filter(|i| i.id == split).for_each(|i| if let Kind::Pour(p) = &mut i.kind { p.net = net }),
                None => b.items.retain(|i| i.id != split),
            }
            resplit(&mut b, &was).unwrap();
            let mut all = b.clone();
            repour_all(&mut all).unwrap();
            assert!(stored(&b, left) == stored(&all, left), "{via:?} {net:?}: a full repour changes the plane beside it");
            assert_eq!(stale(&b), [], "{via:?} {net:?}");
        }
    }
}

/// Traced artwork and halftone dots, whose rings are all edges far shorter than the clearance.
#[test]
fn dense_artwork_is_poured_round_quickly() {
    let mut b = Board::default();
    let dot = |x: i64, y: i64, r: f64, n: i32| (0..n).map(|i| {
        let a = f64::from(i) / f64::from(n) * std::f64::consts::TAU;
        let r = r + r * 0.3 * (5.0 * a).sin() + f64::from(i % 3) * 200.0;
        pt(x + (r * a.cos()) as i64, y + (r * a.sin()) as i64)
    }).collect::<Vec<_>>();
    let art = |b: &mut Board, outline: Vec<Point>| {
        let id = next_id(b);
        b.items.push(Item { id, origin: None, net: None, kind: Kind::Region { layer: Layer::Copper(0), polygon: Polygon { outline: outline.into(), holes: vec![] }, kind: RegionKind::Copper } }.into());
    };
    for i in 0..60 {
        for j in 0..60 {
            art(&mut b, dot(i * 250_000, j * 250_000, 80_000.0, 200));
        }
    }
    art(&mut b, dot(20_000_000, 7_000_000, 1_000_000.0, 16_000));
    let id = add_pour(&mut b, Layer::Copper(0), Some(NetId(0)), pt(-2_000_000, -2_000_000), pt(24_000_000, 17_000_000));
    b.items.iter_mut().for_each(|i| if let Kind::Pour(p) = &mut i.kind { p.remove_islands = false });
    let s = Settings::from_board(&b);
    let ring: Vec<_> = dot(0, 0, 80_000.0, 200).iter().map(|p| geo::ip(*p)).collect();
    assert!(geo::tiny_edges(&ring, s.clearance as f64), "the artwork is made of tiny edges");
    assert!(geo::thinned(&ring).len() < ring.len(), "the crowded artwork is thinned");
    let t = std::time::Instant::now();
    let fill = pour(&b, id, &s).unwrap();
    println!("dense artwork: {:?}, {} pieces", t.elapsed(), fill.len());
    let limit = if cfg!(debug_assertions) { 120 } else { 30 };
    assert!(t.elapsed().as_secs() < limit, "dense artwork took {:?}, expected it to be thinned", t.elapsed());
    let least = f64::from(s.clearance as i32);
    let ends = edges(&fill);
    let cu = flat::flatten(&b, 5_000);
    let artwork: Vec<_> = cu.iter().filter(|c| matches!(&c.geo, Geo::Poly(_)) && c.item != b.items.iter().position(|i| i.id == id)).collect();
    assert_eq!(artwork.len(), 60 * 60 + 1, "every region is in the artwork");
    let (mut shapes, mut points) = (0usize, 0usize);
    for c in artwork.iter().copied().step_by(7) {
        shapes += 1;
        let Geo::Poly(rings) = &c.geo else { continue };
        for p in rings[0].iter().step_by(5) {
            points += 1;
            assert!(ends.iter().all(|(a, b)| coppercraft_geom::distance_to_segment(*p, *a, *b) >= least), "too close at {p:?}");
        }
    }
    assert_eq!(shapes, 515, "the sampled artwork must not be skipped");
    assert_eq!(points, 20_600, "the sampled points must not be skipped");
    assert!(inside(&fill, pt(-1_500_000, 0)));
    assert!(!inside(&fill, pt(7_625_000, 7_625_000)));
}

#[test]
fn opposite_spokes_are_one_piece() {
    let c = Cu { ..flat::flatten(&led(), 5000).into_iter().find(|c| c.role == Role::Pad).unwrap() };
    let bars = spoke_bars(&c, 0.0, 4, mm(0.3) as f64, mm(0.3) as f64, |_| c.at);
    assert_eq!(bars.len(), 4);
    let near = geo::bounds(bars.iter().flatten());
    // The quick engine does not join what only touches.
    let two = [bars[0].clone(), bars[2].clone()];
    assert_eq!(cross::shapes(cross::sure(&two, &[near.grow(1000).contour()], cross::Keep::Both, true, &near.grow(1000))).len(), 1);
}

#[test]
fn only_pours_apart_are_filled_side_by_side() {
    let mut b = plain();
    let layer = Copper::of(&b).0[0];
    let at = |x: f64| (pt(mm(x), mm(0.0)), pt(mm(x + 5.0), mm(5.0)));
    for x in [0.0, 50.0, 4.0, 100.0] {
        let (lo, hi) = at(x);
        add_pour(&mut b, layer, None, lo, hi);
    }
    let pours: Vec<usize> = (0..b.items.len()).filter(|i| matches!(b.items[*i].kind, Kind::Pour(_))).collect();
    let (book, s) = (Book::of(&b), Settings::from_board(&b));
    let [p, q, r, t] = pours[..] else { panic!() };
    assert_eq!(waves(&book, &pours, &s, false), [vec![p, q, t], vec![r]]);
    assert_eq!(waves(&book, &pours, &s, true), [[p], [q], [r], [t]]);
}

#[test]
fn the_quick_way_to_hash_a_number_gives_what_its_bytes_do() {
    use std::hash::Hasher;
    for n in [0, 1, 255, 256, 65_536, 0x0100_0001, 1 << 56, u64::MAX, -5i64 as u64, 0xff00_ff00_ff00_ff00] {
        let (mut quick, mut slow) = (Fnv(0xcbf2_9ce4_8422_2325), Fnv(0xcbf2_9ce4_8422_2325));
        quick.write_u64(n);
        slow.write(&n.to_le_bytes());
        assert_eq!(quick.finish(), slow.finish(), "{n:#x}");
    }
}

/// Pours of the board, filled one at a time, each with a flattening of its own.
fn one_by_one(b: &mut Board) {
    let s = Settings::from_board(b);
    for id in pour_ids(b) {
        repour(b, id, &s).unwrap();
    }
}

#[test]
fn where_a_pour_was_makes_no_difference_to_the_others() {
    let mut b = plain();
    let layer = Copper::of(&b).0[0];
    let ids = [(0.0, 10.0, NetId(0)), (5.0, 20.0, NetId(1))].map(|(x, to, net)| add_pour(&mut b, layer, Some(net), pt(mm(x), 0), pt(mm(to), mm(10.0))));
    for i in &mut b.items {
        if let Kind::Pour(p) = &mut i.kind { p.remove_islands = false }
    }
    repour_all(&mut b).unwrap();
    // The first goes far away and keeps its fill till the next repour, as with refilling turned off.
    pour_mut(&mut b, ids[0]).outline.iter_mut().for_each(|p| p.x += mm(50.0));
    repour_all(&mut b).unwrap();
    let Kind::Pour(p) = &b.items.iter().find(|i| i.id == ids[1]).unwrap().kind else { panic!() };
    assert!((area(&p.fill) / 1e12 - 150.0).abs() < 0.1, "{} mm2", area(&p.fill) / 1e12);
}

#[test]
fn all_at_once_is_one_by_one_after_pours_moved() {
    let mut r = rng(0x9e37_79b9_7f4a_7c15);
    let (mut wrong, mut moved) = (0, 0);
    for _ in 0..300 {
        let mut b = plain();
        let layer = Copper::of(&b).0[0];
        for _ in 0..2 + r(5) as usize {
            let (x, y, net) = (r(40), r(20), r(2) as u32);
            let id = add_pour(&mut b, layer, Some(NetId(net)), pt(mm(x), mm(y)), pt(mm(x + 3.0 + r(15)), mm(y + 3.0 + r(10))));
            let order = r(3) as u32;
            let p = pour_mut(&mut b, id);
            (p.remove_islands, p.order) = (false, order);
        }
        repour_all(&mut b).unwrap();
        for i in &mut b.items {
            let (by, go) = (pt(mm(r(40) - 20.0), mm(r(20) - 10.0)), r(3) == 0.0);
            if let (Kind::Pour(p), true) = (&mut i.kind, go) {
                p.outline.iter_mut().for_each(|p| *p = pt(p.x + by.x, p.y + by.y));
                moved += 1;
            }
        }
        let mut good = b.clone();
        one_by_one(&mut good);
        repour_all(&mut b).unwrap();
        wrong += usize::from(b.items != good.items);
    }
    assert!(moved > 100);
    assert_eq!(wrong, 0, "of 300 boards");
}

/// Holes and splits of another net, many at the edges of the plane and on each other.
#[test]
fn planes_keep_their_gaps() {
    use coppercraft_model::pcb::Via;
    let mut r = rng(0x9e37_79b9_7f4a_7c15);
    // How far the nearest copper of `fill` is from the piece of line from `a` to `c`.
    let nearest = |fill: &[Polygon], a: Point, c: Point| fill.iter().flat_map(|f| std::iter::once(&f.outline).chain(&f.holes)).flat_map(|o| (0..o.len()).map(move |i| (o[i], o[(i + 1) % o.len()]))).map(|(p, q)| segment_distance(a, c, p, q)).fold(f64::MAX, f64::min);
    let mut split_gap = None;
    for board in 0..60 {
        let mut b = plane_board();
        let id = add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), pt(0, 0), pt(mm(10.0), mm(10.0)));
        // The first board has a split alone, to see how far the plane keeps from one.
        let splits: Vec<(Point, Point)> = (0..if board == 0 { 1 } else { r(4) as usize }).map(|_| {
            let (x, y) = if board == 0 { (4.0, 4.0) } else { (r(9), r(9)) };
            (pt(mm(x), mm(y)), pt(mm((x + 1.0 + r(3)).min(10.0)), mm((y + 1.0 + r(3)).min(10.0))))
        }).collect();
        for (lo, hi) in &splits {
            add_pour(&mut b, Layer::Plane(0), Some(NetId(1)), *lo, *hi);
        }
        let holes: Vec<Point> = (0..if board == 0 { 0 } else { 5 + r(60) as usize }).map(|_| pt(mm(r(101) / 10.0), mm(r(101) / 10.0))).collect();
        for at in &holes {
            let v = Via { at: *at, diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(2), mask: Default::default() };
            let id = next_id(&b);
            b.items.push(Item { id, origin: None, net: Some(NetId(1)), kind: Kind::Via(v) }.into());
        }
        let fill = pour(&b, id, &Settings { min_width: 0, ..Settings::default() }).unwrap();
        for at in holes {
            // Half the hole and the 10 mil that a plane keeps from it.
            assert!(!inside(&fill, at) && nearest(&fill, at, at) >= mm(0.15 + 0.254) as f64 - 1.0, "board {board}: {} nm", nearest(&fill, at, at));
        }
        for (lo, hi) in splits {
            let gap = [(lo, pt(hi.x, lo.y)), (pt(hi.x, lo.y), hi), (hi, pt(lo.x, hi.y)), (pt(lo.x, hi.y), lo)].map(|(a, c)| nearest(&fill, a, c)).into_iter().fold(f64::MAX, f64::min);
            let least = *split_gap.get_or_insert(gap);
            assert!(gap >= mm(0.254) as f64 - 2.0, "board {board}: {gap} nm from a split, closer than the 10 mil clearance");
            assert!(gap >= least - 2.0, "board {board}: {gap} nm from a split, not {least}");
            assert!(!inside(&fill, pt((lo.x + hi.x) / 2, (lo.y + hi.y) / 2)));
        }
    }
}

/// Cutouts with an edge or two exactly on the plane's. The first cuts a piece off round a via.
#[test]
fn a_plane_is_cut_where_a_cutout_lies_on_its_edge() {
    use coppercraft_model::pcb::Via;
    let mil = |x: i64, y: i64| pt(x * 25_400, y * 25_400);
    let c = [(500, 1000), (900, 1000), (900, 1600), (500, 1600), (500, 1500), (800, 1500), (800, 1100), (500, 1100)];
    let mut plane = plane_board();
    // Each side of the plane, wound either way, and from each corner of the cutout.
    for side in 0..4 {
        for turn in 0..2 * c.len() {
            let mut b = plane.clone();
            let at = |x: i64, y: i64| (0..side).fold((x, y), |(x, y), _| (3000 - y, x));
            let id = add_pour(&mut b, Layer::Plane(0), Some(NetId(0)), mil(500, 500), mil(2500, 2500));
            for i in &mut b.items {
                if let Kind::Pour(p) = &mut i.kind {
                    (p.settings.min_width, p.remove_islands) = (Some(0), false);
                }
            }
            for (x, y) in [(600, 1300), (2000, 2000)].map(|(x, y)| at(x, y)) {
                let v = Via { at: mil(x, y), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(2), mask: Default::default() };
                let id = next_id(&b);
                b.items.push(Item { id, origin: None, net: Some(NetId(0)), kind: Kind::Via(v) }.into());
            }
            let mut ring: Vec<Point> = c.iter().map(|(x, y)| at(*x, *y)).map(|(x, y)| mil(x, y)).collect();
            ring.rotate_left(turn % c.len());
            if turn >= c.len() {
                ring.reverse();
            }
            let cut = Kind::Region { layer: Layer::Plane(0), polygon: Polygon::new(ring), kind: RegionKind::Cutout };
            b.items.push(Item { id: next_id(&b), origin: None, net: None, kind: cut }.into());
            repour_all(&mut b).unwrap();
            let fill = stored(&b, id);
            assert_eq!(fill.len(), 2, "side {side}, turn {turn}");
            let on = |x, y| { let (x, y) = at(x, y); fill.iter().position(|f| f.contains(mil(x, y))) };
            assert!(on(700, 1300).is_some() && on(1500, 1500).is_some() && on(700, 1300) != on(1500, 1500));
        }
    }
}

#[test]
fn covering_the_same_is_not_having_the_same_size() {
    let p = |v: &[(i64, i64)]| Polygon::new(v.iter().map(|&(x, y)| pt(x * 1_000_000, y * 1_000_000)).collect());
    let ell = p(&[(0, 0), (7, 0), (7, 3), (3, 3), (3, 7), (0, 7)]);
    let other = p(&[(0, 0), (7, 0), (7, 7), (4, 7), (4, 3), (0, 3)]);
    assert!(!cover_the_same(std::slice::from_ref(&ell), &[other], 60));
    // In two pieces, from another corner, and a little off.
    assert!(cover_the_same(std::slice::from_ref(&ell), &[p(&[(0, 0), (7, 0), (7, 3), (0, 3)]), p(&[(3, 3), (3, 7), (0, 7), (0, 3)])], 60));
    let mut near = ell.clone();
    near.outline.rotate_left(2);
    near.outline.iter_mut().for_each(|q| q.x += 20);
    assert!(cover_the_same(std::slice::from_ref(&ell), &[near.clone()], 60));
    near.outline.iter_mut().for_each(|q| q.x += 1_000);
    assert!(!cover_the_same(&[ell], &[near], 60));
}

/// [`stale_since`] as two passes of their own: the stale pours, then the stamp of each on both boards.
fn slow_stale_since(board: &Board, was: &Board) -> Vec<Id> {
    let mut old = stale(board);
    let of = |b: &Board| {
        let s = Settings::from_board(b);
        let pours: Vec<usize> = (0..b.items.len()).filter(|i| old.contains(&b.items[*i].id)).collect();
        let (book, cu) = (Book::of(b), flat::flatten(b, s.tolerance.max(100)));
        stamps(&book, &pours, &s, &Layered::of(&cu, &book.copper)).into_iter().map(|(i, h)| (b.items[i].id, h)).collect::<BTreeMap<_, _>>()
    };
    let (now, before) = (of(board), of(was));
    old.retain(|id| now.get(id) != before.get(id));
    old
}

#[test]
fn stale_since_takes_the_stamps_of_one_pass_and_names_the_same_pours() {
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let (mut named, mut left_out) = (0, 0);
    for round in 0..40 {
        let mut b = led();
        let layers = Copper::of(&b).0;
        let nets = b.nets.len() as u64;
        let spot = |next: &mut dyn FnMut(u64) -> u64| pt(mm(next(25) as f64), mm(next(15) as f64));
        for _ in 0..2 + next(5) {
            let a = spot(&mut next);
            let c = pt(a.x + mm(2.0 + next(10) as f64), a.y + mm(2.0 + next(8) as f64));
            let net = Some(NetId(next(nets) as u32));
            add_pour(&mut b, layers[next(layers.len() as u64) as usize], net, a, c);
        }
        repour_all(&mut b).unwrap();
        // Out of date before the change, for its own reasons: named only if the change reaches it too.
        let change = |b: &mut Board, next: &mut dyn FnMut(u64) -> u64| {
            let (a, net) = (spot(next), Some(NetId(next(nets) as u32)));
            let layer = layers[next(layers.len() as u64) as usize];
            match next(4) {
                0 => track(b, layer, net, a, spot(next), mm(0.25)),
                1 => {
                    let id = next_id(b);
                    let kind = Kind::Via(coppercraft_model::pcb::Via { at: a, diameter: mm(0.6), hole: mm(0.3), from: layers[0], to: *layers.last().unwrap(), mask: Default::default() });
                    b.items.push(Item { id, origin: None, net, kind }.into());
                }
                k => {
                    let tracks: Vec<usize> = (0..b.items.len()).filter(|i| matches!(b.items[*i].kind, Kind::Track { .. })).collect();
                    let Some(&i) = tracks.get(next(tracks.len().max(1) as u64) as usize) else { return };
                    if k == 2 {
                        b.items.remove(i);
                    } else {
                        let mut moved = (*b.items[i]).clone();
                        moved.net = net;
                        b.items[i] = moved.into();
                    }
                }
            }
        };
        change(&mut b, &mut next);
        let was = b.clone();
        for _ in 0..1 + next(3) {
            change(&mut b, &mut next);
        }
        let got = stale_since(&b, &was);
        assert_eq!(got, slow_stale_since(&b, &was), "round {round}");
        named += got.len();
        left_out += stale(&b).len() - got.len();
    }
    assert!(named > 10 && left_out > 3, "both kinds turn up: {named} named, {left_out} left out");
}
