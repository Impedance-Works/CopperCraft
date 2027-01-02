//! What an agent may do with each command, and under which setting.

use serde_json::Value;

/// The panel's permission setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Setting {
    /// Read and check only.
    ReadOnly,
    #[default]
    Ask,
    /// Design changes run without asking.
    Allow,
}

impl Setting {
    pub const ALL: [Setting; 3] = [Setting::ReadOnly, Setting::Ask, Setting::Allow];

    pub fn id(self) -> &'static str {
        match self {
            Setting::ReadOnly => "read",
            Setting::Ask => "ask",
            Setting::Allow => "allow",
        }
    }
    /// The setting saved as `id`; anything else is the default.
    pub fn from_id(id: &str) -> Setting {
        Setting::ALL.into_iter().find(|s| s.id() == id).unwrap_or_default()
    }
    pub fn label(self) -> &'static str {
        match self {
            Setting::ReadOnly => "Read and check only",
            Setting::Ask => "Ask before changes",
            Setting::Allow => "Allow changes",
        }
    }
}

/// How far a command reaches, least first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reach {
    /// Looks, checks, selects: nothing in the design changes.
    Read,
    /// Changes the open design, and can be undone.
    Design,
    /// Files, the network, or another project: undo does not take it back.
    Outside,
    /// Never for an agent.
    Never,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Run,
    Ask,
    Refuse(String),
}

/// Commands that change nothing. A command that is neither here nor an edit asks first.
const READS: &[&str] = &[
    "design.check", "design.netlist", "edit.change", "edit.copy", "edit.copy_as_text", "edit.deselect.*", "edit.find_similar", "edit.find_text", "edit.history", "edit.select",
    "edit.select.*", "footprint.list", "inspect.list", "inspect.pins", "library.footprints", "library.generics", "library.import_pins", "library.mpns", "library.search", "library.where_used", "part.footprint.users", "part.get", "part.item.copy", "pcb.board.regions",
    "pcb.component_links", "pcb.drc", "pcb.impedance", "pcb.impedance.suggest", "pcb.jump.component", "pcb.pour.list", "pcb.select.*", "pcb.select_connected", "pcb.stackup.presets", "pcb.stackup.preview", "pcb.table.list",
    "pcb.tools.net_length_report", "pcb.tools.select_net_by_layer", "pcb.tuning.list", "pcb.tuning.suggest", "project.altium_changes", "project.change_orders", "project.navigator", "project.summary", "project.variant.list", "reports.bill_of_materials", "reports.board_information",
    "reports.component_cross_reference", "reports.measure_distance", "reports.measure_selected_objects", "reports.net_connectivity", "reports.net_status_list", "reports.pick_place", "reports.report_duplicate_net_names",
    "reports.report_project_hierarchy", "reports.report_project_statistics", "reports.report_single_pin_nets", "reports.routing_status", "reports.silkscreen_cut", "review.list", "rules.list", "sch.design.sheet_sync.preview", "sch.erc",
    "sch.blanket.nets", "sch.erc.options", "sch.harness.types", "sch.navigator.net", "sch.parameters.table", "sch.select.query", "sch.sheet.frame", "sch.sheet.template.list", "sch.style.check", "sch.tools.component_management", "sch.tools.component_rule_check", "sch.tools.find_component",
    "sch.tools.footprint_manager", "sch.tools.footprint_manager.candidates", "sch.tools.generate_footprint_report", "vcs.diff", "vcs.log", "vcs.releases", "vcs.status",
];

/// Commands that write or read files, use the network, or swap the project, whatever their
/// `edits` flag says. `edit.undo` and `edit.redo` are here for steps the agent did not make.
const OUTSIDE: &[&str] = &[
    "edit.redo", "edit.undo", "export.*", "footprint.delete", "footprint.save", "library.add", "library.commit", "library.contribute", "library.contribute.check", "library.create_part", "library.export.altium", "library.generate.standard", "library.import.*", "library.remove", "library.unverify", "library.update",
    "library.update_from", "outjob.*", "part.create", "part.save", "part.search.supplier", "part.supplier.*", "pcb.drc.report",
    "preferences.*", "project.add_existing_to_project", "project.add_template", "project.compare_kicad", "project.find_altium", "project.import_altium", "project.import_kicad", "project.logo", "project.new", "project.open", "project.recover", "project.save",
    "project.save_as", "project.save_copy", "project.save_kicad", "reports.export_csv", "reports.export_xlsx", "reports.fab_files", "reports.test_point_report", "rules.export", "rules.import", "rules.replace",
    "sch.design.generate_netlist", "sch.design.make_schematic_library", "sch.design.update_schematics_in_sheet", "sch.place.add_sheet_from_file",
    "sch.place.device_sheet_symbol", "sch.place.drawing_tools.graphic", "template.outjob.custom", "vcs.commit", "vcs.discard", "vcs.init", "vcs.open", "vcs.pull", "vcs.push", "vcs.release",
    "vcs.remote.set", "vcs.tag",
];

fn listed(list: &[&str], id: &str) -> bool {
    list.iter().any(|p| match p.strip_suffix('*') {
        Some(start) => id.starts_with(start),
        None => *p == id,
    })
}

/// Whether [`reach`] names this command itself rather than falling back to asking.
pub fn is_sorted(id: &str, edits: bool) -> bool {
    edits || id == "library.verify" || id.starts_with("review.") || listed(OUTSIDE, id) != listed(READS, id)
}

/// Whether a value names the `Verified` mark, as a key or as a parameter's name.
fn touches_verified(v: &Value) -> bool {
    let is = |s: &str| s.trim().eq_ignore_ascii_case("verified");
    match v {
        Value::String(s) => is(s),
        Value::Array(a) => a.iter().any(touches_verified),
        Value::Object(o) => o.iter().any(|(k, v)| is(k) || touches_verified(v)),
        _ => false,
    }
}

/// Whether an editing command is given a file, folder or address to work with, or a file to delete.
fn names_a_file(params: &Value) -> bool {
    !matches!(params["delete_file"], Value::Null | Value::Bool(false)) || ["path", "file", "folder", "url", "out"].iter().any(|k| params[k].is_string()) || params["from"].as_str().is_some_and(|f| f.to_ascii_lowercase().ends_with(".kicad_mod"))
}

/// How far command `id` with these params reaches. `edits`: the command's own flag.
pub fn reach(id: &str, edits: bool, params: &Value) -> Reach {
    let outside = listed(OUTSIDE, id);
    if id == "library.verify" || ((edits || outside) && touches_verified(params)) {
        Reach::Never
    } else if outside || (edits && names_a_file(params)) {
        Reach::Outside
    } else if edits || (id.starts_with("review.") && !listed(READS, id)) {
        // A review comment only adds lines beside the project: like an edit, it follows the setting.
        Reach::Design
    } else if listed(READS, id) {
        Reach::Read
    } else {
        Reach::Outside
    }
}

/// What happens to a command of this reach under the setting.
pub fn verdict(reach: Reach, setting: Setting) -> Verdict {
    match (reach, setting) {
        (Reach::Read, _) | (Reach::Design, Setting::Allow) => Verdict::Run,
        (Reach::Never, _) => Verdict::Refuse(
            "only a person can mark a part verified, after checking it against the manufacturer's datasheet. Leave it unverified, and tell the user what you compared and what still needs checking".into(),
        ),
        (_, Setting::ReadOnly) => Verdict::Refuse(
            "the user has set the Agents panel to `Read and check only`, so nothing was changed. Say what you would change; the user can switch the setting to `Ask before changes`".into(),
        ),
        _ => Verdict::Ask,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_run_edits_follow_the_setting_and_files_always_ask() {
        let table = [
            ("pcb.drc", false, [Verdict::Run, Verdict::Run, Verdict::Run]),
            ("pcb.route", true, [Verdict::Refuse(String::new()), Verdict::Ask, Verdict::Run]),
            ("project.save", false, [Verdict::Refuse(String::new()), Verdict::Ask, Verdict::Ask]),
            ("export.gerbers", false, [Verdict::Refuse(String::new()), Verdict::Ask, Verdict::Ask]),
            ("library.add", true, [Verdict::Refuse(String::new()), Verdict::Ask, Verdict::Ask]),
            ("some.new.command", false, [Verdict::Refuse(String::new()), Verdict::Ask, Verdict::Ask]),
        ];
        for (id, edits, want) in table {
            for (setting, want) in Setting::ALL.into_iter().zip(want) {
                let got = verdict(reach(id, edits, &json!({})), setting);
                assert_eq!(std::mem::discriminant(&got), std::mem::discriminant(&want), "{id} under {setting:?}: {got:?}");
            }
        }
    }

    #[test]
    fn no_setting_lets_an_agent_mark_a_part_verified() {
        for (id, edits, params) in [
            ("library.verify", true, json!({"part": "X"})),
            ("library.create_part", false, json!({"id": "X", "verified": {"by": "me"}})),
            ("sch.component.set", true, json!({"params": [{"name": " Verified ", "value": "yes"}]})),
        ] {
            assert!(matches!(verdict(reach(id, edits, &params), Setting::Allow), Verdict::Refuse(_)), "{id}");
        }
        assert_eq!(reach("library.search", false, &json!({"trust": "verified"})), Reach::Read);
    }

    #[test]
    fn an_edit_given_a_path_is_a_file_command() {
        assert_eq!(reach("part.open", true, &json!({"part": "RES-0603"})), Reach::Design);
        assert_eq!(reach("part.open", true, &json!({"part": "X", "path": "/tmp/x.cclib"})), Reach::Outside);
        assert_eq!(reach("part.footprint.use", true, &json!({"from": "RES-0805"})), Reach::Design);
        assert_eq!(reach("part.footprint.use", true, &json!({"from": "/x/a.kicad_mod"})), Reach::Outside);
        for (delete, want) in [(json!(false), Reach::Design), (json!(true), Reach::Outside), (json!("/x/A.ccsch"), Reach::Outside)] {
            assert_eq!(reach("sch.sheet.remove", true, &json!({"sheet": 0, "delete_file": delete})), want);
        }
    }

    #[test]
    fn a_shared_library_is_never_contacted_unasked() {
        let params = json!({"parts": ["X"], "library": "team"});
        for s in [Setting::Ask, Setting::Allow] {
            assert_eq!(verdict(reach("library.contribute", false, &params), s), Verdict::Ask);
            assert_eq!(verdict(reach("library.contribute.check", false, &params), s), Verdict::Ask);
        }
    }

    #[test]
    fn the_setting_survives_saving() {
        for s in Setting::ALL {
            assert_eq!(Setting::from_id(s.id()), s);
        }
        assert_eq!(Setting::from_id("bypass"), Setting::Ask);
    }
}
