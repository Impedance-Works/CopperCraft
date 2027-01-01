//! Footprints on their own in the editor: starting one, opening the one a part links to, making
//! a copy for one part, and the rename, copy and delete questions of the Projects panel. The
//! `footprint.*` commands do the work.

use super::dialog::{Part, Popup, Size, button, field, main_button};
use super::{DocKind, Shell};
use coppercraft_engine::commands::{footprint, part_fp};
use egui::{RichText, Ui};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;

pub(super) mod save;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum What {
    Rename,
    Copy,
    Delete,
    /// It cannot be deleted while parts link to it.
    InUse,
}

/// A question about one footprint of a library.
pub(super) struct Ask {
    pub what: What,
    name: String,
    /// The params that name it for the `footprint.*` commands.
    which: Value,
    /// Open and never saved.
    unsaved: bool,
    /// The library's title in the Projects panel.
    library: String,
    parts: Vec<String>,
    /// The new name.
    pub to: String,
    pub error: String,
}

impl Ask {
    pub fn new(what: What, name: &str, which: Value, unsaved: bool, library: &str, parts: &[String]) -> Ask {
        let to = if what == What::Copy { format!("{name}-COPY") } else { name.to_string() };
        Ask { what, name: name.into(), which, unsaved, library: library.into(), parts: parts.to_vec(), to, error: String::new() }
    }

    /// The window's title and its main button.
    fn words(&self) -> (String, &'static str) {
        match self.what {
            What::Rename => ("Rename Footprint".into(), "Rename"),
            What::Copy => ("Copy Footprint".into(), "Make a Copy"),
            What::Delete => ("Delete Footprint".into(), "Delete"),
            What::InUse => (format!("{} is in use", self.name), "Show the Parts"),
        }
    }
}

/// "A, B and C", up to six names.
pub(super) fn names(parts: &[String]) -> String {
    match parts {
        [] => "no part".into(),
        [one] => one.clone(),
        [most @ .., last] if parts.len() <= 6 => format!("{} and {last}", most.join(", ")),
        _ => format!("{} and {} more", parts[..5].join(", "), parts.len() - 5),
    }
}

/// "A links", "A and B link".
pub(super) fn parts_text(parts: &[String], one: &str, several: &str) -> String {
    format!("{} {}", names(parts), if parts.len() == 1 { one } else { several })
}

impl Shell {
    /// Start a footprint of its own in `library` (None: the project's), named PCBComponent_1
    /// (then _2...) as Altium names a new library footprint.
    pub(super) fn fp_new(&mut self, library: Option<&str>) {
        let s = &self.session;
        let taken = |n: &str| s.editing.iter().any(|p| p.footprint.name.eq_ignore_ascii_case(n)) || !footprint::listed(s, None, true, |have| have.eq_ignore_ascii_case(n)).is_empty();
        let name = (1..).map(|n| format!("PCBComponent_{n}")).find(|n| !taken(n)).expect("a free name");
        if self.engine("footprint.new", json!({"name": name, "library": library})).is_some() {
            self.lib_show(&footprint::id_of(&name), DocKind::Pcb);
            self.pe_command("part.tool.pad");
            self.messages.push(format!("New footprint {name}: place pads (P,P), silkscreen lines (P,L) and arcs (P,A), set the reference (E,F,C), then Save to the library. Parts link to it afterwards"));
        }
    }

    /// Open a library footprint in its own tab. `from`: the part it was opened from, which its
    /// tab then offers a copy for.
    pub(super) fn fp_open(&mut self, which: Value, from: Option<&str>) {
        self.fp_forget_closed();
        let Some(v) = self.engine("footprint.open", which) else { return };
        let id = v["part"].as_str().unwrap_or_default().to_string();
        self.pn.fp_from.remove(&id);
        if let Some(part) = from {
            self.pn.fp_from.insert(id.clone(), part.into());
        }
        if let Some(note) = v["note"].as_str() {
            self.messages.push(note.to_string());
        }
        self.lib_show(&id, DocKind::Pcb);
    }

    /// Open the footprint that library part `id` links to. False when the part has none, holds
    /// edits of its own to it, or is built in, so its own tab is the one to show.
    pub(super) fn fp_open_linked(&mut self, id: &str) -> bool {
        let s = &self.session;
        let Some(p) = s.library.get(id).filter(|p| s.project_parts.contains(&p.id) || s.pinned.contains_key(&p.id)) else { return false };
        if p.footprint.name.is_empty() || s.editing.iter().any(|o| o.id == p.id && o.footprint != p.footprint) {
            return false;
        }
        let (part, name) = (p.id.clone(), p.footprint.name.clone());
        self.fp_open(json!({"footprint": name, "part": part}), Some(&part));
        true
    }

    /// The line across the top of a footprint's canvas: which parts link to it, and a button that
    /// gives the part it was opened from a copy of its own.
    pub(super) fn fp_banner(&mut self, ui: &mut Ui) {
        let Some((part, false)) = self.pe_active() else { return };
        let users = self.lib_shared(&part);
        if users.is_empty() {
            return;
        }
        let name = &part.footprint.name;
        let (text, copy_for) = if footprint::is_footprint(&part.id) {
            let from = self.pn.fp_from.get(&part.id).filter(|f| users.len() > 1 && users.contains(f)).cloned();
            (format!("{name} is used by {}. Saving changes {}.", names(&users), if users.len() == 1 { "that part" } else { "them all" }), from)
        } else {
            (format!("{name} is also used by {}. Saving changes {} too.", names(&users), if users.len() == 1 { "it" } else { "them" }), Some(part.id.clone()))
        };
        let t = Tokens::get();
        let mut copy = false;
        // The side panels float over its ends, so the words keep between them.
        let all = ui.available_rect_before_wrap();
        let free = super::docking::uncovered().filter(|f| f.width() > 100.0).unwrap_or(all);
        egui::Panel::top("fp_banner").frame(egui::Frame::NONE.fill(t.panel).inner_margin(egui::Margin::symmetric(0, 6))).resizable(false).show(ui, |ui| {
            let row = egui::Rect::from_min_size(egui::pos2(free.left().max(all.left()) + 12.0, ui.cursor().top()), egui::vec2(free.width().min(all.width()) - 24.0, 28.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(row).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
                if let Some(p) = &copy_for {
                    copy = button(ui, &format!("Make a Copy for {p} Only")).on_hover_text("Its edits then change no other part").clicked();
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(RichText::new(text).color(t.text)).truncate()));
            });
        });
        if let (true, Some(p)) = (copy, copy_for) {
            self.fp_copy_for(&p);
        }
    }

    /// Give `part` its own copy of the footprint in the active tab, with the edits made to it
    /// there, and show that. The shared one goes back to how it is saved.
    pub(super) fn fp_copy_for(&mut self, part: &str) {
        let Some((shown, _)) = self.pe_active() else { return };
        let Some(copy) = self.fp_take_copy(part, &shown.id) else { return };
        self.lib_show(part, DocKind::Pcb);
        self.messages.push(format!("{part} has its own footprint now, {copy}; Save puts it in the library, and {} stays as it was for the other parts", shown.footprint.name));
    }

    /// Give `part` a copy of the footprint open as `shown`, with the edits made to it there, in
    /// one undo step. One open on its own closes. Returns the copy's name.
    fn fp_take_copy(&mut self, part: &str, shown: &str) -> Option<String> {
        let v = self.engine("part.footprint.copy", json!({"part": part, "edits": footprint::is_footprint(shown)}))?;
        if let Some(key) = self.session.editing.iter().find(|p| p.id.eq_ignore_ascii_case(part)).map(|p| p.key()) {
            self.closed_part_tabs.retain(|(id, _)| *id != key);
        }
        Some(v["footprint"].as_str().unwrap_or_default().to_string())
    }

    /// Select the components with this footprint on the first board that has any, and zoom to them.
    pub(super) fn fp_find_on_board(&mut self, name: &str) {
        let placed = part_fp::placed(&self.session, name);
        let Some(&(board, _)) = placed.first() else {
            let line = format!("No board has a component with footprint {name}");
            self.notice_action(line.clone());
            self.messages.push(line);
            return;
        };
        let on: Vec<(u64, _)> = self.session.project.boards[board].components.iter().filter(|c| c.footprint.name.eq_ignore_ascii_case(name)).map(|c| (c.id.0, crate::view::footprint_box(c))).collect();
        self.pn_open_doc(DocKind::Pcb, board);
        let items: Vec<Value> = on.iter().map(|(id, _)| json!({"in": "board", "board": board, "id": id})).collect();
        self.engine("edit.select", json!({"items": items}));
        if let Some(r) = on.into_iter().map(|(_, r)| r).reduce(|a, b| a.union(b)) {
            self.pn_zoom_to(r.inflate(2_000_000));
        }
        let more = placed.iter().filter(|p| p.0 != board).count();
        self.messages.push(format!("{name}: {} selected{}", names(&placed.iter().filter(|p| p.0 == board).map(|p| p.1.clone()).collect::<Vec<_>>()), if more > 0 { format!("; {more} more on other boards") } else { String::new() }));
    }

    /// The Rename, Copy, Delete and In Use windows, and the question before a save.
    pub(super) fn fp_prompt(&mut self, ctx: &egui::Context) {
        self.fp_save_window(ctx);
        let Some(mut a) = self.pn.fp_ask.take() else { return };
        let (title, action) = a.words();
        let (mut go, mut cancel) = (false, false);
        let ready = match a.what {
            What::Rename | What::Copy => !a.to.trim().is_empty() && a.to.trim() != a.name,
            What::Delete | What::InUse => true,
        };
        let subtitle = if a.what == What::InUse { "" } else { a.name.as_str() };
        let (it, to) = if a.parts.len() == 1 { ("it", "links") } else { ("them", "link") };
        let shown = Popup { id: "fp_prompt", title: &title, subtitle, size: Size::Small }.show_modal(ctx, |ui, at| match at {
            Part::Body => match a.what {
                What::Rename | What::Copy => {
                    ui.label(if a.what == What::Rename { "New name" } else { "Name of the copy" });
                    let r = field(ui, &mut a.to, ui.available_width());
                    if !r.has_focus() && a.error.is_empty() && !r.lost_focus() {
                        r.request_focus();
                    }
                    ui.label(match (a.what, a.unsaved) {
                        (What::Copy, _) => "No part links to the copy until one is given it. Save puts it in the library.",
                        (_, true) => "It is not in a library until you save it.",
                        _ => "Parts and placed components stay linked. The library file is changed at once.",
                    });
                }
                What::Delete => drop(ui.label(match a.unsaved {
                    true => format!("{} was never saved. Close it and lose the drawing?", a.name),
                    false => format!("Delete {} from the library {}? Undo does not bring it back.", a.name, a.library),
                })),
                What::InUse => drop(ui.label(format!("{} to it. Choose another footprint for {it} first, then delete it.", parts_text(&a.parts, to, to)))),
            },
            Part::Buttons => {
                go |= main_button(ui, action, ready).clicked();
                cancel |= button(ui, if a.what == What::InUse { "Close" } else { "Cancel" }).clicked();
            }
            Part::Status => {
                if !a.error.is_empty() {
                    ui.colored_label(Tokens::get().error, &a.error);
                }
            }
        });
        if (go || shown.enter) && ready {
            self.fp_answer(a);
        } else if !cancel && !shown.close {
            self.pn.fp_ask = Some(a);
        }
    }

    pub(super) fn fp_answer(&mut self, mut a: Ask) {
        // Another library's footprint of the same name can be open too: only this library's own counts.
        let id = footprint::open_id(&self.session, &a.which);
        let key = self.session.editing.iter().find(|p| Some(&p.id) == id.as_ref()).map(|p| p.key());
        let with = |key: &str, v: &str| {
            let mut p = a.which.clone();
            p[key] = json!(v.trim());
            p
        };
        let done = match a.what {
            What::Rename => self.engine("footprint.rename", with("to", &a.to)).map(|_| {
                let new = self.session.editing.iter().find(|p| Some(p.key()) == key).map(|p| p.id.clone());
                let (Some(id), Some(new)) = (&id, new) else { return self.rebuild_docs() };
                if let Some(from) = self.pn.fp_from.remove(id) {
                    self.pn.fp_from.insert(new.clone(), from);
                }
                if self.pn.fp_asked.remove(id) {
                    self.pn.fp_asked.insert(new.clone());
                }
                let shown = key.is_some_and(|k| self.docs.get(self.active).is_some_and(|d| matches!(&d.key, super::DocKey::Part(_, key) if *key == k)));
                if shown && !self.home.active { self.lib_show(&new, DocKind::Pcb) } else { self.rebuild_docs() }
            }),
            What::Copy => self.engine("footprint.open", with("as", &a.to)).map(|v| self.lib_show(v["part"].as_str().unwrap_or_default(), DocKind::Pcb)),
            What::Delete => self.fp_delete(&a, id),
            What::InUse => {
                self.pn_show_parts(&a.library, &a.parts);
                Some(())
            }
        };
        if done.is_none() {
            a.error = self.messages.items.last().map(|m| m.text.clone()).unwrap_or_default();
            self.pn.fp_ask = Some(a);
        }
    }

    /// Close the footprint if it is open, then take it out of its library.
    fn fp_delete(&mut self, a: &Ask, open: Option<String>) -> Option<()> {
        let shown = self.pe_active().is_some_and(|(p, _)| Some(&p.id) == open.as_ref());
        if let Some(open) = &open {
            self.engine("part.close", json!({"part": open}))?;
        }
        if !a.unsaved && self.engine("footprint.delete", a.which.clone()).is_none() {
            // Refused: what was open comes back.
            if let Some(open) = &open {
                self.session.undo();
                self.rebuild_docs();
                if shown {
                    self.lib_show(open, DocKind::Pcb);
                }
            }
            return None;
        }
        self.rebuild_docs();
        if self.pn_none_open() {
            self.home_show();
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::pcb;

    /// A saved project whose parts A and B link to LAND, with C linking to nothing.
    pub(super) fn bench(name: &str) -> (Shell, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("coppercraft-fptools-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Shell::new(&egui::Context::default(), None);
        let mut run = |id: &str, v: Value| s.session.run(id, v).unwrap();
        run("project.save", json!({"path": dir.join("t.ccprj")}));
        run("footprint.new", json!({"name": "LAND"}));
        run("part.pad.add", json!({"part": "footprint:LAND", "at": [0, 0], "size": ["1mm", "1mm"]}));
        run("footprint.save", json!({"footprint": "LAND"}));
        run("part.close", json!({"part": "footprint:LAND"}));
        for id in ["A", "B", "C"] {
            run("part.new", json!({"id": id}));
            run("part.pin.add", json!({"part": id, "at": [0, 0], "side": "left", "number": "1"}));
            if id != "C" {
                run("part.footprint.use", json!({"part": id, "from": "footprint:LAND"}));
            }
            run("part.save", json!({"part": id}));
            run("part.close", json!({"part": id}));
        }
        s.rebuild_docs();
        (s, dir)
    }

    pub(super) fn pads(f: &pcb::Footprint) -> usize {
        f.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Pad(_))).count()
    }

    fn tabs(s: &Shell) -> Vec<&str> {
        s.docs.iter().filter(|d| d.page.part().is_some()).map(|d| d.name.as_str()).collect()
    }

    #[test]
    fn a_new_footprint_has_one_tab_and_no_part() {
        let (mut s, dir) = bench("new");
        s.dispatch("app.new.library.pcb_library");
        assert_eq!(tabs(&s), ["PCBComponent_1 Footprint"]);
        s.pe_click(coppercraft_model::geom::pt(0, 0), true, 10_000);
        s.dispatch("app.save");
        s.dispatch("app.new.library.pcb_library");
        assert_eq!(tabs(&s), ["PCBComponent_1 Footprint", "PCBComponent_2 Footprint"]);
        let v = s.session.run("footprint.list", json!({"query": "PCBComponent"})).unwrap();
        assert_eq!((&v["count"], &v["footprints"][0]["parts"]), (&json!(1), &json!([])));
        // Renamed before it is saved: the same tab, under the new name.
        let mut a = Ask::new(What::Rename, "PCBComponent_2", json!({"footprint": "PCBComponent_2"}), true, "", &[]);
        a.to = "LAND".into();
        s.fp_answer(a);
        let mut a = s.pn.fp_ask.take().expect("a taken name asks again");
        assert!(a.error.contains("LAND already"), "{}", a.error);
        a.to = "TP-1MM".into();
        s.fp_answer(a);
        assert_eq!(s.pe_active().unwrap().0.id, "footprint:TP-1MM");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_part_opens_the_footprint_it_shares_and_can_take_a_copy_with_its_edits() {
        let (mut s, dir) = bench("copy");
        s.lib_edit_footprint("A");
        assert_eq!(tabs(&s), ["LAND Footprint"]);
        assert_eq!(s.pn.fp_from["footprint:LAND"], "A");
        let shown = s.pe_active().unwrap().0;
        assert_eq!(s.lib_shared(&shown), ["A", "B"]);
        s.session.run("part.pad.add", json!({"part": "footprint:LAND", "at": ["3mm", 0], "size": ["1mm", "1mm"]})).unwrap();
        s.fp_copy_for("A");
        assert_eq!(s.pe_active().unwrap().0.id, "A");
        s.dispatch("app.save");
        let of = |s: &Shell, id: &str| (s.session.library.get(id).unwrap().footprint.name.clone(), pads(&s.session.library.get(id).unwrap().footprint));
        assert_eq!((of(&s, "A"), of(&s, "B")), (("LAND-A".into(), 2), ("LAND".into(), 1)));
        assert!(!s.session.editing.iter().any(|p| p.id == "footprint:LAND"), "the shared one is closed without its edits");
        // Saving the shared one from its own tab changes the part that is left.
        s.lib_edit_footprint("B");
        s.session.run("part.pad.add", json!({"part": "footprint:LAND", "at": ["3mm", 0], "size": ["1mm", "1mm"]})).unwrap();
        s.dispatch("app.save");
        assert_eq!(of(&s, "B").1, 2);
        assert!(s.messages.items.iter().any(|m| m.text.contains("LAND is shared, so B took")), "{:?}", s.messages.last());
        // One with no footprint opens at its own tab.
        s.lib_edit_footprint("C");
        assert_eq!(s.pe_active().unwrap().0.id, "C");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn delete_closes_an_unused_footprint_and_keeps_a_refused_one_open() {
        let (mut s, dir) = bench("delete");
        s.fp_open(json!({"footprint": "LAND", "as": "SPARE"}), None);
        s.dispatch("app.save");
        let ask = |name: &str| Ask::new(What::Delete, name, json!({"footprint": name}), false, "t", &[]);
        s.fp_answer(ask("SPARE"));
        assert!(s.pn.fp_ask.is_none() && tabs(&s).is_empty());
        assert_eq!(s.session.run("footprint.list", json!({"query": "SPARE"})).unwrap()["count"], 0);
        s.fp_open(json!({"footprint": "LAND"}), None);
        s.fp_answer(ask("LAND"));
        let a = s.pn.fp_ask.take().unwrap();
        assert!(a.error.contains("used by A, B"), "{}", a.error);
        assert_eq!(tabs(&s), ["LAND Footprint"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rename_and_delete_act_on_the_tab_of_their_own_library() {
        let (mut s, dir) = bench("own-library");
        let mut twin = s.session.library.get("A").unwrap().clone();
        twin.id = "TWIN".into();
        twin.footprint.items.pop();
        let team = dir.join("team.cclib");
        coppercraft_parts::cclib::save(&team, &[twin]).unwrap();
        s.session.run("library.add", json!({"path": team})).unwrap();
        s.lib_edit_footprint("A");
        s.lib_edit_footprint("TWIN");
        let ids = |s: &Shell| s.session.editing.iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&s), ["footprint:LAND", "footprint:LAND#2"]);
        let team = team.display().to_string();
        let ask = |what, name: &str| Ask::new(what, name, json!({"footprint": name, "library": team}), false, "team", &[]);
        // A refused delete closes neither.
        s.fp_answer(ask(What::Delete, "LAND"));
        assert!(s.pn.fp_ask.take().is_some_and(|a| a.error.contains("used by TWIN")));
        assert_eq!(ids(&s), ["footprint:LAND", "footprint:LAND#2"]);
        let mut a = ask(What::Rename, "LAND");
        a.to = "TEAM-LAND".into();
        s.fp_answer(a);
        assert!(s.pn.fp_ask.is_none());
        assert_eq!(ids(&s), ["footprint:LAND", "footprint:TEAM-LAND"]);
        assert_eq!(s.pe_active().unwrap().0.id, "footprint:TEAM-LAND", "the renamed tab stays in front");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn opening_the_same_footprint_twice_gives_one_tab_and_another_library_its_own() {
        let (mut s, dir) = bench("twice");
        s.lib_edit_footprint("A");
        s.lib_edit_footprint("A");
        assert_eq!(tabs(&s), ["LAND Footprint"]);
        let mut twin = s.session.library.get("A").unwrap().clone();
        twin.id = "TWIN".into();
        twin.footprint.items.pop();
        let team = dir.join("team.cclib");
        coppercraft_parts::cclib::save(&team, &[twin]).unwrap();
        s.session.run("library.add", json!({"path": team})).unwrap();
        s.lib_edit_footprint("A");
        s.lib_edit_footprint("TWIN");
        s.lib_edit_footprint("TWIN");
        assert_eq!(tabs(&s), ["LAND Footprint", "LAND Footprint"]);
        let ids: Vec<&str> = s.session.editing.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["footprint:LAND", "footprint:LAND#2"]);
        let origins: Vec<String> = (0..s.docs.len()).filter_map(|i| s.doc_origin(i)).collect();
        assert!(origins.iter().any(|o| o.contains("Project")) && origins.iter().any(|o| o.contains("team")), "{origins:?}");
        let before = s.docs[s.active].key.clone();
        s.lib_edit_footprint("A");
        assert_eq!(s.session.editing.len(), 2);
        assert_eq!(tabs(&s).len(), 2);
        assert_ne!(s.docs[s.active].key, before, "opening it again shows its tab");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn find_on_the_board_selects_every_component_with_it() {
        let (mut s, dir) = bench("find");
        for (part, d, x) in [("A", "U1", "0mil"), ("B", "U2", "2000mil"), ("RES-0603", "R1", "4000mil")] {
            s.session.run("sch.place.part", json!({"sheet": 0, "part": part, "at": [x, 0], "designator": d})).unwrap();
        }
        s.session.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        s.rebuild_docs();
        s.fp_find_on_board("LAND");
        assert_eq!(s.kind(), DocKind::Pcb);
        assert_eq!(s.session.selection.len(), 2);
        s.fp_find_on_board("NOPE");
        assert!(s.notice.contains("No board has"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn names_read_as_a_sentence() {
        let v: Vec<String> = ["A", "B", "C", "D", "E", "F", "G"].map(String::from).into();
        assert_eq!(names(&v[..1]), "A");
        assert_eq!(parts_text(&v[..3], "links", "link"), "A, B and C link");
        assert_eq!(names(&v), "A, B, C, D, E and 2 more");
    }
}
