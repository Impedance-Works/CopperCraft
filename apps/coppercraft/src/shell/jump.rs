//! Edit > Jump (Origin, Location, Net, Previous and Next Position) and the report menu entries that
//! print their engine result into Messages (Board Information, Net Status List, Routing Status,
//! Measure Selected Objects, Report Single Pin Nets, Report Duplicate Net Names, Report Project
//! Statistics). Jumps only move the view; they never change the design.

use super::dialog::{Part, Popup, Size, button, keep_focus, main_button};
use super::Shell;
use crate::view;
use coppercraft_model::geom::Point;
use egui::pos2;
use serde_json::{Value, json};
use std::sync::Mutex;

#[derive(Default)]
struct Jumps {
    /// Where the view (document index and centre) was before each jump, newest last, and the positions undone by Previous.
    back: Vec<(usize, Point)>,
    forward: Vec<(usize, Point)>,
    /// Open prompt: "location" or "net", with its text.
    ask: Option<&'static str>,
    text: String,
}

static JUMPS: Mutex<Jumps> = Mutex::new(Jumps { back: vec![], forward: vec![], ask: None, text: String::new() });

/// Forget the jump history, when another project replaces the open one.
pub(super) fn forget() {
    let mut j = JUMPS.lock().unwrap_or_else(|e| e.into_inner());
    j.back.clear();
    j.forward.clear();
}

const REPORTS: &[&str] = &["board_information", "net_status_list", "routing_status", "measure_selected_objects", "report_single_pin_nets", "report_duplicate_net_names", "net_connectivity", "report_project_statistics"];

/// A result as readable lines: scalars `key: value`, arrays of objects one line per entry.
fn lines(v: &Value, indent: usize, out: &mut Vec<String>) {
    let pad = " ".repeat(indent);
    let scalar = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Null => "-".into(),
        Value::Array(a) => a.iter().map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_owned)).collect::<Vec<_>>().join(" "),
        o => o.to_string(),
    };
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                match x {
                    Value::Object(_) | Value::Array(_) if !matches!(x, Value::Array(a) if a.is_empty()) => {
                        out.push(format!("{pad}{}:", k.replace('_', " ")));
                        lines(x, indent + 2, out);
                    }
                    Value::Array(_) => out.push(format!("{pad}{}: none", k.replace('_', " "))),
                    _ => out.push(format!("{pad}{}: {}", k.replace('_', " "), scalar(x))),
                }
            }
        }
        Value::Array(a) => {
            for x in a {
                match x {
                    Value::Object(m) => out.push(format!("{pad}{}", m.iter().map(|(k, v)| format!("{k} {}", scalar(v))).collect::<Vec<_>>().join(", "))),
                    Value::Array(_) => lines(x, indent, out),
                    _ => out.push(format!("{pad}{}", scalar(x))),
                }
            }
        }
        _ => out.push(format!("{pad}{}", scalar(v))),
    }
}

impl Shell {
    /// Commands this file owns; false for anything else.
    pub(super) fn jump_command(&mut self, command: &str) -> bool {
        if let Some(r) = command.strip_prefix("reports.").filter(|r| REPORTS.contains(r)).or((command == "pcb.tools.net_length_report").then_some("net_length_report")) {
            let board = self.board_index().unwrap_or(0);
            match self.session.run(command, json!({"board": board})) {
                Ok(v) => {
                    self.messages.push(format!("{}:", self.session.command(command).map_or(r, |c| c.title)));
                    let mut out = vec![];
                    lines(&v, 2, &mut out);
                    self.messages.extend(out);
                }
                Err(e) => self.messages.push(format!("{r}: {e}")),
            }
            self.show_panel("view.panel.log");
            return true;
        }
        let Some(kind) = command.strip_prefix("edit.jump.") else { return false };
        if !matches!(kind, "jump_to_origin" | "jump_to_location" | "jump_to_net" | "jump_to_previous_position" | "jump_to_next_position") {
            return false;
        }
        let doc = self.active;
        if self.board_index().is_none() && self.sheet_index().is_none() {
            self.messages.push("Jump: open a schematic sheet or a PCB document first (these jumps move the view)".into());
            return true;
        }
        let here = self.view_point();
        let mut j = JUMPS.lock().unwrap_or_else(|e| e.into_inner());
        match kind {
            "jump_to_origin" => {
                let at = self.board_index().and_then(|b| self.session.project.boards.get(b)).and_then(|b| b.options.as_ref()).map_or(Point { x: 0, y: 0 }, |o| o.origin);
                j.back.push((doc, here));
                j.forward.clear();
                drop(j);
                self.jump_to(doc, at);
            }
            "jump_to_location" => {
                j.ask = Some("location");
                j.text.clear();
            }
            "jump_to_net" => {
                j.ask = Some("net");
                j.text.clear();
            }
            "jump_to_previous_position" => match j.back.pop() {
                Some((d, p)) => {
                    j.forward.push((doc, here));
                    drop(j);
                    self.jump_to(d, p);
                }
                None => self.messages.push("Jump to Previous Position: there is no earlier position yet".into()),
            },
            _ => match j.forward.pop() {
                Some((d, p)) => {
                    j.back.push((doc, here));
                    drop(j);
                    self.jump_to(d, p);
                }
                None => self.messages.push("Jump to Next Position: there is no later position (use Jump to Previous Position first)".into()),
            },
        }
        true
    }

    /// Centre document `doc` on `at` and show it.
    fn jump_to(&mut self, doc: usize, at: Point) {
        let Some(d) = self.docs.get_mut(doc) else { return };
        d.centre = pos2(at.x as f32 / view::NM_PER_MIL, at.y as f32 / view::NM_PER_MIL);
        d.zoom = d.zoom.max(3.0);
        d.fit = None;
        self.active = doc;
    }

    /// Where the active view is centred, in nanometres.
    fn view_point(&self) -> Point {
        let c = self.docs.get(self.active).map_or(pos2(0.0, 0.0), |d| d.centre);
        Point { x: (c.x * view::NM_PER_MIL) as i64, y: (c.y * view::NM_PER_MIL) as i64 }
    }

    /// The Jump to Location and Jump to Net prompt.
    pub(super) fn jump_window(&mut self, ctx: &egui::Context) {
        let (kind, mut text) = {
            let j = JUMPS.lock().unwrap_or_else(|e| e.into_inner());
            let Some(k) = j.ask else { return };
            (k, j.text.clone())
        };
        let (mut go, mut cancel) = (false, false);
        let title = if kind == "location" { "Jump to Location" } else { "Jump to Net" };
        let hint = if kind == "location" { "x, y such as 10mm, 5mm (units: mm, mil, in)" } else { "net name, such as GND" };
        let shown = Popup { id: "jump", title, subtitle: "", size: Size::Small }.show(ctx, |ui, part| match part {
            Part::Body => {
                ui.weak(hint);
                let r = ui.text_edit_singleline(&mut text);
                keep_focus(ui, &r);
            }
            Part::Buttons => {
                go |= main_button(ui, "Jump", true).clicked();
                cancel |= button(ui, "Cancel").clicked();
            }
            Part::Status => {}
        });
        let mut j = JUMPS.lock().unwrap_or_else(|e| e.into_inner());
        j.text = text.clone();
        if shown.close || cancel {
            j.ask = None;
        }
        if !go && !shown.enter {
            return;
        }
        j.ask = None;
        drop(j);
        let doc = self.active;
        let target = if kind == "location" { self.parse_location(&text) } else { self.net_point(text.trim()) };
        match target {
            Ok(p) => {
                let here = self.view_point();
                let mut j = JUMPS.lock().unwrap_or_else(|e| e.into_inner());
                j.back.push((doc, here));
                j.forward.clear();
                drop(j);
                self.jump_to(doc, p);
            }
            Err(e) => self.messages.push(format!("Jump: {e}")),
        }
    }

    fn parse_location(&self, text: &str) -> Result<Point, String> {
        let bad = || format!("type the place as x, y with units, such as 10mm, 5mm (not `{}`)", text.trim());
        let (x, y) = text.split_once(',').ok_or_else(bad)?;
        let len = |s: &str| { let t = s.trim(); coppercraft_model::rules::parse_length(&if t.ends_with(|c: char| c.is_ascii_alphabetic()) { t.to_string() } else { format!("{t}mm") }).ok_or_else(bad) };
        Ok(Point { x: len(x)?, y: len(y)? })
    }

    /// A spot on net `name`: its first pad on a board, its first label, power port or port on a sheet.
    fn net_point(&self, name: &str) -> Result<Point, String> {
        let p = &self.session.project;
        if let Some(board) = self.board_index() {
            let b = p.boards.get(board).map(|x| &**x).ok_or("no such board")?;
            let ix = b.nets.iter().position(|n| n.name.eq_ignore_ascii_case(name)).ok_or_else(|| format!("no net `{name}` on this board (try the Navigator for the net names)"))?;
            return b.components.iter().flat_map(|c| &c.footprint.items).chain(b.items.iter().map(|i| &**i)).find_map(|i| match &i.kind {
                coppercraft_model::pcb::Kind::Pad(p) if p.net.or(i.net).is_some_and(|n| n.0 as usize == ix) => Some(p.at),
                _ => None,
            }).ok_or_else(|| format!("net `{name}` has no pads to jump to"));
        }
        let sheet = self.sheet_index().and_then(|i| p.sheets.get(i)).ok_or("no sheet is open")?;
        sheet.items.iter().find_map(|i| match &i.kind {
            coppercraft_model::sch::Kind::NetLabel(l) if l.text.eq_ignore_ascii_case(name) => Some(l.at),
            coppercraft_model::sch::Kind::PowerPort(q) if q.net.eq_ignore_ascii_case(name) => Some(q.at),
            coppercraft_model::sch::Kind::Port(q) if q.name.eq_ignore_ascii_case(name) => Some(q.at),
            _ => None,
        }).ok_or_else(|| format!("no net label, power port or port named `{name}` on this sheet"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{DocKind, planning, tools::Tool};

    #[test]
    fn another_project_forgets_planning_the_highlight_and_the_jump_history() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("a board tab");
        let bi = s.board_index().unwrap();
        s.session.run("pcb.outline.rect", json!({"board": bi, "a": [0, 0], "b": ["60mm", "30mm"]})).unwrap();
        s.dispatch("view.board_planning_mode");
        assert!(s.plan_on() && planning::is_on(bi));
        s.net_hl = Some((bi, coppercraft_model::pcb::NetId(0)));
        s.cross.net = Some("GND".into());
        s.tool = Tool::Wire { points: vec![] };
        s.drag = Some(Point { x: 1, y: 2 });
        s.drag_view = Some((Point { x: 1, y: 2 }, s.session.project.clone()));
        {
            let mut j = JUMPS.lock().unwrap_or_else(|e| e.into_inner());
            j.back.push((s.active, Point { x: 0, y: 0 }));
            j.forward.push((s.active, Point { x: 1, y: 1 }));
        }
        s.replace_project_session(coppercraft_engine::session());
        assert!(!planning::is_on(bi));
        assert_eq!(s.net_hl, None);
        assert_eq!(s.cross.net, None);
        assert!(matches!(s.tool, Tool::Select));
        assert_eq!((s.drag, s.drag_view), (None, None));
        assert!(s.live.is_none());
        let j = JUMPS.lock().unwrap_or_else(|e| e.into_inner());
        assert!(j.back.is_empty() && j.forward.is_empty());
    }
}
