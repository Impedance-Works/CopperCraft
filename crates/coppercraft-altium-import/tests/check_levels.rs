//! The check levels and the connection matrix of a real project come back in a new project file.
//! Prints counts only.

use coppercraft_altium_import::{import, writeback::render_new};

/// The `TypeN=` and `LN=` lines of the two sections, in order.
fn lines(text: &str) -> Vec<String> {
    let mut on = false;
    let mut out = vec![];
    for l in text.lines().map(str::trim) {
        if l.starts_with('[') {
            on = ["[Electrical Rules Check]", "[ERC Connection Matrix]"].contains(&l);
        } else if on && (l.starts_with("Type") || l.starts_with('L')) {
            out.push(l.to_string());
        }
    }
    out
}

#[test]
fn corpus_check_levels_come_back_in_a_new_project_file() {
    let projects: Vec<_> = coppercraft_altium::corpus_files(&["PrjPcb"]);
    if projects.is_empty() {
        coppercraft_skips::skip("corpus_check_levels_come_back_in_a_new_project_file", "COPPERCRAFT_CORPUS");
        return;
    }
    for (k, path) in projects.iter().enumerate() {
        let was = lines(&String::from_utf8_lossy(&std::fs::read(path).unwrap()));
        let (files, _) = render_new(&import(path).unwrap().project).unwrap();
        let now = lines(&String::from_utf8_lossy(&files[0].1));
        let lost = was.iter().filter(|l| !now.contains(l)).count();
        println!("project {k}: {} lines, {} written, {lost} lost or changed", was.len(), now.len());
        assert_eq!(lost, 0, "project {k}");
    }
}
