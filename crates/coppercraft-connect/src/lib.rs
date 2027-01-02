//! Schematic connectivity: which pins are joined, and what each net is called.
//!
//! Wires join where an end lands on another wire or where a junction sits. Pin ends join a
//! wire at its ends, corners and junctions. Net labels and power ports name the wire they
//! sit on. The project’s NetIdentifierScope controls whether labels, ports and power ports
//! join across sheets. Hidden pins join globally by name. A net takes its name from a net
//! label, then a power port, a port, a sheet entry, or the first pin.

pub mod board_names;
pub mod built;
pub mod bus_ends;
mod bus_shorts;
pub mod channel_names;
pub mod channels;
pub mod directives;
pub mod erc_kinds;
pub mod erc_options;
pub mod harness;
mod harness_bus;
pub mod harness_view;
mod joints;
pub mod kicad;
mod naming;
pub mod spelling;
mod ties;
pub mod top;
pub mod variants;
pub mod xref;

use bus_shorts::{BusNets, member};
use coppercraft_model::Project;
use coppercraft_model::contact::Lines;
use coppercraft_model::geom::{Point, distance_to_segment, to_mm};
use coppercraft_model::sch::{Kind, SheetEntry, SheetSymbol};
use serde::Serialize;
pub use naming::{HIGHER_PARAM, NAMING_PARAMS, NUMBERS_PARAM, POWER_PARAM, is_net_option, naming_option};
use spelling::{fold, same};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub use coppercraft_model::contact::{entry_point, port_ends};

mod nets;
mod scope;
mod build;
mod port_scope;
mod bus_names;
pub use nets::*;
pub use scope::*;
use scope::masked;
pub use build::*;
use build::{Strength, Uf, group};
pub use bus_names::*;

#[cfg(test)]
mod bus_ends_tests;
#[cfg(test)]
mod kicad_tests;
#[cfg(test)]
mod contact_tests;

#[cfg(test)]
mod tests;
