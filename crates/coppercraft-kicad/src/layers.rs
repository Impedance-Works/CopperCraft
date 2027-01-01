//! Board layer naming: the model's layers to KiCad's.

use coppercraft_model::Id;
use coppercraft_model::pcb::{Board, Item, KeptOut, Kind, Layer, RegionKind, StackKind, part_takes_kinds};
use std::collections::{BTreeSet, HashMap, HashSet};

/// The copper stack of one board and the names its layers get.
#[derive(Debug, Clone)]
pub struct LayerMap {
    /// Top to bottom: the model layer, its KiCad name, whether it is a plane, its user name.
    pub copper: Vec<(Layer, String, bool, Option<String>)>,
    /// Total copper layers KiCad is told about (even, at least two).
    pub total: usize,
    pub edge_free: bool,
    /// Keepouts that keep out some kinds of copper only.
    pub(crate) kept: HashMap<Id, Vec<KeptOut>>,
    /// The ids of the board's own keepouts, which a footprint's keepout may share.
    pub(crate) board_keepouts: HashSet<Id>,
    /// Mechanical layers go by the names an import gave them, not by their numbers.
    pub imported: bool,
}

fn copper_of(b: &Board) -> Vec<Layer> {
    let mut v: Vec<Layer> = b
        .stack
        .layers
        .iter()
        .filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane))
        .filter_map(|l| l.layer)
        .collect();
    if !v.is_empty() {
        return v;
    }
    let mut seen: BTreeSet<Layer> = BTreeSet::new();
    let mut note = |l: Layer| {
        if matches!(l, Layer::Copper(_) | Layer::Plane(_)) {
            seen.insert(l);
        }
    };
    for it in &b.items {
        item_layers(&it.kind, &mut note);
    }
    for c in &b.components {
        for it in &c.footprint.items {
            item_layers(&it.kind, &mut note);
        }
    }
    let max = seen.iter().filter_map(|l| if let Layer::Copper(i) = l { Some(*i as usize) } else { None }).max().unwrap_or(1).max(1);
    let planes: Vec<Layer> = seen.iter().copied().filter(|l| matches!(l, Layer::Plane(_))).collect();
    for i in 0..max {
        v.push(Layer::Copper(i as u8));
    }
    v.extend(planes);
    v.push(Layer::Copper(max as u8));
    v
}

fn item_layers(k: &Kind, f: &mut impl FnMut(Layer)) {
    match k {
        Kind::Track { layer, .. } | Kind::Arc { layer, .. } | Kind::Fill { layer, .. } | Kind::Region { layer, .. } => f(*layer),
        Kind::Via(v) => {
            f(v.from);
            f(v.to);
        }
        Kind::Pad(p) => f(p.layer),
        Kind::Text(t) => f(t.layer),
        Kind::Pour(p) => f(p.layer),
        Kind::Dimension(d) => f(d.layer),
    }
}

fn kept_of(b: &Board) -> HashMap<Id, Vec<KeptOut>> {
    b.keepout_kinds.iter().map(|k| (k.id, k.kinds.clone())).collect()
}

fn board_keepouts(b: &Board) -> HashSet<Id> {
    b.items.iter().filter(|i| i.is_keepout()).map(|i| i.id).collect()
}

impl LayerMap {
    /// The kinds of copper the region `item` keeps out: pours alone for a cutout. `of_part` says it
    /// is a placed footprint's ([`part_takes_kinds`]).
    pub fn kept_out(&self, item: &Item, of_part: bool, kind: RegionKind) -> &[KeptOut] {
        const ALL: &[KeptOut] = &[KeptOut::Via, KeptOut::Track, KeptOut::Copper, KeptOut::SmdPad, KeptOut::ThroughPad];
        match kind {
            RegionKind::Cutout => &[KeptOut::Copper],
            _ if of_part && !part_takes_kinds(item, self.board_keepouts.contains(&item.id)) => ALL,
            _ => self.kept.get(&item.id).map_or(ALL, Vec::as_slice),
        }
    }

    /// This map with the keepout kinds of `b`, another state of the same board.
    pub fn for_board(&self, b: &Board) -> LayerMap {
        LayerMap { kept: kept_of(b), board_keepouts: board_keepouts(b), ..self.clone() }
    }

    /// Whether to put right what KiCad's design check calls broken. Only for new files: a save over
    /// the KiCad originals writes what is there.
    pub fn tidy(&self) -> bool {
        !self.imported
    }

    pub fn new(b: &Board) -> LayerMap {
        let layers = copper_of(b);
        let n = layers.len().max(2);
        let total = if n % 2 == 1 { n + 1 } else { n };
        let mut copper = vec![];
        for (i, l) in layers.iter().enumerate() {
            let name = if i == 0 {
                "F.Cu".to_string()
            } else if i == layers.len() - 1 {
                "B.Cu".to_string()
            } else {
                format!("In{i}.Cu")
            };
            let (plane, user) = b
                .stack
                .layers
                .iter()
                .find(|s| s.layer == Some(*l))
                .map(|s| (s.kind == StackKind::Plane, Some(s.name.clone()).filter(|n| !n.is_empty() && *n != name)))
                .unwrap_or((false, None));
            copper.push((*l, name, plane, user));
        }
        if copper.len() < 2 {
            copper.push((Layer::Copper(1), "B.Cu".into(), false, None));
        }
        let edge_free = b.outline.is_empty() && b.cutouts.iter().all(|c| c.is_empty());
        let kept = kept_of(b);
        LayerMap { copper, total, edge_free, kept, board_keepouts: board_keepouts(b), imported: false }
    }

    /// The KiCad names of all copper layers including padding inner layers, top to bottom, with
    /// their ids as KiCad numbers them.
    pub fn declared(&self) -> Vec<(i64, String, bool, Option<String>)> {
        let mut v: Vec<(i64, String, bool, Option<String>)> = vec![];
        let have = self.copper.len();
        for (i, (_, name, plane, user)) in self.copper.iter().enumerate() {
            if i == have - 1 {
                // Padding inner layers sit just above the bottom layer.
                for k in have - 1..self.total - 1 {
                    v.push((inner_id(k), format!("In{k}.Cu"), false, None));
                }
            }
            let id = if i == 0 {
                0
            } else if i == have - 1 {
                2
            } else {
                inner_id(i)
            };
            v.push((id, name.clone(), *plane, user.clone()));
        }
        v
    }

    fn copper_index(&self, l: Layer) -> Option<usize> {
        // As the Gerbers do: a layer the stack lists as a plane still has its number's position.
        self.copper.iter().position(|c| c.0 == l).or(match l {
            Layer::Copper(i) if (i as usize) < self.copper.len() => Some(i as usize),
            _ => None,
        })
    }

    /// The KiCad name for a model layer; `flip` is for items of a bottom-side footprint.
    pub fn name(&self, l: Layer, flip: bool) -> String {
        let f = |front: &str, back: &str| if flip { back } else { front }.to_string();
        match l {
            Layer::Copper(_) | Layer::Plane(_) => {
                let last = self.copper.len() - 1;
                let i = self.copper_index(l).unwrap_or(if l == Layer::Copper(0) { 0 } else { last });
                let i = if flip { last - i } else { i };
                self.copper[i].1.clone()
            }
            Layer::MultiLayer => f("F.Cu", "B.Cu"),
            Layer::TopOverlay => f("F.SilkS", "B.SilkS"),
            Layer::BottomOverlay => f("B.SilkS", "F.SilkS"),
            Layer::TopPaste => f("F.Paste", "B.Paste"),
            Layer::BottomPaste => f("B.Paste", "F.Paste"),
            Layer::TopSolder => f("F.Mask", "B.Mask"),
            Layer::BottomSolder => f("B.Mask", "F.Mask"),
            Layer::Mechanical(n) => {
                if let Some(name) = crate::project::layers::drawing(n, flip).filter(|_| self.imported) {
                    name
                } else if n == 1 && self.edge_free {
                    "Edge.Cuts".into()
                } else if Layer::Mechanical(n) == Layer::COURTYARD {
                    f("F.CrtYd", "B.CrtYd")
                } else if Layer::Mechanical(n) == Layer::BOTTOM_COURTYARD {
                    f("B.CrtYd", "F.CrtYd")
                } else {
                    format!("User.{}", n.clamp(1, 9))
                }
            }
            Layer::KeepOut => "Cmts.User".into(),
            Layer::DrillGuide => "Eco1.User".into(),
            Layer::DrillDrawing => "Dwgs.User".into(),
        }
    }

    /// [`name`](Self::name) for a text. A mark in the profile is what KiCad's text on Edge.Cuts
    /// is; only a text, as a line there would be outline.
    pub fn text_name(&self, l: Layer, flip: bool) -> String {
        if l == Layer::OUTLINE_MARKS { "Edge.Cuts".into() } else { self.name(l, flip) }
    }

    pub fn is_through(&self, from: Layer, to: Layer) -> bool {
        let (a, b) = (self.name(from, false), self.name(to, false));
        from == Layer::MultiLayer
            || to == Layer::MultiLayer
            || (a == "F.Cu" && b == "B.Cu")
            || (a == "B.Cu" && b == "F.Cu")
    }
}

fn inner_id(i: usize) -> i64 {
    4 + 2 * (i as i64 - 1)
}

/// The fixed non-copper layers every board declares.
pub const FIXED_LAYERS: &[(i64, &str, &str, Option<&str>)] = &[
    (9, "F.Adhes", "user", Some("F.Adhesive")),
    (11, "B.Adhes", "user", Some("B.Adhesive")),
    (13, "F.Paste", "user", None),
    (15, "B.Paste", "user", None),
    (5, "F.SilkS", "user", Some("F.Silkscreen")),
    (7, "B.SilkS", "user", Some("B.Silkscreen")),
    (1, "F.Mask", "user", None),
    (3, "B.Mask", "user", None),
    (17, "Dwgs.User", "user", Some("User.Drawings")),
    (19, "Cmts.User", "user", Some("User.Comments")),
    (21, "Eco1.User", "user", Some("User.Eco1")),
    (23, "Eco2.User", "user", Some("User.Eco2")),
    (25, "Edge.Cuts", "user", None),
    (27, "Margin", "user", None),
    (31, "F.CrtYd", "user", Some("F.Courtyard")),
    (29, "B.CrtYd", "user", Some("B.Courtyard")),
    (35, "F.Fab", "user", None),
    (33, "B.Fab", "user", None),
];
