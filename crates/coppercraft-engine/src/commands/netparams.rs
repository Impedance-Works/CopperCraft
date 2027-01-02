//! A net's class and parameters, read and set from any wire, net label, port or power port on it
//! (the Net section of Properties). They are still Parameter Set directives, so ERC, Update PCB,
//! Altium export and the PDF see nothing new.

use super::{blanket, push_sch};
use crate::{Command, Error, Result, Session, params};
use coppercraft_connect::Netlist;
use coppercraft_model::geom::{Point, distance_to_segment};
use coppercraft_model::{Id, Param, Project, sch};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub fn all() -> Vec<&'static Command> {
    vec![&SET_NET_PARAMETER]
}

/// One value a net is given, and where it comes from.
#[derive(Debug, Clone, PartialEq)]
pub struct NetValue {
    pub name: String,
    pub value: String,
    pub source: String,
    /// Why it cannot be changed from the net (it is shared with other nets).
    pub fixed: Option<String>,
    /// The sheet of the directive, bus directive or blanket it comes from, and its item id.
    pub sheet: usize,
    pub item: u64,
}

/// The net of a wire, net label, port or power port, with its class and parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct NetInfo {
    pub net: String,
    pub values: Vec<NetValue>,
}

fn carries_net(k: &sch::Kind) -> bool {
    matches!(k, sch::Kind::Wire { .. } | sch::Kind::NetLabel(_) | sch::Kind::Port(_) | sch::Kind::PowerPort(_))
}

/// The net and its values for the object `id`, when it is one that names a net.
pub fn net_info(project: &Project, netlist: &Netlist, sheet: usize, id: Id) -> Option<NetInfo> {
    let item = project.sheets.get(sheet)?.items.iter().find(|i| i.id == id)?;
    if !carries_net(&item.kind) {
        return None;
    }
    let net = netlist.nets_at(sheet, id).next()?.to_string();
    let values = values_of(project, netlist, &net);
    Some(NetInfo { net, values })
}

/// The directives whose tip is on `net`, as (sheet, item id), in sheet order.
fn directives_on(netlist: &Netlist, net: &str) -> Vec<(usize, Id)> {
    let mut out: Vec<(usize, Id)> = netlist.directives.iter().filter(|(_, n)| *n == net).filter_map(|(&(si, id), _)| Some((*netlist.drawn.get(si)?, id))).collect();
    out.sort_by_key(|&(si, id)| (si, id.0));
    out.dedup();
    out
}

/// Every net that one of `directives` is on: a sheet used more than once has one for each use.
fn nets_with(netlist: &Netlist, directives: &[(usize, Id)]) -> BTreeSet<String> {
    netlist.directives.iter().filter(|((si, id), _)| netlist.drawn.get(*si).is_some_and(|sheet| directives.contains(&(*sheet, *id)))).map(|(_, net)| net.to_string()).collect()
}

fn set_of(project: &Project, sheet: usize, id: Id) -> Option<&sch::ParameterSet> {
    project.sheets.get(sheet)?.items.iter().find(|i| i.id == id).and_then(|i| match &i.kind {
        sch::Kind::ParameterSet(p) => Some(p),
        _ => None,
    })
}

const ON_EDGE: &str = "its directive sits on a blanket's edge, so it applies to every net inside the blanket; select the directive to change it";

fn values_of(project: &Project, netlist: &Netlist, net: &str) -> Vec<NetValue> {
    let mut out = vec![];
    let sheet_name = |si: usize| project.sheets.get(si).map_or(String::new(), |s| s.name.clone());
    for (si, id) in directives_on(netlist, net) {
        let Some(p) = set_of(project, si, id) else { continue };
        let shared = blanket::on_blanket_edge(project, si, p.at);
        let label = if p.name.trim().is_empty() { "Directive".to_string() } else { format!("Directive `{}`", p.name) };
        for q in &p.params {
            out.push(NetValue { name: q.name.clone(), value: q.value.clone(), source: format!("{label} on {}", sheet_name(si)), fixed: shared.then(|| ON_EDGE.to_string()), sheet: si, item: id.0 });
        }
    }
    for (&(si, id), nets) in netlist.bus_directives.iter().filter(|(_, nets)| nets.iter().any(|n| n == net)) {
        let Some((si, p)) = netlist.drawn.get(si).and_then(|&si| Some((si, set_of(project, si, id)?))) else { continue };
        let why = format!("its directive is on a bus, so it applies to {} net{}; select the directive to change it", nets.len(), if nets.len() == 1 { "" } else { "s" });
        out.extend(p.params.iter().map(|q| NetValue { name: q.name.clone(), value: q.value.clone(), source: format!("Bus directive on {}", sheet_name(si)), fixed: Some(why.clone()), sheet: si, item: id.0 }));
    }
    for (si, sheet) in project.sheets.iter().enumerate() {
        for item in &sheet.items {
            let sch::Kind::Blanket(bl) = &item.kind else { continue };
            let nets = blanket::nets_in(project, netlist, si, item.id);
            if !nets.contains(net) {
                continue;
            }
            let mut all = bl.params.clone();
            for other in &sheet.items {
                if let sch::Kind::ParameterSet(ps) = &other.kind && coppercraft_connect::directives::sets_blanket(sheet, bl, ps.at) {
                    all.extend(ps.params.iter().filter(|q| !bl.params.iter().any(|b| b.name.eq_ignore_ascii_case(&q.name))).cloned());
                }
            }
            if coppercraft_model::param(&all, "ClassName").is_none() && !bl.name.trim().is_empty() && !bl.is_diff_pair() {
                all.push(Param { name: "ClassName".into(), value: bl.name.trim().to_string() });
            }
            let source = format!("Blanket{} on {}", if bl.name.trim().is_empty() { String::new() } else { format!(" `{}`", bl.name) }, sheet_name(si));
            let why = format!("a blanket gives it to {} net{}; select the blanket to change it", nets.len(), if nets.len() == 1 { "" } else { "s" });
            out.extend(all.into_iter().map(|q| NetValue { name: q.name, value: q.value, source: source.clone(), fixed: Some(why.clone()), sheet: si, item: item.id.0 }));
        }
    }
    out
}

/// Where a directive could touch the selected object, then the rest of its net on that sheet.
fn places(project: &Project, netlist: &Netlist, net: &str, from: Option<(usize, Id)>) -> Vec<(usize, Point)> {
    fn of(k: &sch::Kind) -> Vec<Point> {
        match k {
            sch::Kind::Wire { points, .. } => points.windows(2).flat_map(|w| {
                let at = |f: f64| Point { x: w[0].x + ((w[1].x - w[0].x) as f64 * f) as i64, y: w[0].y + ((w[1].y - w[0].y) as f64 * f) as i64 };
                [at(0.5), at(0.25), at(0.75), w[0], w[1], at(0.375), at(0.625), at(0.125), at(0.875)]
            }).collect(),
            sch::Kind::NetLabel(l) => vec![l.at],
            sch::Kind::PowerPort(p) => vec![p.at],
            sch::Kind::Port(p) => {
                let end = if p.vertical { Point { x: p.at.x, y: p.at.y + p.width } } else { Point { x: p.at.x + p.width, y: p.at.y } };
                vec![p.at, end]
            }
            _ => vec![],
        }
    }
    let mut out = vec![];
    let mut add = |si: usize, id: Id| {
        if let Some(i) = project.sheets.get(si).and_then(|s| s.items.iter().find(|i| i.id == id)) {
            // A label or port that sits on a wire is where the net's wire is, so try the wire too.
            out.extend(of(&i.kind).into_iter().map(|p| (si, p)));
        }
    };
    if let Some((si, id)) = from {
        add(si, id);
    }
    let mut others: Vec<(usize, Id)> = netlist.items.iter().filter(|(_, n)| *n == net).filter_map(|(&(si, id), _)| Some((*netlist.drawn.get(si)?, id))).filter(|&(si, _)| from.is_none_or(|f| f.0 == si)).collect();
    others.sort_by_key(|&(si, id)| (si, id.0));
    for (si, id) in others {
        add(si, id);
    }
    out
}

/// Place a new directive on `net`, only where it touches that net and changes no connection.
fn place(s: &mut Session, before: &Netlist, net: &str, from: Option<(usize, Id)>, param: Param) -> Result<(usize, Id)> {
    for (si, at) in places(&s.project, before, net, from) {
        let taken = s.project.sheets[si].items.iter().any(|i| matches!(&i.kind, sch::Kind::ParameterSet(p) if p.at == at));
        if taken || blanket::on_blanket_edge(&s.project, si, at) {
            continue;
        }
        let name = if param.name.eq_ignore_ascii_case("ClassName") { "Net Class".to_string() } else { String::new() };
        // The flag hangs below a horizontal wire, so it does not lie along it and over the parts.
        let flat = s.project.sheets[si].items.iter().any(|i| matches!(&i.kind, sch::Kind::Wire { points, .. } if points.windows(2).any(|w| w[0].y == w[1].y && distance_to_segment(at, w[0], w[1]) < 1.0)));
        let angle = if flat { 270.0 } else { 0.0 };
        let id = Id(push_sch(s, si, sch::Kind::ParameterSet(sch::ParameterSet { at, angle, name, params: vec![param.clone()], ..Default::default() }))?["id"].as_u64().unwrap_or(0));
        let after = coppercraft_connect::netlist(&s.project);
        if after.nets == before.nets && directives_on(&after, net).contains(&(si, id)) {
            return Ok((si, id));
        }
        s.project.sheets[si].items.retain(|i| i.id != id);
    }
    Err(Error::Refused(format!("nowhere on net `{net}` can take another directive without touching another net or directive: draw a short wire on it (sch.place.wire) and try again")))
}

/// The type `t` names, when `value` can be one.
pub(super) fn param_type(name: &str, t: &Value, value: &str) -> Result<sch::ParamType> {
    let word = t.as_str().unwrap_or_default().trim().to_ascii_lowercase();
    let kind: sch::ParamType = serde_json::from_value(json!(word)).map_err(|_| Error::Refused(format!("parameter {name} cannot be of type {t}: a type is String, Boolean, Integer or Float")))?;
    if !value.is_empty() && !kind.fits(value) {
        return Err(Error::Refused(format!("parameter {name} is `{value}`, which is not of type {kind:?}: give it {}, or the type String", match kind { sch::ParamType::Boolean => "True or False", sch::ParamType::Integer => "a whole number", _ => "a number" })));
    }
    Ok(kind)
}

/// Change the parameters of one directive; it is removed when none are left.
fn edit(s: &mut Session, sheet: usize, id: Id, f: impl FnOnce(&mut sch::ParameterSet)) {
    let Some(items) = s.project.sheets.get_mut(sheet).map(|s| &mut s.items) else { return };
    let mut empty = false;
    if let Some(item) = items.iter_mut().find(|i| i.id == id) && let sch::Kind::ParameterSet(p) = &mut item.kind {
        f(p);
        p.tidy();
        empty = p.params.is_empty();
    }
    if empty {
        items.retain(|i| i.id != id);
    }
}

/// What to do to one directive: `old` picks between parameters of the same name on it.
struct Change<'a> {
    name: &'a str,
    old: Option<&'a str>,
    value: &'a str,
    kind: Option<sch::ParamType>,
}

/// Change, add or remove a parameter of the directive `id` and of no other. Returns the nets it is on.
fn change_one(s: &mut Session, nl: &Netlist, sheet: usize, id: Id, c: &Change) -> Result<BTreeSet<String>> {
    let Some(set) = set_of(&s.project, sheet, id) else {
        return Err(Error::Refused(format!("item {} on sheet {sheet} is not a Parameter Set directive (sch.tools.set_net_parameter gives the `sheet` and `item` of the one it changes)", id.0)));
    };
    let nets = nets_with(nl, &[(sheet, id)]);
    if blanket::on_blanket_edge(&s.project, sheet, set.at) {
        return Err(Error::Refused(format!("directive {} cannot be changed from a net: {ON_EDGE} (sch.set_property)", id.0)));
    }
    if nets.is_empty() {
        return Err(Error::Refused(format!("directive {} on sheet {sheet} is not on a wire of one net (on a bus it applies to every net of it), so select it to change it (sch.set_property)", id.0)));
    }
    let named: Vec<&Param> = set.params.iter().filter(|p| p.name.eq_ignore_ascii_case(c.name)).collect();
    let values = || named.iter().map(|p| format!("`{}`", p.value)).collect::<Vec<_>>().join(" and ");
    let at = match c.old {
        Some(old) => Some(named.iter().position(|p| p.value.trim() == old.trim()).ok_or_else(|| Error::Refused(if named.is_empty() { format!("directive {} has no `{}`", id.0, c.name) } else { format!("directive {} has no `{}` of `{old}`: it has {}", id.0, c.name, values()) }))?),
        None if named.len() > 1 => return Err(Error::Refused(format!("directive {} has more than one `{}`: say which with `old_value`, {}", id.0, c.name, values()))),
        None if named.is_empty() && c.value.is_empty() => return Err(Error::Refused(format!("directive {} has no `{}`, so there is nothing to remove", id.0, c.name))),
        None => (!named.is_empty()).then_some(0),
    };
    edit(s, sheet, id, |ps| {
        let at = at.and_then(|n| ps.params.iter().enumerate().filter(|(_, p)| p.name.eq_ignore_ascii_case(c.name)).nth(n)).map(|(i, _)| i);
        match at {
            Some(i) if c.value.is_empty() => drop(ps.params.remove(i)),
            Some(i) => c.value.clone_into(&mut ps.params[i].value),
            None => ps.params.push(Param { name: c.name.into(), value: c.value.into() }),
        }
        if let Some(kind) = c.kind {
            ps.set_type(c.name, kind);
        }
    });
    Ok(nets)
}

/// The directive a call names: an existing one, or one to place beside those there.
enum Directive {
    New,
    At(Id),
}

fn directive(v: Option<&Value>) -> Result<Option<Directive>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(v) if v.as_str().is_some_and(|t| t.trim().eq_ignore_ascii_case("new")) => Ok(Some(Directive::New)),
        Some(v) => v.as_u64().map(|id| Some(Directive::At(Id(id)))).ok_or_else(|| Error::Refused(format!("`directive` is the id of a Parameter Set directive, or \"new\" to place another one, not {v}"))),
    }
}

cmd!(SET_NET_PARAMETER, "sch.tools.set_net_parameter", "Set Net Parameter", "Set one parameter of a net, or its net class (`name` \"ClassName\" or \"Net Class\"). Name the net by `net`, or by `sheet` and `item`: the id of a wire, net label, port or power port on it. An existing Parameter Set directive on the net is changed; otherwise one is placed on that object. `type` is String, Boolean, Integer or Float (left as it is when not given). An empty `value` removes the parameter, and the directive with it when nothing is left. Values that come from a blanket are shared with other nets and are not touched. `nets` lists every net that has the change: on a sheet used more than once, the one of each channel. `sheet` and `item` give the directive that holds the value, or held the one removed, so it can be selected. A net can be in several classes: `directive` \"new\" puts it in one more, with a directive of its own, and `directive` with the id of one (on `sheet`; leave out `item`) changes or removes the value on that one only. `old_value` says which, when a directive has the parameter more than once.", edits: true,
    example: json!({"net": "VBUS", "name": "ClassName", "value": "Power"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { net: Option<String>, sheet: Option<usize>, item: Option<u64>, name: String, #[serde(default)] value: serde_json::Value, #[serde(default, rename = "type")] kind: Option<Value>, directive: Option<Value>, old_value: Option<String> }
        let a: A = params("sch.tools.set_net_parameter", v)?;
        let value = match &a.value { serde_json::Value::Null => String::new(), v => v.as_str().map_or_else(|| v.to_string(), |t| t.trim().to_string()) };
        let mut name = a.name.trim().to_string();
        if name.is_empty() {
            return Err(Error::Refused("give the parameter a name, e.g. \"name\": \"ClassName\" for the net class".into()));
        }
        if matches!(name.to_ascii_lowercase().replace([' ', '_'], "").as_str(), "class" | "netclass" | "classname") {
            name = "ClassName".into();
        }
        let kind = a.kind.as_ref().map(|t| param_type(&name, t, &value)).transpose()?;
        let nl = coppercraft_connect::netlist(&s.project);
        let which = directive(a.directive.as_ref())?;
        if a.old_value.is_some() && !matches!(which, Some(Directive::At(_))) {
            return Err(Error::Refused("`old_value` picks one value of a directive: give that directive's id as `directive` too".into()));
        }
        if let Some(Directive::At(id)) = which {
            if a.item.is_some() {
                return Err(Error::Refused("give `item` (an object on the net) or `directive` (the directive to change), not both".into()));
            }
            let sheet = a.sheet.unwrap_or(0);
            let nets = change_one(s, &nl, sheet, id, &Change { name: &name, old: a.old_value.as_deref(), value: &value, kind })?;
            let net = match a.net {
                Some(net) if !nets.contains(&net) => return Err(Error::Refused(format!("directive {} on sheet {sheet} is on {}, not on `{net}`", id.0, nets.into_iter().collect::<Vec<_>>().join(", ")))),
                Some(net) => Some(net),
                None => nets.first().cloned(),
            };
            return Ok(json!({"net": net, "nets": nets, "name": name, "value": value, "sheet": sheet, "item": id.0}));
        }
        let (net, from) = match (a.item, &a.net) {
            (Some(item), _) => {
                let sheet = a.sheet.unwrap_or(0);
                let info = net_info(&s.project, &nl, sheet, Id(item)).ok_or_else(|| Error::Refused(format!("object {item} on sheet {sheet} is not a wire, net label, port or power port on a net (a label must touch a wire, and a compile mask hides what is in it)")))?;
                (info.net, Some((sheet, Id(item))))
            }
            (None, Some(net)) if nl.nets.iter().any(|n| &n.name == net) => (net.clone(), None),
            (None, Some(net)) => return Err(Error::Refused(format!("no net `{net}` (design.netlist lists them)"))),
            (None, None) => return Err(Error::Refused("say which net: \"net\": \"VBUS\", or \"sheet\" and \"item\" for a wire, label or port on it".into())),
        };
        let own: Vec<(usize, Id)> = directives_on(&nl, &net).into_iter().filter(|&(si, id)| set_of(&s.project, si, id).is_some_and(|p| !blanket::on_blanket_edge(&s.project, si, p.at))).collect();
        let is = |p: &Param| p.name.eq_ignore_ascii_case(&name);
        let holding: Vec<(usize, Id)> = own.iter().copied().filter(|&(si, id)| set_of(&s.project, si, id).is_some_and(|p| p.params.iter().any(is))).collect();
        let another = which.is_some();
        if another {
            if value.is_empty() {
                return Err(Error::Refused("a new directive needs a `value`".into()));
            }
            let values: Vec<&str> = holding.iter().filter_map(|&(si, id)| set_of(&s.project, si, id)).flat_map(|p| &p.params).filter(|p| is(p)).map(|p| p.value.trim()).collect();
            if name == "ClassName" && values.contains(&value.as_str()) {
                return Err(Error::Refused(format!("net `{net}` is already in net class `{value}`")));
            }
            if name != "ClassName" && !values.is_empty() {
                return Err(Error::Refused(format!("net `{net}` already has `{name}`, and only net classes can be given more than once: leave out `directive` to change it")));
            }
        }
        let mut nets = nets_with(&nl, &holding);
        let (src_sheet, src_item) = if value.is_empty() {
            let Some(&(sheet, item)) = holding.first() else {
                let why = values_of(&s.project, &nl, &net).into_iter().find(|v| v.name.eq_ignore_ascii_case(&name)).and_then(|v| Some(format!("`{}` of net `{net}` comes from {}: {}", v.name, v.source, v.fixed?)));
                return Err(Error::Refused(why.unwrap_or_else(|| format!("net `{net}` has no directive setting `{name}`, so there is nothing to remove"))));
            };
            for &(si, id) in &holding {
                edit(s, si, id, |ps| ps.params.retain(|p| !is(p)));
            }
            (sheet, item.0)
        } else if let Some((&(si, id), rest)) = holding.split_first().filter(|_| !another) {
            edit(s, si, id, |ps| {
                let mut done = false;
                ps.params.retain_mut(|p| {
                    if !is(p) {
                        return true;
                    }
                    p.value.clone_from(&value);
                    !std::mem::replace(&mut done, true)
                });
                if let Some(kind) = kind {
                    ps.set_type(&name, kind);
                }
            });
            for &(si, id) in rest {
                edit(s, si, id, |ps| ps.params.retain(|p| !is(p)));
            }
            (si, id.0)
        } else {
            // One flag per net where it can be: join a directive already on this sheet that shows
            // its parameters.
            let here = own.iter().copied().filter(|_| !another).find(|&(si, id)| from.is_none_or(|f| f.0 == si) && set_of(&s.project, si, id).is_some_and(|p| !p.only_mark()));
            let param = Param { name: name.clone(), value: value.clone() };
            let (si, id) = match here {
                Some((si, id)) => {
                    edit(s, si, id, |ps| ps.params.push(param));
                    nets = nets_with(&nl, &[(si, id)]);
                    (si, id)
                }
                None => {
                    let placed = place(s, &nl, &net, from, param)?;
                    nets = nets_with(&coppercraft_connect::netlist(&s.project), &[placed]);
                    placed
                }
            };
            edit(s, si, id, |ps| ps.set_type(&name, kind.unwrap_or_default()));
            (si, id.0)
        };
        Ok(json!({"net": net, "nets": nets, "name": name, "value": value, "sheet": src_sheet, "item": src_item}))
    });

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn sets(s: &Session) -> Vec<Vec<(String, String)>> {
        s.project.sheets[0].items.iter().filter_map(|i| match &i.kind {
            sch::Kind::ParameterSet(p) => Some(p.params.iter().map(|q| (q.name.clone(), q.value.clone())).collect()),
            _ => None,
        }).collect()
    }

    fn id(r: Value) -> u64 {
        r["id"].as_u64().unwrap()
    }

    fn session() -> (Session, u64, u64) {
        let mut s = crate::session();
        s.run("project.new", json!({"name": "T"})).unwrap();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        for (x, d) in [("1300mil", "R1"), ("2000mil", "R2")] {
            s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, "1000mil"], "designator": d})).unwrap();
        }
        let wire = id(s.run("sch.place.wire", json!({"sheet": 0, "points": [["1500mil", "1000mil"], ["1800mil", "1000mil"]]})).unwrap());
        let label = id(s.run("sch.place.net_label", json!({"sheet": 0, "at": ["1600mil", "1000mil"], "text": "SIG"})).unwrap());
        (s, wire, label)
    }

    #[test]
    fn class_is_placed_once_edited_in_place_and_undone() {
        let (mut s, wire, label) = session();
        s.run("sch.tools.set_net_parameter", json!({"sheet": 0, "item": label, "name": "Net Class", "value": "Fast"})).unwrap();
        s.run("sch.tools.set_net_parameter", json!({"sheet": 0, "item": wire, "name": "ClassName", "value": "Faster"})).unwrap();
        assert_eq!(sets(&s), vec![vec![("ClassName".to_string(), "Faster".to_string())]]);
        s.run("sch.tools.set_net_parameter", json!({"net": "SIG", "name": "Voltage", "value": 5})).unwrap();
        assert_eq!(sets(&s), vec![vec![("ClassName".to_string(), "Faster".to_string()), ("Voltage".to_string(), "5".to_string())]]);
        let info = net_info(&s.project, &coppercraft_connect::netlist(&s.project), 0, Id(wire)).unwrap();
        assert_eq!((info.net.as_str(), info.values.len()), ("SIG", 2));
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.update_from_schematic", json!({})).unwrap();
        let classes = &s.project.boards[0].classes;
        assert!(classes.iter().any(|c| c.name == "Faster" && c.nets == ["SIG"]), "{classes:?}");
        s.run("edit.undo", json!({})).unwrap();
        s.run("edit.undo", json!({})).unwrap();
        s.run("sch.tools.set_net_parameter", json!({"net": "SIG", "name": "Voltage", "value": ""})).unwrap();
        s.run("sch.tools.set_net_parameter", json!({"net": "SIG", "name": "ClassName", "value": ""})).unwrap();
        assert!(sets(&s).is_empty());
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(sets(&s), vec![vec![("ClassName".to_string(), "Faster".to_string())]]);
    }

    #[test]
    fn the_result_and_net_info_name_the_directive() {
        let (mut s, wire, label) = session();
        let r = s.run("sch.tools.set_net_parameter", json!({"sheet": 0, "item": label, "name": "Net Class", "value": "Fast"})).unwrap();
        let set = s.project.sheets[0].items.iter().find_map(|i| match &i.kind {
            sch::Kind::ParameterSet(p) if p.params.iter().any(|q| q.name == "ClassName") => Some(i.id.0),
            _ => None,
        }).unwrap();
        assert_eq!((r["sheet"].as_u64(), r["item"].as_u64()), (Some(0), Some(set)));
        let info = net_info(&s.project, &coppercraft_connect::netlist(&s.project), 0, Id(wire)).unwrap();
        assert!(info.values.iter().any(|v| v.name == "ClassName" && v.value == "Fast" && v.sheet == 0 && v.item == set), "{info:?}");
        let r = s.run("sch.tools.set_net_parameter", json!({"net": "SIG", "name": "ClassName", "value": "Slower"})).unwrap();
        assert_eq!((r["sheet"].as_u64(), r["item"].as_u64()), (Some(0), Some(set)), "editing keeps the same directive");
    }

    #[test]
    fn the_nets_own_class_is_removed_with_its_value() {
        let (mut s, wire, label) = session();
        let first = s.run("sch.tools.set_net_parameter", json!({"sheet": 0, "item": label, "name": "ClassName", "value": "Fast"})).unwrap();
        let set = first["item"].as_u64().unwrap();
        s.run("sch.tools.set_net_parameter", json!({"sheet": 0, "item": label, "name": "Voltage", "value": "5"})).unwrap();
        let r = s.run("sch.tools.set_net_parameter", json!({"sheet": 0, "item": wire, "name": "ClassName", "value": ""})).unwrap();
        assert_eq!((r["sheet"].as_u64(), r["item"].as_u64()), (Some(0), Some(set)));
        assert_eq!(sets(&s), vec![vec![("Voltage".to_string(), "5".to_string())]]);
        s.run("sch.tools.set_net_parameter", json!({"sheet": 0, "item": wire, "name": "Voltage", "value": ""})).unwrap();
        assert!(sets(&s).is_empty());
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(sets(&s), vec![vec![("Voltage".to_string(), "5".to_string())]]);
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(sets(&s), vec![vec![("ClassName".to_string(), "Fast".to_string()), ("Voltage".to_string(), "5".to_string())]]);
    }

    #[test]
    fn a_blanket_value_is_shown_but_not_removed() {
        let (mut s, wire, _) = session();
        let blanket = s.run("sch.place.directives.blanket", json!({"sheet": 0, "a": ["1000mil", "900mil"], "b": ["2300mil", "1100mil"], "class": "Group"})).unwrap()["id"].as_u64().unwrap();
        let nl = coppercraft_connect::netlist(&s.project);
        let info = net_info(&s.project, &nl, 0, Id(wire)).unwrap();
        assert!(info.values.iter().any(|v| v.value == "Group" && v.fixed.is_some() && v.sheet == 0 && v.item == blanket), "{info:?}");
        let before = s.project.clone();
        let e = s.run("sch.tools.set_net_parameter", json!({"sheet": 0, "item": wire, "name": "ClassName", "value": ""})).unwrap_err();
        assert!(e.to_string().contains("blanket"), "{e}");
        assert_eq!(s.project, before);
    }
}
