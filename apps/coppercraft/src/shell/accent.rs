//! Copper orange as the app's accent, on top of SolidCraft's light and dark palettes.

use egui::Color32;
use solidcraft_theme::{AccentRecipe, Custom, Reach, Tokens};

/// The accent in the dark and light themes.
const DARK: Color32 = Color32::from_rgb(0xF0, 0x91, 0x4A);
const LIGHT: Color32 = Color32::from_rgb(0xA9, 0x52, 0x1A);
/// The selected-row tint in the dark and light themes.
const SOFT_DARK: Color32 = Color32::from_rgb(0x5D, 0x3A, 0x23);
const SOFT_LIGHT: Color32 = Color32::from_rgb(0xFA, 0xE3, 0xD2);
/// Links and selected-row ink in the dark and light themes.
const LINK_DARK: Color32 = Color32::from_rgb(0xF5, 0xA3, 0x66);
const LINK_LIGHT: Color32 = Color32::from_rgb(0x9D, 0x4A, 0x10);

/// The blue of a picked symbol or sheet entry: what is drawn on a sheet never takes the accent.
pub const DRAWN_BLUE: Color32 = Color32::from_rgb(0x3A, 0x88, 0xEE);

/// The tokens of `dark` with copper orange in place of the blue accent.
pub fn tokens(dark: bool) -> Tokens {
    let accent = if dark { DARK } else { LIGHT };
    let base = if dark { Tokens::dark() } else { Tokens::light() };
    let mut t = base.with_accent_recipe(accent, dark, &AccentRecipe { reach: Reach::CONTROLS.with(Reach::FILE), ..Default::default() });
    t.accent_soft = if dark { SOFT_DARK } else { SOFT_LIGHT };
    t.selected_bg = t.accent_soft;
    t.selected_ink = if dark { LINK_DARK } else { LINK_LIGHT };
    t.pref_on_accent = t.on_accent;
    t.figure_accent = accent;
    t
}

/// Switch the theme, with copper orange as the accent.
pub fn set_dark(dark: bool) {
    solidcraft_theme::set_dark(dark);
    solidcraft_theme::set_custom(Some(Custom { dark, tokens: tokens(dark) }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_theme::{contrast_ratio, is_dark, to_oklch};

    fn hue_gap(a: Color32, b: Color32) -> f32 {
        let d = (to_oklch(a).2 - to_oklch(b).2).abs() % 360.0;
        d.min(360.0 - d)
    }

    #[test]
    fn text_reads_on_the_accent_link_and_selected_row() {
        for dark in [true, false] {
            let t = tokens(dark);
            for (what, ink, fill) in [
                ("text on the accent", t.on_accent, t.accent),
                ("the link on the panel", t.selected_ink, t.panel),
                ("the plain text on a selected row", t.text, t.selected_bg),
                ("the selected ink on a selected row", t.selected_ink, t.selected_bg),
            ] {
                let ratio = contrast_ratio(ink, fill);
                assert!(ratio >= 4.5, "dark {dark}: {what}: {ratio:.2}:1");
            }
        }
    }

    #[test]
    fn the_accent_is_orange_in_both_themes_and_after_switching_back() {
        let was = is_dark();
        set_dark(true);
        assert_eq!(Tokens::get().accent, DARK);
        set_dark(false);
        assert_eq!(Tokens::get().accent, LIGHT);
        set_dark(true);
        assert_eq!(Tokens::get().accent, DARK);
        set_dark(was);
    }

    #[test]
    fn status_and_viewport_colours_stay_the_plain_palettes() {
        for dark in [true, false] {
            let t = tokens(dark);
            let plain = if dark { Tokens::dark() } else { Tokens::light() };
            assert_eq!(t.warning, plain.warning);
            assert_eq!(t.error, plain.error);
            assert_eq!(t.sel_face, plain.sel_face);
            assert_eq!(t.manipulator, plain.manipulator);
        }
    }

    #[test]
    fn the_accent_and_warning_are_clearly_different_hues() {
        for dark in [true, false] {
            let t = tokens(dark);
            let apart = hue_gap(t.accent, t.warning);
            assert!(apart >= 19.0, "dark {dark}: accent and warning are {apart:.1} degrees apart");
        }
    }
}
