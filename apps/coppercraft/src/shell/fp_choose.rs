//! Choose Footprint: one window that searches every library for the footprint a part links to
//! (part.footprint.use), or a placed component uses (sch.tools.footprint_manager.set). It shows
//! the pads, how they match the pins, and who else uses the footprint.
//!
//! Any window opens it with [`Shell::choose_footprint`]: which part or component it is for, and
//! what to do with the choice.

mod list;
mod land;
mod view;

use super::footprint_tools::names;
use super::{DocKind, Shell, panels};
use coppercraft_engine::Session;
use coppercraft_engine::commands::{choosefp, footprint, part_fp};
use coppercraft_model::pcb;
use list::{Found, List, Only, Row};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

/// What the footprint is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Target {
    /// A part, by id: one open in the editor, or one of a library.
    Part(String),
    /// A placed component, by designator.
    Component(String),
    /// A component on a board, by board and designator: only that one changes.
    Placed(usize, String),
}

#[derive(Clone, Debug)]
struct Choice {
    /// The footprint's name; blank for "No Footprint".
    name: String,
    /// `from`, and `library` where the name alone could mean another one.
    params: Value,
}

/// The selected footprint, looked up once when it is selected.
struct Detail {
    row: u32,
    library: String,
    footprint: pcb::Footprint,
    /// It is in the library the part is saved in, so linking copies nothing.
    here: bool,
    /// That library has another footprint of this name, which linking may not replace.
    clash: bool,
    /// The other parts that link to it.
    parts: Vec<String>,
    no_pad: Vec<String>,
    no_pin: Vec<String>,
    /// Another footprint with its name, and how this one differs.
    twin: Option<(pcb::Footprint, String)>,
    dims: land::Dims,
    params: Value,
}

pub struct Chooser {
    target: Target,
    pins: HashSet<String>,
    search: String,
    /// None until the first list is there: then what fits, if anything does.
    only: Option<Only>,
    list: Option<Arc<List>>,
    found: Found,
    job: Option<list::Work>,
    sel: Option<u32>,
    detail: Option<Detail>,
    /// Scroll to the selected row on the next frame.
    reveal: bool,
    /// The keyboard goes to the search box on the first frame.
    focus: bool,
    /// The other footprint of that name is outlined over this one.
    compare: bool,
    /// Set by the `fpc:ok` screenshot hook: press the main button on the next frame.
    ok: bool,
}

/// What was asked for in the window this frame.
#[derive(Default)]
struct Asked {
    close: bool,
    link: bool,
    none: bool,
    draw: bool,
    sizes: bool,
    file: bool,
}

fn pads(f: &pcb::Footprint) -> impl Iterator<Item = &pcb::Pad> {
    f.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(p) } else { None })
}

/// Has every pin a pad, and every named pad a pin?
fn fits(pins: &HashSet<String>, fp: &pcb::Footprint) -> bool {
    let mut seen: Vec<&str> = vec![];
    for p in pads(fp).filter(|p| !p.name.is_empty()) {
        if !pins.contains(&p.name) { return false }
        seen.push(&p.name);
    }
    seen.sort_unstable();
    seen.dedup();
    seen.len() == pins.len()
}

impl Target {
    fn name(&self) -> &str {
        match self { Target::Part(n) | Target::Component(n) | Target::Placed(_, n) => n }
    }

    /// The footprint a component on a board has now.
    fn placed<'a>(&self, s: &'a Session) -> Option<&'a pcb::Footprint> {
        let Target::Placed(board, d) = self else { return None };
        s.project.boards.get(*board)?.components.iter().find(|c| c.designator == *d).map(|c| &c.footprint)
    }

    /// The library part it is, and its pin numbers (a placed footprint's pad numbers).
    fn part(&self, s: &Session) -> (String, HashSet<String>) {
        let numbers = |p: &coppercraft_parts::Part| p.pins().map(|p| p.number.clone()).filter(|n| !n.is_empty()).collect();
        match self {
            Target::Part(id) => (id.clone(), s.editing.iter().find(|p| p.id == *id).or_else(|| s.library.get(id)).map(numbers).unwrap_or_default()),
            Target::Component(d) => {
                let c = s.project.sch_components().map(|(_, c)| c).find(|c| c.designator == *d);
                let from = c.map(|c| choosefp::chosen_part(c).unwrap_or(&c.lib_ref).to_string()).unwrap_or_default();
                (from, choosefp::component_pins(s, d).unwrap_or_default().into_iter().collect())
            }
            Target::Placed(..) => (String::new(), self.placed(s).map(|f| pads(f).map(|p| p.name.clone()).filter(|n| !n.is_empty()).collect()).unwrap_or_default()),
        }
    }
}

impl Chooser {
    fn new(s: &Session, target: Target, ctx: &egui::Context) -> Chooser {
        let (part, pins) = target.part(s);
        let name = s.editing.iter().find(|p| p.id == part).map(|p| &p.footprint).or_else(|| target.placed(s)).map(|f| f.name.as_str());
        let rows = list::rows(s, &part, name, |f| !pins.is_empty() && fits(&pins, f));
        Chooser { target, pins, search: String::new(), only: None, list: None, found: Found::default(), job: Some(list::Work::first(ctx, rows)), sel: None, detail: None, reveal: true, focus: true, compare: false, ok: false }
    }

    /// The filter in force.
    fn only(&self) -> Only {
        self.only.unwrap_or(Only::All)
    }

    /// Take what the search thread found, and start it again when the question changed since.
    fn work(&mut self, ctx: &egui::Context) {
        if let Some(done) = self.job.as_mut().and_then(|j| j.poll()) {
            self.job = None;
            if self.list.is_none() {
                self.only = Some(if done.1.fits > 0 { Only::Fits } else { Only::All });
                self.sel = done.0.rows.iter().position(|r| r.current).map(|i| i as u32);
                // It may be one that does not fit.
                if self.sel.is_some_and(|i| !done.0.rows[i as usize].fits) { self.only = Some(Only::All) }
            }
            self.list = Some(done.0);
            self.found = done.1;
        }
        let Some(list) = &self.list else { return };
        if self.job.is_none() && !self.found.answers(&self.search, self.only()) {
            self.job = Some(list::Work::next(ctx, list.clone(), &self.search, self.only()));
        }
        if self.job.is_none() && !self.sel.is_some_and(|i| self.found.shown.contains(&i)) {
            self.sel = self.found.shown.first().copied();
        }
    }

    /// Select the row `step` further down.
    fn step(&mut self, step: isize) {
        let shown = &self.found.shown;
        let at = self.sel.and_then(|i| shown.iter().position(|&s| s == i)).unwrap_or(0);
        self.sel = shown.get(at.saturating_add_signed(step).min(shown.len().saturating_sub(1))).copied();
        self.reveal = true;
    }

    fn row(&self) -> Option<&Row> {
        self.list.as_ref()?.rows.get(self.sel? as usize)
    }

    /// Look up the selected footprint, if that is another one now.
    fn look(&mut self, s: &Session) {
        if self.detail.as_ref().map(|d| d.row) == self.sel { return }
        self.detail = self.sel.zip(self.row()).and_then(|(row, r)| self.detail(s, row, r));
        self.compare = false;
    }

    fn detail(&self, s: &Session, row: u32, r: &Row) -> Option<Detail> {
        let own = s.project_lib_path();
        let same = footprint::listed(s, own.as_deref(), true, |n| n.eq_ignore_ascii_case(&r.name));
        let at = same.iter().position(|e| e.library == r.library && e.parts.first().copied() == r.part.as_deref())?;
        let e = &same[at];
        let from = e.parts.iter().rev().find(|id| s.library.get(id).is_some_and(|p| p.footprint == *e.footprint));
        let params = from.map_or_else(|| json!({"from": r.name, "library": e.library}), |id| json!({"from": id}));
        let id = self.target.name();
        let file = match &self.target { Target::Part(_) => part_fp::save_path(s, id), Target::Component(_) | Target::Placed(..) => own.clone() };
        let home = |e: &footprint::Listed| e.library != "Built-in" && e.file == file.as_deref();
        let here = home(e);
        // One that only this part links to is replaced.
        let clash = !here && !matches!(self.target, Target::Placed(..)) && same.iter().any(|o| home(o) && o.footprint != e.footprint && !(matches!(self.target, Target::Part(_)) && o.parts == [id]));
        let twin = (0..same.len()).filter(|&i| i != at).min_by_key(|&i| same[i].footprint == e.footprint)
            .map(|i| (same[i].footprint.clone(), land::twins(&r.name, same.len(), e.footprint, same[i].footprint, same[i].library)));
        let (no_pad, no_pin) = choosefp::pairing(self.pins.iter().map(String::as_str), e.footprint);
        Some(Detail {
            row, here, clash, no_pad, no_pin, twin, params,
            library: e.library.into(),
            parts: e.parts.iter().filter(|p| **p != id).map(|p| p.to_string()).collect(),
            footprint: e.footprint.clone(),
            dims: land::Dims::of(e.footprint),
        })
    }

    /// The main button's words, and whether it can be pressed.
    fn action(&self) -> (String, bool) {
        let verb = if matches!(self.target, Target::Part(_)) { "Link" } else { "Use" };
        // While a search runs, the selection is about to change.
        let settled = self.job.is_none() && self.found.answers(&self.search, self.only());
        let Some(d) = self.detail.as_ref().filter(|_| settled) else { return (format!("{verb} Footprint"), false) };
        // A part being made may be unfinished; a placed component must match to stay wired.
        (format!("{verb} {}", d.footprint.name), !d.clash && (matches!(self.target, Target::Part(_)) || d.no_pad.is_empty() && d.no_pin.is_empty()))
    }

    /// What the main button will do, in the footer.
    fn status(&self) -> String {
        let Some(d) = &self.detail else { return String::new() };
        let to = if d.here { "Nothing is copied." } else { "A copy of it goes into the project library." };
        match &self.target {
            Target::Part(_) if d.clash => format!("The part's library has another {}. Link to that one, or rename one of them first.", d.footprint.name),
            Target::Component(_) if d.clash => format!("The project library has another {}. Use that one, or rename one of them first.", d.footprint.name),
            Target::Part(_) if d.here => format!("The part will link to it. {to}"),
            Target::Part(_) => "A copy goes into the part's library when it is saved, and the part links to that.".into(),
            Target::Component(c) if !self.action().1 => format!("Its pads must match the pins of {c}"),
            Target::Component(c) => format!("{c} will use it. {to}"),
            Target::Placed(_, c) if !self.action().1 => format!("Its pads must match those of {c}"),
            Target::Placed(_, c) => format!("{c} will use it on this board. The schematic keeps its own."),
        }
    }
}

impl Shell {
    #[cfg(test)]
    pub(super) fn fp_choose_target(&self) -> Option<&Target> {
        self.align.footprint.as_ref().map(|c| &c.target)
    }

    /// Open the Choose Footprint window for `target`, which is linked to the choice.
    /// Nothing happens when the user cancels.
    pub(super) fn choose_footprint(&mut self, target: Target) {
        self.align.footprint = Some(Chooser::new(&self.session, target, self.jobs.ctx()));
    }

    /// Give `target` the footprint chosen. A part open in the editor is changed there, and saved
    /// with it; another one is changed in its library at once. False, with the reason in
    /// Messages, when it was refused.
    fn link_footprint(&mut self, target: &Target, choice: &Choice) -> bool {
        let mut params = choice.params.clone();
        let done = match target {
            Target::Part(id) => {
                params["part"] = json!(id);
                self.engine("part.footprint.use", params)
            }
            Target::Component(d) => {
                params["designators"] = json!([d]);
                if let Some(o) = params.as_object_mut() {
                    let from = o.remove("from").unwrap_or_default();
                    o.insert("footprint".into(), from);
                }
                self.engine("sch.tools.footprint_manager.set", params)
            }
            Target::Placed(board, d) => self.engine("pcb.component.set", json!({"board": board, "designator": d, "footprint": params["from"]})),
        };
        let Some(out) = done else { return false };
        for w in out["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            self.messages.push(w.to_string());
        }
        if let (Target::Part(id), Some(path)) = (target, out["path"].as_str()) {
            self.messages.push(format!("{id} {} (saved in {path})", if choice.name.is_empty() { "has no footprint now".into() } else { format!("links to {}", choice.name) }));
            self.lib_saved(id, &out);
        }
        true
    }

    pub(super) fn footprint_window(&mut self, ctx: &egui::Context) {
        let Some(mut c) = self.align.footprint.take() else { return };
        c.work(ctx);
        c.look(&self.session);
        let mut asked = view::show(ctx, &mut c);
        asked.link |= std::mem::take(&mut c.ok);
        let choice = if asked.none {
            Some(Choice { name: String::new(), params: json!({"from": ""}) })
        } else if asked.link && c.action().1 {
            c.detail.as_ref().map(|d| Choice { name: d.footprint.name.clone(), params: d.params.clone() })
        } else if asked.file {
            let file: Option<PathBuf> = super::dialog::FileDialog::new().set_title("Choose a footprint").add_filter("KiCad footprint", &["kicad_mod"]).pick_file();
            file.map(|f| Choice { name: f.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), params: json!({"from": f}) })
        } else {
            None
        };
        match choice {
            Some(choice) if self.link_footprint(&c.target, &choice) => {}
            _ if asked.draw || asked.sizes => self.make_footprint(&c.target, asked.sizes),
            _ if !asked.close => self.align.footprint = Some(c),
            _ => {}
        }
    }

    /// New Footprint, or From Datasheet Sizes: in the part's own tab when it is open, since that
    /// is where its footprint is made, else a footprint on its own.
    fn make_footprint(&mut self, target: &Target, sizes: bool) {
        // The list of parts with no footprint would cover the editor.
        self.align.need = None;
        match target {
            Target::Part(id) if sizes && self.session.editing.iter().any(|p| p.id == *id) => self.lib_show(id, DocKind::Pcb),
            _ => {
                self.fp_new(None);
                self.messages.push(format!("When it is saved, choose it for {}", target.name()));
            }
        }
        if sizes {
            self.pn.pe.wizard = Some(panels::Wizard::pick());
        }
    }

    /// Screenshot hooks: `fpc:open` (the part being edited), `fpc:open=R1` (a component),
    /// `fpc:part=ID` (a library part), `fpc:search=TEXT`, `fpc:sel=NAME@LIBRARY`, `fpc:compare`, `fpc:ok`.
    pub(super) fn footprint_dev(&mut self, c: &str) -> bool {
        let Some(c) = c.strip_prefix("fpc:") else { return false };
        let (what, value) = c.split_once('=').unwrap_or((c, ""));
        let target = match what {
            "open" if value.is_empty() => self.session.editing.last().map(|p| Target::Part(p.id.clone())),
            "open" => Some(Target::Component(value.into())),
            "part" => Some(Target::Part(value.into())),
            _ => None,
        };
        if let Some(target) = target {
            self.choose_footprint(target);
        }
        let ctx = self.jobs.ctx().clone();
        let Some(d) = self.align.footprint.as_mut() else { return false };
        match what {
            "search" => d.search = value.into(),
            "compare" => d.compare = true,
            "ok" => d.ok = true,
            _ => {}
        }
        // The next hook, and the picture, find the list done.
        while { d.work(&ctx); d.job.is_some() } {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        if what == "sel" {
            let (name, library) = value.split_once('@').unwrap_or((value, ""));
            d.sel = d.list.iter().flat_map(|l| &l.rows).position(|r| r.name == name && (library.is_empty() || r.library == library)).map(|i| i as u32);
        }
        d.look(&self.session);
        d.compare |= what == "compare";
        true
    }
}

#[cfg(test)]
mod tests;
