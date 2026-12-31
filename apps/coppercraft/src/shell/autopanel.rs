//! Panels that come forward by themselves, from ui/panel_triggers.txt: Properties when a tool
//! starts or changes, a part is picked to place, or something is selected, Messages when a check or export set reports errors. Each
//! fires on the change, not every frame, so a tab the user picks afterwards stays picked. Agents in
//! front of the same tabs stays there.

use super::Shell;
use super::msgs::{Kind, Sev};
use super::tools::Tool;

const TRIGGERS: &str = include_str!("../../ui/panel_triggers.txt");

#[derive(Debug, PartialEq)]
enum When {
    Tool { except: Vec<String> },
    Select,
    Errors { kinds: Vec<Kind> },
}

fn rules() -> Vec<(When, String)> {
    TRIGGERS
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let (when, panel) = (f.next()?, f.next()?.to_string());
            let rest = f.collect::<Vec<_>>().join(" ");
            let list = |key: &str| rest.strip_prefix(key).map(|v| v.split(',').map(|s| s.trim().to_string()).collect::<Vec<_>>()).unwrap_or_default();
            let when = match when {
                "tool" => When::Tool { except: list("except=") },
                "select" => When::Select,
                "errors" => When::Errors {
                    kinds: list("kinds=").iter().filter_map(|k| match k.as_str() {
                        "drc" => Some(Kind::Drc),
                        "erc" => Some(Kind::Erc),
                        "output" => Some(Kind::Output),
                        "general" => Some(Kind::General),
                        _ => None,
                    }).collect(),
                },
                _ => return None,
            };
            Some((when, panel))
        })
        .collect()
}

/// What the last frame saw, to fire on changes only.
#[derive(Default)]
pub struct Auto {
    /// The running tool's name, so switching straight from one tool to another fires too.
    tool: Option<&'static str>,
    selected: bool,
    /// The newest error a trigger looks for, for this version of the messages: a check that runs
    /// again replaces its rows, so their number says little.
    error: u32,
    messages: (u32, usize),
}

impl Shell {
    /// Once a frame: bring forward the panels whose trigger changed since the last frame.
    pub(super) fn auto_panels(&mut self) {
        let tool = (self.tool != Tool::Select || self.st.tool.is_some()).then(|| self.mode_name().or_else(|| self.sch_tool_name()).unwrap_or(self.tool.name()));
        let selected = !self.session.selection.is_empty();
        let messages = self.messages.version();
        let error = if messages == self.auto.messages { self.auto.error } else {
            let kinds: Vec<Kind> = rules().into_iter().flat_map(|(w, _)| if let When::Errors { kinds } = w { kinds } else { vec![] }).collect();
            self.messages.items.iter().rev().find(|m| m.sev == Sev::Error && !m.suppressed && kinds.contains(&m.kind)).map_or(0, |m| m.no)
        };
        let mut show = vec![];
        for (when, panel) in rules() {
            // A board checked from its own panel lists what it found there: Messages does not cover it.
            let listed = || self.messages.items.iter().rev().find(|m| m.no == error).is_some_and(|m| m.kind == Kind::Drc) && self.docking.as_ref().is_some_and(|d| d.fronts_of_all().iter().any(|p| p.0 == "view.panel.pcb_rules_and_violations"));
            let fire = match &when {
                When::Tool { except } => tool.is_some_and(|t| self.auto.tool != Some(t) && !except.iter().any(|e| e == t)),
                When::Select => selected && !self.auto.selected && tool.is_none(),
                When::Errors { .. } => error > self.auto.error && !listed(),
            };
            if fire && !show.contains(&panel) {
                show.push(panel);
            }
        }
        self.auto = Auto { tool, selected, error, messages };
        for p in show {
            self.dock_offer(&p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::DocKind;

    #[test]
    fn triggers_parse_and_fire_once_on_each_change() {
        let r = rules();
        assert!(r.contains(&(When::Select, "view.panel.properties".into())));
        assert!(r.iter().any(|(w, p)| matches!(w, When::Errors { kinds } if kinds.contains(&Kind::Drc)) && p == "view.panel.messages"));
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        let shown = |s: &mut Shell| {
            s.auto_panels();
            std::mem::take(&mut s.dock_requests).into_iter().filter_map(|r| if let super::super::docking::Request::Offer(p) | super::super::docking::Request::Show(p) = r { Some(p) } else { None }).collect::<Vec<_>>()
        };
        shown(&mut s);
        // A route tool brings Properties forward once, not every frame.
        s.tool = Tool::Route { points: vec![], net: None, layer: 0 };
        assert_eq!(shown(&mut s), vec!["view.panel.properties".to_string()]);
        assert!(shown(&mut s).is_empty());
        // Straight from routing to placing vias: Properties comes forward again for the via's fields.
        s.tool = Tool::Via;
        assert_eq!(shown(&mut s), vec!["view.panel.properties".to_string()]);
        // Place Part is left to P,P (Components).
        s.tool = Tool::Select;
        shown(&mut s);
        s.tool = Tool::PlacePart { part: "RES-0603".into(), rotation: 0.0 };
        assert!(shown(&mut s).is_empty());
        s.tool = Tool::Select;
        shown(&mut s);
        // P,P on the board opens Components; picking a part there puts it in hand and brings
        // Properties forward with its placement fields.
        s.dispatch("pcb.place.component");
        assert!(matches!(s.tool, Tool::Select));
        assert_eq!(shown(&mut s), vec!["view.panel.components".to_string()]);
        let part = s.session.library.parts.first().expect("the standard library has parts").id.clone();
        s.pn_place(part);
        assert_eq!(shown(&mut s), vec!["view.panel.properties".to_string()]);
        s.tool = Tool::Select;
        shown(&mut s);
        // New DRC errors open Messages.
        s.messages.note(Sev::Error, Kind::Drc, "Clearance", "test".into());
        assert_eq!(shown(&mut s), vec!["view.panel.messages".to_string()]);
        assert!(shown(&mut s).is_empty());
    }
}
