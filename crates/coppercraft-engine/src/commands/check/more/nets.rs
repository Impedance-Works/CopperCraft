//! What the netlist compiler says about whole nets, and the nets hidden pins join by name.

use super::{Ctx, Spot, loc};
use crate::commands::check::{ErcViolation, SchRef};
use coppercraft_connect::{NetIssue, Place};
use coppercraft_model::contact::{Lines, Part};
use coppercraft_model::geom::Point;
use coppercraft_model::sch;
use std::collections::{BTreeMap, HashMap, HashSet};

pub(super) fn check(c: &Ctx, out: &mut Vec<ErcViolation>) {
    warnings(c, out);
    hidden_pins(c, out);
}

/// Where things are on the sheets, gathered once for all the nets reported.
struct Places<'a> {
    /// Where each net's names are written, one place for each name.
    names: HashMap<&'a str, Vec<(&'a str, Point, SchRef)>>,
    /// The placed units of each part.
    units: HashMap<&'a str, Vec<(usize, u64, &'a sch::Component)>>,
}

impl<'a> Places<'a> {
    fn new(c: &'a Ctx) -> Places<'a> {
        let (mut names, mut units) = (HashMap::<_, Vec<_>>::new(), HashMap::<_, Vec<_>>::new());
        let mut said = HashSet::new();
        for (si, sheet) in c.p.sheets.iter().enumerate() {
            for i in &sheet.items {
                let (at, name) = match &i.kind {
                    sch::Kind::NetLabel(l) => (l.at, &l.text),
                    sch::Kind::PowerPort(x) => (x.at, &x.net),
                    sch::Kind::Port(x) => (x.at, &x.name),
                    sch::Kind::Component(x) => {
                        units.entry(x.designator.as_str()).or_default().push((si, i.id.0, x));
                        continue;
                    }
                    _ => continue,
                };
                if let Some(net) = c.netlist.items.get(&(si, i.id)).map(String::as_str) && said.insert((net, name)) {
                    names.entry(net).or_default().push((name.as_str(), at, SchRef { sheet: si, id: i.id.0, pin: None }));
                }
            }
        }
        Places { names, units }
    }

    /// The names of `net`, or those of them in `only`.
    fn names(&self, net: &str, only: Option<&[String; 2]>) -> Vec<(Point, SchRef)> {
        self.names.get(net).into_iter().flatten().filter(|n| only.is_none_or(|o| o.iter().any(|x| x == n.0))).map(|n| (n.1, n.2.clone())).collect()
    }

    /// The placed pins `designator.number`: one for each unit that has it.
    fn pins(&self, designator: &str, number: &str) -> Vec<(Spot, &'a sch::Pin)> {
        self.units.get(designator).into_iter().flatten()
            .flat_map(|(sheet, id, x)| x.symbol.pins.iter().filter(|pin| pin.number == number && (pin.part == 0 || pin.part == x.part)).map(|pin| (Spot { sheet: *sheet, id: *id, at: x.placement.apply(pin.hot()) }, pin)))
            .collect()
    }
}

/// What the netlist compiler warns about. A sheet entry without its port, a sheet symbol without its
/// sheet, a directive on no net and a sheet set up to repeat wrongly are found by the checks that know
/// where they are.
fn warnings(c: &Ctx, out: &mut Vec<ErcViolation>) {
    const LOCATED: [(&str, &str); 3] = [("sheet entry ", " has no port "), ("sheet symbol ", ": no sheet to open"), ("a parameter set (", " touches no net")];
    if c.netlist.warnings.is_empty() {
        return;
    }
    let places = Places::new(c);
    for w in c.netlist.warnings.iter().filter(|w| !c.design.issues.iter().any(|i| i.message == **w)) {
        if LOCATED.iter().any(|(start, part)| w.starts_with(start) && w.contains(part)) {
            continue;
        }
        let mut v = ErcViolation { kind: "netlist", message: w.clone(), fix: "give each net one name".into(), ..Default::default() };
        if let Some((issue, net)) = c.netlist.about.get(w) {
            let found = match issue {
                NetIssue::Names => {
                    v.kind = "net_short";
                    let (rename, meant) = ("keep one name: rename the others to match (sch.set_property) or delete them", "When it is meant, put sch.place.no_erc {\"violation\": \"net_short\"} on a wire of the net");
                    v.fix = format!("{rename}; if the two are different nets, find the wire that joins them and split it. {meant}");
                    let place = c.netlist.places.get(w);
                    let mut found = places.names(net, place.map(|p| &p.names));
                    if let Some(place) = place {
                        let spot = |id| (place.at, SchRef { sheet: place.sheet, id, pin: None });
                        match joining_wire(c, net, place, &found) {
                            Some(id) => {
                                v.fix = format!("if they are two nets, delete that wire or end it on one of them; if they are one, {rename}. {meant}");
                                found.push(spot(id));
                            }
                            None => for id in place.items.iter().map(|i| i.0) {
                                if !found.iter().any(|(_, r)| r.sheet == place.sheet && r.id == id) {
                                    found.push(spot(id));
                                }
                            },
                        }
                        // The objects on the sheet where the names meet come first: a marker at the violation's place finds its sheet.
                        found.sort_by_key(|(_, r)| r.sheet != place.sheet);
                    }
                    found
                }
                NetIssue::Spelling => {
                    v.kind = "net_name_spelling";
                    v.fix = "spell it the same everywhere (sch.set_property); if they are two nets, give one a name that differs in more than capital letters".into();
                    places.names(net, None)
                }
                NetIssue::Duplicate => {
                    v.kind = "duplicate_nets";
                    v.fix = "give both the same net label, power port or port if they are one net; if not, rename one (sch.set_property)".into();
                    places.names(net, None)
                }
                NetIssue::SplitPin => {
                    let pin = w.strip_prefix("pin ").and_then(|w| w.split_once(" is on ")).and_then(|(pin, _)| pin.rsplit_once('.'));
                    let units: Vec<_> = pin.map(|(d, n)| places.pins(d, n)).unwrap_or_default();
                    v.kind = if units.iter().any(|(_, pin)| pin.hidden) { "hidden_pin_mismatch" } else { "pin_on_two_nets" };
                    v.fix = "wire the pin the same on every unit (sch.connect); a hidden pin joins the net it is named for (`hidden_net` in the symbol)".into();
                    units.into_iter().map(|(s, pin_)| (s.at, SchRef { pin: pin.map(|(d, _)| format!("{d}.{}", pin_.number)), ..s.item() })).collect()
                }
            };
            v.net = Some(net.clone());
            let pin = || c.netlist.get(net).and_then(|n| n.pins.iter().find_map(|r| {
                let pi = c.pins.get(&(r.designator.clone(), r.pin.clone()))?;
                Some((pi.at, SchRef { sheet: pi.sheet, id: pi.id, pin: Some(format!("{}.{}", r.designator, r.pin)) }))
            }));
            let found = if found.is_empty() { pin().into_iter().collect() } else { found };
            v.at = c.netlist.places.get(w).map(|p| p.at).or(found.first().map(|f| f.0));
            v.items = found.into_iter().map(|f| f.1).collect();
        } else if let Some(place) = c.netlist.places.get(w) {
            let shorted = w.contains(coppercraft_connect::bus_ends::SHORTED);
            if shorted {
                v.kind = "bus_short";
            }
            v.fix = if shorted {
                "give each port or sheet entry a piece of bus of its own, on one end only and not touching the others, with one net label of exactly the same range (sch.place.net_label): the labels join the pieces by number"
            } else if w.contains(coppercraft_connect::bus_ends::LEFT_APART) {
                "place the net label the message names (sch.place.net_label): it says which net joins which"
            } else if w.contains(coppercraft_connect::bus_ends::BY_PLACE) {
                "to join by number, put the port or sheet entry on a piece of bus of its own, not touching the other, and give that piece a net label of exactly the same range (sch.place.net_label); if this order is what you want, nothing needs to change"
            } else if w.starts_with("harness") { "draw a bus on the entry at both ends, with one range in the same order, as D[0..7]" } else { "label the bus with the name of the port or sheet entry, or with another name of as many nets (sch.place.net_label): with one label on the bus, its first net joins the first of the port or entry, and so on" }.into();
            v.at = Some(place.at);
            v.items = place.items.iter().map(|id| SchRef { sheet: place.sheet, id: id.0, pin: None }).collect();
        }
        out.push(v);
    }
}

/// The wire with no name of its own that alone joins the names at `place`: without it the first of
/// `names` does not reach the other. None when no one wire does it, or several do.
fn joining_wire(c: &Ctx, net: &str, place: &Place, names: &[(Point, SchRef)]) -> Option<u64> {
    /// A net with more wires than this on a sheet is a rail, not a slip of the mouse.
    const MANY: usize = 200;
    let at: Vec<Point> = names.iter().filter(|(_, r)| r.sheet == place.sheet).map(|(at, _)| *at).collect();
    let [one, two] = at[..] else { return None };
    let sheet = &c.p.sheets[place.sheet];
    let on_net = |i: &sch::Item| c.netlist.items.get(&(place.sheet, i.id)).is_some_and(|n| n == net);
    let wires: Vec<(u64, &[Point])> = sheet.items.iter().filter_map(|i| if let sch::Kind::Wire { points, .. } = &i.kind { Some((i, points)) } else { None }).filter(|(i, _)| on_net(i)).map(|(i, points)| (i.id.0, points.as_slice())).collect();
    if wires.len() < 3 || wires.len() > MANY {
        return None;
    }
    let lines = Lines::new(wires.iter().copied());
    let named: HashSet<u64> = sheet.items.iter().filter(|i| on_net(i)).flat_map(|i| match &i.kind {
        sch::Kind::NetLabel(l) => vec![l.at],
        sch::Kind::PowerPort(x) => vec![x.at],
        sch::Kind::Port(x) => coppercraft_connect::port_ends(x).to_vec(),
        _ => vec![],
    }).flat_map(|at| lines.joined(at, None)).collect();
    // Wires join where one ends on another, at shared corners, and at a dot.
    let ends = wires.iter().flat_map(|(id, l)| [l.first(), l.last()].into_iter().flatten().map(|p| (*id, *p)));
    let mut pairs: Vec<(u64, u64)> = ends.flat_map(|(id, p)| lines.joined(p, Some(id)).into_iter().map(move |other| (id, other))).collect();
    pairs.extend(lines.corners().into_iter().filter(|x| x.3 != Part::Side).map(|(id, _, other, _)| (id, other)));
    for i in &sheet.items {
        let sch::Kind::Junction { at } = i.kind else { continue };
        let on: Vec<u64> = lines.through(at).collect();
        pairs.extend(on.windows(2).map(|w| (w[0], w[1])));
    }
    let goal = lines.joined(two, None);
    // Whether the first name reaches the other along the wires, but for `without`.
    let reaches = |without: u64| {
        let mut seen: HashSet<u64> = lines.joined(one, None).into_iter().collect();
        loop {
            let more: Vec<u64> = pairs.iter().filter(|(a, b)| *a != without && *b != without && seen.contains(a) != seen.contains(b)).map(|(a, b)| if seen.contains(a) { *b } else { *a }).collect();
            if more.is_empty() {
                break;
            }
            seen.extend(more);
        }
        goal.iter().any(|w| seen.contains(w))
    };
    if !reaches(0) {
        return None;
    }
    let mut alone = wires.iter().map(|w| w.0).filter(|id| !named.contains(id) && !reaches(*id));
    alone.next().filter(|_| alone.next().is_none())
}

/// Pins nobody can see on the sheet that join a net by name: said once for each part and net.
fn hidden_pins(c: &Ctx, out: &mut Vec<ErcViolation>) {
    /// The pins of one part on one net, and where the part is.
    type Hidden<'a> = (Vec<&'a str>, Spot);
    let mut hidden: BTreeMap<(&str, &str), Hidden> = BTreeMap::new();
    let mut all: HashSet<(&str, &str)> = HashSet::new();
    for (si, sheet) in c.p.sheets.iter().enumerate() {
        let imported = sheet.is_imported();
        for item in &sheet.items {
            let sch::Kind::Component(x) = &item.kind else { continue };
            for pin in x.symbol.pins.iter().filter(|pin| pin.part == 0 || pin.part == x.part) {
                if pin.power_net_on(imported).is_some() && let Some(net) = c.netlist.net_of(&x.designator, &pin.number) && all.insert((&x.designator, &pin.number)) {
                    let spot = Spot { sheet: si, id: item.id.0, at: x.placement.at };
                    hidden.entry((&x.designator, net)).or_insert_with(|| (vec![], spot)).0.push(&pin.number);
                }
            }
        }
    }
    if hidden.is_empty() {
        return;
    }
    let drawn: HashSet<&str> = c.netlist.items.values().map(String::as_str)
        .chain(c.netlist.nets.iter().filter(|n| n.pins.iter().any(|r| !all.contains(&(r.designator.as_str(), r.pin.as_str())))).map(|n| n.name.as_str())).collect();
    for ((d, net), (pins, spot)) in hidden {
        let sheet = &c.p.sheets[spot.sheet].name;
        let which = format!("hidden pin{} {}", if pins.len() == 1 { "" } else { "s" }, pins.iter().map(|n| format!("{d}.{n}")).collect::<Vec<_>>().join(", "));
        let (kind, message) = if drawn.contains(net) {
            ("hidden_pin_joined", format!("{which} on {sheet} at {} joined net {net} by name, which the sheet does not show", loc(spot.at)))
        } else {
            ("hidden_net_added", format!("{which} on {sheet} at {} made net {net}, and nothing drawn is on it", loc(spot.at)))
        };
        super::report(out, kind, spot, message, format!("check that {d} should be on {net}. To see and wire the pins, show them in the symbol (part.open, then part.save); to put {net} on the sheet, place a power port of that name (sch.place.power_port); when it is meant, mark {d} with sch.place.no_erc {{\"sheet\": {}, \"at\": [{}, {}], \"violation\": \"{kind}\"}}", spot.sheet, spot.at.x, spot.at.y));
    }
}
