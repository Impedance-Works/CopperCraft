//! Preferences fields marked built are drawn by their page's own code. The General page draws the
//! sheet template fields but not the auto-increment steps, so those must stay marked unbuilt and
//! show as coming soon instead of disappearing.

#[test]
fn auto_increment_fields_are_not_marked_built_before_the_general_page_draws_them() {
    let src = include_str!("../ui/panel_fields.txt");
    let (_, rest) = src.split_once("[prefs.schematic.general]").expect("panel_fields.txt lists prefs.schematic.general");
    let (kind, _) = rest.split_once("\n[").unwrap_or((rest, ""));
    let (_, section) = kind.split_once("# Auto-Increment During Placement").expect("the auto-increment section is listed");
    let fields: Vec<&str> = section.lines().map(str::trim).skip_while(|l| l.is_empty()).take_while(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with('[')).collect();
    assert_eq!(
        fields.iter().filter(|l| l.ends_with(" Primary") || l.ends_with(" Secondary")).copied().collect::<Vec<_>>(),
        vec!["- Primary", "- Secondary"],
        "the General page does not draw Primary or Secondary; mark them unbuilt or draw them there"
    );
}
