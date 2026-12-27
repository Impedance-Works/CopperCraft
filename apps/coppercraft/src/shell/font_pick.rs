//! The board text font picker, as Altium's Font Type and Font rows: Stroke, or a bundled
//! TrueType family with Bold and Italic. Tools use it for the text being placed, and Properties
//! shares its list of fonts.

use coppercraft_model::pcb::TextFont;

/// Draw the picker for `now` (one Font row, then Bold and Italic for TrueType). Returns the font the
/// user picked when it differs from `now`. `stroke` is what [`TextFont::Stroke`] is called: a
/// schematic calls it "Default" (the sheet's own font on screen, stroke letters in PDF). `label` is
/// the word before the list, empty where the row has one of its own.
pub fn picker_as(ui: &mut egui::Ui, id: &str, label: &str, now: &TextFont, stroke: &str) -> Option<TextFont> {
    let mut out = now.clone();
    ui.horizontal(|ui| {
        if !label.is_empty() {
            ui.label(label);
        }
        egui::ComboBox::from_id_salt(id).selected_text(name(now, stroke)).height(420.0).show_ui(ui, |ui| {
            if let Some(f) = choices(ui, Some(now), stroke) {
                out = f;
            }
        });
    });
    if let TextFont::TrueType { family, bold, italic } = &mut out {
        let can_bold = coppercraft_gerber::ttf::has_bold(family);
        ui.horizontal(|ui| {
            ui.add_enabled(can_bold, egui::Checkbox::new(bold, "Bold")).on_disabled_hover_text("This font has no bold face");
            ui.checkbox(italic, "Italic");
        });
    }
    (out != *now).then_some(out)
}

/// What a font is called, with `stroke` for the stroke font.
pub fn name<'a>(f: &'a TextFont, stroke: &'a str) -> &'a str {
    match f {
        TextFont::Stroke => stroke,
        TextFont::StrokeAltium => "Stroke (Altium spacing)",
        TextFont::TrueType { family, .. } => family,
    }
}

/// The list of fonts, for a menu. `now` is None when the texts differ; then any pick counts.
pub fn choices(ui: &mut egui::Ui, now: Option<&TextFont>, stroke: &str) -> Option<TextFont> {
    let board = stroke == "Stroke";
    let hover = if board { "Single-line vector font: thin, fast to plot, the fab default" } else { "The schematic's own font on screen, stroke letters in PDF" };
    let mut out = None;
    if ui.selectable_label(now.is_some_and(TextFont::is_default), stroke).on_hover_text(hover).clicked() {
        out = Some(TextFont::Stroke);
    }
    // Board text only: a schematic's "Default" is not the Stroke font.
    if board && ui.selectable_label(now.is_some_and(TextFont::altium_spacing), "Stroke (Altium spacing)").on_hover_text("The Stroke font, one text height a character, as text imported from Altium").clicked() {
        out = Some(TextFont::StrokeAltium);
    }
    for f in coppercraft_gerber::ttf::FAMILIES {
        let on = matches!(now, Some(TextFont::TrueType { family, .. }) if family.eq_ignore_ascii_case(f));
        if ui.selectable_label(on, f).on_hover_text("TrueType: filled letters, as the font draws them").clicked() {
            let (bold, italic) = match now {
                Some(TextFont::TrueType { bold, italic, .. }) => (*bold && coppercraft_gerber::ttf::has_bold(f), *italic),
                _ => (false, false),
            };
            out = Some(TextFont::TrueType { family: f.to_string(), bold, italic });
        }
    }
    out.filter(|f| Some(f) != now)
}

/// The params `pcb.set_text` and `pcb.board.options` take for `f`, under `prefix` (`""` or
/// `"text_"`).
pub fn params(f: &TextFont, prefix: &str) -> serde_json::Map<String, serde_json::Value> {
    let mut m = serde_json::Map::new();
    match f {
        TextFont::Stroke => {
            m.insert(format!("{prefix}font"), "stroke".into());
        }
        TextFont::StrokeAltium => {
            m.insert(format!("{prefix}font"), f.label("stroke").into());
        }
        TextFont::TrueType { family, bold, italic } => {
            m.insert(format!("{prefix}font"), family.clone().into());
            m.insert(format!("{prefix}bold"), (*bold).into());
            m.insert(format!("{prefix}italic"), (*italic).into());
        }
    }
    m
}
