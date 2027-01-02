//! The window's control channel for agents (`coppercraft-cli mcp --attach`): a loopback server
//! (`solidcraft-control`, token in `<data folder>/control/<port>.token`) whose requests run here,
//! on the open design, so the person watches them land and can undo them. Requests:
//! `command.run {id, params}`, `command.script {steps}` and `project.get {}`.
//!
//! It listens on 127.0.0.1:27879 (or the next free port) unless `COPPERCRAFT_CONTROL=0`;
//! `COPPERCRAFT_CONTROL_PORT` asks for exactly one port. Automated runs (screenshots) listen only
//! when a port is given.

use super::Shell;
use coppercraft_engine::{Error, Session, autosave};
use coppercraft_mcp::attach::APP;
use eframe::egui;
use serde_json::{Value, json};
use solidcraft_control::server::{self, Hub, Protocol, Summary};
use solidcraft_control::{ControlRequest, Effect, auth};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

#[derive(Default)]
pub struct State {
    started: bool,
    requests: Option<Receiver<ControlRequest>>,
    /// The port and token files to take away at exit.
    files: Option<(u16, String)>,
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some((port, token)) = &self.files {
            if let Some(path) = APP.token_path(*port) {
                auth::remove_token_file(&path, token);
            }
            APP.remove_current_port(*port, token);
        }
    }
}

struct Coppercraft;

impl Protocol for Coppercraft {
    fn summary(&self, method: &str, p: &Value) -> Summary {
        let effect = if method == "project.get" { Effect::ReadsOnly } else { Effect::Changes };
        let what = match p["id"].as_str() {
            Some(id) => format!("`{method}` ({id})"),
            None => format!("`{method}`"),
        };
        let long = method == "command.script" || p["id"].as_str().is_some_and(contributes);
        Summary { what, effect, command: None, steps: p["steps"].as_array().map(Vec::len), long }
    }
    fn document(&self) -> &'static str {
        "design"
    }
    fn change_event(&self) -> &'static str {
        "design.changed"
    }
    fn revision_method(&self) -> &'static str {
        "project.get"
    }
    fn docs(&self) -> &'static str {
        "crates/coppercraft-mcp/src/attach.rs"
    }
    fn capabilities(&self) -> Value {
        json!({"version": crate::version::label(), "methods": ["command.run", "command.script", "project.get"]})
    }
    fn is_read_only(&self, method: &str, _: &Value) -> bool {
        method == "project.get"
    }
}

/// A server for this window's requests.
pub(super) fn hub(ctx: &egui::Context) -> Arc<Hub> {
    let wake = ctx.clone();
    Arc::new(Hub::new(Coppercraft, move || wake.request_repaint(), 32 << 20))
}

/// Commands that wait for a library's server.
pub(super) fn contributes(id: &str) -> bool {
    matches!(id, "library.contribute" | "library.contribute.check")
}

/// The commands of a request, with their parameters.
pub(super) fn steps(r: &ControlRequest) -> impl Iterator<Item = (&str, &Value)> {
    let p = &r.params;
    let one = (r.method == "command.run").then(|| (p["id"].as_str().unwrap_or(""), &p["params"]));
    let all = p["steps"].as_array().filter(|_| r.method == "command.script");
    one.into_iter().chain(all.into_iter().flatten().map(|s| (s["command"].as_str().unwrap_or(""), &s["params"])))
}

/// Send the result of a request back.
pub(super) fn answer(req: &ControlRequest, result: Result<Value, String>) {
    let _ = req.reply.send(match result {
        Ok(v) => json!({"ok": true, "result": v}),
        Err(e) => json!({"ok": false, "error": e}),
    });
}

/// Start listening; the port, or why not.
fn listen(ctx: &egui::Context) -> Result<(u16, String, Receiver<ControlRequest>), String> {
    let exact = std::env::var("COPPERCRAFT_CONTROL_PORT").ok().and_then(|p| p.trim().parse::<u16>().ok());
    let token = APP.env_token().or_else(server::new_token).ok_or("no random token available")?;
    let listener = match exact {
        Some(port) => std::net::TcpListener::bind(("127.0.0.1", port)),
        None => auth::bind_with_fallback(APP.default_port, auth::PORT_TRIES),
    }
    .map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    if let Some(path) = APP.token_path(port) {
        APP.write_token_file(&path, &token).map_err(|e| format!("could not write the token file {}: {e}", path.display()))?;
    }
    APP.write_current_port(port).map_err(|e| e.to_string())?;
    let (tx, rx) = channel();
    hub(ctx).listen(listener, token.clone(), tx, false).map_err(|e| e.to_string())?;
    Ok((port, token, rx))
}

/// Before an agent's command `id`: refuse one that would drop unsaved work in the window, unless
/// its params say `discard_unsaved`. Then the work's autosave goes too, so it is not offered back.
/// Returns whether there was one.
fn guard_unsaved(s: &Session, id: &str, params: &mut Value) -> Result<bool, Error> {
    // project.recover with `discard` only throws away an autosave.
    let loses = s.command(id).is_some_and(|c| c.drops_unsaved()) && !(id == "project.recover" && params["discard"] == true);
    if !loses {
        return Ok(false);
    }
    let discard = params.as_object_mut().and_then(|p| p.remove("discard_unsaved")).is_some_and(|v| v == true);
    let parts: Vec<&str> = s.edited_parts().iter().map(|p| p.id.as_str()).collect();
    if !s.dirty && parts.is_empty() {
        return Ok(false);
    }
    if discard {
        return Ok(autosave::clear(s));
    }
    let mut unsaved = vec![];
    if s.dirty {
        unsaved.push(format!("`{}` has unsaved changes ({})", s.project.name, if s.path.is_some() { "project.save {}" } else { "project.save {\"path\": \"<folder>/<name>.ccprj\"}" }));
    }
    if !parts.is_empty() {
        unsaved.push(format!("{} {} open with unsaved edits (part.save {{\"part\": \"{}\"}})", parts.join(", "), if parts.len() == 1 { "is" } else { "are" }, parts[0]));
    }
    Err(Error::Refused(format!("{id} would lose work in the open window: {}. Save it first, or ask the user and add \"discard_unsaved\": true to lose it", unsaved.join(", and "))))
}

/// After the command: work that is still unsaved, as when it failed, gets its autosave back.
fn autosave_again(s: &Session, had: bool) {
    if had && (s.dirty || !s.edited_parts().is_empty()) {
        let _ = autosave::write(s);
    }
}

impl Shell {
    /// Once a frame: start listening on the first, then run the requests that came in.
    pub(super) fn control_frame(&mut self, ctx: &egui::Context) {
        if !self.fm.control.started {
            self.fm.control.started = true;
            let automated = super::recovery::automated();
            let off = std::env::var("COPPERCRAFT_CONTROL").is_ok_and(|v| v == "0");
            if !off && (!automated || std::env::var_os("COPPERCRAFT_CONTROL_PORT").is_some()) {
                match listen(ctx) {
                    Ok((port, token, rx)) => {
                        self.fm.control.requests = Some(rx);
                        self.fm.control.files = Some((port, token));
                        eprintln!("coppercraft: agents can attach on 127.0.0.1:{port} (coppercraft-cli mcp --attach)");
                    }
                    Err(e) => self.messages.push(format!("agents cannot attach to this window: {e} (set COPPERCRAFT_CONTROL_PORT to another port)")),
                }
            }
        }
        // While a task holds the design they wait their turn: what they changed would be lost.
        while !self.job_running() && let Some(req) = self.fm.control.requests.as_ref().and_then(|rx| rx.try_recv().ok()) {
            req.started.store(true, std::sync::atomic::Ordering::Relaxed);
            if steps(&req).any(|(id, _)| contributes(id)) {
                self.control_contribute(req, |_, _| {});
            } else {
                answer(&req, self.control_request(&req.method, &req.params, false));
            }
        }
    }

    /// Run a check of parts for a shared library, or their send, off the window's thread: the
    /// library's server may not answer. `then` sees the result before the agent does.
    pub(super) fn control_contribute(&mut self, req: ControlRequest, then: impl FnOnce(&mut Shell, &Result<Value, String>) + 'static) {
        let id = req.params["id"].as_str().unwrap_or("").to_string();
        if req.method != "command.run" {
            return answer(&req, Err("library.contribute and library.contribute.check wait for the library's server, so they do not run in a script here, and nothing was run. Run each by itself".into()));
        }
        if self.job_running() {
            return answer(&req, Err(format!("{id} did not start, because the window is busy with another task; try again when that is done")));
        }
        let params = if req.params["params"].is_null() { json!({}) } else { req.params["params"].clone() };
        let (title, mut copy, run) = (self.session.command(&id).map_or("", |c| c.title), self.session.clone(), id.clone());
        // It changes nothing in the project, so the design goes on as it is.
        let work = move |_: &super::jobs::Worker<Result<Value, String>>| copy.run(&run, params).map_err(|e| e.to_string());
        self.run_job_writing(title, true, work, move |shell, got| {
            let got = got.and_then(|r| r);
            shell.messages.push(match &got {
                Ok(v) => format!("Agent: {title}: {}", super::short(v)),
                Err(e) => format!("Agent: {id}: {e}"),
            });
            then(shell, &got);
            answer(&req, got);
        });
    }

    /// Run an agent's commands on the window's session, answering as they do without a window:
    /// an agent has no status bar, so their replies name the pours left out of date.
    fn for_agent<T>(&mut self, run: impl FnOnce(&mut Session) -> T) -> T {
        let watched = std::mem::replace(&mut self.session.watches_pours, false);
        let out = run(&mut self.session);
        self.session.watches_pours = watched;
        out
    }

    /// A save an agent ran updates Home and draws its picture, as one from the menus does.
    fn keep_home_saved(&mut self, id: &str, v: &Value) {
        let path = match id {
            "project.save" | "project.save_as" => v["path"].as_str().map(std::path::PathBuf::from),
            "project.save_kicad" => self.session.path.clone(),
            _ => None,
        };
        if let Some(path) = path {
            self.home_keep(&path);
        }
    }

    /// Carry out one request. `turn`: it is part of the Agents panel's current request.
    pub(super) fn control_request(&mut self, method: &str, p: &Value, turn: bool) -> Result<Value, String> {
        match method {
            "command.run" => {
                let id = p["id"].as_str().ok_or("`id` is required, e.g. \"pcb.route\"")?;
                let mut params = if p["params"].is_null() { json!({}) } else { p["params"].clone() };
                let previous_generation = self.session.project_generation();
                let previous_replacement = self.session.project_replacement();
                // An agent's check puts the same marks in the Projects panel.
                let board = (id == "pcb.drc").then(|| params["board"].as_u64().unwrap_or(0) as usize);
                let check = (board.is_some() || id == "sch.erc").then(|| super::panels::Seen::of(&self.session));
                let r = self.for_agent(|session| {
                    guard_unsaved(session, id, &mut params).and_then(|had| {
                        let r = if turn { session.in_turn(|s| s.run(id, params)) } else { session.run(id, params) };
                        autosave_again(session, had);
                        r
                    })
                });
                self.refresh_project_references(previous_generation, previous_replacement);
                self.libraries_changed(id);
                if let Ok(v) = &r {
                    self.keep_home_saved(id, v);
                }
                if let (Some(seen), Ok(v)) = (check, &r) {
                    self.keep_check(board, seen, v);
                }
                let title = self.session.command(id).map(|c| c.title).unwrap_or(id);
                match &r {
                    Ok(v) => self.messages.push(format!("Agent: {title}: {}", super::short(v))),
                    Err(e) => self.messages.push(format!("Agent: {id}: {e}")),
                }
                self.rebuild_docs();
                if let Ok(v) = &r {
                    self.show_recovered(v);
                }
                r.map_err(|e| e.to_string())
            }
            "command.script" => {
                let previous_generation = self.session.project_generation();
                let previous_replacement = self.session.project_replacement();
                let mut had = false;
                let check = |s: &Session, id: &str, params: &mut Value| {
                    had |= guard_unsaved(s, id, params)?;
                    Ok(())
                };
                let r = self.for_agent(|session| if turn { session.in_turn(|s| s.run_script_checked(&p["steps"], check)) } else { session.run_script_checked(&p["steps"], check) });
                autosave_again(&self.session, had);
                // A failing script can still have replaced the project in an earlier step.
                self.refresh_project_references(previous_generation, previous_replacement);
                for step in p["steps"].as_array().into_iter().flatten() {
                    self.libraries_changed(step["command"].as_str().unwrap_or(""));
                }
                self.rebuild_docs();
                match r {
                    Ok(out) => {
                        for (step, v) in p["steps"].as_array().into_iter().flatten().zip(&out) {
                            self.keep_home_saved(step["command"].as_str().unwrap_or(""), v);
                        }
                        out.iter().for_each(|v| self.show_recovered(v));
                        self.messages.push(format!("Agent: ran {} steps", out.len()));
                        Ok(coppercraft_engine::script_reply(&p["steps"], &out))
                    }
                    Err(e) => {
                        self.messages.push(format!("Agent: script stopped: {e}"));
                        Err(e.to_string())
                    }
                }
            }
            "project.get" => Ok(json!({"project": self.session.project, "path": self.session.path, "dirty": self.session.dirty})),
            m => Err(format!("unknown method `{m}`: the window answers command.run, command.script and project.get")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::msgs::{Kind, Sev};

    #[test]
    fn only_a_script_that_replaces_the_project_clears_findings() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.messages.note(Sev::Error, Kind::Erc, "Pin", "a design finding".into());
        shell.messages.push("Log from the active project".into());
        let fail = json!({"command": "unknown_test_command"});
        let replace = json!({"command": "project.new", "params": {"name": "Replacement"}});

        assert!(shell.control_request("command.script", &json!({"steps": [&fail, &replace]}), false).is_err());
        assert_eq!(shell.messages.design_len(), 1);
        assert!(shell.control_request("command.script", &json!({"steps": [&replace, &fail]}), false).is_err());
        assert_eq!(shell.session.project.name, "Replacement");
        assert_eq!(shell.messages.design_len(), 0);
        assert!(shell.messages.items.iter().any(|m| m.text == "Log from the active project"));
    }

    /// A window on a project saved in a folder of its own, with one sheet and its autosaves there too.
    fn window(name: &str) -> (Shell, std::path::PathBuf) {
        let mut shell = Shell::new(&egui::Context::default(), None);
        let dir = std::env::temp_dir().join(format!("cc-control-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        shell.session.unsaved_autosave = dir.join("unsaved/own");
        shell.session.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        shell.session.run("project.save", json!({"path": dir.join("Work.ccprj")})).unwrap();
        (shell, dir)
    }

    fn run(shell: &mut Shell, id: &str, params: &Value) -> Result<Value, String> {
        shell.control_request("command.run", &json!({"id": id, "params": params}), false)
    }

    const TEXT: &str = "sch.place.text";

    fn text() -> Value {
        json!({"sheet": 0, "at": [0, 0], "text": "Mine"})
    }

    /// What an agent asks for while the window works on a copy of the design is carried out after.
    #[test]
    fn an_agents_request_waits_for_the_running_task() {
        let (mut shell, dir) = window("waits");
        let ctx = egui::Context::default();
        let (tx, rx) = channel();
        shell.fm.control.started = true;
        shell.fm.control.requests = Some(rx);
        shell.jobs.wait_not_at_all();
        shell.engine_start("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["20mm", "20mm"]}));
        assert!(shell.job_running());
        let (req, reply) = ControlRequest::new("command.run", json!({"id": TEXT, "params": text()}));
        tx.send(req).unwrap();
        shell.control_frame(&ctx);
        assert!(reply.try_recv().is_err(), "it ran while the task held the design");
        while shell.job_running() {
            ctx.run_ui(egui::RawInput::default(), |ui| shell.jobs_frame(ui.ctx())).textures_delta.clear();
        }
        shell.control_frame(&ctx);
        assert_eq!(reply.try_recv().unwrap()["ok"], json!(true));
        assert!(!shell.session.project.boards[0].outline.is_empty(), "the task's own change is still there");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// #683 point 1, #584 point 2: an agent cannot swap the project under a person's unsaved work
    /// unless it says to discard it, in a script either.
    #[test]
    fn an_agent_is_refused_what_would_drop_unsaved_work() {
        let (mut shell, dir) = window("refuse");
        run(&mut shell, TEXT, &text()).unwrap();
        let before = shell.session.project.clone();
        let swaps = [
            ("project.new", json!({"name": "Other"})),
            ("project.open", json!({"path": dir.join("Work.ccprj")})),
            ("project.import_altium", json!({"path": dir.join("Board.PrjPcb")})),
            ("project.import_kicad", json!({"path": dir.join("Board.kicad_pro")})),
            ("project.recover", json!({})),
            ("vcs.open", json!({"rev": "HEAD"})),
            ("vcs.discard", json!({})),
        ];
        for (id, params) in &swaps {
            let e = run(&mut shell, id, params).unwrap_err();
            assert!(e.contains("project.save") && e.contains("discard_unsaved"), "{id}: {e}");
            assert!(shell.session.project == before && shell.session.dirty, "{id} changed something");
        }
        // The Agents panel's requests come the same way, and so do the steps of a script.
        assert!(shell.control_request("command.run", &json!({"id": "project.new"}), true).is_err());
        let e = shell.control_request("command.script", &json!({"steps": [{"command": "project.new"}]}), false).unwrap_err();
        assert!(e.starts_with("step 1 (project.new)") && e.contains("discard_unsaved"), "{e}");
        assert!(shell.session.project == before);
        // Saved, or saved by the step before, nothing is lost.
        let steps = json!([{"command": "project.save"}, {"command": "project.new", "params": {"name": "Next"}}]);
        shell.control_request("command.script", &json!({"steps": steps}), false).unwrap();
        assert_eq!(shell.session.project.name, "Next");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A part open with unsaved edits counts although the project is saved; the refusal names it.
    #[test]
    fn an_agent_is_refused_over_an_unsaved_part() {
        let (mut shell, dir) = window("part");
        run(&mut shell, "part.new", &json!({"id": "NEW-1", "prefix": "U"})).unwrap();
        run(&mut shell, "project.save", &json!({})).unwrap();
        assert!(!shell.session.dirty);
        let e = run(&mut shell, "project.new", &json!({"name": "Other"})).unwrap_err();
        assert!(e.contains("NEW-1") && e.contains("part.save"), "{e}");
        assert_eq!(shell.session.editing.len(), 1);
        run(&mut shell, "project.new", &json!({"name": "Other", "discard_unsaved": true})).unwrap();
        assert!(shell.session.editing.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Told to discard, it goes ahead and the dropped work is not offered back later; a command
    /// that then fails leaves the work and its autosave.
    #[test]
    fn discarded_work_is_not_offered_back() {
        use coppercraft_engine::autosave;
        let (mut shell, dir) = window("discard");
        let file = dir.join("Work.ccprj");
        run(&mut shell, TEXT, &text()).unwrap();
        autosave::write(&shell.session).unwrap();
        assert!(run(&mut shell, "project.open", &json!({"path": dir.join("none.ccprj"), "discard_unsaved": true})).is_err());
        assert!(shell.session.dirty && autosave::pending(&shell.session, Some(&file)).is_some(), "nothing was dropped");
        let opened = run(&mut shell, "project.open", &json!({"path": file, "discard_unsaved": true})).unwrap();
        assert!(opened["recovery"].is_null(), "{opened}");
        assert!(!shell.session.dirty && shell.session.project.sheets[0].items.is_empty());
        assert!(autosave::pending(&shell.session, Some(&file)).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A project an agent opens shows one tab, not one per document (#1109); another revision of
    /// the project keeps the tabs that were open.
    #[test]
    fn a_project_an_agent_opens_has_one_tab() {
        let (mut shell, dir) = window("tabs");
        for name in ["Power", "Radio"] {
            run(&mut shell, "sch.sheet.add", &json!({"name": name})).unwrap();
        }
        run(&mut shell, "pcb.board.add", &json!({"name": "Board"})).unwrap();
        run(&mut shell, "project.save", &json!({})).unwrap();
        let documents = shell.session.project.sheets.len() + shell.session.project.boards.len();
        assert_eq!(shell.docs.len(), documents, "documents added by hand or by an agent do open");
        let file = shell.session.path.clone().unwrap();
        run(&mut shell, "project.open", &json!({"path": file})).unwrap();
        assert_eq!(shell.docs.len(), documents, "the same project keeps its tabs");
        run(&mut shell, "project.new", &json!({"name": "Other"})).unwrap();
        run(&mut shell, "project.open", &json!({"path": file, "discard_unsaved": true})).unwrap();
        assert_eq!(shell.docs.iter().map(|d| (d.kind, d.page)).collect::<Vec<_>>(), [(super::super::DocKind::Schematic, super::super::Page::Design(0))]);
        assert!(!shell.pn_none_open());
        let _ = std::fs::remove_dir_all(dir);
    }
}
