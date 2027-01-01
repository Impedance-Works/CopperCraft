//! Contribute Part (#744): send parts of the project to a shared git library. The window shows
//! what `library.contribute.check` found and runs `library.contribute`; what may be sent is
//! decided there, not here.

use super::fp_choose::Target;
use super::jobs::Job;
use super::sheet_marks::capital;
use super::{Shell, dialog, msgs, soon};
use coppercraft_engine::commands::contribute::address;
use coppercraft_engine::commands::libs::is_folder;
use coppercraft_engine::{Session, cclib_files};
use dialog::{Mark, Part, Popup, Size, button, main_button, mark};
use egui::{Align, Color32, Label, Layout, RichText, Sense, Stroke, Ui, vec2};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;

/// What the last check was made from.
type Seen = ((u64, u64), u64, [usize; 3]);

pub struct Contribute {
    parts: Vec<String>,
    library: String,
    /// The file of a pinned folder the parts go into, when the user chose one.
    file: Option<String>,
    project_name_ok: bool,
    /// The address the user said yes to here.
    approve: String,
    preview: bool,
    seen: Option<Seen>,
    job: Option<Job<Result<Value, String>>>,
    found: Option<Result<Value, String>>,
    /// Why the last send was refused.
    refused: String,
}

/// A git library the parts can go to, and the files a pinned folder has.
struct Place {
    name: String,
    files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum Act {
    To(String),
    File(String),
    AddLibrary,
    ChooseFootprint(String),
    CheckNow(String),
    Save(String),
    NameOk,
    /// Use the address the library has.
    Approve(String),
    Again,
    Preview,
    Send,
    Close,
}

/// One line under Ready to share?
#[derive(Debug, PartialEq)]
struct Line {
    sign: Sign,
    name: String,
    detail: String,
    button: Option<(&'static str, Act)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Sign {
    Fine,
    /// Worth knowing; it can be sent.
    Note,
    /// It cannot be sent like this.
    Stop,
}

fn list<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> + use<'a> {
    v[key].as_array().into_iter().flatten()
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// The lines for what the check found.
fn lines(found: &Value) -> Vec<Line> {
    let parts: Vec<&Value> = list(found, "parts").collect();
    let line = |sign, name: &str, detail: String, button| Line { sign, name: name.into(), detail, button };
    let is = |p: &Value, kind: &str| list(found, "problems").any(|x| x["part"] == p["part"] && x["kind"] == kind);
    let bad = |p: &Value| is(p, "no_footprint") || is(p, "pins_without_pad");
    let one = if let [p] = parts[..] { Some(p) } else { None };
    let all = parts.len();
    let mut out = vec![];
    out.push(line(Sign::Fine, "Symbol", one.map_or(count(all, "part"), |p| count(p["pins"].as_u64().unwrap_or(0) as usize, "pin")), None));

    let choose = |p: &Value| Some(("Choose Footprint...", Act::ChooseFootprint(text(&p["part"]))));
    let missing = parts.iter().filter(|p| bad(p)).count();
    out.push(match one {
        Some(p) if is(p, "no_footprint") => line(Sign::Stop, "Footprint", "none yet".into(), choose(p)),
        Some(p) if bad(p) => {
            let pins: Vec<String> = list(p, "pins_without_pad").map(text).collect();
            line(Sign::Stop, "Footprint", format!("{}, no pad for pin {}", text(&p["footprint"]), pins.join(", ")), choose(p))
        }
        Some(p) => line(Sign::Fine, "Footprint", format!("{}, every pin has a pad", text(&p["footprint"])), None),
        None if missing == 0 => line(Sign::Fine, "Footprint", "every pin has a pad".into(), None),
        None => line(Sign::Stop, "Footprint", format!("missing or without a pad for every pin on {}", count(missing, "part")), None),
    });

    let linked = parts.iter().filter(|p| p["datasheet"] != "").count();
    let detail = match one {
        Some(_) if linked == 1 => "has a link".into(),
        Some(_) => "no web link, so others cannot check it".into(),
        None => format!("{linked} of {all} have a link"),
    };
    out.push(line(if linked == all { Sign::Fine } else { Sign::Note }, "Datasheet", detail, None));

    let open = parts.iter().find(|p| p["verified"] != true);
    let checked = parts.iter().filter(|p| p["verified"] == true).count();
    let detail = match one {
        Some(_) if checked == 1 => "yes, but others get it as not verified, as a check names who made it".into(),
        Some(_) => "not yet".into(),
        None => format!("{checked} of {all}"),
    };
    out.push(line(if open.is_none() { Sign::Fine } else { Sign::Note }, "Checked against the datasheet", detail, open.map(|p| ("Check Now...", Act::CheckNow(text(&p["part"]))))));

    let held = |what: &str| parts.iter().filter(|p| p["in_library"] == what).count();
    let twin = parts.iter().find(|p| p["same_number"].is_string());
    let (sign, detail) = match (held("different"), held("same"), twin) {
        _ if held("not_checked") > 0 => (Sign::Stop, "not known until the library answers".into()),
        (0, 0, None) => (Sign::Fine, if one.is_some_and(|p| p["mpn"] == "") { "no part with this name" } else { "no part with this number" }.into()),
        (0, 0, Some(p)) => (Sign::Note, format!("{} has the number {}", text(&p["same_number"]), text(&p["mpn"]))),
        (0, n, _) if n == all => (Sign::Stop, "the same is there, so there is nothing to send".into()),
        (0, n, _) => (Sign::Note, format!("{} there already, and left out", count(n, "part"))),
        (n, ..) => (Sign::Stop, if all == 1 { "a different part has this name".into() } else { format!("{} there under the same name, but different", count(n, "part")) }),
    };
    out.push(line(sign, "Not in the library already", detail, None));

    for p in list(found, "problems") {
        let id = text(&p["part"]);
        let kind = p["kind"].as_str().unwrap_or_default();
        let footprint = ["no_footprint", "pins_without_pad"].contains(&kind);
        if one.is_some() && footprint {
            continue; // its row says so
        }
        let button = match kind {
            _ if footprint => Some(("Choose Footprint...", Act::ChooseFootprint(id.clone()))),
            "unsaved" => Some(("Save", Act::Save(id.clone()))),
            "unreachable" => Some(("Try Again", Act::Again)),
            "project_name" => Some(("It Is an Ordinary Word", Act::NameOk)),
            _ => None,
        };
        // The check's own words also name the command, for an agent; here there is a button.
        let why = match kind {
            "no_footprint" => "no footprint yet".into(),
            "pins_without_pad" => "its footprint has no pad for some pins".into(),
            _ => text(&p["text"]),
        };
        let name = if id.is_empty() { text(&found["library"]) } else { id };
        out.push(line(Sign::Stop, &name, why, button));
    }
    // What a row above does not say already.
    for w in list(found, "warnings").filter_map(Value::as_str).filter(|w| !w.contains("no datasheet link is sent; ") && !w.contains("same manufacturer's part number")) {
        let (name, why) = w.split_once(": ").filter(|(id, _)| parts.iter().any(|p| p["part"] == *id)).unwrap_or(("Please check", w));
        out.push(line(Sign::Note, name, why.split("; part.set").next().unwrap_or(why).into(), None));
    }
    out
}

/// The texts of one part, exactly as they go out. Those of the same kind, such as the names of its
/// pins, are one row.
fn texts(part: &Value) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for pair in list(part, "sent") {
        let (what, words) = (capital(pair[0].as_str().unwrap_or_default()), pair[1].as_str().unwrap_or_default());
        match out.iter_mut().find(|r| r.0 == what) {
            Some(r) => r.1 = format!("{}   {words}", r.1),
            None => out.push((what, words.into())),
        }
    }
    out
}

/// What a check found would be sent, as text: for the question about an agent's send.
pub(super) fn described(found: &Value) -> String {
    let commit = &found["commit"];
    let mut out = vec![
        format!("Library: {}", text(&found["library"])),
        format!("Address: {}", text(&found["url"])),
        format!("Branch: {}", text(&commit["branch"])),
        format!("Files: {}", list(found, "files").map(|f| text(&f["path"])).collect::<Vec<_>>().join(", ")),
        format!("From: {}", text(&commit["author"])),
        format!("Message: {}", text(&commit["message"])),
    ];
    out.extend(list(found, "project_name_in").map(|n| format!("HOLDS THIS PROJECT'S NAME: {} {} \"{}\"", text(&n["part"]), text(&n["what"]), text(&n["text"])).replace(":  ", ": ")));
    out.extend(list(found, "warnings").map(|w| format!("Note: {}", text(w))));
    for p in list(found, "parts").filter(|p| list(p, "sent").next().is_some()) {
        out.push(format!("\n{}, every text that is sent:", text(&p["part"])));
        out.extend(texts(p).into_iter().map(|(what, words)| format!("  {what}: {words}")));
    }
    out.join("\n")
}

/// Where a check of `library` goes, for the question about an agent's.
pub(super) fn going(s: &Session, library: &str, command: &str) -> Option<String> {
    let (at, known) = address(s, library).ok()?;
    let new = if known { "" } else { "NEW ADDRESS: it came with the project and has not been used on this computer. Git may give it a sign-in saved here, so allow this only if you know it. " };
    let what = if command == "library.commit" { "Git sends the changes to the library's parts there." } else { "Git reads the library there. Nothing is sent." };
    Some(format!("Library: {library}\nAddress: {at}\n{new}{what}"))
}

/// What goes and what stays, in a sentence each.
fn summary(found: &Value) -> String {
    let any = |key: &str, no: Value| list(found, "parts").any(|p| p[key] != no);
    let mut what = vec!["symbol", "footprint"];
    if any("model", json!(false)) { what.push("3D model") }
    if any("mpn", json!("")) { what.push("part number") }
    what.push("description");
    if list(found, "parts").flat_map(|p| list(p, "sent")).any(|s| s[0].as_str().is_some_and(|n| n.starts_with("parameter"))) { what.push("electrical values") }
    if any("datasheet", json!("")) { what.push("datasheet link") }
    let last = what.pop().unwrap_or_default();
    let stays = if list(found, "project_name_in").next().is_some() { "Prices" } else { "Your project name, prices" };
    format!("The {} and {last}, with no text but these. {stays}, notes and file locations stay here.", what.join(", "))
}

impl Shell {
    /// Open the window on these library parts.
    pub(super) fn contribute_open(&mut self, parts: Vec<String>) {
        let library = self.contribute_places().first().map(|p| p.name.clone()).unwrap_or_default();
        self.align.contribute = Some(Contribute { parts, library, file: None, project_name_ok: false, approve: String::new(), preview: false, seen: None, job: None, found: None, refused: String::new() });
    }

    /// A part or library changed: look again.
    pub(super) fn contribute_changed(&mut self) {
        if let Some(c) = &mut self.align.contribute { c.seen = None }
    }

    /// The git libraries of the project.
    fn contribute_places(&self) -> Vec<Place> {
        let s = &self.session;
        s.project.libraries.iter().filter(|l| !l.url.is_empty()).map(|l| {
            let root = s.cache.join(&l.name);
            let files = if is_folder(&l.path) { cclib_files(&root.join(&l.path)) } else { vec![] };
            Place { name: l.name.clone(), files: files.iter().filter_map(|f| f.strip_prefix(&root).ok()).map(|f| f.to_string_lossy().replace('\\', "/")).collect() }
        }).collect()
    }

    pub(super) fn contribute_window(&mut self, ctx: &egui::Context) {
        // These take its place until they are done: over them, it would hide them.
        if self.align.footprint.is_some() || self.pe_checking() {
            return;
        }
        let Some(mut c) = self.align.contribute.take() else { return };
        c.look(&self.session, ctx);
        let places = self.contribute_places();
        let act = show(ctx, &c, &places, &self.session);
        self.align.contribute = Some(c);
        if let Some(act) = act { self.contribute_act(act) }
    }

    fn contribute_act(&mut self, act: Act) {
        let Some(c) = &mut self.align.contribute else { return };
        match act {
            Act::To(name) => (c.library, c.file, c.found, c.seen) = (name, None, None, None),
            Act::Approve(address) => (c.approve, c.found, c.seen) = (address, None, None),
            Act::File(file) => (c.file, c.seen) = (Some(file), None),
            Act::NameOk => (c.project_name_ok, c.seen) = (true, None),
            Act::Again => (c.refused, c.seen) = (String::new(), None),
            Act::Preview => c.preview ^= true,
            Act::Close => self.align.contribute = None,
            Act::AddLibrary => {
                self.align.contribute = None;
                self.pn.libs_open = true;
            }
            Act::ChooseFootprint(id) => self.choose_footprint(Target::Part(id)),
            Act::CheckNow(id) => self.pe_check_open(&id),
            Act::Save(id) => {
                self.lib_save_now(&id);
            }
            Act::Send => self.contribute_send(),
        }
    }

    /// Run the send off the window's thread. It changes nothing in this project, so the design
    /// goes on as it is whatever comes of it.
    fn contribute_send(&mut self) {
        let Some(c) = &self.align.contribute else { return };
        let (mut params, library, mut copy) = (c.params(), c.library.clone(), self.session.clone());
        // Only what this window shows is sent: anything else has another digest.
        let Some(digest) = c.settled().map(|f| f["digest"].clone()) else { return };
        params["digest"] = digest;
        let work = move |_: &super::jobs::Worker<Result<Value, String>>| copy.run("library.contribute", params).map_err(|e| e.to_string());
        self.run_job_writing("Contribute Part", true, work, move |shell, got| match got.and_then(|r| r) {
            Ok(v) => {
                let sent: Vec<String> = list(&v, "sent").map(text).collect();
                let what = if sent.len() > 3 { count(sent.len(), "part") } else { sent.join(", ") };
                shell.notice = format!("Sent {what} to {library}");
                shell.messages.note(msgs::Sev::Info, msgs::Kind::General, "", format!("{}. Update the library to use the shared copy here", shell.notice)).source = "Contribute Part".into();
                shell.align.contribute = None;
            }
            Err(why) => {
                shell.messages.note(msgs::Sev::Error, msgs::Kind::General, "", why.clone()).source = "Contribute Part".into();
                if let Some(c) = &mut shell.align.contribute { (c.refused, c.preview, c.seen) = (why, false, None) }
            }
        });
    }

    /// Screenshot hooks: `contrib:open=ID,ID`, `contrib:to=LIBRARY`, `contrib:approve=ADDRESS`, `contrib:preview`, `contrib:send`.
    pub(super) fn contribute_dev(&mut self, c: &str) -> bool {
        let Some(c) = c.strip_prefix("contrib:") else { return false };
        match c.split_once('=').unwrap_or((c, "")) {
            ("open", ids) => self.contribute_open(ids.split(',').map(String::from).collect()),
            ("to", name) => self.contribute_act(Act::To(name.into())),
            ("approve", at) => self.contribute_act(Act::Approve(at.into())),
            ("preview", _) => self.contribute_act(Act::Preview),
            ("send", _) => self.contribute_act(Act::Send),
            _ => return false,
        }
        let ctx = self.jobs.ctx().clone();
        // The next hook, and the picture, find the check done.
        if let Some(d) = &mut self.align.contribute {
            while { d.look(&self.session, &ctx); d.job.is_some() } {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        true
    }
}

impl Contribute {
    fn params(&self) -> Value {
        json!({"parts": self.parts, "library": self.library, "file": self.file, "project_name_ok": self.project_name_ok, "approve_address": self.approve})
    }

    /// Take what the check found, and start it again when something changed since.
    fn look(&mut self, s: &Session, ctx: &egui::Context) {
        if let Some(done) = self.job.as_mut().and_then(Job::poll_done) {
            self.job = None;
            self.found = Some(done.and_then(|r| r));
        }
        let now = (s.document_change_revision(), s.project_generation(), [s.library.parts.len(), s.editing.len(), s.project.libraries.len()]);
        if self.job.is_some() || self.library.is_empty() || self.seen == Some(now) {
            return;
        }
        self.seen = Some(now);
        let (mut copy, mut params) = (s.clone(), self.params());
        params["lines"] = json!(true);
        self.job = Some(Job::start("Checking the parts", ctx, move |_| {
            let (at, known) = address(&copy, params["library"].as_str().unwrap_or("")).map_err(|e| e.to_string())?;
            // Ask before anything goes there.
            if !known && params["approve_address"] != at.as_str() { return Ok(json!({"new_address": at})) }
            copy.run("library.contribute.check", params).map_err(|e| e.to_string())
        }));
    }

    /// The check of the parts as they are now, if it is done.
    fn settled(&self) -> Option<&Value> {
        self.found.as_ref().filter(|_| self.job.is_none() && self.seen.is_some())?.as_ref().ok().filter(|f| f["new_address"].is_null())
    }

    fn ready(&self) -> bool {
        self.settled().is_some_and(|f| f["ready"] == true)
    }
}

fn show(ctx: &egui::Context, c: &Contribute, places: &[Place], s: &Session) -> Option<Act> {
    let mut act = None;
    let subtitle = if c.parts.len() > 3 { count(c.parts.len(), "part") } else { c.parts.join(", ") };
    let title = if c.parts.len() > 1 { "Contribute Parts" } else { "Contribute Part" };
    let shown = Popup { id: "contribute", title, subtitle: &subtitle, size: Size::Large }.show(ctx, |ui, at| match at {
        Part::Body if c.preview => preview(ui, c, s),
        Part::Body => ui.columns_const(|[left, right]| {
            act = act.take().or(body(left, c, places));
            if let Some(Ok(found)) = &c.found && found["new_address"].is_null() { outgoing(right, c, found) }
        }),
        Part::Buttons => {
            if main_button(ui, "Send", c.ready()).clicked() { act = Some(Act::Send) }
            if button(ui, "Cancel").clicked() { act = Some(Act::Close) }
            if c.settled().is_some() && button(ui, if c.preview { "Back" } else { "Preview" }).on_hover_text("Everything that is sent, and what stays here").clicked() { act = Some(Act::Preview) }
        }
        Part::Status => {
            let text = if c.job.is_some() { "Checking..." } else if c.ready() { "Sent as not verified" } else { "" };
            ui.add(Label::new(text).truncate());
        }
    });
    if shown.close {
        return Some(Act::Close);
    }
    act.or((shown.enter && c.ready()).then_some(Act::Send))
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(15.0).strong());
}

/// A place to send to, as a card. The words after the name say how it goes in.
fn card(ui: &mut Ui, on: bool, built: bool, name: &str, about: &str) -> bool {
    let t = Tokens::get();
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), if built { Sense::click() } else { Sense::hover() });
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, built, on, name));
    let (fill, edge) = if on { (t.accent_soft, t.accent) } else if built && r.hovered() { (t.hover, t.dialog_rule) } else { (Color32::TRANSPARENT, t.dialog_rule) };
    ui.painter().rect(rect, 7.0, fill, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    let at = egui::pos2(rect.left() + 19.0, rect.center().y);
    ui.painter().circle_stroke(at, 6.0, Stroke::new(1.4, if on { t.accent } else { t.text_dim }));
    if on { ui.painter().circle_filled(at, 3.0, t.accent); }
    let right = if built { 12.0 } else { soon::pill(ui, rect.right() - 12.0, rect.center().y) + 22.0 };
    let words = egui::Rect::from_min_max(egui::pos2(rect.left() + 36.0, rect.top()), egui::pos2(rect.right() - right, rect.bottom()));
    ui.scope_builder(egui::UiBuilder::new().max_rect(words).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.add(Label::new(RichText::new(name).strong().color(if built { t.text } else { t.text_dim })).selectable(false));
        ui.add(Label::new(RichText::new(about).color(t.text_dim)).selectable(false).truncate());
    });
    r.clicked()
}

/// Ask about the address of a library nobody here agreed to. True when the person says to use it.
pub(in crate::shell) fn ask_address(ui: &mut Ui, library: &str, at: &str) -> bool {
    heading(ui, "Is this address right?");
    ui.add(Label::new(format!("The project says {library} is at this address. It has not been used on this computer.")).wrap());
    // Not justified: stretched letters would make the address hard to compare.
    ui.with_layout(Layout::top_down(Align::Min), |ui| ui.add(Label::new(RichText::new(at).monospace()).wrap()));
    ui.add(Label::new(RichText::new("Nothing has gone there yet. Git may give it a sign-in saved on this computer, so go on only if you know it.").color(Tokens::get().text_dim)).wrap());
    button(ui, "Use This Address").clicked()
}

fn body(ui: &mut Ui, c: &Contribute, places: &[Place]) -> Option<Act> {
    let mut act = None;
    heading(ui, "Send to");
    if soon::shown() { card(ui, false, false, "CopperCraft parts", "Public. Someone reviews it before it goes in."); }
    for p in places {
        if card(ui, p.name == c.library, true, &p.name, "Shared in git. Goes in straight away.") && p.name != c.library { act = Some(Act::To(p.name.clone())) }
        if p.name == c.library && p.files.len() > 1 {
            ui.horizontal(|ui| {
                ui.add_space(36.0);
                ui.label("File");
                let now = c.file.clone().or_else(|| c.settled().map(|f| text(&f["file"]))).unwrap_or_else(|| "Choose one".into());
                egui::ComboBox::from_id_salt("contribute_file").width(300.0).selected_text(&now).show_ui(ui, |ui| {
                    for f in &p.files {
                        if ui.selectable_label(*f == now, f).clicked() { act = Some(Act::File(f.clone())) }
                    }
                });
            });
        }
    }
    if places.is_empty() {
        ui.horizontal(|ui| {
            ui.set_min_height(32.0);
            ui.add(Label::new("This project has no shared git library yet.").wrap());
            if button(ui, "Add Git Library...").clicked() { act = Some(Act::AddLibrary) }
        });
        return act;
    }
    let t = Tokens::get();
    if !c.refused.is_empty() { ui.add(Label::new(RichText::new(&c.refused).color(t.error)).wrap()); }
    ui.add_space(4.0);
    if let Some(Ok(at)) = c.found.as_ref().map(|f| f.as_ref().map(|f| &f["new_address"])) && let Some(at) = at.as_str() {
        if ask_address(ui, &c.library, at) { act = Some(Act::Approve(at.to_string())) }
        return act;
    }
    heading(ui, "Ready to share?");
    match &c.found {
        None => drop(ui.weak("Looking at the parts")),
        Some(Err(why)) => drop(ui.add(Label::new(RichText::new(why).color(t.error)).wrap())),
        Some(Ok(found)) => {
            for l in lines(found) {
                if row(ui, &l) { act = l.button.map(|b| b.1) }
            }
        }
    }
    act
}

/// What leaves this computer, beside the rest so that it is seen before Send without a click.
fn outgoing(ui: &mut Ui, c: &Contribute, found: &Value) {
    let t = Tokens::get();
    heading(ui, "What is sent");
    ui.add(Label::new(RichText::new(summary(found)).color(t.text_dim)).wrap());
    for p in list(found, "parts").filter(|p| list(p, "sent").next().is_some()) {
        ui.add_space(4.0);
        if c.parts.len() > 1 { ui.label(RichText::new(text(&p["part"])).strong()); }
        rows(ui, found, &text(&p["part"]), texts(p));
    }
    let commit = &found["commit"];
    if commit["author"] == "" { return } // the library did not answer
    ui.add_space(4.0);
    heading(ui, "Everyone with the library sees");
    rows(ui, found, "", vec![("From".into(), text(&commit["author"])), ("Message".into(), text(&commit["message"])), ("Branch".into(), text(&commit["branch"])), ("Address".into(), text(&found["url"]))]);
}

/// Its sign, name and detail, and its button at the right: true when that was pressed.
fn row(ui: &mut Ui, l: &Line) -> bool {
    let t = Tokens::get();
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
        let pressed = l.button.as_ref().is_some_and(|(b, _)| button(ui, b).clicked());
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            mark(ui, if l.sign == Sign::Fine { Mark::Checked } else { Mark::Warning }, 18.0);
            ui.add(Label::new(&l.name).selectable(false));
            ui.add(Label::new(RichText::new(&l.detail).color(if l.sign == Sign::Stop { t.error } else { t.text_dim })).wrap());
        });
        pressed
    }).inner
}

/// Texts under what they are, word for word, and what the check is not sure about beside them.
fn rows(ui: &mut Ui, found: &Value, id: &str, texts: Vec<(String, String)>) {
    let t = Tokens::get();
    egui::Grid::new(("contribute", id)).num_columns(2).spacing(vec2(16.0, 6.0)).show(ui, |ui| {
        for (what, words) in texts {
            ui.add(Label::new(RichText::new(&what).color(t.text_dim)).extend());
            ui.vertical(|ui| {
                ui.add(Label::new(words).wrap());
                for d in list(found, "doubtful").filter(|d| d["part"] == id && capital(d["what"].as_str().unwrap_or("")) == what) {
                    ui.horizontal(|ui| {
                        mark(ui, Mark::Warning, 14.0);
                        ui.add(Label::new(RichText::new(format!("\"{}\" {}", text(&d["text"]), text(&d["why"]))).color(t.text_dim)).wrap());
                    });
                }
            });
            ui.end_row();
        }
    });
}

/// Everything that is sent, as the check gives it, then what stays.
fn preview(ui: &mut Ui, c: &Contribute, s: &Session) {
    let t = Tokens::get();
    let Some(found) = c.settled() else { return drop(ui.weak("Looking at the parts")) };
    let dim = |ui: &mut Ui, text: String| drop(ui.add(Label::new(RichText::new(text).color(t.text_dim)).wrap()));
    for p in list(found, "parts") {
        let id = text(&p["part"]);
        heading(ui, &id);
        if p["in_library"] == "same" { dim(ui, "Not sent: the library has it already.".into()); continue }
        if let Some(part) = s.library.get(&id).or_else(|| s.editing.iter().find(|p| p.id == id)) {
            let size = vec2((ui.available_width() - 8.0) / 2.0, 130.0);
            ui.horizontal(|ui| {
                super::panels::symbol_preview(ui, &part.symbol, size);
                if !part.symbol_only() { super::panels::footprint_preview(ui, &part.footprint, size); }
            });
        }
        rows(ui, found, &id, texts(p));
        dim(ui, format!("And its drawing, with {} and {}.", count(p["pins"].as_u64().unwrap_or(0) as usize, "pin"), count(p["pads"].as_u64().unwrap_or(0) as usize, "pad")));
        ui.add_space(4.0);
    }
    heading(ui, "Written to the library");
    for f in list(found, "files") {
        ui.label(text(&f["path"]));
    }
    let commit = &found["commit"];
    dim(ui, format!("Commit \"{}\" on {} by {}, with the date and time.", text(&commit["message"]).replace("\n\n", ": ").replace('\n', ", "), text(&commit["branch"]), text(&commit["author"])));
    let left: Vec<String> = list(found, "left_out").map(text).collect();
    if !left.is_empty() {
        heading(ui, "Stays here");
        for l in left { dim(ui, l) }
    }
    let exact: Vec<&str> = list(found, "lines").filter_map(Value::as_str).collect();
    if !exact.is_empty() {
        egui::CollapsingHeader::new("The exact lines").id_salt("contribute_lines").show(ui, |ui| ui.add(Label::new(RichText::new(exact.join("\n")).monospace().size(11.0)).wrap()));
    }
}

#[cfg(test)]
pub(super) mod tests;
