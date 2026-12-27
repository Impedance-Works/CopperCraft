//! The layer stack and board finish from a board's setup.

use crate::import::{child_text, num};
use crate::sexpr::Node;
use coppercraft_model::geom::{Coord, mm};
use coppercraft_model::pcb::{DEFAULT_MASK, FabSpec, Layer, LayerStack, Ply, StackKind, StackLayer};

const COPPER: Coord = 35_000;
const FIX: &str = "set it under Design > Layer Stack Manager (pcb.stackup.layer)";

fn row(layer: Option<Layer>, name: &str, kind: StackKind, thickness: Coord) -> StackLayer {
    let material = if matches!(kind, StackKind::Signal) { "Copper".into() } else { String::new() };
    StackLayer { layer, name: name.into(), kind, thickness, material, dielectric_constant: None, ply: None, altium: None }
}

fn positive(n: &Node, name: &str) -> Option<f64> {
    child_text(n, name).and_then(|v| v.parse::<f64>().ok()).filter(|v| *v > 0.0)
}

/// A dielectric's plies: the row itself and one for each `addsublayer` in it.
fn plies(n: &Node) -> Vec<Node> {
    let Node::List(v) = n else { return vec![] };
    v.split(|c| matches!(c, Node::Atom(a) if a == "addsublayer")).map(|part| {
        let mut part = part.to_vec();
        if part.first().and_then(Node::text) != Some("layer") {
            part.insert(0, Node::Atom("layer".into()));
        }
        Node::List(part)
    }).collect()
}

/// The dielectric rows between copper `n` and the next.
fn dielectric(n: usize, rows: &[&Node], assumed: &mut Vec<String>) -> Vec<StackLayer> {
    let mut out = vec![];
    for r in rows {
        let ply = child_text(r, "type").and_then(Ply::of);
        for p in plies(r) {
            let name = if out.is_empty() { format!("Dielectric {n}") } else { format!("Dielectric {n}.{}", out.len() + 1) };
            let thickness = positive(&p, "thickness").map(mm).unwrap_or_else(|| {
                assumed.push(format!("{name} 200 um thick"));
                200_000
            });
            out.push(StackLayer { material: child_text(&p, "material").unwrap_or("").into(), dielectric_constant: positive(&p, "epsilon_r"), ply, ..row(None, &name, StackKind::Dielectric, thickness) });
        }
    }
    out
}

/// The rows of a stack with the copper layers `copper` (KiCad's names) called `names`.
pub(super) fn stack(root: &Node, copper: &[String], names: &[String], warnings: &mut Vec<String>) -> LayerStack {
    let given: Vec<&Node> = root.find("setup").and_then(|s| s.find("stackup")).map(|s| s.find_all("layer").collect()).unwrap_or_default();
    let find = |name: &str| given.iter().position(|r| r.arg(0) == Some(name));
    let mut assumed = vec![];
    let side = |name: &str, layer, title: &str, kind| {
        let r = find(name).map(|i| given[i]);
        let mask = kind == StackKind::SolderMask;
        let mut l = row(Some(layer), title, kind, if mask { r.and_then(|r| positive(r, "thickness")).map_or(DEFAULT_MASK, mm) } else { 0 });
        if let Some(r) = r.filter(|_| mask) {
            l.material = child_text(r, "material").unwrap_or("").into();
            l.dielectric_constant = positive(r, "epsilon_r");
        }
        l
    };
    let mut rows = vec![
        side("F.SilkS", Layer::TopOverlay, "Top Overlay", StackKind::Overlay),
        side("F.Paste", Layer::TopPaste, "Top Paste", StackKind::Paste),
        side("F.Mask", Layer::TopSolder, "Top Solder", StackKind::SolderMask),
    ];
    // With no stackup the board's thickness is shared out between the copper.
    let total = root.find("general").and_then(|g| positive(g, "thickness")).map_or(1_600_000, mm);
    let gaps = copper.len().saturating_sub(1).max(1) as Coord;
    let even = ((total - 2 * DEFAULT_MASK - COPPER * copper.len() as Coord) / gaps).max(50_000);
    for (i, name) in copper.iter().enumerate() {
        let at = find(name);
        let thickness = at.and_then(|a| positive(given[a], "thickness")).map_or(COPPER, mm);
        rows.push(row(Some(Layer::Copper(i as u8)), &names[i], StackKind::Signal, thickness));
        let Some(next) = copper.get(i + 1) else { break };
        let between = match (at, find(next)) {
            (Some(a), Some(b)) if a < b => dielectric(i + 1, &given[a + 1..b], &mut assumed),
            _ => vec![],
        };
        if between.is_empty() {
            assumed.push(format!("Dielectric {} {} um thick", i + 1, even / 1000));
            rows.push(row(None, &format!("Dielectric {}", i + 1), StackKind::Dielectric, even));
        }
        rows.extend(between);
    }
    rows.extend([
        side("B.Mask", Layer::BottomSolder, "Bottom Solder", StackKind::SolderMask),
        side("B.Paste", Layer::BottomPaste, "Bottom Paste", StackKind::Paste),
        side("B.SilkS", Layer::BottomOverlay, "Bottom Overlay", StackKind::Overlay),
    ]);
    if given.is_empty() {
        warnings.push(format!("the KiCad board has no stackup, so its {} mm are shared out evenly between {} copper layers; {FIX}", total as f64 / 1e6, copper.len()));
    } else if !assumed.is_empty() {
        warnings.push(format!("the KiCad stackup does not give all of the layers, so these are assumed: {}; {FIX}", assumed.join(", ")));
    }
    LayerStack { layers: rows }
}

/// The finish and colours the stackup names.
pub(super) fn fab(root: &Node) -> Option<FabSpec> {
    let s = root.find("setup")?.find("stackup")?;
    let known = |t: Option<&str>| t.filter(|t| !t.is_empty() && !matches!(*t, "None" | "Not specified" | "User defined")).unwrap_or("").to_string();
    let colour = |name: &str| known(s.find_all("layer").find(|l| l.arg(0) == Some(name)).and_then(|l| child_text(l, "color"))).to_lowercase();
    let spec = FabSpec { finish: known(child_text(s, "copper_finish")), mask: colour("F.Mask"), silk: colour("F.SilkS"), rules: None };
    (!(spec.finish.is_empty() && spec.mask.is_empty() && spec.silk.is_empty())).then_some(spec)
}

/// The number at `i` of the setup entry `name`.
pub(super) fn setup(root: &Node, name: &str) -> Option<f64> {
    root.find("setup")?.find(name).filter(|n| n.arg(0).is_some()).map(|n| num(n, 0))
}
