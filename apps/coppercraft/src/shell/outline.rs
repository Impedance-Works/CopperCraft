//! The UI's menus, Active Bar groups and panels are data (`apps/coppercraft/ui/*.txt`), so the
//! whole Altium-equivalent surface exists from day one and each command lights up as it is built.
//!
//! Format: two spaces of indent per level; a line is `Label  command.id  key=value...` with
//! fields split on two or more spaces; a line with children has no command; `---` separates;
//! `#` starts a comment. A release leaves out what is not built ([`Ui::leave_out_soon`]).

use super::soon;
use coppercraft_keymap::Context;
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub label: String,
    pub command: Option<String>,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
    pub separator: bool,
    /// Char index of the underlined accelerator letter, set by `accel::assign`.
    pub accel: Option<usize>,
}

impl Node {
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// Every command under this node, depth first.
    pub fn commands<'a>(&'a self, out: &mut Vec<&'a str>) {
        if let Some(c) = &self.command {
            out.push(c);
        }
        for c in &self.children {
            c.commands(out);
        }
    }
}

pub fn parse(src: &str) -> Result<Vec<Node>, String> {
    // (depth, node) stack; finished children fold into their parent as the depth drops.
    let mut stack: Vec<(usize, Node)> = Vec::new();
    let mut roots = Vec::new();
    let fold = |stack: &mut Vec<(usize, Node)>, roots: &mut Vec<Node>, depth: usize| {
        while stack.last().is_some_and(|(d, _)| *d >= depth) {
            let (_, n) = stack.pop().unwrap();
            match stack.last_mut() {
                Some((_, parent)) => parent.children.push(n),
                None => roots.push(n),
            }
        }
    };
    for (no, raw) in src.lines().enumerate() {
        let line = raw.split(" #").next().unwrap_or(raw).trim_end();
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if indent % 2 != 0 {
            return Err(format!("line {}: indent of {indent} is not a multiple of two", no + 1));
        }
        let depth = indent / 2;
        if depth > stack.last().map_or(0, |(d, _)| d + 1) {
            return Err(format!("line {}: indented more than one level", no + 1));
        }
        fold(&mut stack, &mut roots, depth);
        let text = line.trim_start();
        let node = if text == "---" {
            Node { label: String::new(), command: None, attrs: vec![], children: vec![], separator: true, accel: None }
        } else {
            let mut fields = split_fields(text).into_iter();
            let label = fields.next().unwrap_or_default();
            let (mut command, mut attrs) = (None, vec![]);
            for f in fields {
                match f.split_once('=') {
                    Some((k, v)) => attrs.push((k.to_string(), v.to_string())),
                    None if command.is_none() => command = Some(f),
                    None => return Err(format!("line {}: unexpected field `{f}`", no + 1)),
                }
            }
            Node { label, command, attrs, children: vec![], separator: false, accel: None }
        };
        stack.push((depth, node));
    }
    fold(&mut stack, &mut roots, 0);
    Ok(roots)
}

/// Fields are split on runs of two or more spaces, so labels keep their single spaces.
/// `key=value` attributes may also follow one space (`cmd icon=wire`).
fn split_fields(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for chunk in text.split("  ").map(str::trim).filter(|s| !s.is_empty()) {
        if out.is_empty() {
            out.push(chunk.to_string());
            continue;
        }
        out.extend(chunk.split(' ').filter(|s| !s.is_empty()).map(str::to_string));
    }
    out
}

/// A library editor's menu bar: the editor's File, Edit, View and Project, its own menus (Place, Tools,
/// Reports), then Window and Help.
fn library_menus(base: &[Node], own: Vec<Node>) -> Vec<Node> {
    let pick = |names: &[&str]| base.iter().filter(|n| names.contains(&n.label.as_str())).cloned().collect::<Vec<_>>();
    let mut out = pick(&["File", "Edit", "View", "Project"]);
    out.extend(own);
    out.extend(pick(&["Window", "Help"]));
    out
}

/// Put the panels that work in `editor` ("sch" or "pcb") at the top of View > Panels.
fn list_panels(menus: &mut [Node], panels: &[Node], editor: &str) {
    let list = menus.iter_mut().filter(|m| m.label == "View").flat_map(|m| &mut m.children).find(|n| n.label == "Panels").expect("a View > Panels menu");
    list.children.splice(0..0, panels.iter().filter(|p| super::docking::panel_works_in(p, editor)).cloned());
}

pub struct Ui {
    pub sch_menus: Vec<Node>,
    pub pcb_menus: Vec<Node>,
    /// The Schematic Library and PCB Library editors' menu bars (symbol and footprint tabs).
    pub schlib_menus: Vec<Node>,
    pub pcblib_menus: Vec<Node>,
    pub sch_bar: Vec<Node>,
    pub pcb_bar: Vec<Node>,
    /// The Active Bar of Board Planning Mode (shell/planning.rs).
    pub plan_bar: Vec<Node>,
    pub panels: Vec<Node>,
    /// The commands [`Ui::leave_out_soon`] took out, so their shortcuts can go too.
    left_out: HashSet<String>,
}

/// Take what is not built in the editor `ctx` out of `nodes`, then the groups and separators left with nothing to hold.
fn prune(nodes: &mut Vec<Node>, ctx: Context) {
    nodes.retain_mut(|n| {
        let group = !n.children.is_empty();
        prune(&mut n.children, ctx);
        if group { !n.children.is_empty() } else { n.command.as_deref().is_none_or(|c| soon::is_built_in(c, ctx)) }
    });
    let mut last = true;
    nodes.retain(|n| {
        let keep = !(n.separator && last);
        if keep {
            last = n.separator;
        }
        keep
    });
    if nodes.last().is_some_and(|n| n.separator) {
        nodes.pop();
    }
}

impl Ui {
    pub fn load() -> Self {
        let p = |name: &str, src: &str| parse(src).unwrap_or_else(|e| panic!("ui/{name}: {e}"));
        let panels = p("panels.txt", include_str!("../../ui/panels.txt"));
        let mut sch_menus = p("menus/schematic.txt", include_str!("../../ui/menus/schematic.txt"));
        let mut pcb_menus = p("menus/pcb.txt", include_str!("../../ui/menus/pcb.txt"));
        list_panels(&mut sch_menus, &panels, "sch");
        list_panels(&mut pcb_menus, &panels, "pcb");
        Self {
            schlib_menus: library_menus(&sch_menus, p("menus/schlib.txt", include_str!("../../ui/menus/schlib.txt"))),
            pcblib_menus: library_menus(&pcb_menus, p("menus/pcblib.txt", include_str!("../../ui/menus/pcblib.txt"))),
            sch_menus,
            pcb_menus,
            sch_bar: p("activebar/schematic.txt", include_str!("../../ui/activebar/schematic.txt")),
            pcb_bar: p("activebar/pcb.txt", include_str!("../../ui/activebar/pcb.txt")),
            plan_bar: p("activebar/planning.txt", include_str!("../../ui/activebar/planning.txt")),
            panels,
            left_out: HashSet::new(),
        }
    }

    /// The release's view: only what is built.
    pub fn leave_out_soon(&mut self) {
        self.left_out = self.commands().into_iter().filter(|c| !soon::is_built(c)).map(str::to_string).collect();
        for list in [&mut self.sch_menus, &mut self.schlib_menus, &mut self.sch_bar] {
            prune(list, Context::Schematic);
        }
        for list in [&mut self.pcb_menus, &mut self.pcblib_menus, &mut self.pcb_bar, &mut self.plan_bar] {
            prune(list, Context::Pcb);
        }
        prune(&mut self.panels, Context::Any);
    }

    /// Whether this view leaves out `command` in the editor `ctx` stands for.
    pub fn leaves_out(&self, command: &str, ctx: Context) -> bool {
        self.left_out.contains(command) || !self.left_out.is_empty() && soon::is_built(command) && !soon::is_built_in(command, ctx)
    }

    pub fn all(&self) -> impl Iterator<Item = &Node> {
        [&self.sch_menus, &self.pcb_menus, &self.schlib_menus, &self.pcblib_menus, &self.sch_bar, &self.pcb_bar, &self.plan_bar, &self.panels].into_iter().flatten()
    }

    pub fn commands(&self) -> Vec<&str> {
        let mut out = vec![];
        for n in self.all() {
            n.commands(&mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nests_and_reads_fields() {
        let t = parse("File\n  New\n    Schematic  app.new.sch  icon=sheet\n  ---\n  Exit  app.exit\nEdit\n  Undo  edit.undo\n").unwrap();
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].children.len(), 3);
        let s = &t[0].children[0].children[0];
        assert_eq!((s.label.as_str(), s.command.as_deref(), s.attr("icon")), ("Schematic", Some("app.new.sch"), Some("sheet")));
        assert!(t[0].children[1].separator);
    }

    #[test]
    fn rejects_bad_indent() {
        assert!(parse("File\n   New  a.b\n").is_err());
        assert!(parse("File\n    New  a.b\n").is_err());
    }
}

#[cfg(test)]
mod coverage {
    use super::Ui;

    /// View > Panels in every editor is panels.txt for that editor, then Explorer (a view of
    /// Projects, not a panel) and Reset Panel Layout, which has no submenu of its own any more.
    #[test]
    fn view_panels_lists_every_panel_of_the_editor() {
        let ui = Ui::load();
        for (menus, editor) in [(&ui.sch_menus, "sch"), (&ui.pcb_menus, "pcb"), (&ui.schlib_menus, "sch"), (&ui.pcblib_menus, "pcb")] {
            let view = &menus.iter().find(|m| m.label == "View").unwrap().children;
            let rows = &view.iter().find(|n| n.label == "Panels").unwrap().children;
            let mut want: Vec<_> = ui.panels.iter().filter(|p| super::super::docking::panel_works_in(p, editor)).map(|p| p.command.as_deref()).collect();
            want.extend([Some("view.panel.explorer"), None, Some("view.workspace_panels.reset_panel_layout")]);
            assert_eq!(rows.iter().map(|n| n.command.as_deref()).collect::<Vec<_>>(), want, "{editor}");
            assert!(rows[rows.len() - 2].separator);
            assert!(view.iter().all(|n| n.label != "Workspace Panels"));
        }
    }

    /// Keys that act on what is being placed or dragged and have no menu item in Altium either
    /// (L flips the part's side while it is on the cursor).
    const KEY_ONLY: &[&str] = &["pcb.layer.flip"];

    /// Every shortcut in the Altium keymap reaches something in the menus or the Active Bar.
    #[test]
    fn every_keymap_command_is_in_the_ui() {
        let ui = Ui::load();
        let cmds = ui.commands();
        let map = coppercraft_keymap::Keymap::from_toml(super::super::keys::ALTIUM).unwrap();
        let missing: Vec<_> = map.bindings.iter().map(|b| b.command.as_str()).filter(|c| !matches!(*c, "app.cancel" | "place.backspace" | "place.enter") && !KEY_ONLY.contains(c) && !cmds.contains(c)).collect();
        assert!(missing.is_empty(), "keymap commands with no menu or tool: {missing:?}");
    }

    /// A built command must be reachable, or BUILT has a stale id.
    #[test]
    fn every_built_command_is_in_the_ui() {
        let ui = Ui::load();
        let cmds = ui.commands();
        let stale: Vec<_> = super::super::soon::BUILT.iter().filter(|c| **c != "app.cancel" && !KEY_ONLY.contains(*c) && !cmds.contains(c)).collect();
        assert!(stale.is_empty(), "BUILT ids not in the UI data: {stale:?}");
    }

    /// Each panel has a dock and the editors it belongs to.
    #[test]
    fn panels_name_a_dock() {
        for p in Ui::load().panels {
            assert!(matches!(p.attr("dock"), Some("left" | "right" | "bottom")), "{}", p.label);
            assert!(p.command.as_deref().is_some_and(|c| c.starts_with("view.panel.")), "{}", p.label);
        }
    }
}
