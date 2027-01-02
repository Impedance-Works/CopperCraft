//! Length tuning patterns: the bumps that make a net longer, kept as one object that can be
//! changed later. The copper stays ordinary tracks and arcs in [`Board::items`], so every check
//! and output sees what it always did; a [`Tuning`] says which of them it owns, how they were
//! made and the straight run they replaced.

use crate::geom::{Coord, Point, Rect};
use crate::pcb::{Board, Item, Kind, Layer, NetId};
use crate::{Id, Origin};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A length tuning pattern on the board.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tuning {
    pub id: Id,
    /// Its record in the Altium or KiCad file it came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    pub settings: TuningSettings,
    /// The tuned net, or both nets of a pair.
    pub lanes: Vec<Lane>,
}

/// One net's part of a pattern. Its net and layer are those of its copper.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lane {
    /// The straight run the pattern took the place of, end to end. An Altium pattern may go
    /// round a slight bend, so this can be more than one piece.
    pub base: Vec<Straight>,
    /// The tracks and arcs of the pattern, in order along it.
    pub members: Vec<Id>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Straight {
    pub a: Point,
    pub b: Point,
    pub width: Coord,
}

/// How a pattern is drawn. The words are those of `pcb.route.tune_length`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TuningSettings {
    pub style: TuningStyle,
    pub corners: TuningCorners,
    pub size: TuningSize,
    /// The most a bump stands out from the straight run (centreline).
    pub amplitude: Coord,
    /// Copper to copper space between the legs of a bump.
    pub space: Coord,
    /// The size of mitered corners, percent of the distance between legs.
    pub miter: f64,
    /// Bumps on one side of the run only.
    pub single_side: bool,
    /// Stop at the target length; otherwise the bumps fill the run.
    pub clip: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Coord>,
    #[serde(default)]
    pub target_from: TargetFrom,
    #[serde(default)]
    pub tolerance: Coord,
    /// What one press of the plus and minus keys changes.
    pub amplitude_step: Coord,
    pub space_step: Coord,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TuningStyle {
    #[default]
    Accordion,
    Trombone,
    Sawtooth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TuningCorners {
    /// Arcs, as large as the bumps allow.
    #[default]
    Rounded,
    /// Arcs of the size `miter` gives.
    MiteredArcs,
    /// 45 degree lines of the size `miter` gives.
    MiteredLines,
    /// Not cut at all.
    Square,
}

/// Who chooses a pattern's amplitude and space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TuningSize {
    /// They are worked out to reach the target, again each time the pattern is changed.
    Auto,
    /// They are as given, and stay so.
    #[default]
    Manual,
}

/// Where a pattern's target length came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetFrom {
    #[default]
    Manual,
    /// Another net, or the other net of the pair.
    Net,
    /// The Length and Matched Lengths rules.
    Rules,
}

impl Default for TuningSettings {
    fn default() -> TuningSettings {
        const MIL: Coord = 25_400;
        TuningSettings {
            style: Default::default(), corners: Default::default(), size: Default::default(), amplitude: 0, space: 0, miter: TuningCorners::MOST, single_side: true, clip: true, target: None,
            target_from: Default::default(), tolerance: 0, amplitude_step: MIL, space_step: MIL,
        }
    }
}

impl TuningCorners {
    /// The largest `miter`: the corners of a leg meet in its middle.
    pub const MOST: f64 = 50.0;
}

/// Ends of a pattern's copper this close join.
const JOIN: f64 = 1_000.0;

impl Tuning {
    /// Whether its copper, by id in `items`, still runs from the start of what it replaced to the
    /// end of it, each lane on one net and layer.
    pub fn fits(&self, items: &HashMap<Id, &Item>) -> bool {
        !self.lanes.is_empty() && self.lanes.iter().all(|l| {
            let (Some(first), Some(last)) = (l.base.first(), l.base.last()) else { return false };
            let (mut at, mut on) = (first.a, None);
            let whole = l.members.iter().all(|m| {
                let Some((i, Kind::Track { layer, .. } | Kind::Arc { layer, .. })) = items.get(m).map(|i| (i, &i.kind)) else { return false };
                let Some((p, q)) = ends(&i.kind) else { return false };
                let (near, far) = if p.distance(at) <= q.distance(at) { (p, q) } else { (q, p) };
                let joins = near.distance(at) <= JOIN;
                at = far;
                joins && *on.get_or_insert((i.net, *layer)) == (i.net, *layer)
            });
            whole && on.is_some() && at.distance(last.b) <= JOIN
        })
    }

    pub fn members(&self) -> impl Iterator<Item = Id> + '_ {
        self.lanes.iter().flat_map(|l| l.members.iter().copied())
    }

    pub fn owns(&self, id: Id) -> bool {
        self.members().any(|m| m == id)
    }

    /// Move the straight run it remembers.
    pub fn shift(&mut self, by: Point) {
        for s in self.lanes.iter_mut().flat_map(|l| &mut l.base) {
            (s.a, s.b) = (s.a + by, s.b + by);
        }
    }
}

/// The ends of a track or an arc; none for anything a pattern cannot own.
pub fn ends(k: &Kind) -> Option<(Point, Point)> {
    match k {
        Kind::Track { a, b, .. } => Some((*a, *b)),
        Kind::Arc { arc, .. } => Some((arc.start_point(), arc.end_point())),
        _ => None,
    }
}

impl Board {
    pub fn tuning(&self, id: Id) -> Option<&Tuning> {
        self.tunings.iter().find(|t| t.id == id)
    }

    /// The pattern that owns track or arc `item`.
    pub fn tuning_of(&self, item: Id) -> Option<&Tuning> {
        self.tunings.iter().find(|t| t.owns(item))
    }

    /// The board items that select together with `item`: its union's members and its tuning
    /// pattern's members, if it is in either. Empty when it is in neither.
    pub fn select_group(&self, item: Id) -> Vec<Id> {
        let mut ids = Vec::new();
        for u in self.unions.iter().filter(|u| u.members.contains(&item)) {
            ids.extend(u.members.iter().copied());
        }
        if let Some(t) = self.tuning_of(item) {
            ids.extend(t.members());
        }
        ids
    }

    /// The copper of one lane of a pattern, in the board's order.
    pub fn lane_items<'a>(&'a self, lane: &'a Lane) -> impl Iterator<Item = &'a Item> {
        self.items.iter().map(|i| &**i).filter(|i| lane.members.contains(&i.id))
    }

    /// The net and layer of a lane's copper.
    pub fn lane_on(&self, lane: &Lane) -> Option<(Option<NetId>, Layer)> {
        self.lane_items(lane).find_map(|i| match i.kind {
            Kind::Track { layer, .. } | Kind::Arc { layer, .. } => Some((i.net, layer)),
            _ => None,
        })
    }

    /// The box around a pattern's copper, line width included.
    pub fn tuning_bounds(&self, t: &Tuning) -> Rect {
        let mut r = Rect::EMPTY;
        for i in t.lanes.iter().flat_map(|l| self.lane_items(l)) {
            r = r.union(match &i.kind {
                Kind::Track { a, b, width, .. } => Rect::new(*a, *b).inflate(width / 2),
                Kind::Arc { arc, width, .. } => arc.bbox().inflate(width / 2),
                _ => Rect::EMPTY,
            });
        }
        r
    }
}
