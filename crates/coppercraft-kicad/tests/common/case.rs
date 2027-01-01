//! The small project, imported and ready to be edited and saved.
#![allow(dead_code)]

use super::common::{TempDir, temp_dir};
use super::small::{self, uid};
use coppercraft_kicad::project::{Fingerprints, import_project};
use coppercraft_model::Project;
use coppercraft_model::pcb::{Board, Component, Item};
use std::path::PathBuf;

pub struct Case {
    pub dir: TempDir,
    pub from: PathBuf,
    pub p: Project,
    /// The files as the import read them.
    pub read: Fingerprints,
}

impl Case {
    pub fn new() -> Case {
        let dir = temp_dir("edit");
        let from = small::project(&dir);
        let i = import_project(&from).unwrap();
        Case { dir, from, p: i.project, read: i.read }
    }

    pub fn board(&mut self) -> &mut Board {
        &mut self.p.boards[0]
    }

    pub fn item(&mut self, n: u32) -> &mut Item {
        self.board().items.iter_mut().find(|i| i.origin.as_ref().is_some_and(|o| o.stream == uid(n))).unwrap()
    }

    pub fn part(&mut self, n: u32) -> &mut Component {
        self.board().components.iter_mut().find(|c| c.origin.as_ref().is_some_and(|o| o.stream == uid(n))).unwrap()
    }

    /// The case with this text for its board.
    pub fn of(board: &str) -> Case {
        let mut c = Case::new();
        std::fs::write(c.from.with_extension("kicad_pcb"), board).unwrap();
        let i = import_project(&c.from).unwrap();
        (c.p, c.read) = (i.project, i.read);
        c
    }

    /// The case with `with` in its board in the place of `what`.
    pub fn with(what: &str, with: &str) -> Case {
        assert!(small::board().contains(what), "{what}");
        Case::of(&small::board().replacen(what, with, 1))
    }

    /// The item `n` of a part.
    pub fn inner(&mut self, n: u32) -> &mut Item {
        self.board().components.iter_mut().flat_map(|c| c.footprint.items.iter_mut()).find(|i| i.origin.as_ref().is_some_and(|o| o.stream == uid(n))).unwrap()
    }
}
