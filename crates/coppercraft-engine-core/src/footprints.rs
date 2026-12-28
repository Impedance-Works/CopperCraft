//! What the session knows of footprints on their own and of the footprint chosen for a placed
//! component: loading and saving the project's library needs them. The commands that use them
//! are in coppercraft-engine (`footprint.*`, `sch.component.footprint`).

use crate::Session;
use coppercraft_model::{pcb, sch};
use coppercraft_parts::{Part, cclib};
use std::path::{Path, PathBuf};

pub const PREFIX: &str = "footprint:";

/// The id an open footprint, or one chosen for a placed component, goes by.
pub fn id_of(name: &str) -> String {
    format!("{PREFIX}{name}")
}

/// Is `id` a footprint on its own, not a part?
pub fn is_footprint(id: &str) -> bool {
    bare(id).len() != id.len()
}

/// A footprint's name, given that or its id.
pub fn bare(id: &str) -> &str {
    match id.get(..PREFIX.len()) {
        Some(p) if p.eq_ignore_ascii_case(PREFIX) => &id[PREFIX.len()..],
        _ => id,
    }
}

/// A footprint of a loaded library that no part names, as a stand-in part with no symbol.
#[derive(Debug, Clone)]
pub struct Alone {
    /// "Project", or the library's name in the project.
    pub library: String,
    /// None in a project with no folder yet.
    pub file: Option<PathBuf>,
    pub part: Part,
}

impl Alone {
    pub fn new(library: &str, file: Option<PathBuf>, footprint: pcb::Footprint) -> Alone {
        Alone { library: library.into(), file, part: stand_in(footprint) }
    }
}

pub fn stand_in(footprint: pcb::Footprint) -> Part {
    Part { id: id_of(&footprint.name), footprint, ..Default::default() }
}

pub fn same_file(a: &Path, b: &Path) -> bool {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    real(a) == real(b)
}

impl Session {
    /// The library part with this id, or for `footprint:NAME` a part holding that footprint: a
    /// stand-in, or once parts link to it one of them. The project's own library comes first.
    pub fn footprint_source(&self, id: &str) -> Option<&Part> {
        self.library.get(id).or_else(|| {
            let name = is_footprint(id).then(|| bare(id))?;
            let named = |p: &&Part| p.footprint.name.eq_ignore_ascii_case(name);
            let alone = |own: bool| self.footprints.iter().filter(move |f| (f.library == "Project") == own).map(|f| &f.part).find(named);
            alone(true).or_else(|| self.library.parts.iter().rev().filter(|p| self.project_parts.contains(&p.id)).find(named)).or_else(|| alone(false)).or_else(|| self.library.parts.iter().rev().find(named))
        })
    }

    /// Read again which footprints of the project's own library no part names, if `path` is that library.
    pub fn set_project_footprints(&mut self, path: &Path) {
        if self.project_lib_path().is_none_or(|own| !same_file(&own, path)) { return }
        self.footprints.retain(|f| f.library != "Project");
        self.footprints.extend(cclib::read(path).unwrap_or_default().footprints.into_iter().map(|f| Alone::new("Project", Some(path.to_path_buf()), f)));
    }

    /// The footprints placed components were given on their own, not from a part.
    pub fn chosen_footprints(&self) -> Vec<pcb::Footprint> {
        let mut out: Vec<pcb::Footprint> = vec![];
        for (_, c) in self.project.sch_components() {
            if let Some(p) = chosen_id(c).filter(|id| is_footprint(id)).and_then(|id| self.footprint_source(id))
                && !out.iter().any(|f| f.name.eq_ignore_ascii_case(&p.footprint.name))
            {
                out.push(self.for_own_library(p.clone()).footprint);
            }
        }
        out
    }
}

/// The hidden component parameter naming the library part whose footprint was chosen for it.
pub const CHOICE: &str = "_Footprint";
/// The footprint name the choice gave, so it lapses when the sheet names another one.
pub const CHOICE_NAME: &str = "_FootprintName";

/// The id of the library part a placed component's footprint was chosen from, while the choice
/// still stands: naming another footprint on the sheet, or back-annotating one, replaces it.
pub fn chosen_id(c: &sch::Component) -> Option<&str> {
    let name = coppercraft_model::param(&c.params, CHOICE_NAME)?;
    c.footprints.first().filter(|f| *f == name)?;
    coppercraft_model::param(&c.params, CHOICE)
}

/// Whether a pin's `path` names a folder of libraries rather than one .cclib file.
pub fn is_folder(path: &str) -> bool {
    Path::new(path).extension().is_none_or(|e| e != coppercraft_parts::cclib::EXT)
}

/// Whether a git library's `name` can be the folder of its checkout in the shared cache.
pub fn usable_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// Whether a git library's `path` stays inside its repository.
pub fn usable_path(path: &str) -> bool {
    let p = Path::new(path);
    !path.is_empty() && !path.contains(['\\', ':']) && !path.chars().any(char::is_control) && !p.is_absolute() && !p.components().any(|c| matches!(c, std::path::Component::ParentDir))
}

impl Session {
    /// Whether any sheet or board came from an Altium file, so export.altium should be given that
    /// original as `source`. An import from before revisions were recorded (`imported` 0) is
    /// known by its objects' origins.
    pub fn came_from_altium(&self) -> bool {
        let altium = |o: &Option<coppercraft_model::Origin>| o.as_ref().is_some_and(coppercraft_model::Origin::is_altium);
        self.project.sheets_from_altium()
            || self.project.boards.iter().any(|b| b.imported > 0 || b.items.iter().any(|i| altium(&i.origin)) || b.components.iter().any(|c| altium(&c.origin)))
    }

    /// Whether any sheet or board came from a KiCad file.
    pub fn came_from_kicad(&self) -> bool {
        let p = &self.project;
        let sheets = p.sheets.iter().flat_map(|s| s.items.iter()).map(|i| &i.origin);
        let boards = p.boards.iter().flat_map(|b| b.items.iter().map(|i| &i.origin).chain(b.components.iter().map(|c| &c.origin)));
        sheets.chain(boards).flatten().any(coppercraft_model::Origin::is_kicad)
    }
}
