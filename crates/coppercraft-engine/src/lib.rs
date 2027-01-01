//! The session the GUI, the CLI and agents (MCP) all drive, with every command. Everything that
//! changes a design is a command: an id, JSON params checked against the command's own types, and
//! a JSON result. The session itself, its history and the command type are coppercraft-engine-core
//! (re-exported here), which command crates are written against; this crate holds the commands and
//! lists them all.

#[macro_use]
extern crate coppercraft_engine_core;
pub use coppercraft_engine_core::*;

use coppercraft_model::Project;

pub mod altium_exports;
mod altium_heads;
pub mod altium_kept;
pub mod altium_merge;
mod altium_names;
mod altium_net;
mod altium_order;
mod altium_rest;
mod altium_saved;
mod altium_twins;
mod altium_whole;
pub mod autosave;
pub mod commands;
pub mod line_up;
pub mod params;
pub mod reshape;
pub mod pcb_snap;
pub mod sch_snap;
pub mod stackups;
#[cfg(test)]
mod session_tests;
mod trash;

const HOOKS: Hooks = Hooks { restore_joined_pads: commands::restore_joined_pads, after_edit: commands::classes::after_edit, join_tracks: commands::routeclean::join::after_edit, stamp: commands::frame_stamp, trash: trash::to_trash };

/// A session on a new, empty project, with every command.
pub fn session() -> Session {
    session_with(Project::new("Untitled"))
}

/// A session on `project`, with every command.
pub fn session_with(project: Project) -> Session {
    Session::with(project, commands::all(), HOOKS)
}
