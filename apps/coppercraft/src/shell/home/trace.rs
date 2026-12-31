//! The line that is drawn on Home: a differential pair routed to the picked project, with its
//! corners at 45 degrees and its lengths matched, and the outline of the logo at the start.

use egui::{Color32, Painter, Pos2, Shape, Stroke, pos2, vec2};

/// Between the middles of the two tracks, and the width of each.
const GAP: f32 = 11.0;
const WIDTH: f32 = 4.0;

/// The first `part` of the length of `line`.
pub(super) fn part(line: &[Pos2], part: f32) -> Vec<Pos2> {
    let mut left = length(line) * part.clamp(0.0, 1.0);
    let mut out: Vec<Pos2> = line.first().copied().into_iter().collect();
    for w in line.windows(2) {
        let long = w[0].distance(w[1]);
        if left <= long {
            out.push(w[0].lerp(w[1], if long > 0.0 { left / long } else { 0.0 }));
            break;
        }
        out.push(w[1]);
        left -= long;
    }
    out
}

fn length(line: &[Pos2]) -> f32 {
    line.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// The pair from `from` to the two pads around `to`, which is below it. The inner track is
/// shorter: where there is room, bumps make it as long as the outer one.
fn route(from: Pos2, to: Pos2) -> [Vec<Pos2>; 2] {
    const BUMPS: usize = 3;
    let (y, x, half) = (from.y, to.x, GAP / 2.0);
    let turn = 22.0_f32.min(x - half - from.x).max(0.0);
    let end = x + half - turn;
    let outer = vec![from, pos2(end, y), pos2(x + half, y + turn), pos2(x + half, to.y)];
    let (from, y, end) = (from + vec2(0.0, GAP), y + GAP, end - GAP * 0.42);
    let mut inner = vec![from, pos2(end, y), pos2(x - half, y + x - half - end), pos2(x - half, to.y)];
    if end > from.x + 230.0 {
        // A bump goes out and back at 45 degrees.
        let high = (length(&outer) - length(&inner)) / (BUMPS as f32 * 2.0 * (std::f32::consts::SQRT_2 - 1.0));
        let bumps = (0..BUMPS).map(|i| end - 180.0 + 44.0 * i as f32).flat_map(|s| [pos2(s, y), pos2(s + high, y + high), pos2(s + high + 13.0, y + high), pos2(s + 2.0 * high + 13.0, y)]);
        inner.splice(1..1, bumps);
    }
    [outer, inner]
}

/// Draw the pair `age` seconds after it was started.
pub(super) fn paint(p: &Painter, from: Pos2, to: Pos2, ink: Color32, age: f32) {
    let drawn = egui::emath::easing::cubic_in_out((age / 0.9).clamp(0.0, 1.0));
    let pads = egui::emath::easing::back_out(((age - 0.75) / 0.3).clamp(0.0, 1.0));
    for line in route(from, to) {
        p.add(Shape::line(part(&line, drawn), Stroke::new(WIDTH, ink)));
    }
    for x in [-8.0, 8.0] {
        p.circle(to + vec2(x, 5.0), 5.0 * pads, Color32::from_rgb(13, 18, 25), Stroke::new(3.5 * pads.min(1.0), ink));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tracks go straight or at 45 degrees, reach the pads, never run back, and are as long as each other.
    #[test]
    fn the_pair_is_routed_like_a_pair() {
        for x in [70.0, 150.0, 800.0, 2400.0] {
            let (from, to) = (pos2(56.0, 100.0), pos2(x, 150.0));
            let pair = route(from, to);
            assert!(x < 300.0 || (length(&pair[0]) - length(&pair[1])).abs() < 0.01, "not matched to {x}");
            for line in pair {
                assert_eq!(line[0].x, 56.0);
                assert!((line.last().unwrap().x - x).abs() <= GAP && line.last().unwrap().y == to.y);
                for w in line.windows(2) {
                    let d = w[1] - w[0];
                    assert!(d.x > -0.01 && (d.x.abs() < 0.01 || d.y.abs() < 0.01 || (d.x.abs() - d.y.abs()).abs() < 0.01), "{d:?} to {x}");
                }
            }
        }
        let half = part(&[pos2(0.0, 0.0), pos2(10.0, 0.0), pos2(10.0, 10.0)], 0.75);
        assert_eq!(half.last(), Some(&pos2(10.0, 5.0)));
    }
}
