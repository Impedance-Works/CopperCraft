//! That every popup is the shared one.

#[test]
fn picking_several_folders_uses_the_multi_folder_dialog() {
    let _ = super::take_log();
    let picked = super::FileDialog::new().set_title("Footprint folders").pick_folders().expect("an automated run answers with a folder");
    assert_eq!(picked.len(), 1);
    assert!(super::take_log().iter().any(|line| line.starts_with("folders: Footprint folders")), "it asks for folders, not a single folder");
}

/// Every popup is a [`super::Popup`]: none builds an egui window, a modal, a window of the
/// system or a system message box by hand.
#[test]
fn every_popup_is_the_shared_one() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = vec![];
    let app = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for src in ["src", "../../crates/coppercraft-ui/src"] {
        walk(&app.join(src), &mut files);
    }
    let needles = [["Window", "::new("], ["Modal", "::new("], ["dialog::", "window("], ["Message", "Dialog"], ["show_viewport_", "immediate("], ["show_viewport_", "deferred("]].map(|n| n.concat());
    // The shared popup, its tests and its way out of the main window.
    let allowed = ["shell/dialog/tests.rs", "coppercraft-ui/src/popup.rs", "coppercraft-ui/src/popup/tests.rs", "coppercraft-ui/src/popout.rs"];
    let (mut bare, mut popups) = (vec![], 0);
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        popups += text.matches("Popup {").count();
        if allowed.iter().any(|a| f.ends_with(a)) {
            continue;
        }
        for (i, line) in text.lines().enumerate().filter(|(_, l)| !l.trim_start().starts_with("//")) {
            if needles.iter().any(|n| line.contains(n.as_str())) {
                bare.push(format!("{}:{}: {}", f.display(), i + 1, line.trim()));
            }
        }
    }
    assert!(bare.is_empty(), "popups made by hand (use shell::dialog::Popup): {bare:#?}");
    assert!(popups >= 50, "only {popups} popups found; the walk missed the sources");
}
