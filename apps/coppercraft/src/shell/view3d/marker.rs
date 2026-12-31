//! The board's origin in 3D: X, Y and Z arrows drawn over the picture, so they are in no export.

use coppercraft_3d::{Camera, Vec3};
use coppercraft_model::pcb::BoardOptions;
use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Stroke, vec2};

/// An arrow's length on screen, seen from its side.
const LENGTH: f32 = 40.0;

/// Where the marker stands, at height `z`: the origin the 2D view marks, or the middle of the
/// coordinates when none was set. None with the marker switched off, or the origin hidden.
pub(super) fn place(options: Option<&BoardOptions>, on: bool, z: f64) -> Option<Vec3> {
    if !on || options.is_some_and(|o| o.hidden) {
        return None;
    }
    let o = options.map(|o| o.origin).unwrap_or_default();
    Some(Vec3::new(o.x as f64 / 1e6, o.y as f64 / 1e6, z))
}

struct Arrow {
    tip: Pos2,
    name: &'static str,
    colour: Color32,
    /// How much it points at you.
    near: f64,
}

/// The origin on screen and the three arrows from it, the farthest first. None behind the eye.
fn arrows(cam: &Camera, rect: Rect, at: Vec3) -> Option<(Pos2, [Arrow; 3])> {
    let (x, y, _) = cam.to_screen(at, f64::from(rect.width()), f64::from(rect.height()), 1.0)?;
    let from = rect.min + vec2(x as f32, y as f32);
    let mut arrows = [(Vec3::new(1.0, 0.0, 0.0), "X", Color32::from_rgb(0xE8, 0x46, 0x3C)), (Vec3::new(0.0, 1.0, 0.0), "Y", Color32::from_rgb(0x4C, 0xC4, 0x3A)), (Vec3::Z, "Z", Color32::from_rgb(0x3D, 0x8B, 0xFF))]
        .map(|(axis, name, colour)| {
        // The axis along the screen's right and up, and towards you.
        let seen = cam.frame_coords(cam.target + axis);
        Arrow { tip: from + vec2(seen.x as f32, -seen.y as f32) * LENGTH, name, colour, near: seen.z }
    });
    arrows.sort_by(|a, b| a.near.total_cmp(&b.near));
    Some((from, arrows))
}

pub(super) fn paint(p: &Painter, cam: &Camera, rect: Rect, at: Vec3) {
    let Some((from, arrows)) = arrows(cam, rect, at) else { return };
    for a in arrows {
        let along = a.tip - from;
        // Pointing at you, or away: only a dot.
        if along.length() < 5.0 {
            p.circle_filled(from, 4.0, a.colour);
            continue;
        }
        let (dir, side) = (along.normalized(), along.normalized().rot90());
        let neck = a.tip - dir * 8.0f32.min(along.length());
        p.line_segment([from, neck], Stroke::new(2.0, a.colour));
        p.add(egui::Shape::convex_polygon(vec![a.tip, neck + side * 4.0, neck - side * 4.0], a.colour, Stroke::NONE));
        p.text(a.tip + dir * 8.0, Align2::CENTER_CENTER, a.name, FontId::proportional(12.0), a.colour);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::Point;

    #[test]
    fn the_marker_follows_the_origin_and_the_switch() {
        let mut options = BoardOptions { origin: Point { x: 5_000_000, y: -2_000_000 }, ..Default::default() };
        assert_eq!(place(Some(&options), true, 1.6), Some(Vec3::new(5.0, -2.0, 1.6)));
        assert_eq!(place(None, true, 0.0), Some(Vec3::ZERO));
        assert_eq!(place(Some(&options), false, 1.6), None);
        options.hidden = true;
        assert_eq!(place(Some(&options), true, 1.6), None);
    }

    #[test]
    fn arrows_stand_on_the_origin_and_one_that_points_at_you_has_no_length() {
        let rect = Rect::from_min_size(Pos2::new(100.0, 50.0), vec2(600.0, 400.0));
        let mut cam = Camera::default();
        cam.set_view(coppercraft_3d::StandardView::Top);
        let (from, arrows) = arrows(&cam, rect, cam.target).unwrap();
        assert!(from.distance(rect.center()) < 0.1, "{from:?}");
        let tip = |name| arrows.iter().find(|a| a.name == name).unwrap().tip - from;
        assert!((tip("X") - vec2(LENGTH, 0.0)).length() < 0.1 && (tip("Y") - vec2(0.0, -LENGTH)).length() < 0.1);
        assert!(tip("Z").length() < 0.1 && arrows[2].name == "Z");
    }
}
