use coppercraft_geom::{Arc, Coord, Point, mm, pt};
use coppercraft_model::Id;
use coppercraft_model::copper::{layers as copper_layers, position};
use coppercraft_model::pcb::{self, Board, Layer, NetId};
use serde::Serialize;

const MEET: f64 = 5_000.0;
const EPS: f64 = 2.0;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SkewSite {
    pub at: Point,
    pub layer: Layer,
    pub shorter: NetId,
    pub amount: Coord,
    pub downstream: Option<(Id, Point, Point)>,
}

#[derive(Clone)]
struct PadInfo {
    at: Point,
    layers: Vec<usize>,
    reach: f64,
}

#[derive(Clone)]
struct Node {
    at: Point,
    layers: Vec<usize>,
    pad: bool,
}

#[derive(Clone)]
struct Edge {
    a: usize,
    b: usize,
    geom: EdgeGeom,
    len: f64,
    layer: Layer,
    layer_pos: Option<usize>,
    width: Coord,
    id: Option<Id>,
    from_layer: Option<usize>,
    to_layer: Option<usize>,
}

#[derive(Clone)]
enum EdgeGeom {
    Line(Point, Point),
    Arc(Arc),
    Via(Point),
}

struct Graph {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    adj: Vec<Vec<usize>>,
}

struct Builder {
    layers: Vec<Layer>,
    heights: Vec<f64>,
    graph: Graph,
    pads: Vec<PadInfo>,
}

impl Builder {
    fn new(board: &Board, layers: Vec<Layer>) -> Builder {
        let heights = layer_heights(board, &layers);
        Builder { layers, heights, graph: Graph { nodes: vec![], edges: vec![], adj: vec![] }, pads: vec![] }
    }

    fn find_or_make(&mut self, layer_pos: usize, at: Point) -> usize {
        for (i, n) in self.graph.nodes.iter().enumerate() {
            if n.layers.contains(&layer_pos) && n.at.distance(at) <= MEET {
                return i;
            }
        }
        self.graph.nodes.push(Node { at, layers: vec![layer_pos], pad: false });
        self.graph.adj.push(vec![]);
        self.graph.nodes.len() - 1
    }

    fn add_edge(&mut self, edge: Edge) {
        let (a, b) = (edge.a, edge.b);
        if a == b {
            return;
        }
        let i = self.graph.edges.len();
        self.graph.edges.push(edge);
        self.graph.adj[a].push(i);
        self.graph.adj[b].push(i);
    }

    fn add_pads(&mut self, board: &Board, net: NetId) {
        let mut spots: Vec<PadInfo> = vec![];
        for it in board.items.iter() {
            if let pcb::Kind::Pad(p) = &it.kind
                && p.net.or(it.net) == Some(net)
            {
                let ls = pad_layer_positions(&self.layers, p.layer);
                if !ls.is_empty() {
                    spots.push(PadInfo { at: p.at, layers: ls, reach: p.size.x.max(p.size.y) as f64 / 2.0 });
                }
            }
        }
        for c in board.components.iter() {
            for it in c.footprint.items.iter() {
                if let pcb::Kind::Pad(p) = &it.kind
                    && p.net.or(it.net) == Some(net)
                {
                    let layer = c.board_layer(p.layer, self.layers.len());
                    let ls = pad_layer_positions(&self.layers, layer);
                    if !ls.is_empty() {
                        spots.push(PadInfo { at: c.placement.apply(p.at), layers: ls, reach: p.size.x.max(p.size.y) as f64 / 2.0 });
                    }
                }
            }
        }
        spots.sort_by_key(|p| (p.at.x, p.at.y, p.layers.first().copied()));
        for p in spots {
            self.graph.nodes.push(Node { at: p.at, layers: p.layers.clone(), pad: true });
            self.graph.adj.push(vec![]);
            self.pads.push(p);
        }
    }

    fn add_vias(&mut self, board: &Board, net: NetId) {
        let mut vias: Vec<(Point, usize, usize, u64)> = vec![];
        for it in board.items.iter() {
            if it.net != Some(net) {
                continue;
            }
            if let pcb::Kind::Via(v) = &it.kind
                && let (Some(a), Some(b)) = (position(&self.layers, v.from), position(&self.layers, v.to))
            {
                let (a, b) = (a.min(b), a.max(b));
                if a < b {
                    vias.push((v.at, a, b, it.id.0));
                }
            }
        }
        vias.sort_by_key(|v| (v.0.x, v.0.y, v.1, v.2, v.3));
        for (at, a, b, _) in vias {
            let mut ids = vec![];
            for k in a..=b {
                ids.push(self.find_or_make(k, at));
            }
            for k in a..b {
                let len = (self.heights[k + 1] - self.heights[k]).abs();
                let layer = self.layers[k];
                self.add_edge(Edge { a: ids[k - a], b: ids[k - a + 1], geom: EdgeGeom::Via(at), len, layer, layer_pos: None, width: 0, id: None, from_layer: Some(k), to_layer: Some(k + 1) });
            }
        }
    }

    fn add_copper(&mut self, board: &Board, net: NetId) {
        let mut pieces: Vec<Piece> = vec![];
        for it in board.items.iter() {
            if it.net != Some(net) {
                continue;
            }
            match &it.kind {
                pcb::Kind::Track { layer, a, b, width } if a != b => {
                    if let Some(lp) = position(&self.layers, *layer) {
                        pieces.push(Piece::Line { a: *a, b: *b, layer_pos: lp, width: *width, id: it.id.0 });
                    }
                }
                pcb::Kind::Arc { layer, arc, width } if arc.radius > 0 && arc.sweep.abs() > 0.0 && !arc.is_dot() => {
                    if let Some(lp) = position(&self.layers, *layer) {
                        pieces.push(Piece::Arc { arc: *arc, layer_pos: lp, width: *width, id: it.id.0 });
                    }
                }
                _ => {}
            }
        }
        pieces.sort_by_key(piece_key);
        for piece in pieces {
            match piece {
                Piece::Line { a, b, layer_pos, width, id } => {
                    let na = self.find_or_make(layer_pos, a);
                    let nb = self.find_or_make(layer_pos, b);
                    let layer = self.layers[layer_pos];
                    self.add_edge(Edge { a: na, b: nb, geom: EdgeGeom::Line(a, b), len: a.distance(b), layer, layer_pos: Some(layer_pos), width, id: Some(Id(id)), from_layer: None, to_layer: None });
                }
                Piece::Arc { arc, layer_pos, width, id } => {
                    let (a, b) = (arc.start_point(), arc.end_point());
                    let na = self.find_or_make(layer_pos, a);
                    let nb = self.find_or_make(layer_pos, b);
                    let len = arc.radius as f64 * arc.sweep.abs().to_radians();
                    let layer = self.layers[layer_pos];
                    self.add_edge(Edge { a: na, b: nb, geom: EdgeGeom::Arc(arc), len, layer, layer_pos: Some(layer_pos), width, id: Some(Id(id)), from_layer: None, to_layer: None });
                }
            }
        }
    }

    fn add_leads(&mut self) {
        for pad_node in 0..self.pads.len() {
            if !self.graph.adj[pad_node].is_empty() {
                continue;
            }
            let at = self.graph.nodes[pad_node].at;
            let layers = self.graph.nodes[pad_node].layers.clone();
            let reach = self.pads[pad_node].reach + MEET;
            let mut best: Option<(f64, usize, usize)> = None;
            for (i, n) in self.graph.nodes.iter().enumerate() {
                if i == pad_node || n.pad {
                    continue;
                }
                let Some(lp) = n.layers.iter().copied().find(|l| layers.contains(l)) else { continue };
                let d = at.distance(n.at);
                if d <= MEET || d > reach {
                    continue;
                }
                if best.is_none_or(|(bd, _, _)| d < bd) {
                    best = Some((d, i, lp));
                }
            }
            if let Some((d, to, lp)) = best {
                let target = self.graph.nodes[to].at;
                let layer = self.layers[lp];
                self.add_edge(Edge { a: pad_node, b: to, geom: EdgeGeom::Line(at, target), len: d, layer, layer_pos: Some(lp), width: 0, id: None, from_layer: None, to_layer: None });
            }
        }
    }

    fn build(mut self, board: &Board, net: NetId) -> Result<Graph, String> {
        self.add_pads(board, net);
        self.add_vias(board, net);
        self.add_copper(board, net);
        self.add_leads();
        self.check_branches(net, board)?;
        Ok(self.graph)
    }

    fn check_branches(&self, net: NetId, board: &Board) -> Result<(), String> {
        let name = net_name(board, net);
        for (i, n) in self.graph.nodes.iter().enumerate() {
            let deg = self.graph.adj[i].len();
            if deg > 2 {
                let layer = n.layers.first().and_then(|&lp| self.layers.get(lp)).copied().unwrap_or(Layer::Copper(0));
                return Err(format!(
                    "net {name} branches at {} on {layer:?} where {deg} pieces of copper meet; skew sites need one unbranched route from pad to pad (remove the branch or route the pair with pcb.route.diff_pair)",
                    at_mm(n.at)
                ));
            }
        }
        for e in self.graph.edges.iter() {
            let EdgeGeom::Line(a, b) = &e.geom else { continue };
            let (a, b) = (*a, *b);
            if e.layer_pos.is_none() || a == b {
                continue;
            }
            let lp = e.layer_pos.unwrap_or(0);
            for (i, n) in self.graph.nodes.iter().enumerate() {
                if i == e.a || i == e.b || !n.layers.contains(&lp) {
                    continue;
                }
                let (d, t) = segment_projection(a, b, n.at);
                if d <= MEET && t > 1e-4 && t < 1.0 - 1e-4 {
                    return Err(format!(
                        "net {name} branches at {} on {:?} where a track joins another part-way along; skew sites need one unbranched route from pad to pad (split or remove the branch, or route the pair with pcb.route.diff_pair)",
                        at_mm(n.at),
                        self.layers.get(lp).copied().unwrap_or(Layer::Copper(0))
                    ));
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
enum Piece {
    Line { a: Point, b: Point, layer_pos: usize, width: Coord, id: u64 },
    Arc { arc: Arc, layer_pos: usize, width: Coord, id: u64 },
}

fn piece_key(p: &Piece) -> (usize, i64, i64, i64, i64, u8, u64) {
    match p {
        Piece::Line { a, b, layer_pos, id, .. } => point_pair_key(*layer_pos, *a, *b, 0, *id),
        Piece::Arc { arc, layer_pos, id, .. } => point_pair_key(*layer_pos, arc.start_point(), arc.end_point(), 1, *id),
    }
}

fn point_pair_key(layer_pos: usize, a: Point, b: Point, kind: u8, id: u64) -> (usize, i64, i64, i64, i64, u8, u64) {
    let ((x0, y0), (x1, y1)) = if (a.x, a.y) <= (b.x, b.y) { ((a.x, a.y), (b.x, b.y)) } else { ((b.x, b.y), (a.x, a.y)) };
    (layer_pos, x0, y0, x1, y1, kind, id)
}

fn pad_layer_positions(layers: &[Layer], layer: Layer) -> Vec<usize> {
    if layer == Layer::MultiLayer {
        return (0..layers.len()).collect();
    }
    position(layers, layer).into_iter().collect()
}

fn layer_heights(board: &Board, layers: &[Layer]) -> Vec<f64> {
    let mut out = vec![0.0; layers.len()];
    let mut depth = 0.0;
    for s in &board.stack.layers {
        let thick = s.thickness as f64;
        if matches!(s.kind, pcb::StackKind::Signal | pcb::StackKind::Plane)
            && let Some(l) = s.layer
            && let Some(p) = position(layers, l)
        {
            out[p] = depth + thick / 2.0;
        }
        depth += thick;
    }
    out
}

fn net_name(board: &Board, net: NetId) -> String {
    board.net_name(net).unwrap_or("?").to_string()
}

fn at_mm(p: Point) -> String {
    format!("({:.3}, {:.3}) mm", p.x as f64 / 1e6, p.y as f64 / 1e6)
}

fn segment_projection(a: Point, b: Point, p: Point) -> (f64, f64) {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let len2 = dx * dx + dy * dy;
    if len2 <= 0.0 {
        return (p.distance(a), 0.0);
    }
    let (px, py) = ((p.x - a.x) as f64, (p.y - a.y) as f64);
    let t = ((px * dx + py * dy) / len2).clamp(0.0, 1.0);
    let (qx, qy) = (a.x as f64 + dx * t, a.y as f64 + dy * t);
    ((p.x as f64 - qx).hypot(p.y as f64 - qy), t)
}

#[derive(Clone)]
enum StepKind {
    Line,
    Arc { arc: Arc, forward: bool },
    Via,
}

#[derive(Clone)]
struct Step {
    kind: StepKind,
    from: Point,
    to: Point,
    len: f64,
    layer: Layer,
    layer_pos: Option<usize>,
    width: Coord,
    id: Option<Id>,
    from_layer_pos: Option<usize>,
    to_layer_pos: Option<usize>,
}

impl Step {
    fn start_dir(&self) -> Option<(f64, f64)> {
        match &self.kind {
            StepKind::Line => unit(self.from, self.to),
            StepKind::Arc { arc, forward } => arc_tangent(arc, *forward, true),
            StepKind::Via => None,
        }
    }

    fn end_dir(&self) -> Option<(f64, f64)> {
        match &self.kind {
            StepKind::Line => unit(self.from, self.to),
            StepKind::Arc { arc, forward } => arc_tangent(arc, *forward, false),
            StepKind::Via => None,
        }
    }
}

fn unit(a: Point, b: Point) -> Option<(f64, f64)> {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let l = dx.hypot(dy);
    (l > 1e-9).then_some((dx / l, dy / l))
}

fn arc_tangent(arc: &Arc, forward: bool, start: bool) -> Option<(f64, f64)> {
    let sign = if arc.sweep >= 0.0 { 1.0 } else { -1.0 };
    let at = |ang: f64| {
        let a = ang.to_radians();
        (-a.sin() * sign, a.cos() * sign)
    };
    let (dx, dy) = if forward {
        if start { at(arc.start) } else { at(arc.end_angle()) }
    } else if start {
        let (x, y) = at(arc.end_angle());
        (-x, -y)
    } else {
        let (x, y) = at(arc.start);
        (-x, -y)
    };
    let l = dx.hypot(dy);
    (l > 1e-9).then_some((dx / l, dy / l))
}

#[derive(Clone)]
struct ChainNode {
    at: Point,
    layer_pos: Option<usize>,
    layer: Layer,
    pad: bool,
}

struct Chain {
    nodes: Vec<ChainNode>,
    steps: Vec<Step>,
    cum: Vec<f64>,
    total: f64,
}

impl Chain {
    fn new(nodes: Vec<ChainNode>, steps: Vec<Step>) -> Chain {
        let mut cum = Vec::with_capacity(steps.len() + 1);
        let mut total = 0.0;
        cum.push(0.0);
        for s in &steps {
            total += s.len;
            cum.push(total);
        }
        Chain { nodes, steps, cum, total }
    }
}

fn orient_step(edge: &Edge, forward: bool) -> Step {
    match &edge.geom {
        EdgeGeom::Line(a, b) => {
            let (from, to) = if forward { (*a, *b) } else { (*b, *a) };
            Step { kind: StepKind::Line, from, to, len: edge.len, layer: edge.layer, layer_pos: edge.layer_pos, width: edge.width, id: edge.id, from_layer_pos: None, to_layer_pos: None }
        }
        EdgeGeom::Arc(arc) => {
            let (from, to) = if forward { (arc.start_point(), arc.end_point()) } else { (arc.end_point(), arc.start_point()) };
            Step { kind: StepKind::Arc { arc: *arc, forward }, from, to, len: edge.len, layer: edge.layer, layer_pos: edge.layer_pos, width: edge.width, id: edge.id, from_layer_pos: None, to_layer_pos: None }
        }
        EdgeGeom::Via(at) => {
            let (from_layer_pos, to_layer_pos) = if forward { (edge.from_layer, edge.to_layer) } else { (edge.to_layer, edge.from_layer) };
            Step { kind: StepKind::Via, from: *at, to: *at, len: edge.len, layer: edge.layer, layer_pos: None, width: edge.width, id: edge.id, from_layer_pos, to_layer_pos }
        }
    }
}

fn walk(graph: &Graph, start: usize, layers: &[Layer], name: &str) -> Result<Chain, String> {
    let mut used = vec![false; graph.edges.len()];
    let mut cur = start;
    let mut steps: Vec<Step> = vec![];
    let mut nodes: Vec<ChainNode> = vec![];
    let mknode = |i: usize, fallback_layer: Option<Layer>| {
        let n = &graph.nodes[i];
        let layer_pos = n.layers.first().copied();
        let layer = layer_pos.and_then(|lp| layers.get(lp)).copied().or(fallback_layer).unwrap_or(Layer::Copper(0));
        ChainNode { at: n.at, layer_pos, layer, pad: n.pad }
    };
    nodes.push(mknode(cur, None));
    loop {
        let next: Vec<usize> = graph.adj[cur].iter().copied().filter(|&e| !used[e]).collect();
        if next.is_empty() {
            break;
        }
        if next.len() > 1 {
            let n = &graph.nodes[cur];
            return Err(format!(
                "net {name} branches at {} where {} tracks meet; skew sites need one unbranched route from pad to pad (remove the branch or route the pair with pcb.route.diff_pair)",
                at_mm(n.at),
                graph.adj[cur].len()
            ));
        }
        let e = next[0];
        used[e] = true;
        let edge = &graph.edges[e];
        let forward = edge.a == cur;
        let to = if forward { edge.b } else { edge.a };
        if to == cur {
            return Err(format!("net {name} loops back on itself at {}; skew sites need a route with two ends (remove the loop)", at_mm(graph.nodes[cur].at)));
        }
        let step = orient_step(edge, forward);
        let fallback = Some(step.layer);
        let target = mknode(to, fallback);
        steps.push(step);
        nodes.push(target);
        cur = to;
    }
    if used.iter().any(|u| !u) {
        let stray = graph.edges.iter().enumerate().find(|(i, _)| !used[*i]).map(|(_, e)| e.a).unwrap_or(0);
        return Err(format!(
            "net {name} has more than one separate piece of copper, near {}; connect it or remove the loose copper before measuring skew",
            at_mm(graph.nodes.get(stray).map_or(Point::ZERO, |n| n.at))
        ));
    }
    let (steps, nodes) = join_vias(steps, nodes, layers);
    Ok(Chain::new(nodes, steps))
}

/// The steps with each run through one stack of via spans as a single step of its full height, and
/// the nodes between the steps that are left.
fn join_vias(steps: Vec<Step>, nodes: Vec<ChainNode>, layers: &[Layer]) -> (Vec<Step>, Vec<ChainNode>) {
    let mut nodes = nodes.into_iter();
    let mut merged_nodes: Vec<ChainNode> = nodes.next().into_iter().collect();
    let mut merged_steps: Vec<Step> = Vec::with_capacity(steps.len());
    for step in steps {
        let Some(target) = nodes.next() else { break };
        if let Some(last) = merged_steps.last_mut()
            && matches!(&last.kind, StepKind::Via)
            && matches!(&step.kind, StepKind::Via)
            && last.to == step.from
            && last.to_layer_pos == step.from_layer_pos
        {
            last.len += step.len;
            last.to_layer_pos = step.to_layer_pos;
            if let (Some(a), Some(b)) = (last.from_layer_pos, last.to_layer_pos)
                && let Some(layer) = layers.get(a.min(b))
            {
                last.layer = *layer;
            }
            merged_nodes.pop();
            merged_nodes.push(target);
            continue;
        }
        merged_steps.push(step);
        merged_nodes.push(target);
    }
    (merged_steps, merged_nodes)
}

fn nearest_on_chain(chain: &Chain, p: Point, preferred: Option<usize>) -> Option<(f64, f64)> {
    let try_steps = |only_layer: bool| -> Option<(f64, f64)> {
        let mut best: Option<(f64, f64)> = None;
        for (i, step) in chain.steps.iter().enumerate() {
            if only_layer && let Some(lp) = preferred && !step_has_layer(step, lp) {
                continue;
            }
            let s0 = chain.cum[i];
            let (dist, local) = match &step.kind {
                StepKind::Line => {
                    let (d, t) = segment_projection(step.from, step.to, p);
                    (d, t * step.len)
                }
                StepKind::Arc { arc, forward } => {
                    let (d, geo) = nearest_on_arc(arc, p);
                    let off = if *forward { geo } else { (step.len - geo).clamp(0.0, step.len) };
                    (d, off.clamp(0.0, step.len))
                }
                StepKind::Via => {
                    let d = p.distance(step.from);
                    let local = match preferred {
                        Some(lp) if Some(lp) == step.to_layer_pos && Some(lp) != step.from_layer_pos => step.len,
                        Some(lp) if Some(lp) == step.from_layer_pos => 0.0,
                        Some(_) => step.len / 2.0,
                        None => step.len / 2.0,
                    };
                    (d, local)
                }
            };
            let s = (s0 + local).clamp(0.0, chain.total);
            if best.is_none_or(|(bd, bs)| dist < bd - 1e-6 || ((dist - bd).abs() <= 1e-6 && s < bs)) {
                best = Some((dist, s));
            }
        }
        best
    };
    if preferred.is_some() {
        try_steps(true).or_else(|| try_steps(false))
    } else {
        try_steps(false)
    }
}

fn step_has_layer(step: &Step, lp: usize) -> bool {
    match step.kind {
        StepKind::Via => match (step.from_layer_pos, step.to_layer_pos) {
            (Some(a), Some(b)) => lp >= a.min(b) && lp <= a.max(b),
            _ => false,
        },
        _ => step.layer_pos == Some(lp),
    }
}

fn nearest_on_arc(arc: &Arc, p: Point) -> (f64, f64) {
    let (qx, qy) = ((p.x - arc.centre.x) as f64, (p.y - arc.centre.y) as f64);
    let qlen = qx.hypot(qy);
    let rad = arc.radius as f64;
    if qlen < 1e-9 {
        return (rad, 0.0);
    }
    let ang = qy.atan2(qx).to_degrees();
    let abs_sweep = arc.sweep.abs();
    let covered = if abs_sweep >= 360.0 {
        true
    } else if arc.sweep >= 0.0 {
        (ang - arc.start).rem_euclid(360.0) <= abs_sweep
    } else {
        (arc.start - ang).rem_euclid(360.0) <= abs_sweep
    };
    if covered {
        let off = if arc.sweep >= 0.0 { (ang - arc.start).rem_euclid(360.0) } else { (arc.start - ang).rem_euclid(360.0) };
        ((qlen - rad).abs(), off.to_radians() * rad)
    } else {
        let (ds, de) = (p.distance(arc.start_point()), p.distance(arc.end_point()));
        if ds <= de { (ds, 0.0) } else { (de, abs_sweep.to_radians() * rad) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FeatureKind {
    Bend,
    Pad,
    Via,
    Straight,
}

#[derive(Clone, Copy)]
struct Feature {
    kind: FeatureKind,
    at: Point,
    layer: Layer,
    s: f64,
}

fn features(chain: &Chain) -> Vec<Feature> {
    let mut out = vec![];
    for (i, step) in chain.steps.iter().enumerate() {
        if matches!(step.kind, StepKind::Via) {
            out.push(Feature { kind: FeatureKind::Via, at: step.from, layer: step.layer, s: chain.cum[i] + step.len / 2.0 });
        }
        if let StepKind::Arc { arc, .. } = &step.kind
            && arc.sweep.abs() > 1.0
        {
            out.push(Feature { kind: FeatureKind::Bend, at: arc.mid_point(), layer: step.layer, s: chain.cum[i] + step.len / 2.0 });
        }
    }
    for i in 1..chain.steps.len() {
        let prev = &chain.steps[i - 1];
        let next = &chain.steps[i];
        if matches!(prev.kind, StepKind::Via) || matches!(next.kind, StepKind::Via) {
            continue;
        }
        let Some((a0, a1)) = prev.end_dir() else { continue };
        let Some((b0, b1)) = next.start_dir() else { continue };
        let ang1 = a1.atan2(a0).to_degrees();
        let ang2 = b1.atan2(b0).to_degrees();
        let turn = (ang2 - ang1 + 180.0).rem_euclid(360.0) - 180.0;
        if turn.abs() > 1.0 {
            let n = &chain.nodes[i];
            let layer = if prev.layer_pos.is_some() { prev.layer } else { next.layer };
            out.push(Feature { kind: FeatureKind::Bend, at: n.at, layer, s: chain.cum[i] });
        }
    }
    for (i, n) in chain.nodes.iter().enumerate() {
        if n.pad {
            let layer = if i < chain.steps.len() { chain.steps[i].layer } else if i > 0 { chain.steps[i - 1].layer } else { n.layer };
            out.push(Feature { kind: FeatureKind::Pad, at: n.at, layer, s: chain.cum[i] });
        }
    }
    out
}

fn downstream_straight(chain: &Chain, s: f64, layer: Layer) -> Option<(Id, Point, Point)> {
    for (i, step) in chain.steps.iter().enumerate() {
        if chain.cum[i + 1] <= s + 1e-6 {
            continue;
        }
        match &step.kind {
            StepKind::Via => return None,
            StepKind::Line if step.layer == layer && step.len > 1e-9 => {
                let Some(id) = step.id else { continue };
                return Some((id, step.from, step.to));
            }
            _ => {}
        }
    }
    None
}

fn point_at(chain: &Chain, s: f64) -> (Point, Layer) {
    if chain.steps.is_empty() {
        return (chain.nodes.first().map_or(Point::ZERO, |n| n.at), chain.nodes.first().map_or(Layer::Copper(0), |n| n.layer));
    }
    let s = s.clamp(0.0, chain.total);
    for (i, step) in chain.steps.iter().enumerate() {
        let start = chain.cum[i];
        let end = chain.cum[i + 1];
        if s <= end + 1e-9 || i + 1 == chain.steps.len() {
            let local = (s - start).clamp(0.0, step.len);
            let point = match &step.kind {
                StepKind::Line => {
                    if step.len <= 0.0 {
                        step.from
                    } else {
                        let t = local / step.len;
                        pt(step.from.x + ((step.to.x - step.from.x) as f64 * t).round() as Coord, step.from.y + ((step.to.y - step.from.y) as f64 * t).round() as Coord)
                    }
                }
                StepKind::Arc { arc, forward } => {
                    let geo = if *forward { local } else { step.len - local };
                    let frac = if step.len > 0.0 { geo / step.len } else { 0.0 };
                    Point::polar(arc.centre, arc.radius, arc.start + arc.sweep * frac)
                }
                StepKind::Via => step.from,
            };
            return (point, step.layer);
        }
    }
    (chain.nodes.last().map_or(Point::ZERO, |n| n.at), chain.nodes.last().map_or(Layer::Copper(0), |n| n.layer))
}

#[derive(Clone)]
struct RawSite {
    at: Point,
    layer: Layer,
    shorter: NetId,
    amount: f64,
    progress: (f64, f64),
    sign: i8,
    kind: FeatureKind,
    downstream: Option<(Id, Point, Point)>,
}

/// Where on the shorter net to make up the difference. Each net is its chain, the features on it
/// and the stretch of it to look in; `a_shorter` when that is `a`.
fn pick_feature((a, fa, sa): (&Chain, &[Feature], (f64, f64)), (b, fb, sb): (&Chain, &[Feature], (f64, f64)), a_shorter: bool) -> (Point, Layer, FeatureKind, Option<(Id, Point, Point)>) {
    let (short_chain, short_s, short_f, other_lo, other_hi) = if a_shorter { (a, sa, fa, sb.0, sb.1) } else { (b, sb, fb, sa.0, sa.1) };
    let (short_lo, short_hi) = short_s;
    let in_range = |f: &Feature| f.s >= short_lo - 1.0 && f.s <= short_hi + 1.0;
    let in_a = |f: &Feature| f.s >= sa.0 - 1.0 && f.s <= sa.1 + 1.0;
    let in_b = |f: &Feature| f.s >= sb.0 - 1.0 && f.s <= sb.1 + 1.0;
    let all: Vec<Feature> = fa.iter().copied().filter(in_a).chain(fb.iter().copied().filter(in_b)).collect();
    for kind in [FeatureKind::Via, FeatureKind::Bend, FeatureKind::Pad] {
        let on_short: Vec<Feature> = short_f.iter().copied().filter(|f| f.kind == kind && in_range(f)).collect();
        if !on_short.is_empty() {
            let mid = (short_lo + short_hi) / 2.0;
            let fallback = on_short[0];
            let f = on_short.into_iter().min_by(|x, y| (x.s - mid).abs().total_cmp(&(y.s - mid).abs()).then_with(|| (x.at.x, x.at.y).cmp(&(y.at.x, y.at.y)))).unwrap_or(fallback);
            return (f.at, f.layer, kind, downstream_straight(short_chain, f.s, f.layer));
        }
        let others: Vec<Feature> = all.iter().copied().filter(|f| f.kind == kind).collect();
        if !others.is_empty() {
            let mid = (other_lo + other_hi) / 2.0;
            let f = others.into_iter().min_by(|x, y| (x.at.x, x.at.y).cmp(&(y.at.x, y.at.y))).unwrap_or(Feature { kind, at: Point::ZERO, layer: Layer::Copper(0), s: mid });
            let s = nearest_on_chain(short_chain, f.at, None).map(|(_, s)| s).unwrap_or((short_lo + short_hi) / 2.0);
            return (f.at, f.layer, kind, downstream_straight(short_chain, s, f.layer));
        }
    }
    let mid = (short_lo + short_hi) / 2.0;
    let (point, layer) = point_at(short_chain, mid);
    (point, layer, FeatureKind::Straight, downstream_straight(short_chain, mid, layer))
}

fn chain_from_board(board: &Board, net: NetId, layers: &[Layer], side: &str) -> Result<Chain, String> {
    let name = net_name(board, net);
    if coppercraft_drc::net_length(board, net) == 0 {
        return Err(format!("net {name} has no routed copper to measure (route the {side} net of the pair first)"));
    }
    let builder = Builder::new(board, layers.to_vec());
    let graph = builder.build(board, net)?;
    let mut terminal: Vec<usize> = (0..graph.nodes.len()).filter(|&i| graph.adj[i].len() == 1).collect();
    terminal.sort_by(|&x, &y| (graph.nodes[x].at.x, graph.nodes[x].at.y, x).cmp(&(graph.nodes[y].at.x, graph.nodes[y].at.y, y)));
    if terminal.len() < 2 {
        let at = graph.nodes.iter().find(|n| n.pad).map_or(Point::ZERO, |n| n.at);
        return Err(format!(
            "net {name} has {} end{} at {}: skew sites need a route from one pad to the other (route the pair first)",
            terminal.len(),
            if terminal.len() == 1 { "" } else { "s" },
            at_mm(at)
        ));
    }
    if terminal.len() > 2 {
        let extra = graph.nodes[terminal[2]].at;
        return Err(format!(
            "net {name} has {} ends, branching near {}; skew sites need one unbranched route from pad to pad (remove the branch, or ties and extra pads before measuring)",
            terminal.len(),
            at_mm(extra)
        ));
    }
    walk(&graph, terminal[0], layers, &name)
}

fn canonical_pair(mut a: Chain, mut b: Chain) -> (Chain, Chain) {
    if let (Some(first), Some(last)) = (a.nodes.first(), a.nodes.last())
        && (last.at.x, last.at.y) < (first.at.x, first.at.y)
    {
        a = reverse_chain(a);
    }
    let Some(start) = a.nodes.first().map(|n| n.at) else { return (a, b) };
    if let (Some(first), Some(last)) = (b.nodes.first(), b.nodes.last()) {
        let (df, dl) = (first.at.distance(start), last.at.distance(start));
        let flip = match dl.total_cmp(&df) {
            std::cmp::Ordering::Less => true,
            std::cmp::Ordering::Equal => (last.at.x, last.at.y) < (first.at.x, first.at.y),
            std::cmp::Ordering::Greater => false,
        };
        if flip {
            b = reverse_chain(b);
        }
    }
    (a, b)
}

fn reverse_chain(c: Chain) -> Chain {
    let steps: Vec<Step> = c.steps.into_iter().rev().map(reverse_step).collect();
    let nodes = c.nodes.into_iter().rev().collect::<Vec<_>>();
    Chain::new(nodes, steps)
}

fn reverse_step(s: Step) -> Step {
    let kind = match s.kind {
        StepKind::Line => StepKind::Line,
        StepKind::Arc { arc, forward } => StepKind::Arc { arc, forward: !forward },
        StepKind::Via => StepKind::Via,
    };
    Step { kind, from: s.to, to: s.from, len: s.len, layer: s.layer, layer_pos: s.layer_pos, width: s.width, id: s.id, from_layer_pos: s.to_layer_pos, to_layer_pos: s.from_layer_pos }
}

fn align(a: &Chain, b: &Chain) -> Vec<(f64, f64)> {
    let mut internal: Vec<(f64, f64)> = vec![];
    for i in 1..a.nodes.len().saturating_sub(1) {
        let p = a.nodes[i].at;
        let lp = a.nodes[i].layer_pos;
        if let Some((_, sb)) = nearest_on_chain(b, p, lp)
            && sb > EPS
            && sb < b.total - EPS
        {
            internal.push((a.cum[i], sb));
        }
    }
    for j in 1..b.nodes.len().saturating_sub(1) {
        let p = b.nodes[j].at;
        let lp = b.nodes[j].layer_pos;
        if let Some((_, sa)) = nearest_on_chain(a, p, lp)
            && sa > EPS
            && sa < a.total - EPS
        {
            internal.push((sa, b.cum[j]));
        }
    }
    internal.sort_by(|x, y| x.0.total_cmp(&y.0).then_with(|| x.1.total_cmp(&y.1)));
    internal.dedup_by(|x, y| (x.0 - y.0).abs() <= 0.01 && (x.1 - y.1).abs() <= 0.01);
    let mut pts = vec![(0.0, 0.0)];
    pts.extend(internal);
    pts.push((a.total, b.total));
    let n = pts.len();
    let mut dp = vec![1usize; n];
    let mut prev = vec![usize::MAX; n];
    for i in 1..n {
        for j in 0..i {
            if pts[i].0 > pts[j].0 + 1e-6 && pts[i].1 >= pts[j].1 - 1e-6 && dp[j] + 1 > dp[i] {
                dp[i] = dp[j] + 1;
                prev[i] = j;
            }
        }
    }
    let mut out = vec![];
    let mut k = n - 1;
    while k != usize::MAX {
        out.push(pts[k]);
        if k == 0 {
            break;
        }
        k = prev[k];
        if k == usize::MAX {
            out.clear();
            out.push((0.0, 0.0));
            out.push((a.total, b.total));
            break;
        }
    }
    out.reverse();
    if out.first() != Some(&(0.0, 0.0)) {
        out.insert(0, (0.0, 0.0));
    }
    if out.last() != Some(&(a.total, b.total)) {
        out.push((a.total, b.total));
    }
    out
}

fn nearby(x: &RawSite, y: &RawSite) -> bool {
    x.layer == y.layer
        && (x.progress.0 - y.progress.0).abs() <= mm(25.0) as f64
        && (x.progress.1 - y.progress.1).abs() <= mm(25.0) as f64
}

fn merge_and_cancel(mut raws: Vec<RawSite>) -> Vec<RawSite> {
    raws.sort_by(|x, y| x.progress.0.total_cmp(&y.progress.0).then_with(|| x.progress.1.total_cmp(&y.progress.1)).then_with(|| (x.at.x, x.at.y, x.kind as u8).cmp(&(y.at.x, y.at.y, y.kind as u8))));
    let mut merged: Vec<RawSite> = vec![];
    for s in raws {
        if let Some(last) = merged.last_mut()
            && last.sign == s.sign
            && last.kind == s.kind
            && last.at.distance(s.at) <= 1_000.0
            && nearby(last, &s)
        {
            last.amount += s.amount;
            continue;
        }
        merged.push(s);
    }
    let mut out: Vec<RawSite> = vec![];
    for mut s in merged {
        loop {
            if s.amount <= EPS {
                break;
            }
            let cancel = out.last().is_some_and(|last| last.kind == FeatureKind::Bend && s.kind == FeatureKind::Bend && last.sign != s.sign && nearby(last, &s));
            if cancel {
                let idx = out.len() - 1;
                let m = out[idx].amount.min(s.amount);
                out[idx].amount -= m;
                s.amount -= m;
                if out[idx].amount <= EPS {
                    out.remove(idx);
                }
                continue;
            }
            out.push(s);
            break;
        }
    }
    out
}

pub fn skew_sites(board: &Board, pos: NetId, neg: NetId) -> Result<Vec<SkewSite>, String> {
    if pos == neg {
        return Err("the positive and negative nets are the same: give the two nets of the pair".into());
    }
    if board.nets.get(pos.0 as usize).is_none() {
        return Err(format!("no net {} on the board (give the positive net of the pair)", pos.0));
    }
    if board.nets.get(neg.0 as usize).is_none() {
        return Err(format!("no net {} on the board (give the negative net of the pair)", neg.0));
    }
    let layers = copper_layers(board);
    let a = chain_from_board(board, pos, &layers, "positive")?;
    let b = chain_from_board(board, neg, &layers, "negative")?;
    let (a, b) = canonical_pair(a, b);
    let fa = features(&a);
    let fb = features(&b);
    let pairs = align(&a, &b);
    let mut raws: Vec<RawSite> = vec![];
    for k in 0..pairs.len().saturating_sub(1) {
        let (sa1, sb1) = pairs[k];
        let (sa2, sb2) = pairs[k + 1];
        let (la, lb) = (sa2 - sa1, sb2 - sb1);
        let delta = lb - la;
        if delta.abs() < EPS {
            continue;
        }
        let shorter = if delta > 0.0 { pos } else { neg };
        let (at, layer, kind, downstream) = pick_feature((&a, &fa, (sa1, sa2)), (&b, &fb, (sb1, sb2)), shorter == pos);
        raws.push(RawSite { at, layer, shorter, amount: delta.abs(), progress: ((sa1 + sa2) / 2.0, (sb1 + sb2) / 2.0), sign: if shorter == pos { 1 } else { -1 }, kind, downstream });
    }
    let kept = merge_and_cancel(raws);
    let out: Vec<SkewSite> = kept
        .into_iter()
        .filter_map(|s| {
            let amount = s.amount.round() as Coord;
            (amount > 0).then_some(SkewSite { at: s.at, layer: s.layer, shorter: s.shorter, amount, downstream: s.downstream })
        })
        .collect();
    Ok(out)
}

#[cfg(test)]
mod tests;
