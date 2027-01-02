//! Text on the top and bottom tooling strips of a panel (`strip_text` of pcb.panel.new and
//! pcb.panel.auto): where it goes, whether it fits, and what the values in it (`{Rev}`) can be.
//! The words themselves are filled in by [`Fields`], for board text everywhere.

use super::board::{LayerArg, default_stroke, layer, text_width};
use super::Len;
use crate::{Error, Session};
use coppercraft_model::expansion::{Expansions, MASK_GROWTH};
use coppercraft_model::frame::{Fields, text_values};
use coppercraft_model::geom::{Coord, Rect, mm, pt, to_mm};
use coppercraft_model::panel::{self, Along};
use coppercraft_model::pcb::{Board, Item, Kind, Layer, Text};
use coppercraft_model::Project;
use serde::Deserialize;
use serde_json::{Value, json};

/// Between the ink and a hole, a fiducial's mask opening or the strip's edge.
const CLEAR: Coord = 250_000;
/// The letters' height when none is given.
const HEIGHT: Coord = 1_500_000;

/// Text for a panel's strips as a command takes it.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct Arg {
    top: Option<String>,
    bottom: Option<String>,
    layer: Option<LayerArg>,
    align: Option<String>,
    height: Option<Len>,
}

/// The text for each strip and how it is drawn.
pub(super) struct Texts {
    top: String,
    bottom: String,
    layer: Layer,
    along: Along,
    height: Coord,
    /// Width each character had on the top and bottom strips, else its height.
    widths: [Option<Coord>; 2],
}

/// The strips of a panel being laid out: which there are, their width and the panel's size.
pub(super) struct Strips {
    pub bottom: bool,
    pub top: bool,
    pub width: Coord,
    pub panel: Rect,
}

impl Strips {
    fn rect(&self, top: bool) -> Rect {
        let r = self.panel;
        if top { Rect::new(pt(r.min.x, r.max.y - self.width), r.max) } else { Rect::new(r.min, pt(r.max.x, r.min.y + self.width)) }
    }
}

/// The strip text panel `b` has: the item and the text, for the top and the bottom.
fn on_board(b: &Board) -> impl Iterator<Item = (bool, Along, &Item, &Text)> {
    b.items.iter().filter_map(|i| {
        let (top, along) = panel::strip_text(i)?;
        let Kind::Text(t) = &i.kind else { return None };
        Some((top, along, &**i, t))
    })
}

impl Texts {
    /// What `arg` asks for on panel `pi`; what it leaves out stays as the panel has it.
    pub fn read(p: &Project, pi: usize, arg: Option<&Arg>) -> crate::Result<Texts> {
        let b = &p.boards[pi];
        let mut t = Texts { top: String::new(), bottom: String::new(), layer: Layer::TopOverlay, along: Along::Centre, height: HEIGHT, widths: [None; 2] };
        for (top, along, _, x) in on_board(b) {
            *(if top { &mut t.top } else { &mut t.bottom }) = x.text.clone();
            (t.layer, t.along, t.height) = (x.layer, along, x.height);
            t.widths[usize::from(top)] = x.width;
        }
        let Some(a) = arg else { return Ok(t) };
        if let Some(l) = &a.layer {
            t.layer = layer(b, l)?;
            if !matches!(t.layer, Layer::TopOverlay | Layer::BottomOverlay) {
                return Err(Error::Refused("strip text goes on a silkscreen: use layer \"top_silk\" or \"bottom_silk\"".into()));
            }
        }
        if let Some(x) = &a.align {
            t.along = match x.trim().to_ascii_lowercase().as_str() {
                "left" => Along::Left,
                "centre" | "center" | "centred" | "centered" | "middle" => Along::Centre,
                "right" => Along::Right,
                _ => return Err(Error::Refused(format!("strip text align `{x}` is not known: use \"left\", \"centre\" or \"right\""))),
            };
        }
        if let Some(h) = a.height {
            if h.0 < mm(0.5) {
                return Err(Error::Refused("text under 0.5 mm high will not print legibly (most fabs want 0.8 mm or more): give strip_text a bigger `height`".into()));
            }
            t.height = h.0;
        }
        for (to, from) in [(&mut t.top, &a.top), (&mut t.bottom, &a.bottom)] {
            if let Some(x) = from {
                *to = x.split_whitespace().next().map_or_else(String::new, |_| x.trim().to_string());
            }
        }
        Ok(t)
    }

    /// Put the text on the strips of panel `pi`, which is laid out but for it, clear of what is
    /// there. Returns what went on; `warnings` gets what did not fit and why.
    pub fn place(&self, s: &mut Session, pi: usize, strips: &Strips, preset: &str, warnings: &mut Vec<String>) -> crate::Result<Vec<Value>> {
        let (f, mut made) = (Fields::of_board(&s.project, pi), vec![]);
        for (top, name, there, raw) in [(true, "top", strips.top, &self.top), (false, "bottom", strips.bottom, &self.bottom)] {
            if raw.is_empty() {
                continue;
            }
            check(&s.project, &f, raw)?;
            if !there {
                warnings.push(format!("the panel has no {name} strip, so its text {raw:?} is left off: put a strip there (`rails.sides` \"top_bottom\") or clear it"));
                continue;
            }
            for (_, n) in text_values(raw) {
                if f.get(n).is_some_and(|v| v.trim().is_empty()) {
                    warnings.push(format!("{{{}}} in the {name} strip text is empty: {}", n.trim(), empty(n)));
                }
            }
            let words = f.fill_board(raw);
            let width = self.widths[usize::from(top)];
            let len = text_width(&words, &Default::default(), self.height, width.unwrap_or(self.height));
            let b = &s.project.boards[pi];
            let strip = strips.rect(top);
            let at = match spot(b, &f, strip, self, len) {
                Ok((at, cut)) => {
                    if cut > 0 {
                        warnings.push(format!("the {name} strip text is longer than the space between V-score lines, so {cut} of them cut through its letters: shorten it, or lower `strip_text.height`"));
                    }
                    at
                }
                Err(free) => {
                    let least = b.fab.as_ref().and_then(|x| x.rules.as_ref()).map_or(0, |r| r.silk_min_text_height).max(mm(0.8));
                    warnings.push(too_long(&format!("the {name} strip text {words:?}"), &words, len, free, self.height, strip.height() - 2 * CLEAR - default_stroke(self.height), least));
                    continue;
                }
            };
            let width = width.filter(|w| *w != self.height);
            let text = Text { layer: self.layer, at: pt(at, strip.centre().y - self.height / 2), text: raw.clone(), height: self.height, width, stroke: default_stroke(self.height), angle: 0.0, mirror: self.layer == Layer::BottomOverlay, font: Default::default(), text_box: None, on_baseline: false };
            let id = s.project.new_id();
            made.push(json!({"id": id.0, "strip": name, "text": raw, "shows": words}));
            s.project.boards[pi].items.push(Item { id, origin: Some(panel::strip_origin(preset, top, self.along)), net: None, kind: Kind::Text(text) }.into());
        }
        Ok(made)
    }
}

/// Refuse board text naming a value there is none of.
pub(super) fn check(p: &Project, f: &Fields, text: &str) -> crate::Result<()> {
    f.check_board(p, text).map_err(Error::Refused)
}

/// Where an empty value comes from.
fn empty(name: &str) -> &'static str {
    match coppercraft_model::frame::key(name).as_str() {
        "revision" => "give the project a revision (title block Revision, or sch.sheet.template.apply {\"rev\": \"A\"})",
        "thickness" => "give the board a layer stack (Design > Layer Stack Manager; pcb.stackup)",
        _ => "set it, or take it out of the text",
    }
}

/// Why text `len` long has no place in `free` of a strip that takes letters `tallest` high.
fn too_long(what: &str, words: &str, len: Coord, free: Coord, height: Coord, tallest: Coord, least: Coord) -> String {
    if height > tallest {
        return format!("{what} is left off: {} mm letters are too tall for the strip, use `strip_text.height` \"{:.1}mm\" or less, or a wider strip", to_mm(height), (to_mm(tallest) * 10.0).floor() / 10.0);
    }
    let over = words.chars().count() as f64 * (len - free) as f64 / len.max(1) as f64;
    let fits = (to_mm(height) * free as f64 / len.max(1) as f64 * 10.0).floor() / 10.0;
    let lower = if mm(fits) >= least { format!(", or use `strip_text.height` \"{fits}mm\"") } else { String::new() };
    format!("{what} is left off: it is {:.1} mm long and the strip has {:.1} mm clear of tooling holes and fiducials. Shorten it by about {} characters{lower}", to_mm(len), to_mm(free), over.ceil())
}

/// Along the strip, what is taken in the band `y0..y1`: by holes, fiducials, other parts and text
/// (`true`), and by V-score lines and their labels (`false`), which text only avoids if it can.
fn taken(b: &Board, f: &Fields, y0: Coord, y1: Coord, side: Layer) -> Vec<(Coord, Coord, bool)> {
    let (mut out, rules) = (vec![], Expansions::of(b));
    for i in b.items.iter().filter(|i| panel::strip_text(i).is_none()) {
        let (r, hard) = match &i.kind {
            Kind::Pad(p) => {
                let open = pt(p.size.x.max(p.hole.as_ref().map_or(0, |h| h.diameter)), p.size.y);
                let half = open.x.max(open.y) / 2 + rules.of_item(i, None).mask.unwrap_or(MASK_GROWTH).max(0);
                (Rect::new(p.at, p.at).inflate(half), true)
            }
            Kind::Track { layer: Layer::VSCORE, a, b, width } => (Rect::new(*a, *b).inflate(width / 2), false),
            Kind::Text(t) if t.layer == side || t.layer == Layer::OUTLINE_MARKS => {
                (coppercraft_gerber::font::board_text(&f.board_text(t, 0.0)).iter().flat_map(|(a, b)| [*a, *b]).collect::<Rect>().inflate(t.stroke / 2), t.layer == side)
            }
            _ => continue,
        };
        if !r.is_empty() && r.min.y < y1 && r.max.y > y0 {
            out.push((r.min.x - CLEAR, r.max.x + CLEAR, hard));
        }
    }
    out.sort_unstable();
    out
}

/// The clear stretches of `x0..x1` between what is taken.
fn stretches(x0: Coord, x1: Coord, taken: impl Iterator<Item = (Coord, Coord)>) -> Vec<(Coord, Coord)> {
    let (mut out, mut from) = (vec![], x0);
    for (a, b) in taken {
        if a > from {
            out.push((from, a.min(x1)));
        }
        from = from.max(b);
    }
    if from < x1 {
        out.push((from, x1));
    }
    out.retain(|(a, b)| b > a);
    out
}

/// Where text `len` long is anchored on `strip`, and how many V-score lines cut it; the longest
/// clear stretch when it has no place.
fn spot(b: &Board, f: &Fields, strip: Rect, t: &Texts, len: Coord) -> Result<(Coord, usize), Coord> {
    let pen = default_stroke(t.height);
    let (mid, half) = (strip.centre().y, (t.height + pen) / 2 + CLEAR);
    let taken = taken(b, f, mid - half + CLEAR, mid + half - CLEAR, t.layer);
    let (x0, x1) = (strip.min.x + CLEAR, strip.max.x - CLEAR);
    let hard = stretches(x0, x1, taken.iter().filter(|x| x.2).map(|x| (x.0, x.1)));
    let need = len + pen;
    let widest = |v: &[(Coord, Coord)]| v.iter().copied().max_by_key(|(a, b)| b - a);
    let longest = widest(&hard).map_or(0, |(a, b)| (b - a - pen).max(0));
    if 2 * half > strip.height() {
        return Err(longest);
    }
    // Text on the bottom reads from the other side: its left is on the right.
    let along = match t.along {
        Along::Left if t.layer == Layer::BottomOverlay => Along::Right,
        Along::Right if t.layer == Layer::BottomOverlay => Along::Left,
        x => x,
    };
    let find = |v: Vec<(Coord, Coord)>| -> Option<(Coord, Coord)> {
        let fits: Vec<(Coord, Coord)> = v.into_iter().filter(|(a, b)| b - a >= need).collect();
        let c = strip.centre().x;
        let (a, b) = match along {
            Along::Left => *fits.first()?,
            Along::Right => *fits.last()?,
            Along::Centre => fits.iter().copied().find(|(a, b)| c - need / 2 >= *a && c + need / 2 <= *b).map(|_| (c, c)).or_else(|| widest(&fits))?,
        };
        Some(match along {
            Along::Left => (a, a + need),
            Along::Right => (b - need, b),
            Along::Centre => ((a + b) / 2 - need / 2, (a + b) / 2 + need / 2),
        })
    };
    let all = stretches(x0, x1, taken.iter().map(|x| (x.0, x.1)));
    let (a, z) = find(all).or_else(|| find(hard)).ok_or(longest)?;
    let cut = b.items.iter().filter(|i| matches!(&i.kind, Kind::Track { layer: Layer::VSCORE, a: p, b: q, .. } if p.x == q.x && p.x > a && p.x < z)).count();
    Ok((match along {
        Along::Left => a + pen / 2,
        Along::Centre => (a + z) / 2,
        Along::Right => z - pen / 2,
    }, cut))
}

/// For design.check: strip text of panel `bi` whose values have grown until it no longer fits.
pub(super) fn checks(p: &Project, bi: usize) -> Vec<String> {
    let b = &p.boards[bi];
    let mut texts = on_board(b).peekable();
    if texts.peek().is_none() {
        return vec![];
    }
    let (f, outline) = (Fields::of_board(p, bi), panel::outline_box(b));
    texts.filter_map(|(top, along, _, t)| {
        let drawn = f.board_text(t, along.before());
        let r = coppercraft_gerber::font::board_text(&drawn).iter().flat_map(|(a, b)| [*a, *b]).collect::<Rect>().inflate(t.stroke / 2);
        let hit = taken(b, &f, r.min.y, r.max.y, t.layer).iter().any(|(a, z, hard)| *hard && a + CLEAR < r.max.x && z - CLEAR > r.min.x);
        let out = !outline.contains(r.min) || !outline.contains(r.max);
        (!r.is_empty() && (hit || out)).then(|| format!("the {} strip text now reads {:?} and {}: lay the panel out again (pcb.panel.auto; Design > Panelization) and shorten it if it still does not fit", if top { "top" } else { "bottom" }, drawn.text, if out { "runs off the panel" } else { "runs into a tooling hole, a fiducial or other text" }))
    }).collect()
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_gerber::{Options, collect};
    use coppercraft_model::panel;
    use coppercraft_model::pcb::{Board, Kind, Text};
    use serde_json::{Value, json};

    const TOP: &str = "{Board}  REV {Rev}  {Date}";
    const BOTTOM: &str = "PANEL {PanelX} x {PanelY}   {Columns} x {Rows}   GAP {GapX} x {GapY}   STEP {StepX} x {StepY}";

    /// A 40 x 30 mm board at revision A of 24 December 2026.
    fn board() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "USB LED Board"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        s.project.params.push(coppercraft_model::Param { name: "Revision".into(), value: "A".into() });
        s.project.stamp.date = "2026-12-24".into();
        s
    }

    fn new(s: &mut Session, more: Value) -> (usize, Value) {
        let mut p = json!({"board": 0, "rows": 2, "cols": 3});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let r = s.run("pcb.panel.new", p).unwrap();
        (r["board"].as_u64().unwrap() as usize, r)
    }

    fn texts(b: &Board) -> Vec<&Text> {
        b.items.iter().filter_map(|i| if let Kind::Text(t) = &i.kind { Some(t) } else { None }).collect()
    }

    fn words(s: &Session, pi: usize) -> Vec<String> {
        texts(&panel::flatten(&s.project, pi).unwrap()).iter().map(|t| t.text.clone()).collect()
    }

    fn warned(r: &Value) -> String {
        r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap()).collect::<Vec<_>>().join("\n")
    }

    /// Extent of one text as drawn.
    fn extent(t: &Text) -> coppercraft_model::geom::Rect {
        coppercraft_gerber::font::board_text(t).iter().flat_map(|(a, b)| [*a, *b]).collect::<coppercraft_model::geom::Rect>().inflate(t.stroke / 2)
    }

    #[test]
    fn the_strips_show_the_panel_as_it_is_now() {
        let mut s = board();
        let (pi, r) = new(&mut s, json!({"strip_text": {"top": TOP, "bottom": BOTTOM}}));
        assert_eq!(words(&s, pi), ["USB LED Board  REV A  24 DEC 2026", "PANEL 124 mm x 76 mm   3 x 2   GAP 2 mm x 2 mm   STEP 42 mm x 32 mm"], "{r}");
        assert_eq!((r["strip_text"][0]["strip"].as_str(), r["strip_text"][0]["shows"].as_str()), (Some("top"), Some("USB LED Board  REV A  24 DEC 2026")));
        assert_eq!(warned(&r), "");
        // Laid out again with nothing said about the text, it stays and follows.
        s.run("pcb.panel.auto", json!({"board": pi, "rows": 3, "cols": 3, "gap": "3mm"})).unwrap();
        assert_eq!(words(&s, pi)[1], "PANEL 126 mm x 112 mm   3 x 3   GAP 3 mm x 3 mm   STEP 43 mm x 33 mm");
        // Changed without laying out: the revision, on this board and on any other text.
        s.project.params[0].value = "B2".into();
        s.run("pcb.place.text", json!({"board": 0, "at": ["2mm", "2mm"], "text": "{Board} {rev} {Layers}L ${KICAD}"})).unwrap();
        let now = words(&s, pi);
        assert!(now[0].contains("REV B2"), "{now:?}");
        assert!(now.contains(&"USB LED Board B2 2L ${KICAD}".to_string()), "{now:?}");
        assert_eq!(texts(&panel::shown(&s.project, 0).unwrap())[0].text, "USB LED Board B2 2L ${KICAD}");
        // One strip changed, one cleared.
        s.run("pcb.panel.auto", json!({"board": pi, "rows": 3, "cols": 3, "strip_text": {"top": "", "bottom": "{Copies} UP {Separation} {Strip} {Fab} {Thickness}"}})).unwrap();
        let b = &s.project.boards[pi];
        assert_eq!((texts(b).len(), texts(b)[0].text.as_str()), (1, "{Copies} UP {Separation} {Strip} {Fab} {Thickness}"));
        assert!(words(&s, pi)[0].starts_with("9 UP Mouse bites 5 mm JLCPCB"), "{:?}", words(&s, pi));
    }

    #[test]
    fn a_strip_text_keeps_the_width_it_was_given() {
        let mut s = board();
        let (pi, _) = new(&mut s, json!({"strip_text": {"top": "REV {Rev}", "bottom": "LOT"}}));
        let id = |s: &Session, text: &str| s.project.boards[pi].items.iter().find_map(|i| if matches!(&i.kind, Kind::Text(t) if t.text == text) { Some(i.id.0) } else { None }).unwrap();
        s.run("pcb.set_text", json!({"board": pi, "id": id(&s, "REV {Rev}"), "width": "2mm"})).unwrap();
        s.run("pcb.panel.auto", json!({"board": pi, "rows": 2, "cols": 3})).unwrap();
        let width = |s: &Session, text: &str| texts(&s.project.boards[pi]).into_iter().find(|t| t.text == text).unwrap().width;
        assert_eq!(width(&s, "REV {Rev}"), Some(coppercraft_model::geom::mm(2.0)));
        assert_eq!(width(&s, "LOT"), None);
    }

    /// Every strip text keeps off holes, fiducials and the panel's edge, on either side.
    #[test]
    fn text_keeps_clear_and_centred_while_its_values_change() {
        for layer in ["top_silk", "bottom_silk"] {
            for align in ["left", "centre", "right"] {
                let mut s = board();
                let (pi, r) = new(&mut s, json!({"strip_text": {"top": TOP, "bottom": BOTTOM, "layer": layer, "align": align}}));
                assert_eq!(r["strip_text"].as_array().unwrap().len(), 2, "{r}");
                let mid = |s: &Session| {
                    let flat = panel::flatten(&s.project, pi).unwrap();
                    for t in texts(&flat) {
                        let e = extent(t);
                        assert!(e.min.x > 0 && e.max.x < 124_000_000, "{layer} {align} {e:?}");
                        for i in flat.items.iter() {
                            if let Kind::Pad(p) = &i.kind && !p.name.is_empty() {
                                let half = p.size.x / 2 + p.expansion.mask.unwrap_or(super::MASK_GROWTH);
                                assert!(p.at.x + half <= e.min.x || p.at.x - half >= e.max.x || p.at.y + half <= e.min.y || p.at.y - half >= e.max.y, "{layer} {align}: {} over {:?}", t.text, p.name);
                            }
                        }
                    }
                    (extent(texts(&flat)[0]).min.x, extent(texts(&flat)[0]).centre().x, extent(texts(&flat)[0]).max.x)
                };
                let one = mid(&s);
                s.project.params[0].value = "AA10".into();
                let two = mid(&s);
                assert!(two.2 - two.0 > one.2 - one.0);
                let kept = match (align, layer) {
                    ("centre", _) => two.1 - one.1,
                    ("left", "top_silk") | ("right", "bottom_silk") => two.0 - one.0,
                    _ => two.2 - one.2,
                };
                assert!(kept.abs() < 200_000, "{layer} {align}: moved {kept}");
            }
        }
    }

    #[test]
    fn an_unknown_value_is_refused_with_the_known_ones() {
        let mut s = board();
        s.project.params.push(coppercraft_model::Param { name: "Customer".into(), value: "Acme".into() });
        for (id, p) in [
            ("pcb.panel.new", json!({"board": 0, "rows": 2, "cols": 3, "strip_text": {"top": "LOT {Lot}"}})),
            ("pcb.place.text", json!({"board": 0, "at": [0, 0], "text": "LOT {Lot}"})),
            ("pcb.place.text_frame", json!({"board": 0, "a": [0, 0], "b": ["30mm", "20mm"], "text": "LOT {Lot}"})),
        ] {
            let e = s.run(id, p).unwrap_err().to_string();
            assert!(e.contains("`{Lot}`") && e.contains("{Board} {Rev} {Date}") && e.contains("{Thickness} {Customer}") && !e.contains("{Revision}"), "{id}: {e}");
        }
        assert_eq!(s.project.boards.len(), 1);
        let (pi, _) = new(&mut s, json!({"strip_text": {"top": "FOR {customer}"}}));
        assert_eq!(words(&s, pi), ["FOR Acme"]);
        let id = s.project.boards[pi].items.last().unwrap().id.0;
        assert!(s.run("pcb.set_text", json!({"board": pi, "id": id, "text": "{Nope}"})).is_err());
    }

    #[test]
    fn text_that_does_not_fit_says_what_to_shorten() {
        let mut s = board();
        let (pi, r) = new(&mut s, json!({"strip_text": {"top": format!("{TOP} {BOTTOM} {TOP}"), "bottom": "OK"}}));
        assert_eq!(words(&s, pi), ["OK"]);
        let w = warned(&r);
        assert!(w.contains("top strip text") && w.contains("Shorten it by about"), "{w}");
        // Too tall, and no strip to be on.
        let r = s.run("pcb.panel.auto", json!({"board": pi, "rows": 2, "cols": 3, "strip_text": {"height": "5mm"}})).unwrap();
        assert!(warned(&r).contains("too tall"), "{r}");
        let r = s.run("pcb.panel.auto", json!({"board": pi, "rows": 2, "cols": 3, "rails": {"sides": "left_right"}, "strip_text": {"top": "HI"}})).unwrap();
        assert!(warned(&r).contains("no top strip"), "{r}");
        // The height a warning offers does fit.
        let long = "PANEL FOR ASSEMBLY {Board} {Board} {Board} {Board} {Board} {Board}";
        let r = s.run("pcb.panel.auto", json!({"board": pi, "rows": 2, "cols": 3, "strip_text": {"top": long, "height": "1.5mm"}})).unwrap();
        let w = warned(&r);
        let h = w.split("`strip_text.height` \"").nth(1).unwrap_or_else(|| panic!("{w}")).split('"').next().unwrap();
        let r = s.run("pcb.panel.auto", json!({"board": pi, "rows": 2, "cols": 3, "strip_text": {"top": long, "height": h}})).unwrap();
        assert!(!warned(&r).contains("left off"), "{r}");
        // It grows after the panel is laid out: design.check says so.
        s.run("pcb.panel.auto", json!({"board": pi, "rows": 2, "cols": 3, "strip_text": {"top": "{Board} REV {Rev}", "bottom": "", "height": "1.5mm"}})).unwrap();
        assert!(super::checks(&s.project, pi).is_empty());
        s.project.params[0].value = "A".repeat(100);
        assert!(super::checks(&s.project, pi)[0].contains("runs off the panel"), "{:?}", super::checks(&s.project, pi));
        s.project.params[0].value = String::new();
        let r = s.run("pcb.panel.auto", json!({"board": pi, "rows": 2, "cols": 3})).unwrap();
        assert!(warned(&r).contains("{Rev} in the top strip text is empty"), "{r}");
    }

    #[test]
    fn v_score_lines_are_avoided_when_the_text_is_short_enough() {
        let mut s = board();
        let (pi, r) = new(&mut s, json!({"separation": "vscore", "strip_text": {"top": "REV {Rev}", "bottom": BOTTOM}}));
        let w = warned(&r);
        assert!(w.contains("bottom strip text is longer than the space between V-score lines, so 2 of them"), "{w}");
        assert!(!w.contains("top strip"), "{w}");
        let flat = panel::flatten(&s.project, pi).unwrap();
        let t = extent(texts(&flat).iter().find(|t| t.text == "REV A").unwrap());
        assert!(t.min.x > 40_000_000 && t.max.x < 80_000_000, "{t:?}");
        assert!(words(&s, pi).iter().any(|w| w.contains("GAP 0 mm x 0 mm   STEP 40 mm x 30 mm")));
    }

    /// The Gerber, the picture and the PDF take the board from [`panel::flatten`], as the 2D and 3D
    /// views do: the silkscreen file holds the strokes the views draw, line for line.
    #[test]
    fn the_gerber_says_what_the_screen_shows() {
        let mut s = board();
        s.run("pcb.place.text", json!({"board": 0, "at": ["5mm", "5mm"], "text": "{Board} {Rev}"})).unwrap();
        let (pi, _) = new(&mut s, json!({"strip_text": {"top": TOP, "bottom": BOTTOM}}));
        let dir = std::env::temp_dir().join(format!("coppercraft-striptext-{}", std::process::id()));
        for bi in [0, pi] {
            let _ = std::fs::remove_dir_all(&dir);
            let g = s.run("export.gerbers", json!({"board": bi, "dir": dir})).unwrap();
            let file = g["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).find(|f| f.contains("F_Silk") || f.contains("Top_Silk") || f.ends_with(".GTO")).unwrap_or_else(|| panic!("{g}"));
            let got = std::fs::read_to_string(dir.join(file)).unwrap();
            let screen = panel::shown(&s.project, bi).unwrap().into_owned();
            let want: usize = texts(&screen).iter().map(|t| coppercraft_gerber::font::board_text(t).len()).sum();
            assert!(want > 50);
            assert_eq!(collect(&screen, &Options::default()).silk[0].len(), want);
            // Written alone, the words on the screen make the same file.
            let mut plain = s.project.clone();
            plain.boards[bi] = screen.into();
            let mut t = crate::session();
            t.project = plain;
            let again = dir.join("again");
            t.run("export.gerbers", json!({"board": bi, "dir": again})).unwrap();
            let body = |x: &str| x.lines().filter(|l| !l.contains("CreationDate") && !l.contains("ProjectId")).map(str::to_string).collect::<Vec<_>>();
            assert_eq!(body(&got), body(&std::fs::read_to_string(again.join(file)).unwrap()));
        }
        // KiCad has no such values: its file holds the words.
        s.run("export.kicad", json!({"dir": dir.join("k"), "name": "p"})).unwrap();
        let all: String = std::fs::read_dir(dir.join("k")).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|x| x == "kicad_pcb")).map(|f| std::fs::read_to_string(f.path()).unwrap()).collect();
        assert!(all.contains("USB LED Board  REV A  24 DEC 2026") && !all.contains("{Rev}"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Text and its anchor survive saving, so a panel opened again still follows its values.
    #[test]
    fn strip_text_stays_live_after_saving() {
        let mut s = board();
        let (pi, _) = new(&mut s, json!({"strip_text": {"top": TOP, "align": "right"}}));
        let dir = std::env::temp_dir().join(format!("coppercraft-stripsave-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        s.run("project.save", json!({"path": dir.join("p.ccprj")})).unwrap();
        let mut t = crate::session();
        t.run("project.open", json!({"path": dir.join("p.ccprj")})).unwrap();
        t.project.params[0].value = "C".into();
        t.run("pcb.panel.auto", json!({"board": pi, "rows": 2, "cols": 2})).unwrap();
        let item = t.project.boards[pi].items.iter().find(|i| matches!(i.kind, Kind::Text(_))).unwrap();
        assert_eq!(panel::strip_text(item), Some((true, panel::Along::Right)));
        assert!(words(&t, pi)[0].contains("REV C"), "{:?}", words(&t, pi));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
