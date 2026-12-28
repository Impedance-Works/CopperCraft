//! Small painted parts of the editor: icons, badges, wires, pickers and file opening.

use super::*;

pub(super) fn human_size(n: u64) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..1_048_576 => format!("{:.1} KB", n as f64 / 1024.0),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.0),
    }
}

/// Open a file or folder with the system's app for it.
pub(super) fn open_path(p: &Path) {
    let _ = crate::shell::dialog::launch(p);
}

/// Show a file in Finder (Explorer, or its folder elsewhere).
pub(in crate::shell) fn reveal(p: &Path) {
    if crate::shell::dialog::automated() {
        return crate::shell::dialog::note(format!("would show {}", p.display()));
    }
    let _ = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg("-R").arg(p).spawn()
    } else if cfg!(windows) {
        std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(p.parent().unwrap_or(p)).spawn()
    };
}

/// A folder (or, with `zip`, a zipped folder) drawn in `r`, as a container's icon.
pub(super) fn container_icon(ui: &Ui, r: egui::Rect, zip: bool, ink: Color32) {
    let p = ui.painter();
    let st = egui::Stroke::new(1.4, ink);
    let r = r.shrink(1.5);
    let tab = egui::Rect::from_min_size(r.min, vec2(r.width() * 0.42, r.height() * 0.22));
    p.rect_stroke(tab, 1.5, st, egui::StrokeKind::Inside);
    let body = egui::Rect::from_min_max(egui::pos2(r.left(), tab.bottom() - 1.0), r.max);
    p.rect_stroke(body, 2.0, st, egui::StrokeKind::Inside);
    if zip {
        let x = body.center().x;
        let mut y = body.top() + 2.5;
        while y < body.bottom() - 3.0 {
            p.line_segment([egui::pos2(x - 2.0, y), egui::pos2(x + 2.0, y)], st);
            y += 3.0;
        }
    }
}

/// A small coloured pill with `text`, as a run's Passed or Failed badge.
pub(super) fn badge(ui: &mut Ui, text: &str, ink: Color32, fill: Color32) {
    egui::Frame::NONE.fill(fill).corner_radius(8.0).inner_margin(egui::Margin::symmetric(7, 1)).show(ui, |ui| {
        ui.label(RichText::new(text).size(11.0).strong().color(ink));
    });
}

/// A wire from an output's port at `a` to its container's port at `b`.
pub(super) fn wire(ui: &Ui, a: egui::Pos2, b: egui::Pos2, stroke: egui::Stroke) {
    let k = ((b.x - a.x) * 0.5).max(24.0);
    let pts = [a, a + vec2(k, 0.0), b - vec2(k, 0.0), b];
    ui.painter().add(egui::epaint::CubicBezierShape::from_points_stroke(pts, false, Color32::TRANSPARENT, stroke));
}

pub(super) fn faded(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a)
}

/// How a variant picker says the base design, as Altium does.
pub(super) const BASE: &str = "[No Variations]";

/// What a picker says when it names no variant, with the one that means now: the project's current
/// one, or for an output the one its job names.
pub(super) fn follows(job: &OutJob, output: Option<&Output>, active: Option<&str>) -> String {
    let whose = if output.is_some() && job.variant.is_some() { "[Job Variant]" } else { "[Current Variant]" };
    let v = if output.is_some() { job.builds(None, active) } else { active };
    format!("{whose} ({})", v.unwrap_or("base design"))
}

/// The picker of the variant `output`, or with none the whole job, builds: what it says is what is
/// built. One the project does not have is in red. Returns the pick when it changes.
pub(super) fn variant_combo(ui: &mut Ui, id: String, width: f32, job: &OutJob, output: Option<&Output>, active: Option<&str>, names: &[String]) -> Option<String> {
    let own = output.map_or(job.variant.as_deref(), |o| o.variant.as_deref());
    let none = follows(job, output, active);
    let missing = job.builds(output, active).filter(|v| !names.iter().any(|n| n == v));
    let says = match own {
        Some("") => BASE,
        Some(n) => n,
        None => &none,
    };
    let text = RichText::new(says);
    let text = if missing.is_some() { text.color(solidcraft_theme::Tokens::get().error) } else { text };
    let mut pick = None;
    let combo = egui::ComboBox::from_id_salt(id).width(width).truncate().selected_text(text).show_ui(ui, |ui| {
        let choices = [(None, none.as_str()), (Some(""), BASE)].into_iter().chain(names.iter().map(|n| (Some(n.as_str()), n.as_str())));
        for (value, label) in choices {
            if ui.selectable_label(own == value, label).clicked() && own != value {
                pick = Some(value.map_or(String::new(), |_| label.to_string()));
            }
        }
    });
    combo.response.on_hover_text(missing.map_or_else(|| says.to_string(), |v| format!("The project has no variant {v}: it was renamed or removed. Choose another, because the job does not run without it")));
    pick
}

/// A tick or a cross in a circle, `d` across, centred in `r`.
pub(in crate::shell) fn mark(ui: &Ui, r: egui::Rect, ok: bool) {
    let t = solidcraft_theme::Tokens::get();
    let c = if ok { t.form_success } else { t.error };
    let p = ui.painter();
    let o = r.center();
    let s = r.width().min(r.height()) / 2.0;
    p.circle_filled(o, s, c);
    let st = egui::Stroke::new(1.6, Color32::WHITE);
    if ok {
        p.line_segment([o + vec2(-0.45 * s, 0.0), o + vec2(-0.1 * s, 0.38 * s)], st);
        p.line_segment([o + vec2(-0.1 * s, 0.38 * s), o + vec2(0.5 * s, -0.36 * s)], st);
    } else {
        p.line_segment([o + vec2(-0.38 * s, -0.38 * s), o + vec2(0.38 * s, 0.38 * s)], st);
        p.line_segment([o + vec2(0.38 * s, -0.38 * s), o + vec2(-0.38 * s, 0.38 * s)], st);
    }
}

/// A warning triangle filling `r`.
pub(in crate::shell) fn warn_icon(ui: &Ui, r: egui::Rect) {
    let t = solidcraft_theme::Tokens::get();
    let p = ui.painter();
    let (a, b, c) = (egui::pos2(r.center().x, r.top() + 1.0), egui::pos2(r.right(), r.bottom() - 1.0), egui::pos2(r.left(), r.bottom() - 1.0));
    p.add(egui::Shape::convex_polygon(vec![a, b, c], t.warning, egui::Stroke::NONE));
    let ink = egui::Stroke::new(1.5, Color32::BLACK);
    p.line_segment([egui::pos2(a.x, r.top() + r.height() * 0.38), egui::pos2(a.x, r.top() + r.height() * 0.68)], ink);
    p.circle_filled(egui::pos2(a.x, r.top() + r.height() * 0.8), 0.9, Color32::BLACK);
}

/// A cell of fixed width in a table row.
pub(super) fn cell<R>(ui: &mut Ui, w: f32, h: f32, f: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(vec2(w, h), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_size(vec2(w, h));
        f(ui)
    }).inner
}

/// The colour of container `i`, shown as a dot on its outputs and on its card.
pub(super) fn container_colour(i: usize) -> Color32 {
    let t = solidcraft_theme::Tokens::get();
    [t.accent, t.form_success, t.warning, t.render_accent, t.mesh_accent][i % 5]
}

pub(super) fn dot(ui: &mut Ui, c: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
    ui.painter().circle_filled(r.center(), 4.0, c);
}

pub(in crate::shell) fn primary(ui: &mut Ui, text: &str, size: egui::Vec2) -> egui::Response {
    let t = solidcraft_theme::Tokens::get();
    ui.add(egui::Button::new(RichText::new(text).strong().color(t.on_accent)).fill(t.accent).min_size(size))
}
