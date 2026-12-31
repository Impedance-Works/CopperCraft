//! Differential pair directives that do not make a pair.

use super::{Ctx, Directive, directives, report};
use crate::commands::check::ErcViolation;
use std::collections::{BTreeMap, BTreeSet};

/// One directive, read as a side of a pair.
struct Side<'a> {
    pair: String,
    positive: bool,
    of: Directive<'a>,
}

pub(super) fn check(c: &Ctx, out: &mut Vec<ErcViolation>) {
    let sides: Vec<Side> = directives(c).into_iter().filter_map(|of| {
        let (pair, positive) = crate::commands::sch_more::pair_of(of.net, &of.set.params)?;
        Some(Side { pair, positive, of })
    }).collect();
    let mut by_pair: BTreeMap<&str, Vec<&Side>> = BTreeMap::new();
    for s in &sides {
        by_pair.entry(&s.pair).or_default().push(s);
    }
    for (pair, sides) in &by_pair {
        missing(pair, sides, out);
        inverted(c, pair, sides, out);
    }
    // One net in two pairs: the board can route it with only one partner.
    for (i, s) in sides.iter().enumerate() {
        if let Some(first) = sides[..i].iter().find(|o| o.of.net == s.of.net && o.pair != s.pair) {
            report(out, "diff_pair_multiple", s.of.spot, format!("net {} is in two differential pairs, {} and {}", s.of.net, first.pair, s.pair), "a net is one side of one pair: delete one of its two directives (edit.delete)").items.push(first.of.spot.item());
        }
    }
}

/// A pair needs both sides: with one, Update PCB makes no pair at all.
fn missing(pair: &str, sides: &[&Side], out: &mut Vec<ErcViolation>) {
    let first = sides[0];
    for (want, kind, side) in [(true, "diff_pair_missing_positive", "positive"), (false, "diff_pair_missing_negative", "negative")] {
        if !sides.iter().any(|s| s.positive == want) {
            report(out, kind, first.of.spot, format!("differential pair {pair} has no {side} net: only {} is marked, so no pair is made on the board", first.of.net), format!("mark the other net of the pair: sch.place.directives.differential_pair {{\"name\": \"{pair}\", \"polarity\": \"{side}\", ...}} with its tip on a wire of that net; or delete this directive (edit.delete)"));
        }
    }
}

/// The positive net on a part's negative pin and the negative net on its positive pin, going by
/// the pin names (D+ and D-, TX_P and TX_N), or a part where only one of the two nets is on its pin:
/// the other is on a wrong pin of the part, or not on the part at all.
fn inverted(c: &Ctx, pair: &str, sides: &[&Side], out: &mut Vec<ErcViolation>) {
    let side_of = |d: &str, n: &str| crate::commands::blanket::pair_side(&c.pins.get(&(d.to_string(), n.to_string()))?.name);
    let pins_of = |net: &str| -> Vec<(&str, String, bool)> {
        c.netlist.get(net).into_iter().flat_map(|n| n.pins.iter()).filter_map(|r| {
            let (stem, positive) = side_of(&r.designator, &r.pin)?;
            Some((r.designator.as_str(), stem, positive))
        }).collect()
    };
    let (mut said, mut half) = (false, vec![]);
    for pos in sides.iter().filter(|s| s.positive) {
        for neg in sides.iter().filter(|s| !s.positive) {
            let (on_pos, on_neg) = (pins_of(pos.of.net), pins_of(neg.of.net));
            let crossed = on_pos.iter().filter(|a| !a.2).find(|a| on_neg.iter().any(|b| b.2 && a.0 == b.0 && a.1 == b.1));
            if let Some((part, stem, _)) = crossed {
                said = true;
                report(out, "diff_pair_polarity_inverted", pos.of.spot, format!("differential pair {pair}: positive net {} is on the negative {stem} pin of {part}, and negative net {} on its positive one", pos.of.net, neg.of.net), format!("swap the two wires at {part}, or swap the polarity of the pair's two directives if {part} is right"));
            }
            for (have, lack, on, other) in [(&pos.of, &neg.of, &on_pos, &on_neg), (&neg.of, &pos.of, &on_neg, &on_pos)] {
                half.extend(on.iter().filter(|a| !other.iter().any(|b| a.0 == b.0 && a.1 == b.1)).map(|a| (a.clone(), have.spot, have.net, lack.net)));
            }
        }
    }
    // A pair with several directives for one side says it once.
    let mut told = BTreeSet::new();
    for ((part, stem, positive), spot, have, lack) in half {
        let partner = c.pins.range((part.to_string(), String::new())..).take_while(|((d, _), _)| d == part).find(|((d, n), _)| side_of(d, n).is_some_and(|(s, p)| s == stem && p != positive));
        let Some(((_, n), pi)) = partner.filter(|_| !said && told.insert((part, stem.clone()))) else { continue };
        let now = c.netlist.net_of(part, n).map_or("connected to nothing".to_string(), |x| format!("on {x}"));
        if let Some(wrong) = c.netlist.get(lack).and_then(|x| x.pins.iter().find(|r| r.designator == part)) {
            let on = format!("{part}.{}", wrong.pin);
            report(out, "diff_pair_wrong_pin", spot, format!("misconnected differential pair {pair}: net {lack} is on {on}, but should be connected to pin {part}.{n} ({}), which is {now}", pi.name), format!("move the wire of {lack} from {on} to {part}.{n} (sch.connect), or rename the pin in the symbol if {on} is right"));
            continue;
        }
        report(out, "diff_pair_unconnected_pin", spot, format!("differential pair {pair}: net {have} reaches {part}, but net {lack} is not on {part}.{n} ({}), which is {now}", pi.name), format!("wire {part}.{n} to {lack} (sch.connect), or take {have} off {part}"));
    }
}
