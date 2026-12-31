//! Net labels, power ports, wire ends and directives that touch nothing, and net parameters that
//! say nothing or two things.

use super::{Ctx, Spot, View, directives, loc, report};
use crate::commands::blanket;
use crate::commands::check::ErcViolation;
use coppercraft_model::contact::CONTACT_REACH;
use coppercraft_model::geom::{Point, to_mm};
use coppercraft_model::sch;
use std::collections::{BTreeMap, HashSet};

pub(super) fn check(c: &Ctx, v: &View, out: &mut Vec<ErcViolation>) {
    for item in &v.sheet.items {
        let on = |what: String, at: Point| format!("{what} on {} at {}", v.sheet.name, loc(at));
        match &item.kind {
            // The compiler decides what a label names; one on a signal harness names the harness.
            sch::Kind::NetLabel(l) if c.netlist.loose_labels.contains(&(v.si, item.id)) && !v.harnesses.hit(l.at) => {
                // Close enough to look joined on the sheet: say so.
                let near = v.wires.gap(l.at, 2_540_000.0).map(|d| format!("; the nearest wire is {:.2} mm away", to_mm(d.round() as i64))).unwrap_or_default();
                report(out, "floating_net_label", v.spot(item, l.at), format!("{} names nothing: it is not on a wire, a bus or a pin end{near}", on(format!("net label {}", l.text), l.at)), "move it onto the wire or pin end it names (edit.move), or delete it (edit.delete)");
            }
            sch::Kind::PowerPort(x) if !v.wires.near(x.at, None) && v.anchors.within(x.at, CONTACT_REACH).next().is_none() => {
                report(out, "floating_power_object", v.spot(item, x.at), format!("{} connects nothing: it is not on a wire or a pin end", on(format!("power port {}", x.net), x.at)), "move it onto the wire or pin end it powers (edit.move), or delete it (edit.delete)");
            }
            sch::Kind::Wire { points, .. } => wire_ends(v, item, points, out),
            sch::Kind::Blanket(_) => {
                if let Some((at, what)) = blanket::on_no_net(c.drawing, c.netlist, v.si, item) {
                    report(out, "floating_directive", v.spot(item, at), what, blanket::COVER);
                }
            }
            sch::Kind::ParameterSet(set) => directive(c, v, item, set, out),
            _ => {}
        }
    }
}

/// A wire end on nothing. A wire that carries a net label, power port or port is a named stub,
/// which is how a net is taken somewhere else, so its free end is meant.
fn wire_ends(v: &View, item: &sch::Item, points: &[Point], out: &mut Vec<ErcViolation>) {
    if points.len() < 2 || v.named_wires.contains(&item.id.0) {
        return;
    }
    for end in [points[0], points[points.len() - 1]] {
        // Its own end segment is one line through the end; a second is another wire or a loop.
        let joined = v.wires.through(end).count() > 1 || v.wires.near(end, Some(item.id.0)) || v.anchors.within(end, CONTACT_REACH).next().is_some() || v.bus_entries.contains(&end);
        // Ending on a bus or a signal harness is reported as that mistake.
        if !joined && !v.buses.hit(end) && !v.harnesses.hit(end) {
            report(out, "unconnected_wire", v.spot(item, end), format!("a wire on {} ends on nothing at {}", v.sheet.name, loc(end)), "end it on a pin, another wire, a port or a sheet entry, name it with a net label (sch.place.net_label), or delete it (edit.delete)");
        }
    }
}

fn directive(c: &Ctx, v: &View, item: &sch::Item, set: &sch::ParameterSet, out: &mut Vec<ErcViolation>) {
    let spot = v.spot(item, set.at);
    let what = if set.name.is_empty() { "a parameter set".to_string() } else { format!("directive {}", set.name) };
    let on = format!("{what} on {} at {}", v.sheet.name, loc(set.at));
    if let Some(x) = set.params.iter().find(|x| x.name.trim().is_empty()) {
        report(out, "net_parameter_no_name", spot, format!("{on} has a parameter with no name (its value is `{}`)", x.value), "delete the directive (edit.delete) and place it again with every parameter named (sch.place.directives.parameter_set; `ClassName` is a net class)");
    }
    if let Some(x) = set.params.iter().find(|x| !x.name.trim().is_empty() && x.value.trim().is_empty()) {
        report(out, "net_parameter_no_value", spot, format!("{on} gives {} no value", x.name), format!("delete the directive (edit.delete) and place it again with a value for {} (sch.place.directives.parameter_set)", x.name));
    }
    let on_net = c.netlist.directives.contains_key(&(v.si, item.id));
    if let Some(nets) = c.netlist.bus_directives.get(&(v.si, item.id)) {
        if nets.is_empty() {
            report(out, "floating_directive", spot, format!("{on} is on a bus that names no nets, so its parameters go nowhere"), "give the bus a net label with a range, such as D[0..7], for the nets it holds (sch.place.net_label)");
        }
    } else if !on_net && !blanket::on_blanket_edge(c.drawing, v.si, set.at) {
        report(out, "floating_directive", spot, format!("{on} touches no net, so its parameters go nowhere"), "move its tip onto a wire that reaches a pin, a bus or a blanket's edge (edit.move), or delete it (edit.delete)");
    }
}

/// One parameter given two types on one net by two directives, or two values of one type. The pair and its polarity are
/// checked as a differential pair.
pub(super) fn parameters(c: &Ctx, out: &mut Vec<ErcViolation>) {
    let mut first: BTreeMap<(&str, String), (&str, sch::ParamType, Spot)> = BTreeMap::new();
    // Two directives on one bus say it once, not for every net.
    let (mut said, mut told) = (HashSet::new(), HashSet::new());
    for d in directives(c) {
        for x in d.set.params.iter().filter(|x| !x.name.trim().is_empty() && !x.value.trim().is_empty()) {
            let key = (d.net, x.name.trim().to_lowercase());
            if matches!(key.1.as_str(), "differentialpair" | "polarity") {
                continue;
            }
            let kind = d.set.type_of(&x.name);
            match first.get(&key) {
                None => {
                    first.insert(key, (x.value.trim(), kind, d.spot));
                }
                Some((_, was, other)) if *was != kind => {
                    if !told.insert((key.1, d.spot.id, other.id)) { continue }
                    report(out, "parameter_type_conflict", d.spot, format!("net {}: {} is of type {was:?} in one directive and {kind:?} in another", d.net, x.name), format!("give {} one type and value on the net: sch.tools.set_net_parameter {{\"net\": \"{}\", \"name\": \"{}\", \"value\": ..., \"type\": \"{was:?}\"}}", x.name, d.net, x.name));
                    if let Some(v) = out.last_mut() {
                        v.items.push(other.item());
                    }
                }
                Some((value, _, other)) if *value != x.value.trim() && said.insert(key.clone()) && told.insert((key.1, d.spot.id, other.id)) => {
                    report(out, "parameter_value_conflict", d.spot, format!("net {}: one directive sets {} to {value} and another to {}", d.net, x.name, x.value.trim()), format!("give {} one value on the net: delete one of the two directives (edit.delete)", x.name));
                    if let Some(v) = out.last_mut() {
                        v.items.push(other.item());
                    }
                }
                Some(_) => {}
            }
        }
    }
}
