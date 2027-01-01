//! Parts: a placed KiCad footprint as one of the board's components.

use super::board::Cx;
use super::graphic::{Frame, edges};
use super::layers::names;
use super::nets::unescaped;
use super::outline::{ring, same_edge};
use super::pad::{margins, more_of_a_pad};
use super::text::hidden;
use super::unused::point;
use crate::import::{child_text, model_or_why, num};
use crate::sexpr::Node;
use coppercraft_model::geom::{BoardPlacement, Polygon};
use coppercraft_model::pcb::{Body, COMPONENT_KIND, Component, Edge, Footprint, Item, KeepOutOwner, Kind, Layer, RegionKind};
use coppercraft_model::sch::PartType;
use coppercraft_model::{Id, Origin, Param};

/// Board edges drawn in a part, by where each came from.
pub(super) type Cuts = Vec<(Origin, Vec<Edge>)>;

/// A part and what of it the board needs.
pub(super) struct Part {
    pub component: Component,
    /// What it draws on Edge.Cuts, on the board, each shape with where it came from.
    pub edges: Cuts,
    pub not_fitted: bool,
}

/// The words of the part's `(attr ..)`.
fn attributes(n: &Node) -> Vec<&str> {
    match n.find("attr") {
        Some(Node::List(v)) => v.iter().skip(1).filter_map(Node::text).collect(),
        _ => vec![],
    }
}

/// Whether the text or field `n` is the one called `what` (`Reference` or `Value`).
fn is_field(n: &Node, what: &str) -> bool {
    n.arg(0).is_some_and(|a| a.eq_ignore_ascii_case(what))
}

impl Cx<'_> {
    pub fn footprint(&mut self, n: &Node) -> Part {
        let bottom = child_text(n, "layer") == Some("B.Cu");
        let turn = n.find("at").map_or(0.0, |a| num(a, 2));
        let place = BoardPlacement { at: point(n, "at"), rotation: turn.rem_euclid(360.0), mirror: bottom };
        let frame = Frame { place, flip: self.flip, part: true };
        let uuid = child_text(n, "uuid").unwrap_or("").to_string();
        let lib = n.arg(0).unwrap_or("").to_string();
        let name = unescaped(lib.rsplit_once(':').map_or(lib.as_str(), |(_, n)| n));

        let mut params: Vec<Param> = n.find_all("property").filter_map(|p| Some(Param { name: p.arg(0)?.into(), value: p.arg(1)?.into() })).collect();
        let old = |what: &str| n.find_all("fp_text").find(|t| is_field(t, what)).and_then(|t| t.arg(1)).unwrap_or("").to_string();
        let mut take = |what: &str| params.iter().position(|p| p.name == what).map_or_else(|| old(what), |i| params.remove(i).value);
        let (designator, value) = (take("Reference"), take("Value"));
        params.retain(|p| p.name != "Footprint" && !p.value.is_empty() && !p.name.starts_with("ki_"));
        params.insert(0, Param { name: "Value".into(), value: value.clone() });
        self.part_vars = params.iter().map(|p| (p.name.clone(), p.value.clone())).collect();
        self.part_vars.insert("REFERENCE".into(), designator.clone());
        self.part_vars.insert("VALUE".into(), value);
        let who = if designator.is_empty() { name.clone() } else { designator.clone() };

        let attr = attributes(n);
        let tie = n.find("net_tie_pad_groups").is_some();
        let alone = attr.contains(&"board_only");
        let kind = match (tie, attr.contains(&"exclude_from_bom")) {
            (true, true) => Some(PartType::NetTie),
            (true, false) => Some(PartType::NetTieInBom),
            (false, true) => Some(if alone { PartType::Graphical } else { PartType::StandardNoBom }),
            (false, false) => alone.then_some(PartType::Mechanical),
        };
        if let Some(k) = kind {
            params.push(Param { name: COMPONENT_KIND.into(), value: k.label().into() });
        }
        if attr.contains(&"exclude_from_pos_files") {
            params.push(Param { name: coppercraft_model::pcb::PICK_AND_PLACE.into(), value: "No".into() });
        }

        let origin = self.origin(&uuid);
        let id = self.project.new_id();
        let first = self.unused.len();
        self.part_says(n, &designator);
        let kept = self.keepouts.len();
        let (items, edges, models) = self.part_items(n, &frame, &who);
        self.keepouts[kept..].iter_mut().for_each(|k| k.owner = KeepOutOwner::Component(id));
        self.unused[first..].iter_mut().for_each(|u| u.id = id);
        let bodies = self.bodies(models);
        let locked = child_text(n, "locked") == Some("yes") || matches!(n, Node::List(v) if v.iter().any(|c| matches!(c, Node::Atom(a) if a == "locked")));
        let component = Component {
            id,
            origin: Some(origin),
            designator,
            placement: place,
            footprint: Footprint { name, description: child_text(n, "descr").unwrap_or("").into(), items, bodies },
            params,
            unique_id: child_text(n, "path").unwrap_or("").trim_start_matches('/').into(),
            locked,
            part: String::new(),
        };
        self.part_vars.clear();
        Part { component, edges, not_fitted: attr.contains(&"dnp") }
    }

    /// What is drawn in a part, what of it is the board's edge, and its 3D models.
    fn part_items<'n>(&mut self, n: &'n Node, frame: &Frame, who: &str) -> (Vec<Item>, Cuts, Vec<(&'n Node, String)>) {
        let around = margins(n, self.margins);
        let (mut items, mut cut, mut models) = (vec![], vec![], vec![]);
        let Node::List(children) = n else { return (items, cut, models) };
        let mut dimensions = false;
        for c in children {
            let Some(head) = c.head() else { continue };
            let uuid = child_text(c, "uuid").unwrap_or("").to_string();
            match head {
                "pad" => items.extend(self.pad(c, frame, around, who, more_of_a_pad(c, n))),
                "zone" => items.extend(self.zone(c, Some(frame), who)),
                "property" | "fp_text" => items.extend(self.field(c, head == "property", frame, &uuid, who)),
                "model" => models.push((c, who.to_string())),
                "fp_text_box" => items.extend(self.text_box(c, frame, &uuid, who)),
                "table" => items.extend(self.table(c, frame, &uuid, who)),
                "image" | "barcode" => self.notes.fab(&format!("a {} of a part is left out", head.trim_start_matches("fp_").replace('_', " ")), who),
                "dimension" => dimensions = true,
                _ if head.starts_with("fp_") => {
                    if names(c).contains(&"Edge.Cuts") {
                        let drawn = edges(c, &|p| frame.place.apply(frame.local(p)));
                        if !drawn.is_empty() {
                            cut.push((self.origin(&uuid), drawn));
                        }
                    } else {
                        items.extend(self.shape(c, frame, &uuid, who));
                    }
                }
                _ => {}
            }
        }
        if dimensions {
            self.notes.note("dimensions drawn in a part are left out", who);
        }
        (items, cut, models)
    }

    /// A field or text of a part, drawn unless it is hidden.
    fn field(&mut self, c: &Node, property: bool, frame: &Frame, uuid: &str, who: &str) -> Vec<Item> {
        let text = c.arg(1).unwrap_or("").to_string();
        // A field that only carries data has no layer.
        if hidden(c) || c.find("layer").is_none() {
            return vec![];
        }
        let special = [("Reference", ".Designator"), ("Value", ".Comment")].into_iter().find(|(f, _)| (property || c.arg(0) == Some(&f.to_lowercase())) && is_field(c, f)).map(|(_, t)| t);
        self.text(c, &text, special, frame, uuid, who)
    }

    fn bodies(&mut self, models: Vec<(&Node, String)>) -> Vec<Body> {
        let mut out = vec![];
        for (m, _) in models {
            match model_or_why(m) {
                Ok(Some((file, place))) => out.push(Body { file, ..Body::for_model(vec![], Some(place)) }),
                Ok(None) => {}
                Err((file, why)) => {
                    let name = file.rsplit(['/', '\\', ':']).next().unwrap_or_default();
                    let why = why.replace("it is ", "they are ").replace("its ", "their ");
                    self.notes.note(&format!("3D models were left out, as {why}"), name);
                }
            }
        }
        out
    }
}

/// A loop of a part that cuts the board, as the part's own. A loop one shape draws keeps that shape's
/// place as its origin.
pub(super) fn cutout(c: &Component, edges: &[Edge], id: Id, shapes: &[(Origin, Vec<Edge>)]) -> Item {
    let polygon = Polygon::new(ring(edges).into_iter().map(|p| c.placement.unapply(p)).collect());
    let origin = shapes.iter().find(|(_, drawn)| drawn.len() == edges.len() && edges.iter().all(|e| drawn.iter().any(|o| same_edge(e, o)))).map(|(origin, _)| origin.clone());
    Item { id, origin, net: None, kind: Kind::Region { layer: Layer::MultiLayer, polygon, kind: RegionKind::BoardCutout } }
}
