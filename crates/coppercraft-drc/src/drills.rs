//! HoleToHoleClearance: every drilled hole of a board (pad holes, slots and vias), and which two
//! are too close together. The tools that place vias ask the same code, so they agree with DRC.

use super::*;

/// One drilled hole or slot.
#[derive(Debug, Clone)]
pub struct Drill {
    pub geo: Geo,
    pub net: Option<NetId>,
    pub key: ItemRef,
    pub info: Info,
    /// The copper positions it is drilled between.
    pub span: (usize, usize),
    pub plated: bool,
}

/// Two holes closer than a rule allows.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TooClose<'a> {
    pub rule: &'a Rule,
    pub gap: Coord,
    /// Edge to edge; not positive when they overlap.
    pub distance: f64,
    pub at: Point,
}

/// How holes `a` and `b` break HoleToHoleClearance, if they do. Vias whose layer spans do not
/// overlap are drilled separately and never do.
pub(crate) fn too_close<'a>(rules: &'a [Rule], a: &Drill, b: &Drill) -> Option<TooClose<'a>> {
    if a.span.1 < b.span.0 || b.span.1 < a.span.0 {
        return None;
    }
    let rule = applicable(rules, &RuleKind::HoleToHoleClearance, &a.info, Some(&b.info))?;
    let gap = rule.length("GAP")?.0;
    let (distance, at) = distance(&a.geo, &b.geo);
    (distance + SLACK < gap as f64).then_some(TooClose { rule, gap, distance, at })
}

impl Ctx<'_> {
    /// Every hole of the board, those of its parts too.
    pub(crate) fn drills(&self) -> Vec<Drill> {
        let n = self.copper.count();
        let mut out = vec![];
        let mut visit = |item: &Item, xf: Place, comp: Option<&Component>| {
            let (geo, span, net, plated) = match &item.kind {
                pcb::Kind::Via(v) => {
                    let span = self.copper.via(v, xf).unwrap_or((0, n - 1));
                    (Geo::capsule(xf.p(v.at), xf.p(v.at), v.hole), span, item.net, true)
                }
                pcb::Kind::Pad(p) => {
                    let Some(h) = &p.hole else { return };
                    (hole_geo(xf.p(p.at), xf.angle(p.angle), h), (0, n - 1), p.net.or(item.net), h.plated)
                }
                _ => return,
            };
            let key = match (&item.kind, comp) {
                (pcb::Kind::Pad(p), Some(c)) => ItemRef::Pad { designator: c.designator.clone(), pad: p.name.clone() },
                (_, Some(c)) => ItemRef::Part { designator: c.designator.clone(), id: item.id },
                (_, None) => ItemRef::Item(item.id),
            };
            out.push(Drill { geo, net, key, info: self.info(item, comp), span, plated });
        };
        for item in &self.board.items {
            visit(item, Place::FREE, None);
        }
        for comp in &self.board.components {
            for item in &comp.footprint.items {
                visit(item, Place::of(comp), Some(comp));
            }
        }
        out
    }

    /// Drilled holes closer than HoleToHoleClearance's gap, edge to edge.
    pub(crate) fn hole_to_hole(&mut self) {
        let holes = self.drills();
        let boxes: Vec<Rect> = holes.iter().map(|h| h.geo.bbox).collect();
        let mut found = vec![];
        mfg::near_pairs(&boxes, mfg::widest(self.rules, &RuleKind::HoleToHoleClearance, "GAP"), |i, j| {
            let (a, b) = (&holes[i], &holes[j]);
            if a.key == b.key {
                return;
            }
            let Some(TooClose { rule, gap, distance: d, at }) = too_close(self.rules, a, b) else { return };
            let (ka, kb) = mfg::ordered(&a.key, &b.key);
            let what = if d <= 0.0 { "overlap".to_string() } else { format!("are {:.3} mm apart", to_mm(d.round() as Coord)) };
            let message = format!("{}: the holes of {ka} and {kb} {what}; the drill would break through, so move one of them", label(rule, &mm_str(gap)));
            found.push(Violation { kind: Kind::HoleToHole, message, at, items: vec![ka, kb] });
        });
        self.out.extend(found);
    }
}
