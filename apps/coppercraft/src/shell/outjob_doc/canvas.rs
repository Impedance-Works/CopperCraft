//! The body of an Export Set tab: header, readiness strip, outputs and container cards.

use super::*;

/// What a click in the editor asked for, done after it is drawn.
enum Act {
    Enable(String, bool),
    Run(Option<String>),
    /// Set the variant of one output ("Container/Output") or, with none, of the whole job.
    Variant(Option<String>, String),
    Configure(String),
    Go(Go),
    Preview(PathBuf),
    /// Add an output of this kind id.
    Add(String),
    /// Move an output up (-1) or down (1).
    Move(String, i64),
    Delete(String),
    /// Make an output write into another container.
    Link(String, String),
    /// Make an output from another board (None: the job's board).
    Source(String, Option<String>),
    /// Add a container of this kind (folder, zip).
    AddContainer(&'static str),
    /// Make a container write a zip (true) or a folder.
    Zip(String, bool),
    DeleteContainer(String),
}

/// An output's port being dragged onto a container card: the output ("Container/Output").
struct LinkDrag(String);

impl Shell {
    /// The editor area of an Export Set tab. Returns false when the active tab is not one.
    pub(in crate::shell) fn oj_canvas(&mut self, ui: &mut Ui) -> bool {
        let Some(path) = self.oj_active() else { return false };
        let t = solidcraft_theme::Tokens::get();
        let full = ui.available_rect_before_wrap();
        ui.painter().rect_filled(full, 0.0, t.file_background);
        // The editor sits in the part of the document area no panel covers.
        let area = crate::shell::docking::uncovered().map(|f| f.intersect(full)).filter(|r| r.width() > 300.0 && r.height() > 200.0).unwrap_or(full).shrink(t.space_16);
        ui.allocate_rect(full, Sense::hover());
        let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(area));
        let job = match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| OutJob::parse(&t).map_err(|e| e.to_string())) {
            Ok(j) => j,
            Err(e) => {
                ui.colored_label(t.error, format!("{} could not be read: {e}. Fix the file or add it again from File > New > Export Set from Template", path.display()));
                return true;
            }
        };
        let mut act = None;
        let variants: Vec<String> = self.session.project.variants.iter().map(|v| v.name.clone()).collect();
        let active = self.session.project.active_variant().map(|v| v.name.clone());
        // With no variants there is nothing to choose, unless the job still names one that is gone.
        let choose = !variants.is_empty() || job.variant.iter().chain(job.containers.iter().flat_map(|c| &c.outputs).filter_map(|o| o.variant.as_ref())).any(|v| !v.is_empty());
        let boards: Vec<String> = self.session.project.boards.iter().map(|b| b.name.clone()).collect();
        let board = {
            self.oj.board = self.oj.board.min(boards.len().saturating_sub(1));
            self.oj.board
        };
        let board_name = boards.get(board).cloned().unwrap_or_default();
        let project = self.session.project.name.clone();
        let proj_dir = project_dir(self.session.path.as_deref());
        let outputs_rel = crate::shell::prefs::get().output_dir;
        let jlc = job.name.to_ascii_lowercase().contains("jlc") || job.containers.iter().flat_map(|c| &c.outputs).any(|o| matches!(&o.kind, Kind::PickAndPlace(p) if p.jlcpcb));
        let ready = if boards.is_empty() { vec![] } else { self.oj_readiness(ui.ctx(), board, jlc, job.builds(None, active.as_deref()).filter(|v| variants.iter().any(|n| n == v)).unwrap_or("")) };
        let done = self.oj.done.clone();
        let desc = job.extra.get("description").and_then(Value::as_str).unwrap_or("").to_string();
        let row_h = t.control_height.max(24.0);
        let sel = self.oj.selected.clone().filter(|(p, _)| *p == path).map(|(_, id)| id);
        let focus = self.oj.focus.clone().filter(|(p, _)| *p == path).map(|(_, c)| c);
        let by_name = |n: &str| job.containers.iter().position(|c| c.name == n);
        // The container lit up: the one under the pointer last frame, else the picked one, else the picked output's.
        let lit = self.oj.hot.filter(|&i| i < job.containers.len()).or_else(|| focus.as_deref().and_then(by_name)).or_else(|| sel.as_deref().and_then(|id| id.split_once('/')).and_then(|(c, _)| by_name(c)));
        let runs: Vec<(String, u64, bool)> = self.oj.runs.iter().filter(|r| r.0 == path).map(|r| (r.1.clone(), r.2, r.3)).collect();
        let mut hot = None;
        let mut board_pick = None;
        let mut select_output = None;
        let mut focus_pick = None;
        let mut rename = None;

        egui::ScrollArea::both().id_salt("outjob-editor").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(t.space_8, t.space_6);
            let w = ui.available_width();
            // Header: the job, its fab, board and variant, and Generate All.
            egui::Frame::NONE.fill(t.file_surface).stroke(egui::Stroke::new(1.0, t.file_border)).corner_radius(t.radius_md).inner_margin(t.space_16).show(ui, |ui| {
                ui.set_width(w - 2.0 * t.space_16 - 2.0);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
                    icons::doc(ui.painter(), r, "outjob");
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = t.space_2;
                        ui.label(RichText::new(&job.name).size(t.font_heading).strong().color(t.text));
                        let file = path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                        ui.label(RichText::new(format!("Export Set  ·  {file}")).size(t.font_small).color(t.text_dim)).on_hover_text(path.display().to_string());
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let go = primary(ui, "Generate All", vec2(150.0, t.form_button_height.max(34.0)));
                        if go.on_hover_text("Write every container's enabled outputs").clicked() {
                            act = Some(Act::Run(None));
                        }
                        ui.add_space(t.space_8);
                        if jlc {
                            let chip = egui::Frame::NONE.fill(t.accent_soft).corner_radius(t.radius_sm).inner_margin(egui::Margin::symmetric(8, 3)).show(ui, |ui| {
                                ui.label(RichText::new("Fab: JLCPCB").color(t.accent).strong());
                            });
                            if !desc.is_empty() {
                                let _ = chip.response.on_hover_text(&desc);
                            }
                        }
                    });
                });
                // Variant and data source for the whole job, as the top of Altium's editor.
                ui.add_space(t.space_8);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Variant Choice").color(t.text_dim)).on_hover_text("The variant the outputs build; each output that follows one can choose its own");
                    if !choose {
                        ui.add_enabled(false, egui::Button::new(BASE)).on_disabled_hover_text("The project has no variants: add one in the Variants panel");
                    } else if let Some(v) = variant_combo(ui, "outjob-variant".into(), 220.0, &job, None, active.as_deref(), &variants) {
                        act = Some(Act::Variant(None, v));
                    }
                    ui.add_space(t.space_16);
                    ui.label(RichText::new("Data Source").color(t.text_dim)).on_hover_text("The board the outputs are made from, unless an output names its own");
                    egui::ComboBox::from_id_salt("outjob-board").selected_text(if boards.is_empty() { "[No Board]".to_string() } else { format!("{board_name}.ccpcb") }).show_ui(ui, |ui| {
                        for (i, b) in boards.iter().enumerate() {
                            if ui.selectable_label(i == board, format!("{b}.ccpcb")).clicked() {
                                board_pick = Some(i);
                            }
                        }
                    });
                });
                if boards.is_empty() {
                    ui.colored_label(t.error, "The project has no board to make outputs for: add one with File > New > PCB");
                }
                // The readiness strip: click a check to see its problems.
                if ready.is_empty() && !boards.is_empty() {
                    ui.add_space(t.space_6);
                    ui.weak("Checking the design...");
                } else if !ready.is_empty() {
                    ui.add_space(t.space_6);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = t.space_6;
                        for r in &ready {
                            let fill = if r.ok { t.file_background } else { t.form_error_fill };
                            let resp = egui::Frame::NONE.fill(fill).stroke(egui::Stroke::new(1.0, t.file_border)).corner_radius(t.radius_lg).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = t.space_4;
                                    let (m, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                                    mark(ui, m, r.ok);
                                    ui.label(RichText::new(&r.label).color(t.text));
                                });
                            }).response;
                            let resp = ui.interact(resp.rect, ui.scope_id().with(("ready", &r.label)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                            if resp.on_hover_text(if r.ok { "Passes. Click to run the check again" } else { "Click to see the problems in Messages" }).clicked() {
                                act = Some(Act::Go(r.go));
                            }
                        }
                    });
                }
            });
            ui.add_space(t.space_12);

            // Three columns, as Altium's editor: the outputs, the wires, and the containers they write into.
            let cards_w = 320.0_f32.min(w * 0.32).max(220.0);
            let gutter = 96.0_f32.min(w * 0.08);
            let [src_w, on_w, cfg_w, port_w] = [150.0, 58.0, 84.0, 18.0];
            let var_w = if choose { 190.0 } else { 0.0 };
            // Where the page is too narrow for every column it scrolls sideways, so the wires never cross them.
            let fixed_w = 14.0 + 24.0 + src_w + var_w + on_w + cfg_w + port_w + 7.0 * t.space_8;
            let table_w = (w - cards_w - gutter).max(fixed_w + 110.0);
            let mut ports: Vec<(usize, egui::Pos2, bool)> = vec![];
            let mut sockets = vec![None::<egui::Pos2>; job.containers.len()];
            let mut drag_from: Option<(egui::Pos2, Color32)> = None;
            let dragging = egui::DragAndDrop::has_payload_of_type::<LinkDrag>(ui.ctx());
            let offset = crate::shell::msgs::utc_offset();
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                // The outputs, grouped by what they are for.
                ui.allocate_ui_with_layout(vec2(table_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.x = t.space_8;
                    ui.set_width(table_w);
                    let name_w = table_w - fixed_w;
                    ui.horizontal(|ui| {
                        cell(ui, 14.0 + 24.0 + t.space_8, 18.0, |_| {});
                        for (label, cw) in [("Name", name_w), ("Data Source", src_w), ("Variant", var_w), ("Enabled", on_w)] {
                            if cw > 0.0 {
                                cell(ui, cw, 18.0, |ui| ui.label(RichText::new(label).size(t.font_small).color(t.text_dim)));
                            }
                        }
                    });
                    for cat in CATEGORIES {
                        ui.add_space(t.space_4);
                        ui.label(RichText::new(format!("{cat} Outputs")).strong().color(t.text));
                        let (line, _) = ui.allocate_exact_size(vec2(table_w, 1.0), Sense::hover());
                        ui.painter().rect_filled(line, 0.0, t.file_border);
                        for (ci, c) in job.containers.iter().enumerate() {
                            for o in c.outputs.iter().filter(|o| category(&o.kind) == cat) {
                                let id = format!("{}/{}", c.name, o.name);
                                let colour = container_colour(ci);
                                let (row, rresp) = ui.allocate_exact_size(vec2(table_w, row_h), Sense::click());
                                if rresp.hovered() {
                                    hot = Some(ci);
                                    ui.painter().rect_filled(row, t.radius_sm, t.hover);
                                }
                                if lit == Some(ci) {
                                    ui.painter().rect_filled(row, t.radius_sm, faded(colour, 0.12));
                                }
                                if sel.as_deref() == Some(id.as_str()) {
                                    ui.painter().rect_filled(row, t.radius_sm, t.accent_soft);
                                }
                                if rresp.clicked() {
                                    select_output = Some(id.clone());
                                }
                                if rresp.double_clicked() {
                                    act = Some(Act::Configure(id.clone()));
                                }
                                rresp.context_menu(|ui| {
                                    if ui.button("Configure...").clicked() {
                                        act = Some(Act::Configure(id.clone()));
                                    }
                                    if ui.button("Rename...").clicked() {
                                        rename = Some((path.clone(), id.clone(), o.name.clone(), false));
                                    }
                                    ui.menu_button("Write To", |ui| {
                                        for (k, other) in job.containers.iter().enumerate() {
                                            if ui.add_enabled(k != ci, egui::Button::new(&other.name)).clicked() {
                                                act = Some(Act::Link(id.clone(), other.name.clone()));
                                            }
                                        }
                                    });
                                    ui.separator();
                                    if ui.button("Move Up").clicked() {
                                        act = Some(Act::Move(id.clone(), -1));
                                    }
                                    if ui.button("Move Down").clicked() {
                                        act = Some(Act::Move(id.clone(), 1));
                                    }
                                    ui.separator();
                                    if ui.button("Delete").clicked() {
                                        act = Some(Act::Delete(id.clone()));
                                    }
                                });
                                let mut rui = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(Layout::left_to_right(Align::Center)));
                                let rui = &mut rui;
                                dot(rui, colour);
                                rui.add_space(4.0);
                                let (ir, _) = rui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                                icons::paint(rui.painter(), ir, kind_icon(&o.kind), t.text);
                                let ink = if o.enabled { t.text } else { t.text_dim };
                                cell(rui, name_w, row_h, |ui| {
                                    ui.add(egui::Label::new(RichText::new(&o.name).color(ink)).truncate().selectable(false)).on_hover_text(format!("{}, written into {} ({})", kind_title(&o.kind), c.name, o.kind.id()));
                                });
                                cell(rui, src_w, row_h, |ui| {
                                    if o.kind.from_board() && !boards.is_empty() {
                                        let shown = format!("{}.ccpcb", o.source.as_deref().unwrap_or(&board_name));
                                        egui::ComboBox::from_id_salt(("outjob-src", &id)).width(src_w - 8.0).selected_text(shown).show_ui(ui, |ui| {
                                            if ui.selectable_label(o.source.is_none(), format!("Job Data Source ({board_name}.ccpcb)")).clicked() && o.source.is_some() {
                                                act = Some(Act::Source(id.clone(), None));
                                            }
                                            for b in &boards {
                                                if ui.selectable_label(o.source.as_deref() == Some(b.as_str()), format!("{b}.ccpcb")).clicked() && o.source.as_deref() != Some(b.as_str()) {
                                                    act = Some(Act::Source(id.clone(), Some(b.clone())));
                                                }
                                            }
                                        });
                                    } else if !matches!(o.kind, Kind::Unsupported { .. }) {
                                        ui.add(egui::Label::new(RichText::new("[Project]").color(t.text_dim)).selectable(false)).on_hover_text("Made from the whole project, not one board");
                                    }
                                });
                                if var_w > 0.0 {
                                    cell(rui, var_w, row_h, |ui| {
                                        if o.kind.follows_variant() && let Some(v) = variant_combo(ui, format!("outjob-variant-{id}"), var_w - 8.0, &job, Some(o), active.as_deref(), &variants) {
                                            act = Some(Act::Variant(Some(id.clone()), v));
                                        }
                                    });
                                }
                                cell(rui, on_w, row_h, |ui| {
                                    let mut on = o.enabled;
                                    if ui.checkbox(&mut on, "").on_hover_text("Off skips this output when its container runs").changed() {
                                        act = Some(Act::Enable(id.clone(), on));
                                    }
                                });
                                cell(rui, cfg_w, row_h, |ui| {
                                    if ui.button("Configure").on_hover_text("Change this output's settings (or double-click the row)").clicked() {
                                        act = Some(Act::Configure(id.clone()));
                                    }
                                });
                                // The port its wire leaves from: drag it onto a container to write there.
                                let pc = egui::pos2(row.right() - port_w / 2.0, row.center().y);
                                let presp = ui.interact(egui::Rect::from_center_size(pc, vec2(16.0, 16.0)), ui.scope_id().with(("outjob-port", &id)), Sense::drag());
                                presp.dnd_set_drag_payload(LinkDrag(id.clone()));
                                let big = presp.hovered() || presp.dragged();
                                if big {
                                    hot = Some(ci);
                                }
                                if o.enabled {
                                    ui.painter().circle_filled(pc, if big { 6.0 } else { 4.5 }, colour);
                                } else {
                                    ui.painter().circle(pc, if big { 5.5 } else { 4.0 }, t.file_surface, egui::Stroke::new(1.5, faded(colour, 0.6)));
                                }
                                if presp.dragged() {
                                    drag_from = Some((pc, colour));
                                }
                                presp.on_hover_text(format!("Writes into {}: drag onto another container to change where it goes", c.name));
                                ports.push((ci, pc, o.enabled));
                            }
                        }
                        // Add an output of this category, from a dropdown as Altium's.
                        let (r, aresp) = ui.allocate_exact_size(vec2(table_w, row_h), Sense::click());
                        let ink = if aresp.hovered() { t.text } else { t.text_dim };
                        if aresp.hovered() {
                            ui.painter().rect_filled(r, t.radius_sm, t.hover);
                        }
                        let x = r.left() + 14.0 + 22.0 + t.space_8;
                        ui.painter().text(egui::pos2(r.left() + 14.0 + 11.0, r.center().y), egui::Align2::CENTER_CENTER, "+", egui::FontId::proportional(t.font_body + 2.0), ink);
                        let g = ui.painter().layout_no_wrap(format!("Add New {cat} Output"), egui::FontId::proportional(t.font_body), ink);
                        ui.painter().galley(egui::pos2(x, r.center().y - g.size().y / 2.0), g, ink);
                        let aresp = aresp.on_hover_text(format!("Add a {} output to this job", cat.to_lowercase()));
                        egui::Popup::menu(&aresp).show(|ui| {
                            ui.set_min_width(200.0);
                            for (label, kind) in add_choices(cat) {
                                match kind {
                                    Some(k) => {
                                        if ui.button(*label).clicked() {
                                            act = Some(Act::Add(k.to_string()));
                                        }
                                    }
                                    None => {
                                        let b = ui.add_enabled(false, egui::Button::new(*label));
                                        crate::shell::soon::pill(ui, ui.max_rect().right() - t.space_4, b.rect.center().y);
                                    }
                                }
                            }
                        });
                    }
                });
                ui.add_space(gutter);
                // The output containers, as cards.
                ui.allocate_ui_with_layout(vec2(cards_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing = vec2(t.space_8, t.space_6);
                    ui.set_width(cards_w);
                    ui.label(RichText::new("Output Containers").strong().color(t.text));
                    for (ci, c) in job.containers.iter().enumerate() {
                        let colour = container_colour(ci);
                        let on = c.outputs.iter().filter(|o| o.enabled).count();
                        let dest = destination(c, &outputs_rel, &project, &board_name, job.builds(None, active.as_deref()).unwrap_or(""));
                        let picked = focus.as_deref() == Some(c.name.as_str());
                        let card = egui::Frame::NONE.fill(t.file_surface).stroke(egui::Stroke::new(1.0, t.file_border)).corner_radius(t.radius_md).inner_margin(t.space_12).show(ui, |ui| {
                            ui.set_width(cards_w - 2.0 * t.space_12 - 4.0);
                            // The title line: click to light up this container's outputs, right-click for its menu.
                            let (hr, hresp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                            let p = ui.painter();
                            container_icon(ui, egui::Rect::from_center_size(egui::pos2(hr.left() + 11.0, hr.center().y), vec2(20.0, 18.0)), c.zip, colour);
                            let g = p.layout_no_wrap(c.name.clone(), egui::FontId::proportional(t.font_body + 1.0), t.text);
                            p.galley(egui::pos2(hr.left() + 28.0, hr.center().y - g.size().y / 2.0), g, t.text);
                            p.text(egui::pos2(hr.right(), hr.center().y), egui::Align2::RIGHT_CENTER, if c.zip { "Zip" } else { "Folder Structure" }, egui::FontId::proportional(t.font_small), t.text_dim);
                            if hresp.clicked() {
                                focus_pick = Some((c.name.clone(), picked));
                            }
                            hresp.on_hover_text("Click to light up the outputs written into this container; right-click to rename, zip or delete it").context_menu(|ui| {
                                if ui.button("Rename...").clicked() {
                                    rename = Some((path.clone(), c.name.clone(), c.name.clone(), true));
                                }
                                if ui.button(if c.zip { "Write a Folder" } else { "Write One Zip File" }).clicked() {
                                    act = Some(Act::Zip(c.name.clone(), !c.zip));
                                }
                                ui.separator();
                                if ui.button("Delete Container").clicked() {
                                    act = Some(Act::DeleteContainer(c.name.clone()));
                                }
                            });
                            let full = proj_dir.as_ref().map(|d| d.join(&dest));
                            ui.add(egui::Label::new(RichText::new(&dest).size(t.font_small).color(t.text_dim)).wrap()).on_hover_text(full.as_ref().map_or_else(|| format!("{dest} (save the project to choose its folder)"), |f| f.display().to_string()));
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("{on} of {} outputs on", c.outputs.len())).size(t.font_small).color(t.text_dim));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let disk = full.as_ref().map(|f| PathBuf::from(f.to_string_lossy().trim_end_matches('/'))).and_then(|f| std::fs::metadata(f).ok()).and_then(|m| m.modified().ok()).and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
                                    let when = |s: u64| crate::shell::msgs::clock(s, offset).get(..5).unwrap_or("").to_string();
                                    match runs.iter().find(|r| r.0 == c.name) {
                                        Some((_, at, ok)) => {
                                            ui.label(RichText::new(when(*at)).size(t.font_small).color(t.text_dim));
                                            if *ok { badge(ui, "Passed", Color32::WHITE, t.form_success) } else { badge(ui, "Failed", Color32::WHITE, t.error) }
                                        }
                                        None => match disk {
                                            Some(at) => {
                                                ui.label(RichText::new(when(at)).size(t.font_small).color(t.text_dim));
                                                badge(ui, "On disk", t.text, t.file_background);
                                            }
                                            None => badge(ui, "Not run yet", t.text_dim, t.file_background),
                                        },
                                    }
                                });
                            });
                            if primary(ui, "Generate Content", vec2(ui.available_width(), t.form_button_height.max(28.0))).on_hover_text(format!("Write {}'s enabled outputs", c.name)).clicked() {
                                act = Some(Act::Run(Some(c.name.clone())));
                            }
                            hr
                        });
                        let resp = &card.response;
                        // A lit or picked card gets its colour's border, drawn over so the card keeps its size.
                        if lit == Some(ci) || picked {
                            ui.painter().rect_stroke(resp.rect, t.radius_md, egui::Stroke::new(2.0, colour), egui::StrokeKind::Inside);
                        }
                        if resp.contains_pointer() && !dragging {
                            hot = Some(ci);
                        }
                        if resp.dnd_hover_payload::<LinkDrag>().is_some() {
                            ui.painter().rect_stroke(resp.rect.expand(2.0), t.radius_md, egui::Stroke::new(2.0, colour), egui::StrokeKind::Outside);
                        }
                        if let Some(d) = resp.dnd_release_payload::<LinkDrag>() {
                            act = Some(Act::Link(d.0.clone(), c.name.clone()));
                        }
                        // The socket the wires of its outputs end at.
                        let sk = egui::pos2(resp.rect.left(), card.inner.center().y);
                        ui.painter().circle(sk, 5.0, colour, egui::Stroke::new(2.0, t.file_background));
                        sockets[ci] = Some(sk);
                        ui.add_space(t.space_4);
                    }
                    // Add a container, as Altium's Add New Output Container.
                    let (r, aresp) = ui.allocate_exact_size(vec2(cards_w, row_h), Sense::click());
                    let ink = if aresp.hovered() { t.text } else { t.text_dim };
                    if aresp.hovered() {
                        ui.painter().rect_filled(r, t.radius_sm, t.hover);
                    }
                    ui.painter().text(egui::pos2(r.left() + 11.0, r.center().y), egui::Align2::CENTER_CENTER, "+", egui::FontId::proportional(t.font_body + 2.0), ink);
                    ui.painter().text(egui::pos2(r.left() + 28.0, r.center().y), egui::Align2::LEFT_CENTER, "Add New Output Container", egui::FontId::proportional(t.font_body), ink);
                    let aresp = aresp.on_hover_text("Add a folder or zip for outputs to write into");
                    egui::Popup::menu(&aresp).show(|ui| {
                        ui.set_min_width(200.0);
                        if ui.button("Folder Structure").clicked() {
                            act = Some(Act::AddContainer("folder"));
                        }
                        if ui.button("Zip").clicked() {
                            act = Some(Act::AddContainer("zip"));
                        }
                        if crate::shell::soon::shown() {
                            let b = ui.add_enabled(false, egui::Button::new("PDF"));
                            crate::shell::soon::pill(ui, ui.max_rect().right() - t.space_4, b.rect.center().y);
                        }
                    });
                    // The last run's files, one card each.
                    if let Some(done) = &done {
                        ui.add_space(t.space_8);
                        ui.label(RichText::new("Results").strong().color(t.text));
                        if let Some(e) = &done.error {
                            ui.add(egui::Label::new(RichText::new(e).color(t.error)).wrap());
                        }
                        if done.files.is_empty() && done.error.is_none() {
                            ui.label(RichText::new("Nothing was written: every output is off").color(t.text_dim));
                        }
                        for (p, inside) in &done.files {
                            let meta = std::fs::metadata(p).ok();
                            let rel = proj_dir.as_ref().and_then(|d| p.strip_prefix(d).ok()).unwrap_or(p).display().to_string();
                            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                            let when = meta.as_ref().and_then(|m| m.modified().ok()).and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| crate::shell::msgs::clock(d.as_secs(), offset)).unwrap_or_default();
                            let mut facts = vec![meta.as_ref().map_or("missing".into(), |m| human_size(m.len())), when.get(..5).unwrap_or("").to_string()];
                            if *inside > 0 {
                                facts.push(plural(*inside, "file inside", "files inside"));
                            }
                            egui::Frame::NONE.fill(t.file_surface).stroke(egui::Stroke::new(1.0, t.file_border)).corner_radius(t.radius_md).inner_margin(t.space_8).show(ui, |ui| {
                                ui.set_width(cards_w - 2.0 * t.space_8 - 2.0);
                                ui.horizontal(|ui| {
                                    let (ir, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                                    icons::paint(ui.painter(), ir, file_icon(p), t.text);
                                    ui.add(egui::Label::new(RichText::new(&name).color(t.text)).truncate()).on_hover_text(format!("{rel}\n{}", p.display()));
                                });
                                ui.label(RichText::new(facts.join("  \u{b7}  ")).size(t.font_small).color(t.text_dim));
                                ui.horizontal(|ui| {
                                    if ui.button("Open").on_hover_text("Open with the app your computer uses for this file").clicked() {
                                        open_path(p);
                                    }
                                    if ui.button(if cfg!(target_os = "macos") { "Reveal in Finder" } else { "Show in Folder" }).clicked() {
                                        reveal(p);
                                    }
                                    let fab = p.extension().is_some_and(|e| e == "zip") || crate::shell::gerber_doc::is_fab(p);
                                    if fab && ui.button("Preview").on_hover_text("Open the files as the fab will read them, layer by layer").clicked() {
                                        act = Some(Act::Preview(p.clone()));
                                    }
                                });
                            });
                        }
                        for wmsg in &done.warnings {
                            ui.horizontal_top(|ui| {
                                let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                                warn_icon(ui, ir);
                                ui.add(egui::Label::new(RichText::new(wmsg).size(t.font_small).color(t.text)).wrap());
                            });
                        }
                    }
                });
            });
            // The wires, from each output's port to its container's socket: the lit container's
            // stand out and the rest fade; a disabled output's wire is faint.
            for (ci, a, on) in &ports {
                let Some(b) = sockets[*ci] else { continue };
                let (width, alpha) = match lit {
                    Some(l) if l == *ci => (2.4, 1.0),
                    Some(_) => (1.2, 0.16),
                    None => (1.6, 0.7),
                };
                let alpha = if *on { alpha } else { alpha * 0.35 };
                wire(ui, *a + vec2(5.0, 0.0), b - vec2(5.0, 0.0), egui::Stroke::new(width, faded(container_colour(*ci), alpha)));
            }
            if let (Some((a, colour)), Some(to)) = (drag_from, ui.ctx().pointer_latest_pos()) {
                wire(ui, a, to, egui::Stroke::new(2.0, colour));
            }
        });
        if let Some(i) = board_pick {
            self.oj.board = i;
        }
        if let Some(id) = select_output {
            self.oj.selected = Some((path.clone(), id));
            self.oj.focus = None;
        }
        if let Some((name, picked)) = focus_pick {
            self.oj.focus = (!picked).then(|| (path.clone(), name));
            self.oj.selected = None;
        }
        if let Some(r) = rename {
            self.oj.rename = Some(r);
        }
        self.oj.hot = hot;
        match act {
            Some(Act::Enable(output, on)) => {
                self.engine("outjob.output.enable", json!({"job": path, "output": output, "enabled": on}));
            }
            Some(Act::Run(only)) => self.oj_run(Some(&path), only.as_deref()),
            Some(Act::Variant(output, variant)) => {
                self.engine("outjob.set_variant", json!({"job": path, "output": output, "variant": variant}));
            }
            Some(Act::Configure(output)) => {
                let found = job.containers.iter().flat_map(|c| c.outputs.iter().map(move |o| (c, o))).find(|(c, o)| format!("{}/{}", c.name, o.name) == output);
                if let Some((_, o)) = found {
                    let settings = serde_json::to_value(&o.kind).ok().map(|v| v["settings"].clone()).unwrap_or(Value::Null);
                    let title = format!("{}: {}", o.name, kind_title(&o.kind));
                    self.oj.config = Some(Config { job: path.clone(), output, title, fields: fields(&settings), large: false });
                }
            }
            Some(Act::Go(go)) => {
                match go {
                    Go::Erc => {
                        self.oj_show_doc(DocKind::Schematic, 0);
                        self.run_erc();
                    }
                    Go::Drc => {
                        self.oj_show_doc(DocKind::Pcb, board);
                        self.run_drc(board);
                    }
                    Go::Check => {
                        self.oj_show_doc(DocKind::Pcb, board);
                        self.run_check(board);
                    }
                }
                self.dock_show("view.panel.messages");
            }
            Some(Act::Preview(p)) => self.gv_open(p),
            Some(Act::Add(kind)) => {
                if let Some(o) = self.engine("outjob.output.add", json!({"job": path, "kind": kind})).and_then(|v| v["output"].as_str().map(String::from)) {
                    self.oj.selected = Some((path.clone(), o));
                }
            }
            Some(Act::Move(output, by)) => {
                self.engine("outjob.output.move", json!({"job": path, "output": output, "by": by}));
            }
            Some(Act::Delete(output)) => {
                if self.engine("outjob.output.delete", json!({"job": path, "output": output})).is_some()
                    && let Some(sel) = self.oj.selected.take().filter(|(_, id)| *id != output)
                {
                    self.oj.selected = Some(sel);
                }
            }
            Some(Act::Link(output, container)) => {
                if let Some(o) = self.engine("outjob.output.link", json!({"job": path, "output": output, "container": container})).and_then(|v| v["output"].as_str().map(String::from)) {
                    self.oj.selected = Some((path.clone(), o));
                    self.oj.focus = None;
                }
            }
            Some(Act::Source(output, source)) => {
                self.engine("outjob.output.source", json!({"job": path, "output": output, "source": source}));
            }
            Some(Act::AddContainer(kind)) => {
                if let Some(c) = self.engine("outjob.container.add", json!({"job": path, "kind": kind})).and_then(|v| v["container"].as_str().map(String::from)) {
                    self.oj.focus = Some((path.clone(), c));
                    self.oj.selected = None;
                }
            }
            Some(Act::Zip(container, zip)) => {
                self.engine("outjob.container.set", json!({"job": path, "container": container, "zip": zip}));
            }
            Some(Act::DeleteContainer(container)) => {
                if self.engine("outjob.container.delete", json!({"job": path, "container": container})).is_some()
                    && let Some(focus) = self.oj.focus.take().filter(|(_, c)| *c != container)
                {
                    self.oj.focus = Some(focus);
                }
            }
            None => {}
        }
        self.oj_rename_window(ui.ctx());
        true
    }
}
