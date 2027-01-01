//! Compiles a project into its netlist.

use super::*;

#[derive(Default)]
pub(super) struct Uf(pub(super) Vec<usize>);
impl Uf {
    pub(super) fn add(&mut self) -> usize {
        self.0.push(self.0.len());
        self.0.len() - 1
    }
    pub(super) fn find(&mut self, mut x: usize) -> usize {
        while self.0[x] != x {
            self.0[x] = self.0[self.0[x]];
            x = self.0[x];
        }
        x
    }
    pub(super) fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a.max(b)] = a.min(b);
        }
    }
}

/// Names by strength, weakest first: a net label beats a power port beats a port beats a sheet
/// entry, as in Altium with its naming options off ([`naming`] has those).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Strength {
    Entry,
    Port,
    Power,
    Label,
    /// A net named by a signal harness: `HarnessName.EntryName` on a board from Altium.
    Harness,
}

pub(crate) fn on(p: Point, a: Point, b: Point) -> bool {
    distance_to_segment(p, a, b) < 1.0
}

pub(super) fn group(uf: &mut Uf, global: &mut HashMap<(Strength, String), usize>, key: (Strength, String)) -> usize {
    *global.entry(key).or_insert_with(|| uf.add())
}

pub fn netlist(project: &Project) -> Netlist {
    netlist_of(&channels::expand(project))
}

/// The netlist of an expanded design, with sheet indexes into `design.project`.
pub fn netlist_of(design: &channels::Design) -> Netlist {
    let names = &design.project.net_names;
    let (netlist, rightful) = compile(design, !names.is_empty());
    board_names::called(netlist, &rightful, names)
}

/// The netlist with the names that CopperCraft's rules choose and, if `every`, all those that each
/// net could have.
pub(crate) fn compile(design: &channels::Design, every: bool) -> (Netlist, board_names::Rightful) {
    if net_scope(&design.project) == NetScope::KiCad {
        return (kicad::netlist_of(design), Default::default());
    }
    let project = &*design.project;
    let mut psets: Vec<(usize, Vec<coppercraft_model::Param>)> = vec![];
    let mut pset_items: Vec<(usize, coppercraft_model::Id, usize)> = vec![];
    // Parameter sets whose tip sits on a blanket edge belong to the blanket, not to a net.
    let mut on_blanket: HashSet<usize> = HashSet::new();
    let mut bus_sets: BTreeMap<usize, BTreeSet<(Strength, String)>> = BTreeMap::new(); // the nets of the bus each is on
    let scope = effective_scope(project);
    let local_labels = scope != NetScope::Global;
    let global_ports = matches!(scope, NetScope::Flat | NetScope::Global);
    let power_key = |si: usize, name: &str| {
        if scope == NetScope::StrictHierarchical { format!("{si}/{}", fold(name)) } else { fold(name) }
    };
    let hz = harness::analyse_scoped(project, local_labels, global_ports);
    let mut harness_nodes: Vec<(usize, usize, String, usize)> = vec![]; // (sheet, item, entry, node)
    let mut harness_ends: HashMap<usize, harness_bus::End> = HashMap::new(); // by the entry's node, with what is drawn on it
    let mut signals: HashMap<(usize, &str), &str> = HashMap::new(); // the signal each `HARNESS.SIGNAL` label on a sheet names
    let label_key = |si: usize, text: &str| if local_labels { format!("{si}/{}", fold(text)) } else { fold(text) };
    let mut naming = naming::Naming::new(project);
    let from_altium = project.sheets_from_altium();
    let mut harness_named: HashMap<usize, (String, usize)> = HashMap::new();
    for (group, names) in &hz.labelled {
        // Only a harness that a net label (or its own name) names gives its signals their names, as
        // on Altium's boards: one known by its ports and sheet entries alone leaves them as they are.
        let mut list: Vec<naming::Name> = names.iter().map(|(n, si)| (Strength::Label, n.as_str(), *si)).collect();
        naming.sort(&mut list);
        if let Some(&(_, name, si)) = list.first() {
            harness_named.insert(*group, (name.to_string(), si));
        }
    }
    let mut uf = Uf(vec![]);
    let mut pins: Vec<(usize, PinRef)> = vec![];
    let mut names: Vec<(usize, Strength, String, usize)> = vec![];
    let mut global: HashMap<(Strength, String), usize> = HashMap::new();
    let mut warnings: Vec<String> = design.issues.iter().map(|i| i.message.clone()).collect();
    // `Repeat(SIG)` entries: (sheet, child, port, node of what the entry is wired to, channel).
    let mut fans: Vec<(usize, usize, String, Option<String>, channels::Repeat)> = vec![];
    // (sheet, name, node, touches a bus) for ports; entries carry the symbol's child sheet.
    let mut ports: Vec<(usize, String, usize, bool)> = vec![];
    let mut entries: Vec<(usize, usize, String, usize, bool)> = vec![]; // (sheet, child, name, node, on bus)
    let mut symbol_notes: Vec<(usize, String, Option<usize>)> = vec![];
    let mut places = BTreeMap::new();
    let mut loose_labels = std::collections::BTreeSet::new();
    let mut item_nodes: Vec<(usize, coppercraft_model::Id, usize)> = vec![];
    let mut port_nodes = Vec::new();
    let mut entry_nodes = Vec::new();
    let (mut touches, mut corner_on_side, mut wire_nodes) = (vec![], vec![], HashSet::new());

    // With global net labels a power port's name counts from any sheet, otherwise from its own.
    let every_power: HashSet<String> = if local_labels { HashSet::new() } else {
        project.sheets.iter().flat_map(|s| s.items.iter()).filter_map(|i| if let Kind::PowerPort(p) = &i.kind { Some(fold(&p.net)) } else { None }).collect()
    };

    let (mut bus_nets, mut bus_notes) = (BusNets::new(), vec![]);
    let (by_place, mut altium_differs) = (project.sheets_from_altium(), BTreeSet::new());
    let mut matched: HashSet<usize> = HashSet::new(); // the ports and entries whose bus says their nets

    for (si, sheet) in project.sheets.iter().enumerate() {
        let own_names = names.len();
        // Every connectable thing on this sheet: (node, kind of contact).
        let mut wires: Vec<(usize, &[Point])> = vec![];
        let mut label_nodes: HashMap<usize, coppercraft_model::Id> = HashMap::new();
        // Pin ends, labels, ports, power ports; true for the labels and directives, which only note.
        let mut points: Vec<(usize, Point, bool)> = vec![];
        let mut junctions = vec![];
        let mut buses: Vec<(usize, &[Point])> = vec![];
        let mut sheet_ports: Vec<(usize, String, Vec<Point>)> = vec![];
        let mut sheet_entries: Vec<(usize, usize, String, Vec<Point>)> = vec![];
        for (ii, item) in sheet.items.iter().enumerate() {
            match &item.kind {
                Kind::HarnessConnector(c) => {
                    let named = hz.group_of.get(&(si, ii)).and_then(|g| harness_named.get(g)).map(|(h, s)| (h.as_str(), *s));
                    for e in &c.entries {
                        let n = uf.add();
                        if let Some((harness, sheet)) = named.filter(|_| from_altium && !e.name.is_empty()) {
                            names.push((n, Strength::Harness, format!("{harness}.{}", e.name), sheet));
                        }
                        points.push((n, harness::entry_point(c, e), false));
                        harness_nodes.push((si, ii, e.name.clone(), n));
                    }
                }
                Kind::Wire { points: pts, .. } => {
                    let n = uf.add();
                    item_nodes.push((si, item.id, n));
                    wires.push((n, pts));
                }
                Kind::Bus { points: pts, .. } => {
                    buses.push((uf.add(), pts));
                }
                Kind::Junction { at } => junctions.push(*at),
                Kind::Component(c) => {
                    for pin in &c.symbol.pins {
                        if pin.part != 0 && pin.part != c.part {
                            continue;
                        }
                        let n = uf.add();
                        let at = c.placement.apply(pin.hot());
                        // A hidden pin with no net to join is not connected to anything.
                        if pin.hidden && pin.power_net().is_none() {
                            pins.push((n, PinRef { designator: c.designator.clone(), pin: pin.number.clone() }));
                            continue;
                        }
                        if let Some(net) = pin.power_net() {
                            // Hidden power pins join their Connect To net, or the net named
                            // after them, as in Altium.
                            let key = if scope == NetScope::StrictHierarchical { (Strength::Power, format!("/{}", fold(net))) } else { (Strength::Power, fold(net)) };
                            let g = group(&mut uf, &mut global, key);
                            uf.join(n, g);
                            names.push((n, Strength::Power, net.to_string(), si));
                        }
                        pins.push((n, PinRef { designator: c.designator.clone(), pin: pin.number.clone() }));
                        points.push((n, at, false));
                    }
                }
                Kind::NetLabel(l) => {
                    let n = uf.add();
                    item_nodes.push((si, item.id, n));
                    names.push((n, Strength::Label, l.text.clone(), si));
                    if let Some(signal) = hz.signal_of.get(&(si, ii)) {
                        harness_nodes.push((si, ii, signal.clone(), n));
                        signals.insert((si, &l.text), signal);
                    }
                    let g = group(&mut uf, &mut global, (Strength::Label, label_key(si, &l.text)));
                    uf.join(n, g);
                    points.push((n, l.at, true));
                    label_nodes.insert(n, item.id);
                }
                Kind::PowerPort(p) => {
                    let n = uf.add();
                    item_nodes.push((si, item.id, n));
                    names.push((n, Strength::Power, p.net.clone(), si));
                    let g = group(&mut uf, &mut global, (Strength::Power, power_key(si, &p.net)));
                    uf.join(n, g);
                    points.push((n, p.at, false));
                }
                Kind::Port(p) => {
                    let n = uf.add();
                    port_nodes.push((si, item.id, n));
                    names.push((n, Strength::Port, p.name.clone(), si));
                    if global_ports || p.io == coppercraft_model::sch::PortIo::OffSheet {
                        let g = group(&mut uf, &mut global, (Strength::Port, fold(&p.name)));
                        uf.join(n, g);
                        for i in 0..if bus_range(&p.name).is_some() { expand(&p.name).len() } else { 0 } {
                            bus_nets.join(&mut uf, &mut global, (Strength::Port, format!("{}/{i}", fold(&p.name))), member(n, i));
                        }
                    }
                    let ends = port_ends(p);
                    points.extend(ends.iter().map(|e| (n, *e, false)));
                    sheet_ports.push((n, p.name.clone(), ends.to_vec()));
                }
                Kind::SheetSymbol(ss) => {
                    let child = child_sheet(project, ss).filter(|&c| c != si);
                    symbol_notes.push((si, ss.name.clone(), child));
                    let repeat = design.repeats.get(&(si, ii)).copied();
                    for (k, e) in ss.entries.iter().enumerate() {
                        if let (Some(r), Some(c), Some(port)) = (repeat, child, channels::repeat_port(&e.name)) {
                            fans.push((si, c, port.to_string(), fan_bus(sheet, entry_point(ss, e), port), r));
                            continue;
                        }
                        let n = uf.add();
                        names.push((n, Strength::Entry, e.name.clone(), si));
                        entry_nodes.push(((si, item.id, k), n));
                        let at = entry_point(ss, e);
                        points.push((n, at, false));
                        if let Some(c) = child {
                            sheet_entries.push((n, c, e.name.clone(), vec![at]));
                        }
                    }
                }
                Kind::ParameterSet(p) => {
                    let n = uf.add();
                    points.push((n, p.at, true));
                    psets.push((n, p.params.clone()));
                    pset_items.push((si, item.id, n));
                    if directives::sets_a_blanket(sheet, p.at) {
                        on_blanket.insert(n);
                    }
                }
                _ => {}
            }
        }
        // A net label and a power port of the same name are one net, as in Altium: on one sheet,
        // or on any sheets when net labels are global.
        let own_power: HashSet<String> = sheet.items.iter().filter_map(|i| if let Kind::PowerPort(p) = &i.kind { Some(fold(&p.net)) } else { None }).collect();
        let powers = if local_labels { &own_power } else { &every_power };
        for i in &sheet.items {
            if let Kind::NetLabel(l) = &i.kind
                && powers.contains(&fold(&l.text))
            {
                let a = group(&mut uf, &mut global, (Strength::Label, label_key(si, &l.text)));
                let b = group(&mut uf, &mut global, (Strength::Power, power_key(si, &l.text)));
                uf.join(a, b);
            }
        }
        let joints::Joints { contacts, names_net, corner_on_side: sides, wires: is_wire } = joints::on_sheet(sheet, &wires, &points, &junctions, |a, b, at| {
            uf.join(a, b);
            touches.push(ties::Touch { sheet: si, at, a, b });
        });
        corner_on_side.extend(sides.into_iter().map(|(at, n, m)| (si, at, n, m)));
        wire_nodes.extend(is_wire);
        // Buses join the same way, apart from wires.
        let buses_at = Lines::new(buses.iter().copied());
        for (n, e) in joints::ends(&buses) {
            buses_at.joined(e, Some(n)).into_iter().for_each(|m| uf.join(n, m));
        }
        // Harness entries: whether each is on a bus, and what that is called.
        for (_, ii, entry, n) in harness_nodes.iter().filter(|h| h.0 == si) {
            let Some(&(_, at, false)) = points.iter().find(|p| p.0 == *n) else { continue };
            let here = buses_at.joined(at, None).first().map(|b| uf.find(*b));
            let drawn = match here {
                Some(bus) => {
                    let mut on = |n: usize| points.iter().any(|p| p.0 == n && buses_at.joined(p.1, None).first().is_some_and(|b| uf.find(*b) == bus));
                    let ranges = names.iter().filter(|x| x.3 == si && bus_range(&x.2).is_some());
                    harness_bus::Drawn::Bus(ranges.filter(|x| on(x.0)).map(|x| x.2.clone()).collect())
                }
                None if contacts.touching(*n, at, false).is_empty() => continue,
                None => harness_bus::Drawn::Wire,
            };
            harness_ends.insert(*n, harness_bus::End { sheet: si, connector: sheet.items[*ii].id, at, entry: entry.clone(), drawn });
        }
        // Directives on a bus: every range name on the same bus says which nets it holds.
        let bus_at = |p: Point| buses_at.joined(p, None).first().copied();
        let sets: Vec<(usize, usize)> = points.iter().filter(|(n, _, note)| *note && !label_nodes.contains_key(n) && !on_blanket.contains(n)).filter_map(|&(n, p, _)| Some((n, uf.find(bus_at(p)?)))).collect();
        bus_sets.extend(sets.iter().map(|s| (s.0, BTreeSet::new())));
        for (n, strength, name, _) in names.iter().filter(|x| !sets.is_empty() && x.3 == si && bus_range(&x.2).is_some()) {
            let on: Vec<usize> = points.iter().filter(|p| p.0 == *n).filter_map(|p| bus_at(p.1)).map(|b| uf.find(b)).collect();
            for (set, _) in sets.iter().filter(|s| on.contains(&s.1)) {
                bus_sets.entry(*set).or_default().extend(expand(name).iter().enumerate().map(|(i, m)| if *strength == Strength::Label { (Strength::Label, label_key(si, m)) } else { member(*n, i) }));
            }
        }
        for (n, _, name, _) in names.iter().filter(|x| naming.numbers && x.3 == si && bus_range(&x.2).is_some()) {
            if points.iter().any(|p| p.0 == *n && bus_at(p.1).is_some()) {
                naming.whole.extend(expand(name).iter().map(|m| (si, fold(m))));
            }
        }
        let harnessed = harness_nodes.iter().filter(|h| h.0 == si).map(|h| h.3).collect();
        let opens = sheet_entries.iter().map(|e| (e.0, project.sheets[e.1].name.as_str())).collect();
        let bus_ends::Joined { joins: joined, notes, differs, ends } = bus_ends::on_sheet(sheet, by_place, &opens, &names[own_names..], &points, [&buses_at, &contacts.wires], &harnessed, &mut uf);
        altium_differs.extend(differs);
        matched.extend(joined.iter().map(|j| j.0.0).chain(notes.iter().map(|n| n.node)));
        for ((n, i), to) in joined {
            bus_nets.join(&mut uf, &mut global, member(n, i), match to {
                bus_ends::To::Label(m) => (Strength::Label, label_key(si, &m)),
                bus_ends::To::Member(n, i) => member(n, i),
            });
        }
        let shorts = bus_nets.sheet(si, ends, &notes);
        bus_notes.extend(notes.into_iter().chain(shorts).map(|n| (si, n)));
        // A label on bare sheet, or only on another label or a parameter set, names nothing here.
        for &(n, p, _) in &points {
            if let Some(&id) = label_nodes.get(&n) && !names_net[&p] && !buses_at.near(p, None) {
                loose_labels.insert((si, id));
            }
        }
        let on_bus = |pts: &[Point]| pts.iter().any(|p| buses_at.near(*p, None));
        for (n, name, pts) in sheet_ports {
            ports.push((si, name, n, on_bus(&pts)));
        }
        for (n, c, name, pts) in sheet_entries {
            entries.push((si, c, name, n, on_bus(&pts)));
        }
    }

    // Flat bus ports carry matching member nets across sheets even though their labels are local,
    // where no bus on the port says which nets it has.
    if scope == NetScope::Flat {
        let mut bus_members = HashMap::new();
        for (sheet, name, ..) in ports.iter().filter(|p| !matched.contains(&p.2)) {
            let name = fold(name);
            let Some((prefix, first, last, suffix)) = bus_range(&name) else { continue };
            let range = first.min(last)..=first.max(last);
            for item in &project.sheets[*sheet].items {
                let Kind::NetLabel(label) = &item.kind else { continue };
                let text = fold(&label.text);
                let Some(digits) = text.strip_prefix(prefix).and_then(|text| text.strip_suffix(suffix)) else { continue };
                let Ok(index) = digits.parse::<i64>() else { continue };
                if range.contains(&index) && digits == index.to_string() {
                    let local = (Strength::Label, label_key(*sheet, &label.text));
                    let shared = bus_members.entry((name.clone(), index)).or_insert_with(|| local.clone()).clone();
                    bus_nets.join(&mut uf, &mut global, local, shared);
                }
            }
        }
    }

    // Hierarchy: a sheet entry is the port of the same name on the sheet below it. The members
    // of a bus entry join those of the port, each with the nets of the bus drawn on it ([`bus_ends`]).
    for (si, name, child) in &symbol_notes {
        if child.is_none() {
            warnings.push(format!("sheet symbol {name} on {}: no sheet to open (check its file name)", project.sheets[*si].name));
        }
    }
    for (si, child, name, node, on_bus) in &entries {
        let mut found = false;
        for (psi, pname, pnode, port_on_bus) in &ports {
            if psi != child || !same(pname, name) {
                continue;
            }
            found = true;
            uf.join(*node, *pnode);
            if bus_range(name).is_some() {
                if !(*on_bus && *port_on_bus) {
                    warnings.push(format!("bus {name} between {} and {} is not drawn on a bus at both ends, so its nets are not joined there", project.sheets[*si].name, project.sheets[*child].name));
                }
                for i in 0..expand(name).len() {
                    bus_nets.join(&mut uf, &mut global, member(*node, i), member(*pnode, i));
                }
            }
        }
        if !found {
            warnings.push(format!("sheet entry {name} on {} has no port {name} on sheet {}", project.sheets[*si].name, project.sheets[*child].name));
        }
    }

    // A Repeat entry gives each channel's port the matching member of the bus it is wired to.
    for (si, child, name, bus, ch) in &fans {
        let (parent, below) = (&project.sheets[*si].name, &project.sheets[*child].name);
        let mut on_port = ports.iter().filter(|p| p.0 == *child && same(&p.1, name)).map(|p| p.2).peekable();
        if on_port.peek().is_none() {
            warnings.push(format!("sheet entry Repeat({name}) on {parent} has no port {name} on sheet {below}"));
        }
        let Some(bus) = bus else {
            warnings.push(format!("sheet entry Repeat({name}) on {parent} is not wired to a bus with a range, so its channels are not joined to {parent}; end its wire on a bus labelled {name}[{}..{}]", ch.first, ch.last));
            continue;
        };
        let (_, a, b, _) = bus_range(bus).unwrap_or_default();
        if a.abs_diff(b) < ch.last.abs_diff(ch.first) {
            warnings.push(format!("bus {bus} on {parent} has {} nets but Repeat({name}) needs {}, one for each channel", a.abs_diff(b).saturating_add(1), ch.last - ch.first + 1));
        }
        let Some(member) = fan_member(bus, ch) else { continue };
        let net = group(&mut uf, &mut global, (Strength::Label, label_key(*si, &member)));
        on_port.for_each(|n| uf.join(n, net));
    }

    // Harnesses: an entry joins the same-named entry on every connector of its signal harness.
    let mut shared: HashMap<(usize, String), (usize, &str)> = HashMap::new();
    let mut noted: Vec<(String, NetIssue, usize)> = vec![]; // what is said of the net a node is on
    let mut carried: BTreeMap<(usize, String), Vec<harness_bus::End>> = BTreeMap::new();
    for (si, ii, name, n) in &harness_nodes {
        if let Some(&g) = hz.group_of.get(&(*si, *ii)) {
            if let Some(end) = harness_ends.remove(n) {
                carried.entry((g, fold(name))).or_default().push(end);
            }
            match shared.get(&(g, fold(name))) {
                Some(&(m, first)) => {
                    uf.join(*n, m);
                    let said = spelling::said(first, &[name]);
                    if first != name && !warnings.contains(&said) {
                        noted.push((said.clone(), NetIssue::Spelling, m));
                        warnings.push(said);
                    }
                }
                None => {
                    shared.insert((g, fold(name)), (*n, name));
                }
            }
        }
    }

    for ends in carried.values() {
        let (joined, notes) = harness_bus::join(project, ends);
        for [(sa, a), (sb, b)] in joined {
            for (a, b) in expand(a).iter().zip(&expand(b)) {
                bus_nets.join(&mut uf, &mut global, (Strength::Label, label_key(sa, a)), (Strength::Label, label_key(sb, b)));
            }
        }
        for n in notes {
            places.insert(n.message.clone(), Place { sheet: n.sheet, at: n.at, items: vec![n.connector], names: Default::default() });
            warnings.push(n.message);
        }
    }

    bus_notes.extend(bus_nets.shorts(0));
    let end_items: HashMap<usize, coppercraft_model::Id> = if bus_notes.is_empty() { HashMap::new() } else { port_nodes.iter().map(|p| (p.2, p.1)).chain(entry_nodes.iter().map(|e| (e.1, e.0.1))).collect() };
    for (sheet, n) in bus_notes {
        places.insert(n.message.clone(), Place { sheet, at: n.at, items: end_items.get(&n.node).copied().into_iter().collect(), names: Default::default() });
        warnings.push(n.message);
    }

    if naming.numbers {
        let out: HashSet<(usize, usize)> = harness_nodes.iter().filter(|(si, ii, ..)| hz.group_of.get(&(*si, *ii)).is_some_and(|g| hz.leaving.contains(&(*si, *g)))).map(|h| (h.0, uf.find(h.3))).collect();
        naming.whole.extend(names.iter().filter(|x| out.contains(&(x.3, uf.find(x.0)))).map(|x| (x.3, fold(&x.2))));
    }

    let suffix_of = |si: usize| design.instances.get(si).map_or("", |i| i.net_suffix.as_str());
    // Group pins and names by root.
    type Group<'a> = (BTreeSet<PinRef>, Vec<(Strength, &'a str, usize)>);
    let mut groups: BTreeMap<usize, Group<'_>> = BTreeMap::new();
    let mut ties = None;
    for (n, p) in pins {
        let r = uf.find(n);
        groups.entry(r).or_default().0.insert(p);
    }
    let mut nodes: HashMap<usize, Vec<(usize, &str)>> = HashMap::new(); // the names on each root
    for (n, s, name, si) in &names {
        let r = uf.find(*n);
        nodes.entry(r).or_default().push((*n, name));
        groups.entry(r).or_default().1.push((*s, name, *si));
    }
    // (name, sheet the name came from, pins)
    let mut nets: Vec<(String, usize, Vec<PinRef>, usize)> = vec![];
    let mut about = HashMap::new();
    let mut rightful: HashMap<usize, BTreeSet<(String, usize)>> = HashMap::new(); // by root, each name with its sheet
    for (root, (pins, mut nm)) in groups {
        if pins.is_empty() {
            continue;
        }
        if every {
            rightful.insert(root, nm.iter().map(|x| (x.1.to_string(), x.2)).collect());
        }
        harness::drop_addresses(&mut nm, &signals);
        naming.sort(&mut nm);
        let number = nm.first().and_then(|best| naming.number(project, best, &nm));
        // A name local to one channel carries the channel; one that channels share does not.
        let suffix = nm.iter().take_while(|x| (x.0, x.1) == (nm[0].0, nm[0].1)).map(|x| suffix_of(x.2).to_string()).reduce(|a, b| channels::common(&a, &b)).unwrap_or_default();
        nm.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
        let (name, sheet) = match nm.first() {
            Some(&(best, n, si)) => {
                // A label that just repeats the entry of a harness names the same signal.
                let entry = if best == Strength::Harness { n.split_once('.').map(|(_, e)| e) } else { None };
                // Two different names from labels, power ports or ports are a conflict; a repeated
                // sheet's port has to join nets of other names.
                let others: BTreeMap<String, &str> = nm.iter().rev().filter(|x| x.0 > Strength::Entry && !same(x.1, n) && !entry.is_some_and(|e| x.0 == Strength::Label && same(x.1, e)) && (x.0 != Strength::Port || suffix_of(x.2).is_empty())).map(|x| (fold(x.1), x.1)).collect();
                let mut unplaced = vec![];
                for other in others.into_values() {
                    let of = |name: &str| nodes[&root].iter().filter(|x| same(x.1, name)).map(|x| x.0).collect::<Vec<_>>();
                    let Some((t, wire)) = ties.get_or_insert_with(|| ties::Ties::new(&touches, &wire_nodes)).between(&of(n), &of(other)) else {
                        unplaced.push(other);
                        continue;
                    };
                    let [one, two] = [n, other].map(|x| if x.is_empty() { "a blank name" } else { x });
                    let what = if wire { format!("Wire joins {one} and {two}") } else { format!("{one} and {two} touch") };
                    let said = format!("{what} at {} on {}", at_mm(t.at), project.sheets[t.sheet].name);
                    let items = [t.a, t.b].into_iter().filter_map(|x| Some(item_nodes.iter().chain(&port_nodes).find(|i| i.2 == x)?.1)).collect();
                    places.insert(said.clone(), Place { sheet: t.sheet, at: t.at, items, names: [n, other].map(str::to_string) });
                    noted.push((said.clone(), NetIssue::Names, root));
                    warnings.push(said);
                }
                if !unplaced.is_empty() {
                    warnings.push(format!("net {n} also named {}", unplaced.join(", ")));
                }
                for said in spelling::mixed(&nm) {
                    noted.push((said.clone(), NetIssue::Spelling, root));
                    warnings.push(said);
                }
                // A channel's own name already keeps its nets apart, so it takes no number too.
                (number.filter(|_| suffix.is_empty()).map_or_else(|| channels::net_name(n, &suffix.replace(channels::ROOM, "_")), |number| naming::numbered(n, number)), si)
            }
            None if pins.len() < 2 => continue,
            None => {
                let first = pins.iter().next().unwrap();
                (format!("Net{}_{}", first.designator, first.pin), 0)
            }
        };
        nets.push((name, sheet, pins.into_iter().collect(), root));
    }
    // Sheet-local names can repeat on different sheets (hierarchical scope); the later ones
    // get the sheet name in front so every net name is unique.
    nets.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = vec![];
    let mut root_name: HashMap<usize, String> = HashMap::new();
    for (name, sheet, pins, root) in nets {
        let mut unique = name.clone();
        if seen.contains(&fold(&unique)) {
            let sheet_name = project.sheets.get(sheet).map(|s| s.name.replace(' ', "_")).unwrap_or_default();
            unique = format!("{sheet_name}_{name}");
            let mut k = 2;
            while seen.contains(&fold(&unique)) {
                unique = format!("{sheet_name}_{name}_{k}");
                k += 1;
            }
            // Sheet-local names repeat normally; with global names it means two nets that look like one.
            if !local_labels {
                warnings.push(format!("two separate nets are named {name}: the one on sheet {} is called {unique}. If they are one net, name both the same way (net label, power port or port); if not, rename one", project.sheets.get(sheet).map_or("", |s| s.name.as_str())));
                about.insert(warnings[warnings.len() - 1].clone(), (NetIssue::Duplicate, unique.clone()));
            }
        }
        seen.insert(fold(&unique));
        root_name.insert(root, unique.clone());
        out.push(Net { name: unique, pins });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    joints::split_pins(&out, &mut warnings, &mut about);
    about.extend(noted.into_iter().filter_map(|(w, issue, n)| Some((w, (issue, root_name.get(&uf.find(n))?.clone())))));
    let entries = entry_nodes.into_iter().map(|(key, n)| {
        let root = uf.find(n);
        (key, (root, root_name.get(&root).cloned()))
    }).collect();
    let wire_ids: HashMap<usize, coppercraft_model::Id> = if corner_on_side.is_empty() { HashMap::new() } else { item_nodes.iter().map(|i| (i.2, i.1)).collect() };
    let mut unsure: Vec<Unsure> = corner_on_side.into_iter().filter(|c| uf.find(c.2) != uf.find(c.3)).map(|(sheet, at, a, b)| Unsure { sheet, at, corner: wire_ids[&a], side: wire_ids[&b] }).collect();
    unsure.dedup();
    let port_groups = port_nodes.iter().map(|&(si, id, n)| ((si, id), uf.find(n))).collect();
    let items = item_nodes.into_iter().chain(port_nodes).filter_map(|(si, id, n)| Some(((si, id), root_name.get(&uf.find(n))?.clone()))).collect();
    let mut params: BTreeMap<String, Vec<coppercraft_model::Param>> = BTreeMap::new();
    let mut bus_nets: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (n, labels) in bus_sets {
        if !root_name.contains_key(&uf.find(n)) {
            let nets: BTreeSet<String> = labels.into_iter().filter_map(|l| root_name.get(&uf.find(*global.get(&l)?)).cloned()).collect();
            bus_nets.insert(n, nets.into_iter().collect());
        }
    }
    // A net's own directives come before those of its bus, so they win.
    psets.sort_by_key(|(n, _)| bus_nets.contains_key(n));
    for (n, ps) in psets {
        match root_name.get(&uf.find(n)) {
            Some(name) => params.entry(name.clone()).or_default().extend(ps),
            None if on_blanket.contains(&n) => {}
            None if bus_nets.get(&n).is_some_and(|b| !b.is_empty()) => {
                // A pair by name is two nets, so only `DifferentialPair=True` (by the _P and _N of each net) fits a bus.
                let named = !coppercraft_model::param(&ps, "DifferentialPair").unwrap_or("True").eq_ignore_ascii_case("true");
                let ps: Vec<_> = ps.into_iter().filter(|p| !named || !["DifferentialPair", "Polarity"].iter().any(|x| p.name.eq_ignore_ascii_case(x))).collect();
                bus_nets[&n].iter().for_each(|net| params.entry(net.clone()).or_default().extend(ps.iter().cloned()));
            }
            None => warnings.push(format!("a parameter set ({}) touches no net; put its tip on a wire", ps.iter().map(|p| format!("{}={}", p.name, p.value)).collect::<Vec<_>>().join(", "))),
        }
    }
    let bus_directives = pset_items.iter().filter_map(|(si, id, n)| Some(((*si, *id), bus_nets.get(n)?.clone()))).collect();
    let directives = pset_items.into_iter().filter_map(|(si, id, n)| Some(((si, id), root_name.get(&uf.find(n))?.clone()))).collect();
    if project.sheets.len() > design.instances.iter().map(|i| i.sheet + 1).max().unwrap_or(0) {
        // Each channel says the same of its own copy of the sheet.
        let mut said = HashSet::new();
        warnings.retain(|w| said.insert(w.clone()));
    }
    if every {
        // Altium also calls a signal of a harness by the harness's name and its own.
        for (si, ii, entry, n) in &harness_nodes {
            let (Some(own), Some(names)) = (rightful.get_mut(&uf.find(*n)), hz.group_of.get(&(*si, *ii)).and_then(|g| hz.names.get(g))) else { continue };
            own.extend(names.iter().map(|(name, sheet)| (format!("{name}.{entry}"), *sheet)));
        }
    }
    let rightful = rightful.into_iter().filter_map(|(root, names)| Some((root_name.get(&root)?.clone(), names.into_iter().flat_map(|(name, si)| [Some(channels::net_name(&name, suffix_of(si))), design.instances[si].altium_net_name(&name), Some(name)]).flatten().collect()))).collect();
    let netlist = Netlist { nets: out, warnings, about, items, loose_labels, port_groups, entries, params, directives, bus_directives, drawn: design.instances.iter().map(|i| i.sheet).collect(), first_channel: joints::first_channels(design), drawn_names: design.drawn_names(), places, unsure, altium_differs };
    (netlist, rightful)
}
