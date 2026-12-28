//! View > Flip Board as a movement: the board turns over about the upright line through the
//! middle of the view, starting and ending gently.

use coppercraft_3d::{Camera, Vec3, ease_in_out};
use std::f64::consts::PI;

/// How long a whole roll takes, in seconds.
const SECONDS: f64 = 0.5;

pub(super) struct Roll {
    /// The views before and after the flip, each with the place in the middle of it. Edge on
    /// there is none, and the view turns about its target.
    ends: [(Camera, Vec3); 2],
    /// How far it is, from 0 to 1, where the turn it makes now began, and the end it goes to.
    at: f64,
    from: f64,
    to: f64,
    began: Option<f64>,
}

impl Roll {
    pub fn new(before: Camera, after: Camera, places: Option<[Vec3; 2]>) -> Self {
        let [a, b] = places.unwrap_or([before.target, after.target]);
        Self { ends: [(before, a), (after, b)], at: 0.0, from: 0.0, to: 1.0, began: None }
    }

    /// The other way, from where it is.
    pub fn turn_back(&mut self) {
        (self.from, self.to, self.began) = (self.at, 1.0 - self.to, None);
    }

    /// The view it ends at.
    pub fn end(&self) -> Camera {
        self.ends[usize::from(self.to > 0.5)].0
    }

    /// The view at `now` seconds, and whether that is the end. The first call starts the clock.
    pub fn step(&mut self, now: f64) -> (Camera, bool) {
        let whole = SECONDS * (self.to - self.from).abs();
        let gone = now - *self.began.get_or_insert(now);
        if gone >= whole {
            self.at = self.to;
            return (self.end(), true);
        }
        self.at = self.from + (self.to - self.from) * ease_in_out(gone / whole);
        (self.view(), false)
    }

    fn view(&self) -> Camera {
        let [(before, a), (after, b)] = self.ends;
        let part = |a: Vec3, b: Vec3| a + (b - a) * self.at;
        let mut cam = before;
        // The line that is upright in a level view, as this one's roll shows it.
        let (sin, cos) = before.roll.sin_cos();
        cam.rotate_in_view(Vec3::new(sin, cos, 0.0) * (PI * self.at));
        // Both places are on the line of sight through the middle, so all between them are too.
        cam.place(part(a, b), part(before.frame_coords(a), after.frame_coords(b)));
        cam
    }
}

#[cfg(test)]
thread_local! {
    /// Tests get the end at once too, but those of the movement.
    pub(in crate::shell) static MOVES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether views move to where they go. Automated runs, and people who asked their system for
/// less motion, get the end at once.
pub(in crate::shell) fn moves() -> bool {
    #[cfg(test)]
    return MOVES.get();
    #[cfg(not(test))]
    return !crate::splash::headless() && !less_motion();
}

/// Reduce Motion in the system's accessibility settings, where we can read it.
#[cfg(not(test))]
fn less_motion() -> bool {
    #[cfg(target_os = "macos")]
    return objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
    #[cfg(not(target_os = "macos"))]
    false
}
