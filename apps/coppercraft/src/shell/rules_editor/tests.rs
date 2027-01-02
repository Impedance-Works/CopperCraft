//! The editor driven as a person does: clicks and keys in, painted text and the board's rules out.

use super::super::popout::fake;
use super::super::{Shell, net_pick};
use super::*;
use coppercraft_model::rules::{ObjectInfo, ObjectKind, applicable};
use egui::{Context, Event, Key, Modifiers, Rect};

/// An object the rule lookup can test, with the net and classes its scopes ask about.
struct Obj {
    net: &'static str,
    classes: Vec<String>,
}

impl Obj {
    fn new(net: &'static str, classes: &[&str]) -> Self {
        Self { net, classes: classes.iter().map(|c| c.to_string()).collect() }
    }
}

impl ObjectInfo for Obj {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Track
    }

    fn net(&self) -> Option<&str> {
        Some(self.net)
    }

    fn net_classes(&self) -> &[String] {
        &self.classes
    }
}

struct Ui {
    ctx: Context,
    shell: Shell,
}

impl Ui {
    /// A board with a USB class whose clearance is wider than the board's, and the editor open on it.
    fn new() -> Self {
        let ctx = fake::context();
        let mut shell = Shell::new(&ctx, None);
        shell.units_mm = true;
        shell.engine("pcb.outline.rect", json!({"a": [0, 0], "b": ["100mm", "80mm"]})).expect("a board");
        shell.session.project.boards[0].classes.push(coppercraft_model::pcb::NetClass { name: "USB".into(), nets: vec![] });
        shell.engine("rules.set", json!({"kind": "Clearance", "name": "Clearance_USB", "scope1": "InNetClass('USB')", "values": {"GAP": "0.2mm"}})).expect("a rule");
        shell.open_rules_editor(0);
        let mut ui = Ui { ctx, shell };
        ui.text();
        ui
    }

    fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Rect)> {
        let shell = &mut self.shell;
        fake::pass(&self.ctx, events, |ui| shell.rules_editor(ui.ctx())).0
    }

    fn text(&mut self) -> Vec<(String, Rect)> {
        self.frame(vec![]);
        self.frame(vec![])
    }

    fn shows(&mut self, what: &str) -> bool {
        self.text().iter().any(|t| t.0 == what)
    }

    /// The place of the first `what` right of `x`.
    fn at(&mut self, what: &str, x: f32) -> Rect {
        let text = self.text();
        text.iter().find(|t| t.0 == what && t.1.left() > x).unwrap_or_else(|| panic!("no `{what}` right of {x} in {text:#?}")).1
    }

    fn click_at(&mut self, p: egui::Pos2) {
        for events in fake::click(p) {
            self.frame(events);
        }
    }

    fn right_click_at(&mut self, p: egui::Pos2) {
        self.frame(vec![Event::PointerMoved(p)]);
        self.frame(vec![fake::button(p, egui::PointerButton::Secondary, true)]);
        self.frame(vec![fake::button(p, egui::PointerButton::Secondary, false)]);
        self.frame(vec![]);
    }

    fn click(&mut self, what: &str) {
        let p = self.at(what, 0.0).center();
        self.click_at(p);
    }

    /// [`Self::click`] in the pane at the right of the tree.
    fn click_right(&mut self, what: &str) {
        let p = self.at(what, PANE).center();
        self.click_at(p);
    }

    /// Put `text` in place of what the box showing `now` holds.
    fn retype(&mut self, now: Rect, text: &str) {
        self.click_at(now.center());
        let all = Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND };
        self.frame(vec![all]);
        self.frame(vec![Event::Text(text.into())]);
    }

    fn key(&mut self, key: Key) {
        self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        self.frame(vec![]);
    }

    fn rule(&self, name: &str) -> Option<&Rule> {
        self.shell.session.project.boards[0].rules.iter().find(|r| r.name() == name)
    }

    fn draft(&self, name: &str) -> &Rule {
        self.shell.rules_ed.draft.iter().find(|r| r.name() == name).unwrap()
    }

    fn gap(&self, name: &str) -> i64 {
        self.rule(name).unwrap().length("GAP").unwrap().0
    }

    fn open_rule(&mut self, rule: Rule) {
        self.shell.rules_ed.draft.push(rule);
        let i = self.shell.rules_ed.draft.len() - 1;
        self.shell.rules_ed.select(Sel::Rule(i));
    }
}

/// The window is 1180 wide in the middle of 1600, and its tree is 330 of that.
const PANE: f32 = 540.0;

#[test]
fn a_rule_is_found_edited_and_saved_as_one_undo_step() {
    let mut ui = Ui::new();
    let search = ui.at("Search rules", 0.0);
    ui.click_at(search.center());
    ui.frame(vec![Event::Text("usb".into())]);
    assert!(ui.shows("Clearance_USB") && !ui.shows("Routing"), "the search leaves what it found");
    ui.click("Clearance_USB");
    ui.at("0.2 mm", 1000.0); // the picture of the gap
    let value = ui.at("0.2", PANE);
    ui.retype(value, "0.25");
    let name = ui.at("Clearance_USB", PANE);
    ui.retype(name, "USB gap");
    ui.click("OK");
    assert!(!ui.shell.rules_ed.open, "OK closes the window");
    assert_eq!(ui.gap("USB gap"), 249_999, "0.25 mm as Altium's file keeps it, 9.8425mil");
    assert_eq!(ui.rule("USB gap").unwrap().get("GENERICCLEARANCE"), ui.rule("USB gap").unwrap().get("GAP"), "Altium's twin follows");
    ui.shell.dispatch("edit.undo");
    assert_eq!(ui.gap("Clearance_USB"), 200_000, "one undo takes both edits back");
}

#[test]
fn a_kind_shows_its_rules_in_order_and_a_drag_reorders_them() {
    let mut ui = Ui::new();
    ui.click("Clearance");
    assert_eq!(ui.shell.rules_ed.sel, Sel::Kind(RuleKind::Clearance));
    for text in ["Name", "Priority", "Enabled", "First object", "Second object", "InNetClass('USB')", "0.15 mm", "0.2 mm", "New Rule", "Delete Rule"] {
        ui.at(text, PANE);
    }
    let (first, last) = (ui.at("Clearance_USB", PANE).center(), ui.at("0.15 mm", PANE).center());
    assert!(first.y < last.y);
    for events in fake::drag(first, egui::pos2(first.x, last.y)) {
        ui.frame(events);
    }
    assert_eq!((ui.draft("Clearance_USB").priority(), ui.draft("Clearance").priority()), (2, 1));
    assert!(ui.at("Clearance_USB", PANE).center().y > ui.at("0.15 mm", PANE).center().y);
    // On and off from the list, then a double-click opens the rule.
    ui.click_right("On");
    assert!(!ui.draft("Clearance").enabled() && ui.shows("Off"));
    let row = ui.at("Clearance_USB", PANE).center();
    ui.click_at(row);
    ui.click_at(row);
    assert!(ui.shows("Where The First Object Matches"));
    ui.click("Priorities");
    assert!(ui.shows("Second object"), "Priorities goes back to the list");
}

#[test]
fn rules_are_added_and_deleted_and_apply_keeps_the_window() {
    let mut ui = Ui::new();
    ui.click("Clearance");
    ui.click("New Rule");
    assert_eq!(ui.draft("Clearance_1").length("GAP").unwrap().0, 150_000, "a new rule starts from the last one");
    assert!(ui.rule("Clearance_1").is_none(), "nothing reaches the board before Apply");
    ui.click("Apply");
    assert!(ui.rule("Clearance_1").is_some() && ui.shell.rules_ed.open && ui.shows("Applied"));
    ui.click("Priorities");
    ui.click_right("Clearance_1");
    ui.click("Delete Rule");
    ui.click("Cancel");
    assert!(!ui.shell.rules_ed.open && ui.rule("Clearance_1").is_some(), "Cancel drops the change");
}

#[test]
fn a_length_that_cannot_be_read_and_a_name_used_twice_are_refused() {
    let mut ui = Ui::new();
    let at = ui.text().iter().find(|t| t.0 == "Minimum Clearance").unwrap().1;
    let value = Rect::from_center_size(at.center() + vec2(200.0, 0.0), vec2(4.0, 4.0));
    ui.retype(value, "wide");
    ui.click("OK");
    assert!(ui.shell.rules_ed.open && ui.text().iter().any(|t| t.0.starts_with("`wide` is not a length")));
    ui.retype(value, "10mil");
    let name = ui.at("Clearance", PANE);
    ui.retype(name, "Width");
    assert!(ui.shows("Each rule needs its own name"));
    ui.click("OK");
    assert!(ui.shell.rules_ed.open && ui.shell.rules_ed.status.as_ref().is_some_and(|s| !s.0), "the board refuses it");
    assert_eq!(ui.gap("Clearance"), 150_000);
    let name = ui.at("Width", PANE);
    ui.retype(name, "Clearance");
    ui.click("Apply");
    assert!(ui.shows("Applied"));
    assert_eq!(ui.gap("Clearance"), 254_000);
}

#[test]
fn a_length_too_large_for_a_number_is_refused() {
    let mut ui = Ui::new();
    let at = ui.text().iter().find(|t| t.0 == "Minimum Clearance").unwrap().1;
    let value = Rect::from_center_size(at.center() + vec2(200.0, 0.0), vec2(4.0, 4.0));
    for text in ["1e400", "1e300"] {
        ui.retype(value, text);
        ui.click("OK");
        let why = format!("`{text}` is not a length");
        assert!(ui.shell.rules_ed.open && ui.text().iter().any(|t| t.0.starts_with(why.as_str())), "{text}: {:?}", ui.shell.rules_ed.status);
    }
    assert_eq!(ui.gap("Clearance"), 150_000);
}

#[test]
fn a_scope_is_chosen_or_typed_and_a_picked_net_goes_in() {
    let mut ui = Ui::new();
    let all = ui.at("All", PANE).center();
    ui.click_at(all);
    ui.click("Net Class");
    assert!(ui.shows("Matches nothing until you choose one"));
    ui.click("Choose a net class");
    ui.click_right("USB");
    assert_eq!(ui.draft("Clearance").scope1(), "InNetClass('USB')");
    ui.click_right("Net Class");
    ui.click("Custom Query");
    let query = ui.at("InNetClass('USB')", PANE);
    ui.retype(query, "InNet('A'");
    assert!(ui.text().iter().any(|t| t.0.starts_with("Error at character")));
    ui.retype(query, "InNet('A')");
    assert!(ui.shows("Query OK"));
    net_pick::set_picked(("rule_scope", "rq1"), "B");
    ui.text();
    assert_eq!(ui.draft("Clearance").scope1(), "InNet('A') or InNet('B')");
}

/// A stored silkscreen scope is shown with the new name, and typing it saves the stored one.
#[test]
fn a_silkscreen_scope_is_shown_with_the_new_name_and_saved_with_the_old_one() {
    let mut ui = Ui::new();
    ui.shell.rules_ed.draft.push(Rule::new(RuleKind::SilkToSilkClearance, "Ink", 1));
    let i = ui.shell.rules_ed.draft.len() - 1;
    ui.shell.rules_ed.draft[i].set_scope1("OnLayer('Top Overlay') Or IsText");
    ui.shell.rules_ed.select(Sel::Kind(RuleKind::SilkToSilkClearance));
    assert!(ui.shows("OnLayer('Top Silkscreen') Or IsText"));
    ui.shell.rules_ed.select(Sel::Rule(i));
    let query = ui.at("OnLayer('Top Silkscreen') Or IsText", PANE);
    ui.retype(query, "OnLayer('Bottom Silkscreen') Or IsText");
    assert_eq!(ui.draft("Ink").scope1(), "OnLayer('Bottom Overlay') Or IsText");
}

#[test]
fn a_scope_choice_and_its_query_are_the_same_thing() {
    use scope::{Choice, read, write};
    for (q, choice) in [("All", Choice::All), ("InNet('it''s')", Choice::Net), ("InNetClass('P')", Choice::NetClass), ("OnLayer('Top Layer')", Choice::Layer), ("InNet('A') And OnLayer('Top Layer')", Choice::NetAndLayer)] {
        let (got, names) = read(q);
        assert_eq!(got, choice, "{q}");
        assert_eq!(write(got, &names).as_deref(), Some(q));
    }
    for q in ["IsVia", "InNet('A') Or OnLayer('Top Layer')", "InNet("] {
        assert_eq!(read(q).0, Choice::Custom, "{q}");
    }
}

/// Every kind the board can hold is in the tree, with its rules under it, and opens without trouble.
/// A release lists a kind nothing uses only for the rules the board has of it, and says so plainly.
#[test]
fn a_release_shows_an_unbuilt_kind_only_with_its_rules() {
    let _view = crate::shell::soon::release_view::set();
    let mut ui = Ui::new();
    let idle: Vec<&RuleKind> = RuleKind::ALL.iter().filter(|k| !kinds::built(k)).collect();
    let (bare, ruled) = (idle[0], idle[1]);
    ui.shell.rules_ed.draft.retain(|r| r.kind() != *bare && r.kind() != *ruled);
    ui.shell.rules_ed.draft.push(Rule::new(ruled.clone(), "Imported", 1));
    ui.shell.rules_ed.folds.extend(kinds::CATEGORIES.iter().map(|c| c.1.to_string()));
    let lines = ui.shell.rules_ed.lines(true);
    let shown: Vec<&RuleKind> = lines.iter().filter_map(|l| if let Some(Sel::Kind(k)) = &l.sel { Some(k) } else { None }).collect();
    assert!(shown.contains(&ruled) && !shown.contains(&bare));
    assert!(shown.iter().all(|k| kinds::built(k) || !ui.shell.rules_ed.ranked(k).is_empty()));
    assert!(RuleKind::ALL.iter().filter(|k| kinds::built(k)).all(|k| shown.contains(&k)));
    assert!(lines.iter().all(|l| l.value != "Soon"));
    assert!(lines.windows(2).all(|w| w[0].level > 0 || w[1].level > 0) && lines.last().unwrap().level > 0, "no empty folder");
    for sel in [Sel::Kind(RuleKind::Clearance), Sel::Rule(0), Sel::Kind(ruled.clone())] {
        ui.shell.rules_ed.select(sel);
        assert!(ui.text().iter().all(|t| !t.0.to_lowercase().contains("soon") && t.0 != "Rule Wizard" && t.0 != "Table"));
    }
    assert!(ui.shows("Imported") && ui.shows(kinds::unused_note()));
}

#[test]
fn every_kind_is_in_the_tree_and_opens() {
    let mut ui = Ui::new();
    let mut odd = Rule::new(RuleKind::Other("FutureKind".into()), "Odd", 1);
    odd.set("SOMEKEY", "1mil");
    ui.shell.rules_ed.draft.push(odd);
    ui.shell.rules_ed.find = " ".into();
    ui.shell.rules_ed.folds.extend(kinds::CATEGORIES.iter().map(|c| c.1.to_string()));
    let lines = ui.shell.rules_ed.lines(true);
    let kinds: Vec<RuleKind> = lines.iter().filter_map(|l| if let Some(Sel::Kind(k)) = &l.sel { Some(k.clone()) } else { None }).collect();
    for k in RuleKind::ALL {
        assert!(kinds.contains(k), "{k} is missing");
    }
    assert_eq!(kinds.len(), RuleKind::ALL.len() + coppercraft_model::rules::SiKind::ALL.len() + 1);
    for line in lines.iter().filter(|l| l.level == 1) {
        assert_eq!(line.soon, line.value == "Soon", "{}", line.text);
    }
    for k in kinds {
        ui.shell.rules_ed.select(Sel::Kind(k.clone()));
        assert!(ui.text().iter().any(|t| t.0 == kinds::label(&k)), "{k}");
        for i in ui.shell.rules_ed.ranked(&k) {
            ui.shell.rules_ed.select(Sel::Rule(i));
            assert!(ui.shows("Constraints"), "{k}");
        }
    }
    // The values of a kind with no form are edited by key.
    let value = ui.at("1mil", PANE);
    ui.retype(value, "2mil");
    assert_eq!(ui.draft("Odd").get("SOMEKEY"), Some("2mil"));
    // The length box of a rule shows its stored value in the dialog's units.
    let i = ui.shell.rules_ed.draft.iter().position(|r| r.name() == "Clearance").unwrap();
    ui.shell.rules_ed.select(Sel::Rule(i));
    assert!(ui.shows("Minimum Clearance"));
    ui.at("0.15", PANE);
}

#[test]
fn values_read_as_they_do_in_the_tree() {
    let ui = Ui::new();
    let of = |name: &str, mm| kinds::summary(ui.draft(name), mm);
    assert_eq!(of("Clearance", true), "0.15 mm");
    assert_eq!(of("Clearance_USB", false), "7.87 mil");
    assert_eq!(of("RoutingVias", true), "0.6 / 0.3");
    assert_eq!(of("RoutingLayers", true), "All");
    assert_eq!(of("ShortCircuit", true), "Not allowed");
    assert_eq!(of("UnRoutedNet", true), "On");
    assert_eq!(of("PolygonConnect", true), "Relief");
}

#[test]
fn a_starved_relief_message_names_a_field_the_window_shows() {
    use coppercraft_model::Id;
    use coppercraft_model::geom::{mm, pt};
    use coppercraft_model::pcb::{self, Edge, Layer, Net, NetId, Pad, PadShape, Pour};
    let c = [pt(0, 0), pt(mm(20.0), 0), pt(mm(20.0), mm(20.0)), pt(0, mm(20.0))];
    let outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    let ring = vec![pt(mm(2.0), mm(2.0)), pt(mm(18.0), mm(2.0)), pt(mm(18.0), mm(18.0)), pt(mm(2.0), mm(18.0))];
    let pour = Pour { name: "A".into(), layer: Layer::Copper(0), outline: ring, net: Some(NetId(0)), order: 0, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 };
    let pad = Pad { name: "1".into(), at: pt(mm(10.0), mm(10.0)), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(0)) };
    let mut b = pcb::Board { outline, nets: vec![Net { name: "A".into() }, Net { name: "B".into() }], ..Default::default() };
    b.items.push(pcb::Item { id: Id(1), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Pour(pour) }.into());
    b.items.push(pcb::Item { id: Id(2), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Pad(pad) }.into());
    for (id, y) in [(3, 10.8), (4, 9.2)] {
        b.items.push(pcb::Item { id: Id(id), origin: None, net: Some(NetId(1)), kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(mm(7.0), mm(y)), b: pt(mm(13.0), mm(y)), width: mm(0.25) } }.into());
    }
    coppercraft_pour::repour_all(&mut b).unwrap();
    let v = coppercraft_drc::check(&b).into_iter().find(|v| v.kind == coppercraft_drc::Kind::PolygonConnect).expect("a starved relief");
    let labels: Vec<&str> = kinds::fields(&RuleKind::PolygonConnect).into_iter().map(|f| match f {
        kinds::F::Len(_, l) | kinds::F::Choice(_, l, _) | kinds::F::Bool(_, l) | kinds::F::Time(_, l) => l,
    }).collect();
    assert!(labels.iter().any(|l| v.message.contains(l)), "`{}` names none of {labels:?}", v.message);
}

#[test]
fn a_connect_rule_with_values_apart_shows_a_heading_for_each() {
    let mut ui = Ui::new();
    let mut rule = Rule::new(RuleKind::PolygonConnect, "Apart", 1);
    rule.set("CONNECTSTYLE", "Relief");
    for (p, style) in [("THPAD.", "Relief"), ("SMDPAD.", "Direct"), ("VIA.", "NoConnect")] {
        rule.set(&format!("{p}CONNECTSTYLE"), style);
    }
    ui.open_rule(rule);
    for heading in ["Through-Hole Pads", "SMD Pads", "Vias"] {
        assert!(ui.shows(heading), "{heading}");
    }
}

#[test]
fn changing_a_via_width_leaves_the_common_and_other_widths() {
    let mut ui = Ui::new();
    let mut rule = Rule::new(RuleKind::PolygonConnect, "Apart", 1);
    for (key, v) in [
        ("CONNECTSTYLE", "Relief"),
        // Direct, so that their rows leave the vias' room in the window.
        ("THPAD.CONNECTSTYLE", "Direct"),
        ("SMDPAD.CONNECTSTYLE", "Direct"),
        ("RELIEFCONDUCTORWIDTH", "4mil"),
        ("THPAD.RELIEFCONDUCTORWIDTH", "8mil"),
        ("SMDPAD.RELIEFCONDUCTORWIDTH", "12mil"),
        ("VIA.RELIEFCONDUCTORWIDTH", "16mil"),
    ] {
        rule.set(key, v);
    }
    ui.open_rule(rule);
    let value = ui.at("0.406", PANE);
    ui.retype(value, "24mil");
    let rule = ui.draft("Apart");
    assert_eq!(rule.length("VIA.RELIEFCONDUCTORWIDTH").map(|l| l.0), Some(609_600));
    assert_eq!(rule.get("RELIEFCONDUCTORWIDTH"), Some("4mil"));
    assert_eq!(rule.get("THPAD.RELIEFCONDUCTORWIDTH"), Some("8mil"));
    assert_eq!(rule.get("SMDPAD.RELIEFCONDUCTORWIDTH"), Some("12mil"));
}

#[test]
fn changing_a_width_says_it_replaced_a_layer_width_it_does_not_show() {
    let mut ui = Ui::new();
    let mut rule = Rule::new(RuleKind::Width, "Widths", 1);
    rule.set("PREFEREDWIDTH", "0.25mm");
    rule.set("TOPLAYER_PREFWIDTH", "0.5mm");
    ui.open_rule(rule);
    let value = ui.at("0.25", PANE);
    ui.retype(value, "0.3");
    ui.click("Apply");
    let rule = ui.rule("Widths").unwrap();
    let width = rule.length("PREFEREDWIDTH").unwrap().0;
    assert!((width - 300_000).abs() <= 1, "{width}");
    assert_eq!(rule.length("TOPLAYER_PREFWIDTH").unwrap().0, width);
    assert!(ui.shell.messages.items.iter().any(|m| m.text.contains("TOPLAYER_PREFWIDTH 0.5mm") && m.text.contains("Undo")), "{:?}", ui.shell.messages.items.iter().map(|m| &m.text).collect::<Vec<_>>());
}

#[test]
fn a_connect_rule_without_values_apart_has_no_heading_and_sets_the_common_key() {
    let mut ui = Ui::new();
    let mut rule = Rule::new(RuleKind::PolygonConnect, "Plain", 1);
    rule.set("CONNECTSTYLE", "Relief");
    rule.set("RELIEFCONDUCTORWIDTH", "20mil");
    ui.open_rule(rule);
    for heading in ["Through-Hole Pads", "SMD Pads", "Pads", "Vias"] {
        assert!(!ui.shows(heading), "{heading}");
    }
    let value = ui.at("0.508", PANE);
    ui.retype(value, "28mil");
    assert_eq!(ui.draft("Plain").length("RELIEFCONDUCTORWIDTH").map(|l| l.0), Some(711_200));
}

#[test]
fn a_connect_rule_with_styles_apart_says_mixed_when_they_differ() {
    let mut rule = Rule::new(RuleKind::PolygonConnect, "Apart", 1);
    for (p, style) in [("THPAD.", "Relief"), ("SMDPAD.", "Direct"), ("VIA.", "NoConnect")] {
        rule.set(&format!("{p}CONNECTSTYLE"), style);
    }
    assert_eq!(kinds::summary(&rule, true), "Mixed");
    for p in ["THPAD.", "SMDPAD.", "VIA."] {
        rule.set(&format!("{p}CONNECTSTYLE"), "Direct");
    }
    assert_eq!(kinds::summary(&rule, true), "Direct");
}

#[test]
fn a_matched_rule_shows_the_tolerance_it_uses() {
    let mut ui = Ui::new();
    let mut rule = Rule::new(RuleKind::MatchedLengths, "DDR", 1);
    for (k, v) in [("TOLERANCE", "5mil"), ("USEDELAYUNITS", "TRUE"), ("DELAYTOLERANCE", "50.000000")] {
        rule.set(k, v);
    }
    ui.shell.rules_ed.draft.push(rule);
    let i = ui.shell.rules_ed.draft.len() - 1;
    assert_eq!(kinds::summary(ui.draft("DDR"), true), "50 ps");
    ui.shell.rules_ed.select(Sel::Rule(i));
    assert!(ui.shows("ps") && !ui.shows("0.127"));
    let value = ui.at("50", PANE);
    ui.retype(value, "2.5");
    assert_eq!(ui.draft("DDR").get("DELAYTOLERANCE"), Some("2.5"));
    ui.shell.rules_ed.draft[i].set("USEDELAYUNITS", "FALSE");
    assert!(ui.shows("0.127") && !ui.shows("ps"));
}

#[test]
fn esc_closes_only_when_nothing_is_lost() {
    let mut ui = Ui::new();
    ui.frame(vec![Event::PointerMoved(fake::MAIN.center())]);
    ui.shell.rules_ed.draft[0].set_comment("mine");
    ui.key(Key::Escape);
    assert!(ui.shell.rules_ed.open, "changes are kept");
    ui.frame(vec![Event::PointerMoved(egui::pos2(20.0, 20.0))]);
    ui.shell.rules_ed.draft = ui.shell.rules_ed.base.clone();
    ui.key(Key::Escape);
    assert!(ui.shell.rules_ed.open, "Esc over the board is the board's");
    ui.frame(vec![Event::PointerMoved(fake::MAIN.center())]);
    ui.key(Key::Escape);
    assert!(!ui.shell.rules_ed.open);
}

#[test]
fn import_and_export_apply_first() {
    let mut ui = Ui::new();
    let i = ui.shell.rules_ed.draft.iter().position(|r| r.name() == "Clearance").unwrap();
    ui.shell.rules_ed.draft[i].set_comment("sent out");
    dialog::take_log();
    ui.click("Export");
    assert_eq!(ui.rule("Clearance").unwrap().comment(), "sent out");
    let log = dialog::take_log();
    let file = log.iter().find_map(|l| l.split(" -> ").nth(1)).expect("a file was asked for");
    assert!(std::fs::read_to_string(file).unwrap().contains("sent out"));
    let i = ui.shell.rules_ed.draft.iter().position(|r| r.name() == "Clearance").unwrap();
    ui.shell.rules_ed.draft[i].set_comment("pending");
    ui.click("Import");
    assert!(dialog::take_log().iter().any(|l| l.contains("open dialog")), "it asks for a file");
    let path = std::env::temp_dir().join(format!("coppercraft-import-{}.ccrules", std::process::id()));
    let mut rule = Rule::new(RuleKind::Clearance, "Imported", 3);
    rule.set("GAP", "0.3mm");
    std::fs::write(&path, format!("{}\n{}\n", r#"{"format":"ccrules 1"}"#, serde_json::to_string(&rule).unwrap())).unwrap();
    ui.shell.rules_import(0, &path);
    assert_eq!(ui.rule("Clearance").unwrap().comment(), "pending", "the pending edit is applied before importing");
    assert_eq!(ui.rule("Imported").unwrap().length("GAP").unwrap().0, 300_000);
}

#[test]
fn a_pair_rule_shown_and_applied_without_an_edit_keeps_every_byte() {
    let mut ui = Ui::new();
    let i = ui.shell.rules_ed.draft.iter().position(|r| r.kind() == RuleKind::DiffPairsRouting).unwrap();
    let before = serde_json::to_string(&ui.shell.rules_ed.draft[i]).unwrap();
    ui.shell.rules_ed.select(Sel::Rule(i));
    assert!(ui.shows("All layers") && ui.shows("Preferred Width") && ui.shows("Max Uncoupled Length"));
    assert!(!ui.shows("TOPLAYER_PREFWIDTH"));
    ui.click("OK");
    assert_eq!(serde_json::to_string(ui.rule("DiffPairsRouting").unwrap()).unwrap(), before);
}

#[test]
fn a_pair_width_edited_in_mm_writes_only_its_key() {
    let mut ui = Ui::new();
    let mut rule = Rule::new(RuleKind::DiffPairsRouting, "Pairs", 1);
    for (k, v) in [
        ("MINLIMIT", "0.15mm"),
        ("MOSTFREQGAP", "0.16mm"),
        ("MAXLIMIT", "0.17mm"),
        ("TOPLAYER_MINWIDTH", "0.11mm"),
        ("TOPLAYER_PREFWIDTH", "0.21mm"),
        ("TOPLAYER_MAXWIDTH", "0.31mm"),
        ("BOTTOMLAYER_PREFWIDTH", "0.22mm"),
        ("MAXUNCOUPLEDLENGTH", "5mm"),
    ] {
        rule.set(k, v);
    }
    let kept: Vec<_> = rule.props().iter().filter(|(k, _)| k != "TOPLAYER_PREFWIDTH").cloned().collect();
    ui.open_rule(rule);
    let cell = ui.at("0.21", PANE);
    ui.retype(cell, "0.25");
    let rule = ui.draft("Pairs");
    let width = rule.length("TOPLAYER_PREFWIDTH").unwrap().0;
    assert!((width - 250_000).abs() <= 1, "{width}");
    let after: Vec<_> = rule.props().iter().filter(|(k, _)| k != "TOPLAYER_PREFWIDTH").cloned().collect();
    assert_eq!(after, kept, "only the edited key changed");
}

#[test]
fn a_pair_all_layers_writes_each_copper_layer_key() {
    let mut ui = Ui::new();
    ui.shell.engine("pcb.stackup", json!({"board": 0, "layers": ["Top Layer", "Inner 1", "Inner 2", "Inner 3", "Inner 4", "Bottom Layer"]})).expect("six layers");
    let prefixes = ["TOPLAYER", "MIDLAYER1", "MIDLAYER2", "MIDLAYER3", "MIDLAYER4", "BOTTOMLAYER"];
    let mut rule = Rule::new(RuleKind::DiffPairsRouting, "Pairs", 1);
    for p in prefixes {
        rule.set(&format!("{p}_MINWIDTH"), "0.111mm");
    }
    rule.set("MAXUNCOUPLEDLENGTH", "5mm");
    ui.open_rule(rule);
    let cell = ui.at("0.111", PANE);
    ui.retype(cell, "0.5");
    let rule = ui.draft("Pairs");
    for p in prefixes {
        let width = rule.length(&format!("{p}_MINWIDTH")).unwrap().0;
        assert!((width - 500_000).abs() <= 1, "{p}: {width}");
    }
    assert!(rule.props().iter().all(|(k, _)| !k.ends_with("_PREFWIDTH")));
    assert_eq!(rule.get("MAXUNCOUPLEDLENGTH"), Some("5mm"));
}

#[test]
fn a_six_layer_board_shows_a_row_for_each_copper_layer_by_name() {
    let mut ui = Ui::new();
    let names = ["Top Layer", "Inner 1", "Inner 2", "Inner 3", "Inner 4", "Bottom Layer"];
    ui.shell.engine("pcb.stackup", json!({"board": 0, "layers": names})).expect("six layers");
    let i = ui.shell.rules_ed.draft.iter().position(|r| r.kind() == RuleKind::DiffPairsRouting).unwrap();
    ui.shell.rules_ed.select(Sel::Rule(i));
    assert!(ui.shows("All layers"));
    for name in names {
        ui.at(name, PANE);
    }
    assert!(ui.shows("Min Width") && ui.shows("Max Gap"));
}

#[test]
fn a_pair_width_typed_with_a_unit_is_read_as_that_unit() {
    let mut ui = Ui::new();
    let mut rule = Rule::new(RuleKind::DiffPairsRouting, "Pairs", 1);
    rule.set("TOPLAYER_PREFWIDTH", "0.21mm");
    rule.set("BOTTOMLAYER_PREFWIDTH", "0.22mm");
    rule.set("MOSTFREQGAP", "0.16mm");
    ui.open_rule(rule);
    let cell = ui.at("0.21", PANE);
    ui.retype(cell, "10mil");
    let rule = ui.draft("Pairs");
    assert_eq!(rule.get("TOPLAYER_PREFWIDTH"), Some("10mil"));
    assert_eq!(rule.length("TOPLAYER_PREFWIDTH").unwrap().0, 254_000);
    assert_eq!(rule.get("BOTTOMLAYER_PREFWIDTH"), Some("0.22mm"));
    assert_eq!(rule.get("MOSTFREQGAP"), Some("0.16mm"));
}

#[test]
fn a_pair_gap_is_set_once_for_every_layer_and_can_be_set_when_the_rule_has_none() {
    let mut ui = Ui::new();
    let mut rule = Rule::new(RuleKind::DiffPairsRouting, "Pairs", 1);
    rule.set("TOPLAYER_PREFWIDTH", "0.21mm");
    rule.set("MOSTFREQGAP", "0.163mm");
    ui.open_rule(rule);
    assert!(ui.shows("Min Gap") && ui.shows("Preferred Gap") && ui.shows("Max Gap"));
    let cell = ui.at("0.163", PANE);
    ui.retype(cell, "0.2");
    let gap = ui.draft("Pairs").length("MOSTFREQGAP").unwrap().0;
    assert!((gap - 200_000).abs() <= 1, "{gap}");
    assert!(ui.draft("Pairs").get("MINLIMIT").is_none(), "looking at an empty box writes nothing");
}

#[test]
fn a_new_scoped_width_rule_wins_over_the_all_rule_it_sits_above() {
    let mut ui = Ui::new();
    ui.click("Width");
    assert_eq!(ui.shell.rules_ed.sel, Sel::Kind(RuleKind::Width));
    ui.click("New Rule");
    let i = ui.shell.rules_ed.draft.iter().position(|r| r.name() == "Width_1").expect("a new width rule");
    ui.shell.rules_ed.draft[i].set_scope1("InNet('USB')");
    ui.click("Apply");
    let obj = Obj::new("USB", &[]);
    let found = applicable(&ui.shell.session.project.boards[0].rules, &RuleKind::Width, &obj as &dyn ObjectInfo, None);
    assert_eq!(found.map(Rule::name), Some("Width_1"), "the new scoped rule wins over the board-wide one");
}

#[test]
fn a_new_scoped_pair_rule_sits_below_a_narrower_rule_and_wins_over_the_all_rule() {
    let mut ui = Ui::new();
    ui.click("Clearance");
    ui.click("New Rule");
    let i = ui.shell.rules_ed.draft.iter().position(|r| r.name() == "Clearance_1").expect("a new clearance rule");
    ui.shell.rules_ed.draft[i].set_scope1("InNet('B')");
    let order: Vec<String> = ui.shell.rules_ed.ranked(&RuleKind::Clearance).into_iter().map(|j| ui.shell.rules_ed.draft[j].name().to_string()).collect();
    assert_eq!(order, ["Clearance_USB", "Clearance_1", "Clearance"]);
    assert_eq!((ui.draft("Clearance_USB").priority(), ui.draft("Clearance_1").priority(), ui.draft("Clearance").priority()), (1, 2, 3));
    ui.click("Apply");
    let rules = &ui.shell.session.project.boards[0].rules;
    let usb = Obj::new("A", &["USB"]);
    let other = Obj::new("B", &[]);
    let (usb, other): (&dyn ObjectInfo, &dyn ObjectInfo) = (&usb, &other);
    assert_eq!(applicable(rules, &RuleKind::Clearance, usb, Some(other)).map(Rule::name), Some("Clearance_USB"), "the narrower rule that was there stays above");
    assert_eq!(applicable(rules, &RuleKind::Clearance, other, Some(other)).map(Rule::name), Some("Clearance_1"), "the new scoped rule wins over the All rule");
}

#[test]
fn a_new_rule_goes_last_when_no_rule_of_its_kind_covers_everything() {
    let mut ui = Ui::new();
    let mut a = Rule::new(RuleKind::AcuteAngle, "CornersA", 1);
    a.set_scope1("InNet('A')");
    let mut b = Rule::new(RuleKind::AcuteAngle, "CornersB", 2);
    b.set_scope1("InNet('B')");
    ui.shell.rules_ed.draft.extend([a, b]);
    ui.shell.rules_ed.select(Sel::Kind(RuleKind::AcuteAngle));
    ui.click_right("New Rule");
    let order: Vec<String> = ui.shell.rules_ed.ranked(&RuleKind::AcuteAngle).into_iter().map(|i| ui.shell.rules_ed.draft[i].name().to_string()).collect();
    assert_eq!(order, ["CornersA", "CornersB", "AcuteAngle"]);
    assert_eq!((ui.draft("CornersA").priority(), ui.draft("CornersB").priority(), ui.draft("AcuteAngle").priority()), (1, 2, 3));
}

#[test]
fn a_right_click_selects_the_line_under_the_pointer_before_its_menu() {
    let mut ui = Ui::new();
    ui.shell.rules_ed.folds.insert(tree::fold_of(&RuleKind::ShortCircuit));
    let at = ui.at("ShortCircuit", 0.0).center();
    assert_ne!(ui.shell.rules_ed.sel_kind(), Some(RuleKind::ShortCircuit));
    ui.right_click_at(at);
    assert_eq!(ui.shell.rules_ed.sel_kind(), Some(RuleKind::ShortCircuit), "the right-clicked line is selected first");
    assert!(ui.shows("New Rule"));
    ui.click("New Rule");
    assert_eq!(ui.shell.rules_ed.draft.last().unwrap().kind(), RuleKind::ShortCircuit);
    assert_eq!(ui.shell.rules_ed.draft.last().unwrap().name(), "ShortCircuit_1");
}
