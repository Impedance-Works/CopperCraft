//! Drawing the Agents panel: header, conversation, the question that waits for an answer, and the
//! message box.

use super::super::{Shell, panel_parts, prefs};
use super::{Setting, State, prose, setting};
use coppercraft_agent::client::State as Run;
use coppercraft_agent::conversation::{Item, Tool, ToolState, summary};
use coppercraft_agent::{find, gate::Reach};
use egui::{Align, Label, Layout, RichText, Ui};
use solidcraft_theme::Tokens;
use solidcraft_ui_kit as kit;
use solidcraft_ui_kit::{AssistantTone as Tone, AssistantToolState as Mark};

/// What the person did in the panel this frame.
#[derive(Clone, Copy)]
enum Act {
    Send,
    Stop,
    New,
    Attach,
    Detach(usize),
    Answer { yes: bool, all: bool },
    Setting(Setting),
    /// Look for the agent program again.
    Look,
    Start(&'static Starter),
}

/// A starting point: it puts a request in the box, to finish and send.
pub(super) struct Starter {
    title: &'static str,
    about: &'static str,
    /// Ask for the datasheet first.
    datasheet: bool,
    pub(super) request: &'static str,
}

pub(super) const STARTERS: [Starter; 4] = [
    Starter {
        title: "Create a part from a datasheet",
        about: "Symbol and footprint, left unverified for you to check",
        datasheet: true,
        request: "Create a part, with its symbol and footprint, from the attached datasheet. Give the datasheet page for every pin and dimension you use, leave the part unverified, and list what I should check.\n\nPart number and package: ",
    },
    Starter {
        title: "Review a footprint",
        about: "Compare it with its datasheet",
        datasheet: true,
        request: "Review this footprint against the attached datasheet: pad sizes and positions, pin numbers, pin 1 mark, courtyard and hole sizes. Give the datasheet page and both values for each difference. Do not change anything yet.\n\nFootprint: ",
    },
    Starter {
        title: "Review this design",
        about: "Read the open sheet or board and list what to fix",
        datasheet: false,
        request: "Review the document I have open. Run its checks, look at it, and list the problems by importance, each with where it is and what you would do. Do not change anything yet.",
    },
    Starter {
        title: "Explain and fix messages",
        about: "Go through the ERC or DRC results",
        datasheet: false,
        request: "Run the rule checks on the document I have open. Explain each kind of message in plain words, then fix those with one clear answer and tell me which need my decision.",
    },
];

const HINT: &str = "Ask about this design";

impl Shell {
    pub(super) fn agents_box() -> egui::Id {
        egui::Id::unique("agents_input")
    }

    pub(in crate::shell) fn agents_panel(&mut self, ui: &mut Ui) {
        let installed = self.agents_find().is_some() || self.agents.chat.is_some();
        let context = self.agents_context_line();
        let a = &mut self.agents;
        let mut act = None;
        let rect = ui.available_rect_before_wrap();
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(rect));
            header(ui, a, installed, &mut act);
            if !installed {
                return setup(ui, "Set up the agent", "This panel works with Claude Code on this computer, using the account it is signed in to. CopperCraft never asks for a key. Run these in a terminal (the first needs Node.js), then choose Check Again.", &[find::INSTALL, find::SIGN_IN], "Check Again", Act::Look, &mut act);
            }
            if a.chat.as_ref().is_some_and(|c| c.client.state() == &Run::SignIn) {
                return setup(ui, "Sign in to Claude Code", "Claude Code is installed but not signed in. Run this in a terminal, sign in, then choose Try Again. Your message is kept.", &[find::SIGN_IN], "Try Again", Act::New, &mut act);
            }
            a.body_top = ui.cursor().top();
            section(ui, "agents_foot", |ui| foot(ui, a, &context, &mut act));
            if !a.held.is_empty() {
                section(ui, "agents_question", |ui| question(ui, a, &mut act));
            }
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| conversation(ui, a, &mut act));
        });
        if let Some(act) = act {
            self.agents_act(act, &ui.ctx().clone());
        }
    }

    fn agents_act(&mut self, act: Act, ctx: &egui::Context) {
        match act {
            Act::Send => self.agents_send(ctx),
            Act::Stop => self.agents_stop(),
            Act::New => self.agents_new(),
            Act::Attach => self.agents_attach("Attach a File for the Agent"),
            Act::Detach(i) => drop(self.agents.files.remove(i)),
            Act::Answer { yes, all } => self.agents_answer(yes, all),
            Act::Setting(s) => {
                if let Err(e) = prefs::set_agent_setting(s.id()) {
                    self.messages.push(format!("could not save the agent setting: {e}"));
                }
            }
            Act::Look => self.agents.found = None,
            Act::Start(s) => {
                if s.datasheet && self.agents.files.is_empty() {
                    self.agents_attach("Choose the Datasheet");
                }
                self.agents.input = s.request.into();
                ctx.memory_mut(|m| m.request_focus(Self::agents_box()));
            }
        }
    }

    fn agents_attach(&mut self, title: &str) {
        let picked = super::super::dialog::FileDialog::new().set_title(title).add_filter("Datasheets, pictures and text", &["pdf", "png", "jpg", "jpeg", "txt", "md", "csv"]).pick_files();
        for f in picked.into_iter().flatten() {
            if !self.agents.files.contains(&f) {
                self.agents.files.push(f);
            }
        }
    }
}

/// A part at the bottom of the panel, as high as its content. What is drawn next ends above it.
fn section(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    let r = egui::Panel::bottom(name).frame(egui::Frame::NONE).resizable(false).show_separator_line(false).show(ui, add);
    // Its place comes from its last height, so a new height needs another frame.
    let height = r.response.rect.height();
    let before = ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or(egui::Id::unique((name, "height")), 0.0_f32), height));
    if (before - height).abs() > 0.5 {
        ui.ctx().request_repaint();
    }
}

fn dim(ui: &mut Ui, text: &str) {
    let t = Tokens::get();
    ui.add(Label::new(RichText::new(text).size(t.font_small).color(t.form_dim)).wrap());
}

fn header(ui: &mut Ui, a: &State, installed: bool, act: &mut Option<Act>) {
    let t = Tokens::get();
    let state = a.chat.as_ref().map(|c| c.client.state());
    let (label, tone) = match state {
        _ if !installed => ("Not set up", Tone::Neutral),
        _ if !a.held.is_empty() => ("Waiting for you", Tone::Warning),
        None | Some(Run::Ready) => ("Ready", Tone::Success),
        Some(Run::Starting) => ("Starting", Tone::Working),
        Some(Run::Working) => ("Working", Tone::Working),
        Some(Run::Stopping) => ("Stopping", Tone::Working),
        Some(Run::SignIn) => ("Not signed in", Tone::Warning),
        Some(Run::Ended(_)) => ("Ended", Tone::Error),
    };
    kit::assistant_header(ui, |ui| {
        // As high as the button, so the name, the state and the button sit on one line.
        ui.spacing_mut().interact_size.y = panel_parts::CONTROL;
        ui.horizontal(|ui| {
            ui.label(RichText::new(find::NAME).font(kit::type_face::semibold(t.font_label)).color(t.form_ink));
            kit::assistant_badge(ui, label, tone);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if a.chat.is_some() && panel_parts::button(ui, "New", "New conversation: this one is cleared").clicked() {
                    *act = Some(Act::New);
                }
            });
        });
    });
}

/// What to run in a terminal before the agent works.
fn setup(ui: &mut Ui, title: &str, body: &str, lines: &[&str], button: &str, then: Act, act: &mut Option<Act>) {
    let t = Tokens::get();
    egui::ScrollArea::vertical().id_salt("agents_setup").auto_shrink([false, false]).show(ui, |ui| {
        panel_parts::empty(ui, title, body, |ui| {
            for line in lines {
                kit::assistant_tool_detail(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if kit::text_button(ui, "Copy", true).clicked() {
                                ui.ctx().copy_text(line.to_string());
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(Label::new(RichText::new(*line).monospace().size(t.font_small).color(t.form_ink)).wrap()));
                        });
                    });
                });
            }
            if kit::primary_button(ui, button).clicked() {
                *act = Some(then);
            }
        });
    });
}

fn conversation(ui: &mut Ui, a: &mut State, act: &mut Option<Act>) {
    let t = Tokens::get();
    egui::ScrollArea::vertical().id_salt("agents_conversation").min_scrolled_height(0.0).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(t.space_12 as i8, t.space_10 as i8)).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = t.space_10;
            let items = a.chat.as_ref().map_or(&[][..], |c| &c.client.conversation.items);
            if items.is_empty() {
                return starters(ui, act);
            }
            for (i, item) in items.iter().enumerate() {
                ui.push_id(i, |ui| match item {
                    Item::You { text, files } => drop(kit::assistant_bubble(ui, |ui| {
                        ui.add(Label::new(RichText::new(text).size(t.font_label)).wrap());
                        if !files.is_empty() {
                            dim(ui, &files.join(", "));
                        }
                    })),
                    Item::Agent(text) => prose::show(ui, text),
                    Item::Tools(tools) => tool_rows(ui, tools, &mut a.open, i),
                    Item::Note { text, bad: true } => drop(kit::assistant_banner(ui, Tone::Error, |ui| ui.add(Label::new(RichText::new(text).size(t.font_label).color(t.form_ink)).wrap()))),
                    Item::Note { text, .. } => dim(ui, text),
                });
            }
            if let Some(turn) = a.turn.as_ref().filter(|_| a.held.is_empty()) {
                // Counted rather than animated: the whole window is drawn again for each step.
                dim(ui, &format!("Working, {} s", turn.since.elapsed().as_secs()));
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
            }
        });
    });
}

fn starters(ui: &mut Ui, act: &mut Option<Act>) {
    let t = Tokens::get();
    panel_parts::empty(ui, "Work on this design with an agent", "It can read the open design, run the checks, take pictures of it and, when you allow it, make changes. Undo takes back everything it changed for one request.", |_| {});
    ui.add_space(t.space_8);
    for s in &STARTERS {
        let card = kit::assistant_tool_frame(ui, false, |ui| {
            egui::Frame::NONE.inner_margin(t.space_8).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = t.space_2;
                ui.add(Label::new(RichText::new(s.title).font(kit::type_face::semibold(t.font_label)).color(t.form_ink)).selectable(false).wrap());
                ui.add(Label::new(RichText::new(s.about).size(t.font_small).color(t.form_dim)).selectable(false).wrap());
            });
        });
        let r = ui.interact(card.response.rect, ui.scope_id().with(s.title), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, s.title));
        if r.hovered() || r.has_focus() {
            ui.painter().rect_stroke(r.rect, t.radius_lg, egui::Stroke::new(1.0, t.form_primary), egui::StrokeKind::Inside);
        }
        if r.clicked() {
            *act = Some(Act::Start(s));
        }
    }
}

/// The tools used one after another: one line, which folds open to each with what it was given
/// and gave back.
fn tool_rows(ui: &mut Ui, tools: &[Tool], open: &mut std::collections::HashSet<usize>, i: usize) {
    let t = Tokens::get();
    let mark = |s: ToolState| match s {
        ToolState::Running => Mark::Pending,
        ToolState::Done => Mark::Done,
        ToolState::Failed => Mark::Failed,
    };
    let is_open = open.contains(&i);
    let all = if tools.iter().any(|x| x.state == ToolState::Running) { ToolState::Running } else if tools.iter().any(|x| x.state == ToolState::Failed) { ToolState::Failed } else { ToolState::Done };
    kit::assistant_tool_frame(ui, false, |ui| {
        ui.spacing_mut().item_spacing.y = t.space_4;
        let text = summary(tools);
        let row = ui.horizontal(|ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.x = t.space_6;
            let (arrow, _) = ui.allocate_exact_size(egui::Vec2::splat(t.space_16), egui::Sense::hover());
            kit::disclosure(ui.painter(), arrow.center(), is_open, t.form_dim);
            kit::assistant_tool_status(ui, mark(all));
            ui.add(Label::new(RichText::new(&text).size(t.font_small).color(t.form_ink)).selectable(false).truncate());
        });
        let r = ui.interact(row.response.rect, ui.scope_id().with("fold"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::DisclosureTriangle, true, is_open, &text));
        if r.clicked() && !open.remove(&i) {
            open.insert(i);
        }
        if !is_open {
            return;
        }
        for (n, tool) in tools.iter().enumerate() {
            ui.push_id(n, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = t.space_6;
                    ui.add_space(t.space_16);
                    kit::assistant_tool_status(ui, mark(tool.state));
                    ui.add(Label::new(RichText::new(&tool.name).size(t.font_small).color(t.form_ink)).truncate());
                });
                let given = if tool.input.is_null() { String::new() } else { tool.input.to_string() };
                details(ui, "given", &[given.as_str(), tool.output.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("\n\n"), DETAILS);
            });
        }
    });
}

/// The most height longer text gets before it scrolls.
const DETAILS: f32 = 150.0;

/// Longer text in a box of its own that scrolls when it is higher than `most`. Returns the height
/// of the text shown.
fn details(ui: &mut Ui, salt: &str, text: &str, most: f32) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let t = Tokens::get();
    kit::assistant_tool_detail(ui, |ui| {
        ui.set_min_width(ui.available_width());
        egui::ScrollArea::vertical().id_salt(salt).max_height(most).min_scrolled_height(0.0).auto_shrink([false, true]).show(ui, |ui| {
            ui.add(Label::new(RichText::new(text).monospace().size(t.font_small).color(t.form_ink)).wrap());
        }).inner_rect.height()
    }).inner
}

/// The oldest request that waits for an answer. Its details scroll in what is left of the height
/// under a few lines of the conversation, so the buttons stay in view.
fn question(ui: &mut Ui, a: &mut State, act: &mut Option<Act>) {
    let t = Tokens::get();
    let Some(h) = a.held.front() else { return };
    let design = h.reach == Reach::Design;
    let most = (ui.max_rect().bottom() - a.body_top - a.question_rest - 2.0 * t.space_16).clamp(t.space_24, DETAILS);
    let mut shown = 0.0;
    let r = egui::Frame::NONE.inner_margin(egui::Margin { left: t.space_10 as i8, right: t.space_10 as i8, top: t.space_4 as i8, bottom: 0 }).show(ui, |ui| {
        kit::assistant_approval(ui, &h.title, |ui| {
            dim(ui, if design {
                "Changes the design; Undo takes it back. Allow All covers the rest of this request."
            } else {
                "Works with files, the network, another project or your own changes. Undo does not take it back."
            });
            shown = details(ui, "asked", &h.detail, most);
            if a.held.len() > 1 {
                dim(ui, &format!("{} more waiting", a.held.len() - 1));
            }
            // Right to left: Allow is at the right end.
            kit::assistant_actions(ui, |ui| {
                ui.spacing_mut().item_spacing.x = t.space_6;
                if kit::primary_button(ui, "Allow").clicked() {
                    *act = Some(Act::Answer { yes: true, all: false });
                }
                if design && kit::button(ui, "Allow All", kit::Button::Normal).on_hover_text("Do not ask again about design changes until the agent has finished this request").clicked() {
                    *act = Some(Act::Answer { yes: true, all: true });
                }
                if kit::button(ui, "Do Not Allow", kit::Button::Normal).clicked() {
                    *act = Some(Act::Answer { yes: false, all: false });
                }
            });
        });
    });
    a.question_rest = r.response.rect.height() - shown;
}

fn foot(ui: &mut Ui, a: &mut State, context: &str, act: &mut Option<Act>) {
    let t = Tokens::get();
    let ended = a.chat.as_ref().is_some_and(|c| matches!(c.client.state(), Run::Ended(_)));
    let (busy, stopping) = (a.turn.is_some(), a.chat.as_ref().is_some_and(|c| c.client.state() == &Run::Stopping));
    // A long message scrolls before it takes the height of a small panel.
    let input = ((ui.max_rect().bottom() - a.body_top) * 0.25).clamp(2.0 * t.space_16, 160.0);
    kit::assistant_composer_footer(ui, |ui| {
        if let Some(e) = &a.failed {
            kit::assistant_banner(ui, Tone::Error, |ui| ui.add(Label::new(RichText::new(e).size(t.font_label).color(t.form_ink)).wrap()));
        }
        if ended {
            dim(ui, "The agent has ended. Choose New to start another conversation.");
        }
        // Nothing can be sent while a question waits, so it gets this row's height.
        if a.held.is_empty() {
            ui.horizontal_wrapped(|ui| {
                kit::workspace_chip(ui, context).on_hover_text("With each message the agent is told what you have open and selected, and gets the rules for that editor");
                for (i, f) in a.files.iter().enumerate() {
                    let name = f.file_name().unwrap_or_default().to_string_lossy();
                    if ui.small_button(format!("{name}  x")).on_hover_text("Remove this file").clicked() {
                        *act = Some(Act::Detach(i));
                    }
                }
            });
        }
        let id = Shell::agents_box();
        let focused = ui.memory(|m| m.has_focus(id));
        // Enter sends; Shift+Enter is a new line.
        let enter = focused && ui.input_mut(|i| !i.modifiers.any() && i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        let can = !busy && !ended && !a.input.trim().is_empty();
        kit::assistant_composer(ui, focused, |ui| {
            egui::ScrollArea::vertical().id_salt("agents_box").max_height(input).min_scrolled_height(0.0).auto_shrink([false, true]).show(ui, |ui| kit::assistant_input(ui, id, &mut a.input, HINT));
            ui.horizontal(|ui| {
                if kit::assistant_add(ui, !ended, "Attach a datasheet or another file the agent may read").clicked() {
                    *act = Some(Act::Attach);
                }
                let now = setting();
                egui::ComboBox::from_id_salt("agents_setting").selected_text(now.label()).show_ui(ui, |ui| {
                    for s in Setting::ALL {
                        if ui.selectable_label(s == now, s.label()).on_hover_text(about(s)).clicked() {
                            *act = Some(Act::Setting(s));
                        }
                    }
                }).response.on_hover_text(about(now));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let clicked = kit::assistant_send(ui, if busy { !stopping } else { can }, busy, if busy { "Stop" } else { "Send" }).clicked();
                    if busy && clicked {
                        *act = Some(Act::Stop);
                    } else if can && (clicked || enter) {
                        *act = Some(Act::Send);
                    }
                });
            });
        });
        dim(ui, "This conversation and the design data and files the agent reads go to your Claude Code provider.");
    });
}

fn about(s: Setting) -> &'static str {
    match s {
        Setting::ReadOnly => "The agent can read the design, run checks and take pictures. It cannot change anything.",
        Setting::Ask => "Reading and checking run freely. The agent asks before each change.",
        Setting::Allow => "The agent changes the open design without asking; you can undo it. It still asks before it works with files or the network.",
    }
}
