//! The KiCad project a project was imported from, remembered in its `.ccprj`. The hashes are those
//! of [`crate::altium_link::fingerprint`], the function the KiCad save compares with.

use crate::Id;
use crate::altium_link::{Differs, full, hash, local, read, real, shared};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The raw text of KiCad objects that a save took out of its files, by file from the project's
/// folder and then by uuid. Kept in memory only: undo can put them back as they were.
pub type KicadRemoved = BTreeMap<String, BTreeMap<String, String>>;

/// Where the originals are, and what they held at the import: saving back into them compares their
/// fingerprints, so a file that has changed since must not be written over.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KicadLink {
    /// The project file that was imported. In the `.ccprj` it is relative to the project's folder,
    /// with `/` between folders, and only its name when it is outside that folder: see [`KicadLink::shared_from`].
    pub path: PathBuf,
    /// Those files are not in the project's folder, so `path` is a name and does not say where.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub elsewhere: bool,
    /// The fingerprint of each file of the KiCad project that was read, by its path from the project's
    /// folder (its full path when outside), in the form the KiCad save takes.
    pub files: BTreeMap<String, String>,
    /// The fingerprint of the settings file beside it (see the KiCad save), when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<String>,
    /// The id of the board that was imported from those files, so that a board which replaced it
    /// is not written over the originals. Missing in projects saved before it was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<Id>,
    /// A save from here wrote those files last, so what they have and the design has not was taken out here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub written: bool,
}

impl KicadLink {
    /// A link to `source` and the fingerprints of the files it was read with.
    pub fn now(source: &Path, files: BTreeMap<String, String>) -> KicadLink {
        KicadLink { path: real(source), files, ..Default::default() }
    }

    /// Whether the project file is there.
    pub fn there(&self) -> bool {
        self.path.exists()
    }

    /// The same files, now at `source`.
    pub fn moved_to(&self, source: &Path) -> KicadLink {
        KicadLink { path: real(source), elsewhere: false, ..self.clone() }
    }

    /// How the files of the KiCad project at `source` differ from what was imported, by path from its
    /// folder.
    pub fn differs(&self, source: &Path) -> Differs {
        let dir = if source.is_dir() { source } else { source.parent().unwrap_or(Path::new("")) };
        let mut out = Differs::default();
        for (file, was) in &self.files {
            let path = if full(file) { PathBuf::from(file) } else { dir.join(file) };
            match hash(&path) {
                None => out.missing.push(file.clone()),
                Some(now) if now != *was => out.changed.push(file.clone()),
                Some(_) => {}
            }
        }
        out
    }

    /// As the `.ccprj` in `dir` holds it: its path relative to that folder, when inside, and every
    /// file's fingerprint as it was read.
    pub fn shared_from(&self, dir: &Path) -> KicadLink {
        let (path, elsewhere) = shared(&self.path, self.elsewhere, dir);
        KicadLink { path, elsewhere, ..self.clone() }
    }

    /// As an autosave in `dir` holds it, which stays on this computer.
    pub(crate) fn local_from(&self, dir: &Path) -> KicadLink {
        KicadLink { path: local(&self.path, self.elsewhere, dir), ..self.clone() }
    }

    /// The link a `.ccprj` in `dir` holds, with its path in full. A full path of another system is
    /// no place here: of that one only the name counts.
    pub(crate) fn read_in(self, dir: &Path) -> KicadLink {
        let (path, foreign) = read(&self.path, dir);
        KicadLink { path, elsewhere: self.elsewhere || foreign, ..self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Project;
    use crate::altium_link::fingerprint;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cc-kicad-link-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fingerprints(dir: &Path, files: &[&str]) -> BTreeMap<String, String> {
        files.iter().map(|f| (f.to_string(), fingerprint(&std::fs::read(dir.join(f)).unwrap()))).collect()
    }

    #[test]
    fn the_link_round_trips_through_the_project_file() {
        let dir = scratch("round");
        let kicad = dir.join("kicad");
        std::fs::create_dir_all(kicad.join("sub")).unwrap();
        let files = ["Demo.kicad_pro", "Demo.kicad_pcb", "sub/sheet.kicad_sch"];
        for f in files {
            std::fs::write(kicad.join(f), format!("contents of {f}\n")).unwrap();
        }
        let pro = kicad.join("Demo.kicad_pro");
        let read = fingerprints(&kicad, &files);
        let mut p = Project::new("Demo");
        p.kicad = Some(KicadLink::now(&pro, read.clone()));
        let header = crate::file::save(&p, &dir).unwrap();
        let text = std::fs::read_to_string(&header).unwrap();
        let line = text.lines().next().unwrap();
        assert!(line.contains(r#""kicad":{"path":"kicad/Demo.kicad_pro","files":{"#), "{line}");
        let opened = crate::file::open(&header).unwrap();
        assert_eq!(opened.kicad, p.kicad);
        assert_eq!(opened.kicad.as_ref().unwrap().files, read);
        let before = std::fs::read(&header).unwrap();
        crate::file::save(&opened, &header).unwrap();
        assert_eq!(std::fs::read(&header).unwrap(), before, "saving twice gives the same bytes");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_link_outside_the_project_folder_keeps_only_its_name() {
        let dir = scratch("outside");
        let other = dir.join("elsewhere");
        std::fs::create_dir_all(&other).unwrap();
        let pro = other.join("Demo.kicad_pro");
        std::fs::create_dir_all(dir.join("ours")).unwrap();
        let link = KicadLink::now(&pro, BTreeMap::new());
        let shared = link.shared_from(&dir.join("ours"));
        assert_eq!((shared.path, shared.elsewhere), (PathBuf::from("Demo.kicad_pro"), true));
        let inside = dir.join("kicad/Demo.kicad_pro");
        std::fs::create_dir_all(inside.parent().unwrap()).unwrap();
        let link = KicadLink::now(&inside, BTreeMap::new());
        let shared = link.shared_from(&dir);
        assert_eq!((shared.path, shared.elsewhere), (PathBuf::from("kicad/Demo.kicad_pro"), false));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn outside_files_keep_the_paths_their_fingerprints_resolve_at() {
        let dir = scratch("outside-files");
        let (kicad, shared) = (dir.join("kicad"), dir.join("shared"));
        for d in [&kicad, &shared.join("a"), &shared.join("b")] {
            std::fs::create_dir_all(d).unwrap();
        }
        let pro = kicad.join("Demo.kicad_pro");
        std::fs::write(&pro, "project\n").unwrap();
        let outside = [shared.join("a/sheet.kicad_sch"), shared.join("b/sheet.kicad_sch")];
        for (i, f) in outside.iter().enumerate() {
            std::fs::write(f, format!("sheet {i}\n")).unwrap();
        }
        let mut files = BTreeMap::new();
        for f in std::iter::once(&pro).chain(&outside) {
            files.insert(f.to_string_lossy().into_owned(), fingerprint(&std::fs::read(f).unwrap()));
        }
        let mut p = Project::new("Demo");
        p.kicad = Some(KicadLink::now(&pro, files.clone()));
        let header = crate::file::save(&p, &kicad).unwrap();
        let link = crate::file::open(&header).unwrap().kicad.unwrap();
        assert_eq!(link.files, files, "every fingerprint kept its resolving path");
        assert!(link.differs(&pro).is_empty(), "{:?}", link.differs(&pro));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn changed_missing_and_moved_sources_are_told_apart() {
        let root = scratch("differs");
        let kicad = root.join("kicad");
        std::fs::create_dir_all(kicad.join("sub")).unwrap();
        let files = ["Demo.kicad_pro", "Demo.kicad_pcb", "sub/sheet.kicad_sch"];
        for f in files {
            std::fs::write(kicad.join(f), format!("contents of {f}\n")).unwrap();
        }
        let pro = kicad.join("Demo.kicad_pro");
        let link = KicadLink::now(&pro, fingerprints(&kicad, &files));
        assert!(link.there() && link.differs(&pro).is_empty());

        std::fs::write(kicad.join("Demo.kicad_pcb"), "changed\n").unwrap();
        let d = link.differs(&pro);
        assert_eq!((d.changed, d.missing), (vec!["Demo.kicad_pcb".to_string()], vec![]));

        std::fs::remove_file(kicad.join("sub/sheet.kicad_sch")).unwrap();
        let d = link.differs(&pro);
        assert_eq!((d.changed, d.missing), (vec!["Demo.kicad_pcb".to_string()], vec!["sub/sheet.kicad_sch".to_string()]));

        for f in files {
            std::fs::write(kicad.join(f), format!("contents of {f}\n")).unwrap();
        }
        let moved = root.join("moved");
        std::fs::rename(&kicad, &moved).unwrap();
        let moved_pro = moved.join("Demo.kicad_pro");
        let d = link.differs(&link.path);
        assert!(d.changed.is_empty() && d.missing.len() == files.len(), "{d:?}");
        let now = link.moved_to(&moved_pro);
        assert!(now.there() && now.differs(&moved_pro).is_empty(), "moved is not changed or missing");
        std::fs::write(&moved_pro, "changed\n").unwrap();
        let d = now.differs(&moved_pro);
        assert_eq!((d.changed, d.missing), (vec!["Demo.kicad_pro".to_string()], vec![]));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_project_with_no_link_keeps_its_old_bytes() {
        let dir = scratch("none");
        let p = Project::new("Demo");
        let header = crate::file::save(&p, &dir).unwrap();
        let text = std::fs::read_to_string(&header).unwrap();
        assert_eq!(text.lines().next().unwrap(), r#"{"format":"ccprj 1","name":"Demo","next_id":1}"#);
        assert!(!text.contains(r#""kicad""#), "{text}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
