//! What an imported board calls its nets. A net can have several names on its sheets, and Altium
//! and CopperCraft do not always choose the same one: the board of a net labelled `SCK` on a sheet
//! can say `SPI0.SCK`, for the harness SPI0 on a sheet above. An import keeps the board's choice
//! ([`find`]), so that updating the board renames only what somebody renamed on the sheets.

use crate::spelling::{fold, same};
use crate::{Net, Netlist, channels, variants};
use coppercraft_model::pcb::{Board, Kind};
use coppercraft_model::{NetName, Shared};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Every name the sheets give each net, by the name CopperCraft's rules choose.
pub(crate) type Rightful = HashMap<String, BTreeSet<String>>;

/// Whether the sheets can call `net` `name`: a name they give it, the same one in other capital
/// letters, or for a net without a name that of another of its pins.
fn can_be(rightful: &Rightful, net: &Net, name: &str) -> bool {
    let of_a_pin = |name: &str| net.pins.iter().any(|p| same(&format!("Net{}_{}", p.designator, p.pin), name));
    same(&net.name, name) || rightful.get(&net.name).is_some_and(|all| all.iter().any(|n| same(n, name))) || of_a_pin(&net.name) && of_a_pin(name)
}

/// How many pads of each board share a net of `nets` with our pins, by (our net, board net), by
/// designator and pad number.
pub(crate) fn shared_pads(design: &channels::Design, nets: &[Net], boards: &[Shared<Board>]) -> Vec<BTreeMap<(usize, usize), usize>> {
    let index = variants::Index::new(design);
    let mut pins: HashMap<&str, BTreeMap<&str, usize>> = HashMap::new(); // the net of each pin
    for (k, net) in nets.iter().enumerate() {
        for p in &net.pins {
            pins.entry(&p.designator).or_default().insert(&p.pin, k);
        }
    }
    boards.iter().map(|b| {
        let mut shared: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        for c in &b.components {
            let Some(own) = pins.get(index.name_of(&c.part).unwrap_or(&c.designator)) else { continue };
            let pin_of = c.footprint.pins_of_pads(own.keys().copied());
            for item in &c.footprint.items {
                if let Kind::Pad(p) = &item.kind && let Some(net) = p.net && let Some(ours) = pin_of.get(p.name.as_str()).and_then(|pin| own.get(pin)) {
                    *shared.entry((*ours, net.0 as usize)).or_default() += 1;
                }
            }
        }
        shared
    }).collect()
}

/// The nets that `boards` call by another of their names, from our compiled `netlist`. A net of
/// the sheets and one of a board are the same when neither shares more pins with any other.
fn names_of(netlist: &Netlist, rightful: &Rightful, design: &channels::Design, boards: &[Shared<Board>]) -> Vec<NetName> {
    let shared = shared_pads(design, &netlist.nets, boards);
    let mut found: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (b, shared) in boards.iter().zip(&shared) {
        let (mut most_ours, mut most_theirs) = (HashMap::new(), HashMap::new());
        for (&(ours, theirs), &n) in shared {
            let (a, b) = (most_ours.entry(ours).or_insert(0), most_theirs.entry(theirs).or_insert(0));
            (*a, *b) = (n.max(*a), n.max(*b));
        }
        let mut one: BTreeMap<usize, &str> = BTreeMap::new();
        for (&(ours, theirs), n) in shared {
            let (net, Some(name)) = (&netlist.nets[ours], b.nets.get(theirs).map(|n| n.name.as_str())) else { continue };
            if most_ours[&ours] == *n && most_theirs[&theirs] == *n && can_be(rightful, net, name) && one.get(&ours).is_none_or(|_| net.name == name) {
                one.insert(ours, name);
            }
        }
        for (ours, name) in one {
            found.entry(&netlist.nets[ours].name).or_default().insert(name);
        }
    }
    // Two boards that disagree say nothing.
    found.into_iter().filter(|(ours, names)| names.len() == 1 && !names.contains(ours)).flat_map(|(ours, names)| names.into_iter().map(move |name| NetName { sheets: ours.into(), board: name.into() })).collect()
}

/// The nets that `boards` call by another of their names. A net of the sheets and one of a board
/// are the same when neither shares more pins with any other.
pub fn find(design: &channels::Design, boards: &[Shared<Board>]) -> Vec<NetName> {
    if boards.iter().all(|b| b.nets.is_empty()) || design.project.sheets.is_empty() {
        return vec![];
    }
    let (netlist, rightful) = crate::compile(design, true);
    names_of(&netlist, &rightful, design, boards)
}

/// What an import takes from the sheets and boards: the board's names for the nets it calls
/// otherwise, warnings about nets Altium kept apart, and a note about nets the board cannot tell.
#[derive(Default)]
pub struct Report {
    pub names: Vec<NetName>,
    pub warnings: Vec<String>,
    pub info: Vec<String>,
}

/// What an import needs from the sheets and boards, compiling the netlist once.
pub fn report(design: &channels::Design, boards: &[Shared<Board>]) -> Report {
    if design.project.sheets.is_empty() {
        return Report::default();
    }
    let named = boards.iter().any(|b| !b.nets.is_empty());
    if !named && !crate::port_scope::might(&design.project) {
        return Report::default();
    }
    let (netlist, rightful) = crate::compile(design, true);
    let names = if named { names_of(&netlist, &rightful, design, boards) } else { vec![] };
    let netlist = called(netlist, &rightful, &names);
    Report { names, warnings: netlist.port_scope_warnings(), info: netlist.port_scope_info().into_iter().collect() }
}

/// `netlist` with the names an imported board has for its nets, where they still can have them and
/// no other net is called that.
pub(crate) fn called(netlist: Netlist, rightful: &Rightful, names: &[NetName]) -> Netlist {
    if names.is_empty() {
        return netlist;
    }
    let names: HashMap<&str, &str> = names.iter().map(|n| (n.sheets.as_str(), n.board.as_str())).collect();
    let mut other: HashMap<String, String> = netlist.nets.iter().filter_map(|n| names.get(n.name.as_str()).filter(|b| can_be(rightful, n, b)).map(|b| (n.name.clone(), b.to_string()))).collect();
    loop {
        let mut uses: HashMap<String, usize> = HashMap::new();
        netlist.nets.iter().for_each(|n| *uses.entry(fold(other.get(&n.name).unwrap_or(&n.name))).or_default() += 1);
        let was = other.len();
        other.retain(|_, name| uses[&fold(name)] == 1);
        if other.len() == was {
            return netlist.renamed(&other);
        }
    }
}

impl Netlist {
    /// The netlist with the nets in `other` under their other names there.
    fn renamed(mut self, other: &HashMap<String, String>) -> Netlist {
        let call = |name: &mut String| {
            if let Some(one) = other.get(name) {
                name.clone_from(one);
            }
        };
        self.nets.iter_mut().for_each(|n| call(&mut n.name));
        self.nets.sort_by(|a, b| a.name.cmp(&b.name));
        self.items.values_mut().chain(self.directives.values_mut()).for_each(call);
        self.port_scope.iter_mut().for_each(|(name, ..)| call(name));
        self.port_scope_unknown.iter_mut().for_each(|(name, _)| call(name));
        self.bus_directives.values_mut().flatten().chain(self.entries.values_mut().filter_map(|e| e.1.as_mut())).for_each(call);
        self.about.values_mut().for_each(|a| call(&mut a.1));
        self.params = self.params.into_iter().map(|(mut name, params)| {
            call(&mut name);
            (name, params)
        }).collect();
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PinRef;

    fn net(name: &str, pin: &str) -> Net {
        Net { name: name.into(), pins: vec![PinRef { designator: "R1".into(), pin: pin.into() }] }
    }

    fn names(nets: &[&str], rightful: &[(&str, &[&str])], pairs: &[(&str, &str)]) -> Vec<String> {
        let netlist = Netlist { nets: nets.iter().enumerate().map(|(k, n)| net(n, &k.to_string())).collect(), ..Default::default() };
        let rightful = rightful.iter().map(|(n, all)| (n.to_string(), all.iter().map(|n| n.to_string()).collect())).collect();
        let pairs: Vec<NetName> = pairs.iter().map(|(sheets, board)| NetName { sheets: sheets.to_string(), board: board.to_string() }).collect();
        let mut nets = called(netlist, &rightful, &pairs).nets;
        nets.sort_by(|a, b| a.pins[0].pin.cmp(&b.pins[0].pin));
        nets.into_iter().map(|n| n.name).collect()
    }

    #[test]
    fn a_net_takes_the_boards_name_only_while_the_sheets_give_it_that_name() {
        assert_eq!(names(&["SCK"], &[("SCK", &["SCK", "SPI0.SCK"])], &[("SCK", "SPI0.SCK")]), ["SPI0.SCK"]);
        assert_eq!(names(&["SCK"], &[("SCK", &["SCK"])], &[("SCK", "SPI0.SCK")]), ["SCK"]);
        assert_eq!(names(&["WAKEn"], &[], &[("WAKEn", "WAKEN")]), ["WAKEN"]);
        assert_eq!(names(&["NetR1_0"], &[], &[("NetR1_0", "NetR1_9")]), ["NetR1_0"], "pin 9 is on another net");
    }

    #[test]
    fn two_nets_never_get_one_name() {
        let both: &[(&str, &[&str])] = &[("A", &["A", "B"]), ("B", &["A", "B"])];
        assert_eq!(names(&["A", "B"], both, &[("A", "B")]), ["A", "B"]);
        assert_eq!(names(&["A", "B"], both, &[("A", "B"), ("B", "A")]), ["B", "A"], "a swap");
        // C cannot be called A while A stays, and A stays because its other name is taken.
        assert_eq!(names(&["A", "C", "D"], &[("A", &["D"]), ("C", &["A"])], &[("A", "D"), ("C", "a")]), ["A", "C", "D"]);
    }
}
