//! A pair routed from part to part by itself: on one layer, and over all of them where one is not
//! enough.

use super::{PairAt, Stop, Steer, pick_pair, through};
use super::{gate, thin};
use crate::commands::board::{LayerArg, layer};
use crate::commands::pcb_route::{layer_name, repour_crossed};
use crate::commands::{Len, P, board_mut};
use crate::{Error, Result, Session, params};
use coppercraft_model::{Id, pcb};
use coppercraft_route::{InteractivePair, Pair, PairEnd, PairOptions, PairStart, SteerOptions};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct Args {
    #[serde(default)]
    board: usize,
    from: PairAt,
    to: PairAt,
    pair: Option<String>,
    nets: Option<[String; 2]>,
    width: Option<Len>,
    gap: Option<Len>,
    layer: Option<LayerArg>,
    #[serde(default)]
    through: Vec<P>,
    join_duplicates: Option<bool>,
}

/// The pair laid on a copy of the board, not yet checked.
struct Laid {
    work: pcb::Board,
    new: Vec<Id>,
    /// The pair's layer at `from` and at `to`.
    layers: [pcb::Layer; 2],
    width: i64,
    gap: i64,
    tolerance: Option<i64>,
    thin: Value,
}

pub fn run(s: &mut Session, v: Value) -> Result<Value> {
    let a: Args = params("pcb.route.auto_route.pair", v)?;
    let was = s.project.boards.get(a.board).map(|x| (**x).clone()).ok_or_else(|| Error::Refused(format!("no board {}", a.board)))?;
    let pair = pick_pair(&was, a.pair.as_deref(), a.nets.as_ref(), &a.from, &a.to)?;
    let end = |at: &PairAt| -> Result<PairEnd> {
        match at {
            PairAt::Part(d) => coppercraft_route::pair_end(&was, &pair, d).map_err(Error::Refused),
            PairAt::Pads([p, n]) => Ok(PairEnd { pos: p.clone(), neg: n.clone() }),
        }
    };
    let ends = [end(&a.from)?, end(&a.to)?];
    match on_one_layer(s, &a, &was, &pair, &ends) {
        // Through points are corners on one layer: a way through them over several is steered.
        Err(one) if a.layer.is_none() && a.through.is_empty() => over_layers(s, &a, &was, &pair, &ends)
            .and_then(|laid| finish(s, &a, &was, &pair, &ends, laid))
            .map_err(|all| Error::Refused(format!("{one}. Changing layers did not get there either: {all}"))),
        laid => finish(s, &a, &was, &pair, &ends, laid?),
    }
}

/// Tie in the pads the pair's tracks do not reach, unless told not to.
fn tie(s: &mut Session, a: &Args, pair: &Pair, laid: &mut Laid) -> Result<Vec<Value>> {
    let mut ties = vec![];
    if a.join_duplicates == Some(false) {
        return Ok(ties);
    }
    for (des, on) in [a.from.part(), a.to.part()].into_iter().zip(laid.layers) {
        let work = &mut laid.work;
        let t = coppercraft_route::join_duplicates(work, pair, des, on, laid.width).map_err(Error::Refused)?;
        let ids: Vec<Id> = (0..t.ids_needed()).map(|_| s.project.new_id()).collect();
        laid.new.extend(t.apply(work, &mut ids.into_iter()));
        let name = |n| work.net_name(n).unwrap_or("?").to_string();
        ties.extend(t.ties.iter().map(|x| json!({"pad": x.pad, "at": [x.at.x, x.at.y], "net": name(x.net), "length": x.length, "vias": x.vias.len()})));
    }
    Ok(ties)
}

/// The quick way, with all of it checked: nothing of it is kept unless it can stay.
fn on_one_layer(s: &mut Session, a: &Args, was: &pcb::Board, pair: &Pair, [ea, eb]: &[PairEnd; 2]) -> Result<Laid> {
    let opts = PairOptions { width: a.width.map(|w| w.0), gap: a.gap.map(|g| g.0), layer: a.layer.as_ref().map(|l| layer(was, l)).transpose()?, through: a.through.iter().map(|p| p.pt()).collect() };
    let r = coppercraft_route::route_pair(was, pair, ea, eb, &opts).map_err(Error::Refused)?;
    let mut work = was.clone();
    let ids: Vec<Id> = (0..r.ids_needed()).map(|_| s.project.new_id()).collect();
    let new = r.apply(&mut work, &mut ids.into_iter());
    let laid = Laid { work, new, layers: [r.layer; 2], width: r.width, gap: r.gap, tolerance: r.tolerance, thin: json!([]) };
    gate(&laid.work, &r.pair, &coppercraft_route::check_route(was, &laid.work, &r, &laid.new), &laid.new, false)?;
    Ok(laid)
}

/// The way `"auto"` of pcb.route.diff_pair finds: any layer, with vias.
fn over_layers(s: &mut Session, a: &Args, was: &pcb::Board, pair: &Pair, [ea, eb]: &[PairEnd; 2]) -> Result<Laid> {
    let opts = SteerOptions { width: a.width.map(|w| w.0), gap: a.gap.map(|w| w.0), ..Default::default() };
    let mut r = InteractivePair::start(was, &PairStart::Pads(ea.clone()), None, opts).map_err(Error::Refused)?;
    let to_points = vec![Stop::Name("auto".into()), Stop::Pads([eb.pos.clone(), eb.neg.clone()])];
    let steer = Steer { to_points, ..Steer::from_to(Stop::Pads([ea.pos.clone(), ea.neg.clone()])) };
    through(was, &mut r, &steer)?;
    let asked: Vec<i64> = a.width.map(|w| w.0).into_iter().collect();
    let out = r.commit();
    if !out.finished {
        return Err(Error::Refused(format!("pair {} could not be taken all the way to {} and {}", pair.name, eb.pos, eb.neg)));
    }
    let thin = json!(thin::stretches(was, pair, &out, &asked));
    let mut work = was.clone();
    let ids: Vec<Id> = (0..out.ids_needed()).map(|_| s.project.new_id()).collect();
    let new = out.apply(&mut work, &mut ids.into_iter());
    let n = out.numbers;
    let laid = Laid { work, new, layers: [out.start_layer, out.layer], width: n.width, gap: n.gap, tolerance: n.tolerance, thin };
    gate(&laid.work, pair, &coppercraft_route::check_pair(was, &laid.work, pair, &out, &laid.new), &laid.new, false)?;
    Ok(laid)
}

/// Add the ties, check them with the rest and put it all on the board.
fn finish(s: &mut Session, a: &Args, was: &pcb::Board, pair: &Pair, [ea, eb]: &[PairEnd; 2], mut laid: Laid) -> Result<Value> {
    let ties = tie(s, a, pair, &mut laid)?;
    let refill = (s.refill_pours, s.lists_stale_pours());
    let b = board_mut(s, a.board)?;
    *b = laid.work;
    let pours = repour_crossed(b, was, refill.0, refill.1)?;
    let new: std::collections::HashSet<Id> = laid.new.iter().copied().collect();
    let mut used = vec![];
    let mut vias = 0;
    for item in b.items.iter().filter(|i| new.contains(&i.id)) {
        let on = match &item.kind {
            pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } => *layer,
            pcb::Kind::Via(_) => {
                vias += 1;
                continue;
            }
            _ => continue,
        };
        if !used.contains(&on) {
            used.push(on);
        }
    }
    used.sort();
    let (pn, nn) = (b.net_name(pair.pos).unwrap_or("?").to_string(), b.net_name(pair.neg).unwrap_or("?").to_string());
    let (lp, ln) = (coppercraft_drc::net_length(b, pair.pos), coppercraft_drc::net_length(b, pair.neg));
    let mismatch = (lp - ln).abs();
    Ok(json!({
        "ids": laid.new.iter().map(|i| i.0).collect::<Vec<_>>(),
        "pair": pair.name,
        "nets": [pn, nn],
        "pads": {"from": [ea.pos, ea.neg], "to": [eb.pos, eb.neg]},
        "layer": layer_name(b, laid.layers[0]),
        "layers": used.iter().map(|l| layer_name(b, *l)).collect::<Vec<_>>(),
        "vias": vias,
        "width": laid.width,
        "gap": laid.gap,
        "lengths": {pn: lp, nn: ln},
        "mismatch": mismatch,
        "tolerance": laid.tolerance,
        "matched": laid.tolerance.map(|t| mismatch <= t),
        "ties": ties,
        "thin": laid.thin,
        "repoured": pours.repoured,
        "stale_pours": pours.stale,
    }))
}
