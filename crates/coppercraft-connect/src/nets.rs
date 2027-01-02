//! The netlist and what a caller asks it.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct PinRef {
    pub designator: String,
    pub pin: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Net {
    pub name: String,
    pub pins: Vec<PinRef>,
}

/// What a warning about one net is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetIssue {
    /// One net with several names.
    Names,
    /// One name with capital letters in different places.
    Spelling,
    /// Two separate nets with one name.
    Duplicate,
    /// One pin on several nets.
    SplitPin,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Netlist {
    pub nets: Vec<Net>,
    pub warnings: Vec<String>,
    /// The warnings that are about one net, by their text: what each is and the net.
    #[serde(skip)]
    pub about: HashMap<String, (NetIssue, String)>,
    /// The net each wire, net label, power port and port is on, by (sheet, item id), for
    /// highlighting a net on the sheets.
    #[serde(skip)]
    pub items: BTreeMap<(usize, coppercraft_model::Id), String>,
    /// Net labels that touch no wire, bus, pin or other connection, by (sheet, item id).
    #[serde(skip)]
    pub loose_labels: std::collections::BTreeSet<(usize, coppercraft_model::Id)>,
    /// Ports in the same compiled connection share a group, even without component pins.
    #[serde(skip)]
    pub port_groups: BTreeMap<(usize, coppercraft_model::Id), usize>,
    /// The same groups for sheet entries, by (sheet, sheet symbol, place in its list of entries),
    /// with the net the entry is on when that has pins.
    #[serde(skip)]
    pub entries: BTreeMap<(usize, coppercraft_model::Id, usize), (usize, Option<String>)>,
    /// Parameters given to nets by parameter set directives, by net name (`ClassName` puts a
    /// net in that PCB net class).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, Vec<coppercraft_model::Param>>,
    /// The net each parameter set directive's tip is on, by (compiled sheet, item id).
    #[serde(skip)]
    pub directives: BTreeMap<(usize, coppercraft_model::Id), String>,
    /// The nets each parameter set directive on a bus applies to: those its range names (D0 to D7 of
    /// `D[0..7]`). None when the bus has no range, or no pins on its nets.
    #[serde(skip)]
    pub bus_directives: BTreeMap<(usize, coppercraft_model::Id), Vec<String>>,
    /// In a project made here, the ports and sheet entries whose bus Altium joins to other nets, in words.
    #[serde(skip)]
    pub altium_differs: BTreeSet<String>,
    /// Imported Altium nets with a power port and a port (or the sheet entry made from it) on one
    /// sheet and that power port on another sheet too, that the board puts on two or more nets:
    /// the net, its sheets and the board nets, for [`Netlist::port_scope_warnings`].
    #[serde(skip)]
    pub port_scope: Vec<(String, Vec<String>, Vec<String>)>,
    /// Such nets no board pad can tell about: the net and its sheets, for [`Netlist::port_scope_info`].
    #[serde(skip)]
    pub port_scope_unknown: Vec<(String, Vec<String>)>,
    /// Whether there was a board to compare with.
    #[serde(skip)]
    pub port_scope_has_board: bool,
    /// The drawn sheet of each compiled one: a sheet used by several channels is compiled once for
    /// each. The first channel keeps the drawn sheet's index, so `items` finds it directly.
    #[serde(skip)]
    pub drawn: Vec<usize>,
    /// The first channel (R1.1) of each repeated drawn part (R1), which [`Netlist::net_of`] also finds.
    #[serde(skip)]
    pub first_channel: BTreeMap<String, String>,
    /// The drawn part (R1) of each channel's part (R1.2).
    #[serde(skip)]
    pub drawn_names: BTreeMap<String, String>,
    /// Where on a sheet a warning is, for the warnings that have a place, by the warning.
    #[serde(skip)]
    pub places: BTreeMap<String, Place>,
    /// Wire corners on the side of a wire of another net. They do not join, but look as if they might.
    #[serde(skip)]
    pub unsure: Vec<Unsure>,
}

/// A point on a compiled sheet and the items there.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub sheet: usize,
    pub at: Point,
    pub items: Vec<coppercraft_model::Id>,
    /// The two names that meet there, both empty where none do.
    pub names: [String; 2],
}

/// A corner of the wire `corner` on the side of the wire `side`, which do not join there.
#[derive(Debug, Clone, PartialEq)]
pub struct Unsure {
    pub sheet: usize,
    pub at: Point,
    pub corner: coppercraft_model::Id,
    pub side: coppercraft_model::Id,
}

impl Netlist {
    pub fn net_of(&self, designator: &str, pin: &str) -> Option<&str> {
        let find = |d: &str| self.nets.iter().find(|n| n.pins.iter().any(|p| p.designator == d && p.pin == pin)).map(|n| n.name.as_str());
        find(designator).or_else(|| find(self.first_channel.get(designator)?))
    }
    /// The nets a drawn object is on: one, or one for each channel of its sheet.
    pub fn nets_at(&self, sheet: usize, id: coppercraft_model::Id) -> impl Iterator<Item = &str> {
        self.drawn.iter().enumerate().filter(move |(_, d)| **d == sheet).filter_map(move |(si, _)| self.items.get(&(si, id)).map(String::as_str))
    }
    pub fn get(&self, name: &str) -> Option<&Net> {
        self.nets.iter().find(|n| n.name == name)
    }
    /// Warnings for imported Altium nets with a power port and a port (or the sheet entry made from
    /// it) on one sheet that the board puts on two or more nets: Altium kept such a net apart while
    /// CopperCraft joins every power port of its name. One for each net, or one summary when there
    /// are more than five.
    pub fn port_scope_warnings(&self) -> Vec<String> {
        let on = |sheets: &[String]| if sheets.len() == 1 { format!("sheet {}", sheets[0]) } else { format!("sheets {}", sheets.join(", ")) };
        let fix = "rename the power port on that sheet, or remove the port";
        if self.port_scope.len() > 5 {
            let (net, sheets, boards) = &self.port_scope[0];
            let names = boards.join(" and ");
            return vec![format!("{} nets have both a power port and a port on one sheet and are on more than one board net, where Altium kept them apart (the first: net {net} on {} is on board nets {names}): {fix}", self.port_scope.len(), on(sheets))];
        }
        self.port_scope.iter().map(|(net, sheets, boards)| format!("net {net} on {} is on board nets {}: Altium kept it apart, so {fix}", on(sheets), boards.join(" and "))).collect()
    }
    /// One note about imported Altium nets with a power port and a port (or the sheet entry made
    /// from it) on one sheet that no board pad can tell whether Altium kept apart, however many
    /// there are.
    pub fn port_scope_info(&self) -> Option<String> {
        let (net, sheets) = self.port_scope_unknown.first()?;
        let on = if sheets.len() == 1 { format!("sheet {}", sheets[0]) } else { format!("sheets {}", sheets.join(", ")) };
        let n = self.port_scope_unknown.len();
        let (it, pins) = if n == 1 { ("it", "its") } else { ("them", "their") };
        let why = if self.port_scope_has_board {
            format!("the board has no netted pad that matches {pins} pins, so it cannot tell whether Altium kept {it} apart")
        } else {
            format!("the import has no board, so it cannot tell whether Altium kept {it} apart")
        };
        Some(match n {
            1 => format!("net {net} on {on} has both a power port and a port, and {why}"),
            _ => format!("{n} nets have both a power port and a port (the first: net {net} on {on}), and {why}"),
        })
    }
}

/// The net each pin is on, for a caller that asks about many pins of one [`Netlist`].
pub struct PinNets<'a> {
    of: HashMap<(&'a str, &'a str), &'a Net>,
    netlist: &'a Netlist,
}

impl<'a> PinNets<'a> {
    pub fn new(netlist: &'a Netlist) -> PinNets<'a> {
        let mut of = HashMap::new();
        for net in &netlist.nets {
            for p in &net.pins {
                of.entry((p.designator.as_str(), p.pin.as_str())).or_insert(net);
            }
        }
        PinNets { of, netlist }
    }
    /// The same net as [`Netlist::net_of`].
    pub fn get(&self, designator: &str, pin: &str) -> Option<&'a Net> {
        let find = |d: &str| self.of.get(&(d, pin)).copied();
        find(designator).or_else(|| find(self.netlist.first_channel.get(designator)?))
    }
}
