//! The kept Altium copies of a project given by its file name alone. A test of its own, as it
//! changes the folder the whole process works in.

use coppercraft_altium_import::kept::{keep, listed};
use coppercraft_model::AltiumLink;
use std::path::Path;

/// `L.ccprj` is in the folder with no name, and its copies are as safe there.
#[test]
fn copies_in_the_working_folder_stay() {
    let root = std::env::temp_dir().join(format!("cc-kept-here-{}", std::process::id()));
    std::fs::create_dir_all(root.join("cc")).unwrap();
    std::env::set_current_dir(root.join("cc")).unwrap();
    let [link, old] = ["Main.SchDoc", "Old.SchDoc"].map(|f| {
        std::fs::write(root.join(f), format!("{f}\0")).unwrap();
        AltiumLink::now(&root.join(f), &[])
    });
    let here = Path::new("");
    assert!(keep(&link, here, None, None, &mut Default::default()).is_empty() && keep(&old, here, None, None, &mut Default::default()).is_empty());
    // Each save adds to what is there.
    assert!(listed(&link, here) && listed(&old, here));
    std::env::set_current_dir(std::env::temp_dir()).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
