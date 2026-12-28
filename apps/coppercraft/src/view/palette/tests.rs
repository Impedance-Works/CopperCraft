use super::*;
use pcb::Layer::{self, *};

fn sets() -> [(&'static str, &'static Palette); 4] {
    ColorSet::ALL.map(|s| (s.title(), s.palette()))
}

/// Every layer a board can have, `copper` of them copper.
fn layers(copper: u8) -> Vec<Layer> {
    let singles = [TopOverlay, BottomOverlay, TopPaste, BottomPaste, TopSolder, BottomSolder, KeepOut, DrillGuide, DrillDrawing, MultiLayer];
    (0..copper).map(Copper).chain((0..16).map(Plane)).chain((1..=32).map(Mechanical)).chain(singles).collect()
}

/// How far apart two colours look: the distance in OKLab, where 1 is black to white.
fn apart(a: Color32, b: Color32) -> f32 {
    let lab = |c: Color32| {
        let [r, g, b, _] = c.to_array().map(egui::ecolor::linear_f32_from_gamma_u8);
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        [0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s, 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s, 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s]
    };
    let (a, b) = (lab(a), lab(b));
    a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt()
}

/// The colours of before there were sets, written out: the Classic set may never move from them.
#[test]
fn classic_has_the_colour_every_layer_always_had() {
    let mid = [0xBC8E00, 0x70DBFA, 0x00CC66, 0x9966FF, 0x00FFFF, 0x800080, 0xFF00FF, 0x808000];
    let plane = [0x008000, 0x800000, 0x808000, 0x008080];
    let mech = [0xFF00FF, 0x800080, 0x008000, 0x808000, 0xFF6600, 0x0080FF, 0x00FF80, 0xFFAAFF, 0xB0B000, 0x80FFFF, 0x6699FF, 0xFF9999, 0xCC66FF, 0x99FF66, 0x00CCCC, 0xFFCC66];
    assert_eq!(crate::shell::prefs::board_colors(), ColorSet::Classic, "it is what everyone starts with");
    for copper in [2, 4, 32] {
        for l in layers(copper) {
            let was = match l {
                Copper(0) => 0xFF0000,
                Copper(n) if n + 1 == copper => 0x0000FF,
                Copper(n) => mid[(n as usize - 1) % 8],
                Plane(n) => plane[n as usize % 4],
                Mechanical(n) => mech[(n as usize - 1) % 16],
                TopOverlay => 0xFFFF00,
                BottomOverlay => 0x808000,
                TopPaste => 0x808080,
                BottomPaste | DrillGuide => 0x800000,
                TopSolder => 0x800080,
                BottomSolder | KeepOut => 0xFF00FF,
                DrillDrawing => 0xFF002A,
                MultiLayer => 0xC0C0C0,
            };
            assert_eq!(crate::view::layer_color(l, copper as usize), rgb(was), "{l:?} of {copper}");
        }
    }
    let p = palette();
    let grey = Color32::from_gray;
    assert_eq!((p.workspace(), p.grid(), p.board(), p.edge(), p.hole(), p.metal()), (grey(0x1C), [grey(0x26), grey(0x32)], grey(0), grey(0x5A), grey(0x40), grey(0xC0)));
    assert_eq!((p.selected(), p.unrouted(), p.rule_mark()), (rgb(0x00B4FF), rgb(0xE8E8B0), rgb(0x30FF70)));
    assert_eq!((p.open_mark(), p.thermal_mark(), p.mark_ground()), (Color32::from_rgb(255, 199, 115), Color32::from_rgb(138, 216, 254), Color32::from_rgb(22, 27, 34)));
    assert_eq!((p.dim_ground(false), p.dim_ground(true), p.pour(true), p.words_on(Color32::WHITE)), (grey(0x48), grey(0), None, grey(0xF0)));
}

/// On a board of 32 copper layers, whichever of them are planes, no layer looks like the ones
/// next to it.
#[test]
fn neighbouring_layers_differ_on_a_32_layer_board() {
    for (name, p) in sets() {
        let c = |l| p.layer(l, 32);
        for n in 0..31 {
            let mut pairs = vec![(Copper(n), Copper(n + 1)), (Plane(n), Plane(n + 1)), (Mechanical(n + 1), Mechanical(n + 2))];
            // A plane has its own count, so any of the four plane colours can be beside any copper.
            pairs.extend((0..4).map(|q| (Copper(n), Plane(q))));
            for (a, b) in pairs {
                // Classic has always had two near browns; it stays as it is.
                let least = if name == "Classic" { 0.0 } else { 0.08 };
                assert!(apart(c(a), c(b)) > least || matches!((name, a, b), ("Classic", Copper(_), Plane(_))), "{name}: {a:?} and {b:?} are {} apart", apart(c(a), c(b)));
            }
        }
        for (a, b) in [(TopOverlay, BottomOverlay), (TopPaste, BottomPaste), (TopSolder, BottomSolder), (Copper(0), TopOverlay), (Copper(31), BottomOverlay), (Copper(0), MultiLayer)] {
            assert!(apart(c(a), c(b)) > 0.08, "{name}: {a:?} and {b:?}");
        }
    }
}

/// What has to be found on the board stands out from it, in every new set.
#[test]
fn marks_and_copper_stand_out_from_the_board() {
    for (name, p) in &sets()[1..] {
        for (what, c) in [("selection", p.selected()), ("unrouted", p.unrouted()), ("error", p.rule_mark()), ("silkscreen", p.layer(TopOverlay, 2))] {
            assert!(contrast(c, p.board()) >= 4.5, "{name}: {what} {}", contrast(c, p.board()));
        }
        assert!(contrast(p.rule_mark(), p.mark_ground()) >= 4.5, "{name}: error on its ground");
        for l in layers(32).into_iter().filter(|l| !matches!(l, Mechanical(_) | BottomOverlay)) {
            assert!(contrast(p.layer(l, 32), p.board()) >= 2.5, "{name}: {l:?} {}", contrast(p.layer(l, 32), p.board()));
        }
        // No layer can be taken for a selection, an error or an unrouted line.
        for l in layers(32) {
            for mark in [p.selected(), p.unrouted(), p.rule_mark()] {
                assert!(apart(p.layer(l, 32), mark) > 0.05, "{name}: {l:?} is {} from a mark {mark:?}", apart(p.layer(l, 32), mark));
            }
        }
        for l in layers(32) {
            let copper = p.layer(l, 32);
            assert!(contrast(p.words_on(copper), copper) >= 3.9, "{name}: words on {l:?} {}", contrast(p.words_on(copper), copper));
        }
    }
}

/// Tools draw in colours picked for a dark board: those stay on one, and are made to read on a light one.
#[test]
fn a_tool_drawn_on_a_light_board_can_be_read() {
    let inks = [Color32::WHITE, rgb(0xE0E0E0), rgb(0xFFD040), rgb(0xFF6060), rgb(0x5BB8FF), rgb(0x40E0FF), rgb(0xFF8FE0), rgb(0x78AAFF), rgb(0x2EC850)];
    for (name, p) in sets() {
        for c in inks {
            if name == "Daylight" {
                assert!(contrast(p.ink(c), p.board()) >= 4.5, "{c:?} gives {:?}", p.ink(c));
            } else {
                assert_eq!(p.ink(c), c, "{name}");
            }
        }
    }
    let faint = Color32::from_rgba_unmultiplied(0xF0, 0xF0, 0xF0, 90);
    assert_eq!(ColorSet::Daylight.palette().ink(faint).a(), 90);
}
