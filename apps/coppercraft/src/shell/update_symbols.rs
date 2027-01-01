//! Placed parts brought up to date with their library, through the Review Changes
//! dialog (eco.rs): Update Symbols From Libraries, Update From PCB Libraries, Update Footprint
//! From Library, and the offer after a part or footprint is saved. The comparison and the change
//! are library.update_symbols, pcb.tools.update_footprint_from_library and library.update_placed;
//! here their answers become the lines of the list.

use super::eco::Line;
use super::Shell;
use coppercraft_engine::{Sel, Session};
use serde_json::{Value, json};

pub const COMMAND: &str = "sch.tools.update_from_libraries";
const FOOTPRINTS: &str = "pcb.tools.update_footprint_from_library";
const UPDATE_PLACED: &str = "library.update_placed";

/// What the change order updates.
#[derive(Clone)]
pub enum Job {
    /// The symbols of these designators; None for every component.
    Symbols(Option<Vec<String>>),
    /// The footprints of these board parts (board, designator): from `part`, else each from its own.
    Footprints { part: Option<String>, placed: Vec<(usize, String)> },
    /// Everything placed from a saved part: its symbols on the sheets and footprints on the board.
    Saved { part: String, symbols: Vec<String>, placed: Vec<(usize, String)> },
}

/// What can be left out of the update on its own: one component, or for a footprint chosen on the
/// schematic every board part it draws.
#[derive(Clone)]
pub struct Target {
    pub name: String,
    pub placed: Vec<(usize, String)>,
    /// Pins move, go or swap, so wires on the sheet may no longer meet them.
    wiring: bool,
    pub on: bool,
}

/// The library side of an open change order.
#[derive(Clone)]
pub struct LibraryUpdate {
    pub job: Job,
    pub targets: Vec<Target>,
    /// Which target each line of the list belongs to.
    pub of: Vec<usize>,
    /// The user has agreed to pin changes that can break the wiring.
    pub allow: bool,
}

impl LibraryUpdate {
    /// The ticked parts whose wires may come loose.
    pub fn wiring(&self) -> Vec<&str> {
        self.targets.iter().filter(|t| t.on && t.wiring).map(|t| t.name.as_str()).collect()
    }

    pub fn ready(&self) -> bool {
        self.targets.iter().any(|t| t.on) && (self.allow || self.wiring().is_empty())
    }

    /// The command that makes the ticked changes.
    pub fn command(&self) -> (&'static str, Value) {
        self.command_allowing(self.allow)
    }

    /// Whether the ticked changes can be made, by making them on a copy. The pins that move are
    /// confirmed apart from this.
    fn try_on(&self, s: &Session) -> Result<(), String> {
        let (id, params) = self.command_allowing(true);
        s.clone().run(id, params).map(drop).map_err(|e| e.to_string())
    }

    fn command_allowing(&self, allow: bool) -> (&'static str, Value) {
        let on: Vec<&Target> = self.targets.iter().filter(|t| t.on).collect();
        let pins = allow && !self.wiring().is_empty();
        match &self.job {
            Job::Symbols(_) => ("library.update_symbols", json!({"designators": on.iter().map(|t| &t.name).collect::<Vec<_>>(), "apply": true, "allow_pin_changes": pins})),
            Job::Footprints { part, .. } => (FOOTPRINTS, footprints(part.as_deref(), on.iter().flat_map(|t| &t.placed), false)),
            Job::Saved { part, symbols, .. } => {
                let designators: Vec<&str> = on.iter().filter(|t| symbols.contains(&t.name)).map(|t| t.name.as_str()).collect();
                let placed: Vec<Value> = on.iter().flat_map(|t| &t.placed).map(|(board, d)| json!({"board": board, "designator": d})).collect();
                (UPDATE_PLACED, json!({"part": part, "designators": designators, "placed": placed, "apply": true, "allow_pin_changes": pins}))
            }
        }
    }
}

fn footprints<'a>(part: Option<&str>, placed: impl Iterator<Item = &'a (usize, String)>, preview: bool) -> Value {
    json!({"part": part, "placed": placed.map(|(board, d)| json!({"board": board, "designator": d})).collect::<Vec<_>>(), "preview": preview})
}

fn list<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a str> {
    v[key].as_array().into_iter().flatten().filter_map(Value::as_str)
}

fn line(action: &str, object: impl Into<String>, to: impl Into<String>) -> Line {
    Line { action: action.into(), object: object.into(), from: None, to: Some(to.into()).filter(|t: &String| !t.is_empty()) }
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// "RES-0603 from the project library".
fn origin(e: &Value) -> String {
    let library = match text(&e["library"]) {
        "Project" => "the project library",
        "Built-in" => "the built-in library",
        name => name,
    };
    format!("{} from {library}", text(&e["part"]))
}

/// The lines for one entry of library.update_symbols, and whether it can break wiring.
fn symbol_lines(e: &Value) -> (Vec<Line>, bool) {
    let d = text(&e["designator"]);
    let mut out = vec![line("Update Symbol", d, origin(e))];
    let mut wiring = false;
    for p in list(e, "pins_removed") {
        out.push(line("Remove Pin", d, format!("pin {p}")));
        wiring = true;
    }
    out.extend(list(e, "pins_added").map(|p| line("Add Pin", d, format!("pin {p}"))));
    for p in e["pins_changed"].as_array().into_iter().flatten() {
        let pin = format!("{d}.{}", text(&p["pin"]));
        wiring |= list(p, "changes").any(|w| w == "moved");
        let (names, other): (Vec<&str>, Vec<&str>) = list(p, "changes").partition(|w| w.starts_with("name "));
        out.extend(names.iter().map(|n| {
            let (from, to) = n["name ".len()..].split_once(" -> ").unwrap_or(("", n));
            Line { from: Some(from.into()), ..line("Rename Pin", &pin, to) }
        }));
        if !other.is_empty() {
            out.push(line("Change Pin", pin, other.join(", ").replace(" -> ", " to ")));
        }
    }
    let swapped: Vec<&str> = list(e, "pins_swapped").collect();
    if !swapped.is_empty() {
        out.push(line("Undo Pin Swap", d, format!("pins {} go back to their places in the library", swapped.join(", "))));
        wiring = true;
    }
    out.extend(flagged(e, "Change Symbol", d, &[("graphics_changed", "symbol drawing"), ("description_changed", "description"), ("units_changed", "number of units")]));
    (out, wiring)
}

/// A line for each of `kinds` whose key is true in `e`.
fn flagged<'a>(e: &'a Value, action: &'a str, d: &'a str, kinds: &'a [(&str, &str)]) -> impl Iterator<Item = Line> + 'a {
    kinds.iter().filter(|(key, _)| e[*key] == true).map(move |(_, what)| line(action, d, *what))
}

/// The lines for one entry of the footprint update; `d` names the board part.
fn footprint_lines(e: &Value, d: &str) -> Vec<Line> {
    let mut out = vec![];
    if let Some(sheet) = e["schematic_part"].as_str() {
        out.push(line("Set Footprint", format!("{sheet} on the schematic"), format!("the footprint of {}", origin(e))));
    }
    let before = out.len();
    out.extend(list(e, "pads_removed").map(|p| line("Remove Pad", format!("{d}.{p}"), "")));
    out.extend(list(e, "pads_added").map(|p| line("Add Pad", format!("{d}.{p}"), "")));
    for p in e["pads_changed"].as_array().into_iter().flatten() {
        let object = format!("{d}.{}", text(&p["pad"]));
        let details: Vec<&str> = list(p, "details").collect();
        if details.is_empty() {
            out.push(line("Change Pad", object, list(p, "changes").collect::<Vec<_>>().join(", ")));
        } else {
            for detail in details {
                out.push(line("Change Pad", object.clone(), detail));
            }
        }
    }
    out.extend(flagged(e, "Change Footprint", d, &[("graphics_changed", "silkscreen or other drawing"), ("bodies_changed", "3D body"), ("model_added", "3D model")]));
    let new = e["new_footprint"].as_str();
    if out.len() > before || new.is_some() || before == 0 {
        let update = match new {
            Some(new) => Line { from: Some(text(&e["footprint"]).into()), ..line("Update Footprint", d, format!("{new}, {}", origin(e))) },
            None => line("Update Footprint", d, origin(e)),
        };
        out.insert(before, update);
    }
    out
}

/// Add the lines and targets for one engine answer's `changes`.
fn collect_changes(s: &Session, targets: &mut Vec<(Target, Vec<Line>)>, changes: &Value, symbols: bool) {
    for e in changes.as_array().into_iter().flatten() {
        let d = text(&e["designator"]);
        let (name, placed, (lines, wiring)) = if symbols {
            (d.to_string(), None, symbol_lines(e))
        } else {
            let board = e["board"].as_u64().unwrap_or(0) as usize;
            let shown = match s.project.boards.get(board) {
                Some(b) if s.project.boards.len() > 1 => format!("{d} on {}", b.name),
                _ => d.to_string(),
            };
            let lines = footprint_lines(e, &shown);
            (e["schematic_part"].as_str().map_or(shown, |p| format!("{p} on the schematic")), Some((board, d.to_string())), (lines, false))
        };
        let i = targets.iter().position(|(t, _)| t.name == name).unwrap_or_else(|| {
            targets.push((Target { name, placed: vec![], wiring: false, on: true }, vec![]));
            targets.len() - 1
        });
        let (target, have) = &mut targets[i];
        target.placed.extend(placed);
        target.wiring |= wiring;
        // The units of one component, and its channels, share lines.
        for line in lines {
            if !have.contains(&line) {
                have.push(line);
            }
        }
    }
}

/// The list, its warnings and the targets, or why there is none.
pub type Found = Result<(Vec<Line>, Vec<String>, LibraryUpdate), String>;

/// The list, warnings and targets for `job`, from the engine's preview. Changes nothing.
pub fn preview(s: &mut Session, job: &Job) -> Found {
    let (id, params) = match job {
        Job::Symbols(d) => ("library.update_symbols", json!({"designators": d})),
        Job::Footprints { part, placed } => (FOOTPRINTS, footprints(part.as_deref(), placed.iter(), true)),
        Job::Saved { part, symbols, placed } => {
            let placed: Vec<Value> = placed.iter().map(|(b, d)| json!({"board": b, "designator": d})).collect();
            (UPDATE_PLACED, json!({"part": part, "designators": symbols, "placed": placed, "apply": false}))
        }
    };
    let v = s.run(id, params).map_err(|e| e.to_string())?;
    let mut targets: Vec<(Target, Vec<Line>)> = vec![];
    match job {
        Job::Symbols(_) => collect_changes(s, &mut targets, &v["changes"], true),
        Job::Footprints { .. } => collect_changes(s, &mut targets, &v["changes"], false),
        Job::Saved { .. } => {
            for (key, symbols) in [("symbols", true), ("footprints", false)] {
                if let Some(changes) = v.get(key).and_then(|x| x.get("changes")) {
                    collect_changes(s, &mut targets, changes, symbols);
                }
            }
        }
    }
    targets.sort_by(|(a, _), (b, _)| (a.name.len(), &a.name).cmp(&(b.name.len(), &b.name)));
    let subjects: Vec<&Value> = match job {
        Job::Saved { .. } => ["symbols", "footprints"].iter().filter_map(|k| v.get(*k)).collect(),
        _ => vec![&v],
    };
    let mut notes: Vec<String> = vec![];
    let mut missing: Vec<&str> = vec![];
    for sub in subjects {
        notes.extend(list(sub, "warnings").map(String::from));
        missing.extend(list(sub, "missing_parts"));
        missing.extend(sub["missing"].as_array().into_iter().flatten().filter(|m| m["chosen_part"].is_null() && m["parts"].is_null()).map(|m| text(&m["designator"])));
    }
    if !missing.is_empty() {
        notes.push(format!("Not checked, in no library: {}", missing.join(", ")));
    }
    let of = targets.iter().enumerate().flat_map(|(i, (_, lines))| vec![i; lines.len()]).collect();
    let (targets, lines): (Vec<_>, Vec<_>) = targets.into_iter().unzip();
    let library = LibraryUpdate { job: job.clone(), targets, of, allow: false };
    Ok((lines.concat(), notes, library))
}

impl Shell {
    /// The menu commands that update placed parts. With parts selected, only those.
    pub(super) fn usym_command(&mut self, command: &str) -> bool {
        let job = match command {
            COMMAND => Job::Symbols(Some(self.selected_designators()).filter(|d| !d.is_empty())),
            FOOTPRINTS | "pcb.tools.update_from_pcb_libraries" => {
                let Some(board) = self.board_index() else { return false };
                let selected = &self.session.selection;
                let placed: Vec<_> = self.session.project.boards[board].components.iter()
                    .filter(|c| command != FOOTPRINTS || selected.iter().any(|s| matches!(s, Sel::Board { board: b, id } if *b == board && *id == c.id.0)))
                    .map(|c| (board, c.designator.clone())).collect();
                if placed.is_empty() {
                    self.say(if command == FOOTPRINTS { "Update Footprint From Library: select the parts to update on the board first" } else { "Update From PCB Libraries: there are no parts on this board yet" });
                    return true;
                }
                Job::Footprints { part: None, placed }
            }
            _ => return false,
        };
        self.open_eco_library(job);
        true
    }

    /// The change order with only the components placed from part `id`.
    pub(super) fn usym_for_part(&mut self, id: &str) {
        let placed = coppercraft_engine::commands::libupdate::placed_symbols(&self.session, id);
        self.open_eco_library(Job::Symbols(Some(placed)));
    }

    fn say(&mut self, line: &str) {
        self.notice = line.into();
        self.messages.push(line.into());
    }

    /// Work out what `job` would change, off the window's thread, on a copy.
    pub(super) fn usym_preview(&mut self, job: Job, then: impl FnOnce(&mut Shell, Found) + 'static) {
        let mut session = self.session.clone();
        self.run_job("Comparing Parts and Libraries", true, move |worker| worker.watch(|| preview(&mut session, &job)), move |shell, found| then(shell, found.and_then(|p| p)));
    }

    /// The list for `old` made again with its choices, and why the ticked changes cannot be made,
    /// if they cannot: tried on a copy when `trial` is set.
    pub(super) fn usym_again(&mut self, old: LibraryUpdate, trial: bool, then: impl FnOnce(&mut Shell, Result<(Vec<Line>, Vec<String>, LibraryUpdate, Result<(), String>), String>) + 'static) {
        let mut session = self.session.clone();
        let work = move || {
            let (lines, notes, mut library) = preview(&mut session, &old.job)?;
            library.allow = old.allow;
            for t in &mut library.targets {
                t.on = old.targets.iter().find(|o| o.name == t.name).is_none_or(|o| o.on);
            }
            let tried = if trial { library.try_on(&session) } else { Ok(()) };
            Ok((lines, notes, library, tried))
        };
        self.run_job("Comparing Parts and Libraries", true, move |worker| worker.watch(work), move |shell, found| then(shell, found.and_then(|p| p)));
    }

    /// List what `job` would change and wait for Execute Changes; when nothing differs, say so.
    pub(super) fn open_eco_library(&mut self, job: Job) {
        self.usym_preview(job.clone(), move |shell, found| {
            if let Ok((changes, notes, _)) = &found
                && changes.is_empty()
            {
                let line = match &job {
                    Job::Symbols(None) => "Nothing to update: every symbol already matches its library part",
                    Job::Symbols(Some(_)) => "Nothing to update: the symbols of the chosen parts already match the library",
                    Job::Footprints { .. } => "Nothing to update: the footprints already match the library",
                    Job::Saved { .. } => "Nothing to update: the placed parts already match the library",
                };
                shell.say(line);
                shell.messages.extend(notes.iter().cloned());
                return;
            }
            shell.eco_show_library(found);
        });
    }

    /// Make the ticked changes in one undo step. `then` hears whether they were made.
    pub(super) fn usym_execute(&mut self, library: &LibraryUpdate, then: impl FnOnce(&mut Shell, bool) + 'static) {
        let (id, params) = library.command();
        let wiring = !library.wiring().is_empty();
        self.engine_job(id, params, move |shell, done| {
            if done.is_some() && wiring {
                shell.messages.push("Update Symbols From Libraries: pins changed; run Project > Compile Document to find wires left unconnected".into());
            }
            then(shell, done.is_some());
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::DocKind;
    use super::*;

    /// A sheet with R1 and R2, updated to the board.
    fn placed() -> (Shell, usize) {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|doc| doc.kind == DocKind::Schematic).unwrap();
        let sheet = shell.sheet_index().unwrap();
        for (d, x) in [("R1", "1000mil"), ("R2", "3000mil")] {
            shell.session.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": [x, "2000mil"], "designator": d})).unwrap();
        }
        shell.session.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        shell.session.run("edit.select", json!({"items": []})).unwrap();
        (shell, sheet)
    }

    fn library_part(shell: &mut Shell) -> &mut coppercraft_parts::Part {
        shell.session.library.parts.iter_mut().rev().find(|p| p.id == "RES-0603").unwrap()
    }

    fn lines(shell: &Shell) -> Vec<(&str, &str, String)> {
        shell.eco.list.rows.iter().map(|r| (r.line.action.as_str(), r.line.object.as_str(), r.line.detail())).collect()
    }

    /// Save the built-in part as it is edited and take the Update From Library offer.
    fn open_saved(shell: &mut Shell) {
        let fp = shell.session.library.get("RES-0603").unwrap().footprint.name.clone();
        shell.lib_saved("RES-0603", &json!({"footprint": fp}));
        shell.dispatch("part.update_placed");
    }

    fn change_symbol(shell: &mut Shell) {
        library_part(shell).symbol.pins[0].name = "A".into();
    }

    fn remove_pad_2(shell: &mut Shell) {
        let gone = |p: &coppercraft_model::pcb::Item| matches!(&p.kind, coppercraft_model::pcb::Kind::Pad(p) if p.name == "2");
        library_part(shell).footprint.items.retain(|i| !gone(i));
    }

    #[test]
    fn symbols_open_the_change_order_pins_need_confirming_and_one_undo_restores() {
        let (mut shell, sheet) = placed();
        shell.dispatch(COMMAND);
        assert!(!shell.eco.open && shell.notice.starts_with("Nothing to update"), "{}", shell.notice);

        let lib = library_part(&mut shell);
        lib.symbol.pins[0].at.x -= 2_540_000;
        lib.symbol.pins[0].name = "A".into();
        lib.units.clear();
        let before = shell.session.project.clone();
        shell.dispatch(COMMAND);
        assert!(shell.eco.open);
        assert_eq!(shell.session.project, before, "opening it changes nothing");
        let all = lines(&shell);
        assert!(all.contains(&("Update Symbol", "R1", "RES-0603 from the built-in library".into())) && all.contains(&("Change Pin", "R2.1", "moved".into())), "{all:?}");
        assert!(all.iter().any(|l| l.0 == "Rename Pin" && l.1 == "R1.1" && l.2.ends_with(" to A")), "{all:?}");

        // With R1 selected, only R1.
        let r1 = shell.session.project.sheets[sheet].items.iter().find(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.designator == "R1")).unwrap().id.0;
        shell.session.run("edit.select", json!({"items": [Sel::Sheet { sheet, id: r1 }]})).unwrap();
        shell.dispatch(COMMAND);
        assert!(lines(&shell).iter().all(|l| l.1.starts_with("R1")));
        shell.eco_execute();
        assert_eq!(shell.session.project, before, "moved pins wait for the confirmation");
        shell.eco.library.as_mut().unwrap().allow = true;
        shell.eco_execute();
        assert!(shell.eco.done);
        shell.session.run("edit.select", json!({"items": []})).unwrap();
        shell.dispatch(COMMAND);
        assert!(lines(&shell).iter().all(|l| l.1.starts_with("R2")), "only R1 was updated");
        shell.session.run("edit.undo", json!({})).unwrap();
        assert_eq!(shell.session.project, before);
    }

    #[test]
    fn footprints_open_the_change_order_and_a_part_left_unticked_stays() {
        let (mut shell, _) = placed();
        shell.active = shell.docs.iter().position(|doc| doc.kind == DocKind::Pcb).unwrap();
        shell.dispatch(FOOTPRINTS);
        assert!(!shell.eco.open && shell.notice.contains("select the parts"), "{}", shell.notice);
        shell.dispatch("pcb.tools.update_from_pcb_libraries");
        assert!(!shell.eco.open && shell.notice.starts_with("Nothing to update"), "{}", shell.notice);

        let gone = |p: &coppercraft_model::pcb::Item| matches!(&p.kind, coppercraft_model::pcb::Kind::Pad(p) if p.name == "2");
        library_part(&mut shell).footprint.items.retain(|i| !gone(i));
        let before = shell.session.project.clone();
        shell.dispatch("pcb.tools.update_from_pcb_libraries");
        assert_eq!(shell.session.project, before);
        assert_eq!(lines(&shell).iter().filter(|l| l.0 == "Remove Pad").map(|l| l.1).collect::<Vec<_>>(), ["R1.2", "R2.2"]);
        let r2 = shell.eco.list.rows.iter().position(|r| r.line.object.starts_with("R2")).unwrap();
        shell.eco.set(&[r2], false);
        assert!(shell.eco.list.rows.iter().all(|r| r.on == r.line.object.starts_with("R1")), "the lines of one part go together");
        shell.eco_execute();
        assert!(shell.eco.open && !shell.eco.done, "what was left unticked stays open");
        assert!(lines(&shell).iter().all(|l| l.1.starts_with("R2")), "only R2 is left: {:?}", lines(&shell));
        let has: Vec<bool> = shell.session.project.boards[0].components.iter().map(|c| c.footprint.items.iter().any(gone)).collect();
        assert_eq!(has, [false, true]);
        shell.session.run("edit.undo", json!({})).unwrap();
        assert_eq!(shell.session.project, before);
    }

    #[test]
    fn a_saved_part_lists_only_the_symbol_when_only_the_symbol_changed() {
        let (mut shell, _) = placed();
        change_symbol(&mut shell);
        open_saved(&mut shell);
        assert!(shell.eco.open);
        let all = lines(&shell);
        assert!(all.iter().any(|l| l.0 == "Rename Pin"), "{all:?}");
        assert!(all.iter().all(|l| !l.0.contains("Footprint") && !l.0.contains("Pad")), "no footprint lines: {all:?}");
    }

    #[test]
    fn a_saved_part_lists_only_the_footprint_when_only_the_footprint_changed() {
        let (mut shell, _) = placed();
        remove_pad_2(&mut shell);
        open_saved(&mut shell);
        assert!(shell.eco.open);
        let all = lines(&shell);
        assert!(all.iter().any(|l| l.0 == "Remove Pad"), "{all:?}");
        assert!(all.iter().all(|l| !l.0.contains("Symbol") && !l.0.contains("Pin")), "no symbol lines: {all:?}");
    }

    #[test]
    fn a_saved_part_lists_both_when_symbol_and_footprint_changed() {
        let (mut shell, _) = placed();
        change_symbol(&mut shell);
        remove_pad_2(&mut shell);
        open_saved(&mut shell);
        assert!(shell.eco.open);
        let all = lines(&shell);
        assert!(all.iter().any(|l| l.0 == "Rename Pin") && all.iter().any(|l| l.0 == "Remove Pad"), "{all:?}");
    }

    #[test]
    fn a_saved_part_with_nothing_changed_says_so() {
        let (mut shell, _) = placed();
        open_saved(&mut shell);
        assert!(!shell.eco.open && shell.notice.starts_with("Nothing to update"), "{}", shell.notice);
    }

    #[test]
    fn a_full_update_closes_the_window_and_a_part_left_out_stays_open() {
        let (mut shell, _) = placed();
        change_symbol(&mut shell);
        remove_pad_2(&mut shell);
        let before = shell.session.project.clone();
        open_saved(&mut shell);
        shell.eco_execute();
        assert!(!shell.eco.open && shell.eco.done, "a full update closes the window");
        let sch = shell.session.project.sch_components().find(|(_, c)| c.designator == "R1").unwrap().1;
        assert_eq!(sch.symbol.pins[0].name.as_str(), "A");
        assert!(shell.session.project.boards[0].components.iter().all(|c| c.footprint.items.iter().all(|i| !matches!(&i.kind, coppercraft_model::pcb::Kind::Pad(p) if p.name == "2"))));

        shell.session.run("edit.undo", json!({})).unwrap();
        assert_eq!(shell.session.project, before, "one undo takes both updates back");
        remove_pad_2(&mut shell);
        open_saved(&mut shell);
        let r2 = shell.eco.list.rows.iter().position(|r| r.line.object.starts_with("R2")).unwrap();
        shell.eco.set(&[r2], false);
        shell.eco_execute();
        assert!(shell.eco.open && !shell.eco.done, "a partial update stays open");
        assert!(lines(&shell).iter().all(|l| l.1.starts_with("R2")) && !lines(&shell).is_empty(), "what is left is shown: {:?}", lines(&shell));
    }

    #[test]
    fn a_pad_change_is_named_with_its_old_and_new_value() {
        let (mut shell, _) = placed();
        shell.active = shell.docs.iter().position(|doc| doc.kind == DocKind::Pcb).unwrap();
        for i in &mut library_part(&mut shell).footprint.items {
            if let coppercraft_model::pcb::Kind::Pad(p) = &mut i.kind
                && p.name == "1"
            {
                p.expansion.paste = Some(-100_000);
            }
        }
        shell.dispatch("pcb.tools.update_from_pcb_libraries");
        assert!(shell.eco.open);
        let all = lines(&shell);
        let changed: Vec<_> = all.iter().filter(|l| l.0 == "Change Pad").collect();
        assert_eq!(changed.len(), 2, "{all:?}");
        assert!(changed.iter().all(|l| l.2 == "paste expansion by the rule to -0.1 mm"), "{all:?}");
    }

    #[test]
    fn a_list_the_library_has_outrun_is_shown_again_before_it_runs() {
        let (mut shell, _) = placed();
        library_part(&mut shell).description = "one".into();
        shell.dispatch(COMMAND);
        let before = shell.session.project.clone();
        library_part(&mut shell).symbol.pins[0].name = "A".into();
        library_part(&mut shell).units.clear();
        shell.eco_execute();
        assert!(!shell.eco.done && shell.session.project == before);
        assert!(lines(&shell).iter().any(|l| l.0 == "Rename Pin"));
        shell.eco_execute();
        assert!(shell.eco.done);
    }
}
