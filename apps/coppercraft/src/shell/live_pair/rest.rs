//! Riding vias are checked for room on every move; leading both tracks to them can take far
//! longer, so it is done on a copy of the pair, on a thread of its own, when the pointer rests.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use super::LivePair;
use crate::shell::Shell;
use crate::shell::tools::Tool;
use coppercraft_model::geom::Point;
use coppercraft_route::{InteractivePair, NEAREST};

/// How long the pointer stays still before the tracks are routed.
const REST: Duration = Duration::from_millis(50);

#[derive(Default)]
pub(super) struct Rest {
    /// Counts what changes where the vias are, so that an answer for before is left out.
    stamp: u64,
    moved: Option<Instant>,
    job: Option<(u64, Receiver<InteractivePair>)>,
    /// A click waiting for the tracks.
    click: bool,
    /// The free place nearest a refused one, shown faintly: its middle and its vias.
    faint: Option<(Point, [Point; 2], u8)>,
    search: Option<Search>,
}

/// A look for a free place, for the stamp it began at.
struct Search {
    stamp: u64,
    stop: Arc<AtomicBool>,
    answer: Receiver<Option<(Point, [Point; 2], u8)>>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Rest {
    /// Something other than the pointer changed, so the faint place may not be free any more.
    pub(super) fn changed(&mut self) {
        self.faint = None;
        self.moved();
    }

    /// The pointer moved.
    pub(super) fn moved(&mut self) {
        self.search = None;
        self.stamp += 1;
        self.moved = Some(Instant::now());
        self.click = false;
    }

    pub(super) fn waiting(&self) -> bool {
        self.click
    }
}

impl LivePair {
    /// A click on riding vias: placed now if their tracks are there, else as soon as they are.
    /// Why, when they cannot go there.
    pub(super) fn click_vias(&mut self, at: Point) -> Option<String> {
        if self.rest.click {
            return None;
        }
        // A click on the faint vias is a click on their place.
        let (diameter, _) = self.r.pair().via();
        let on = self.rest.faint.filter(|(mid, spots, _)| spots.iter().chain([mid]).any(|s| s.distance(at) <= diameter as f64 / 2.0));
        if let Some((_, _, turn)) = on {
            self.r.ride_use_turn(turn);
        }
        let at = on.map_or(at, |f| f.0);
        if self.cursor != Some(at) {
            self.cursor = Some(at);
            self.rest.moved();
            self.prop = self.r.ride_look(at);
        }
        if self.r.pair().ride_ready() {
            return self.place();
        }
        self.rest.click = true;
        None
    }

    /// Place the riding vias, leading the tracks to them first if that is not done. Why, when they
    /// cannot go there.
    pub(super) fn place(&mut self) -> Option<String> {
        self.rest.click = false;
        if !self.r.ride_place() {
            self.prop = self.r.pair().placed();
            return self.r.pair().riding().and_then(|r| r.2).map(|b| b.why.clone());
        }
        self.cursor = None;
        self.refresh();
        None
    }

    /// Take in the routed copy, and start one when the pointer has come to rest. The outcome of a
    /// click that was waiting: why it placed nothing, or None inside for placed.
    fn rest(&mut self, ctx: &egui::Context) -> Option<Option<String>> {
        if self.r.pair().ride_ready() {
            self.look_near(ctx);
            return None;
        }
        if let Some((stamp, answer)) = &self.rest.job
            && *stamp == self.rest.stamp
        {
            let copy = answer.try_recv().ok()?;
            self.rest.job = None;
            self.r.take(copy);
            let routed = self.r.pair().riding().is_some_and(|r| r.2.is_none());
            self.prop = if routed { self.r.pair().proposal() } else { self.r.pair().placed() };
            // A click made before this was known does not lay a turn that breaks the length rule:
            // it is shown first, with its difference, and the next click lays it.
            if self.rest.click && self.r.ride_skew().is_some() {
                self.rest.click = false;
                return Some(Some("the vias only go turned, which leaves the pair's lengths further apart than its rule allows (see Difference): click again to place them".into()));
            }
            return self.rest.click.then(|| self.place());
        }
        let still = self.rest.moved.map_or(REST, |m| m.elapsed());
        if !self.rest.click && still < REST {
            ctx.request_repaint_after(REST - still);
            return None;
        }
        // One for an earlier place runs out on its own, and nobody hears its answer.
        let (tell, answer) = channel();
        let (mut copy, ctx) = (self.r.copy(), ctx.clone());
        std::thread::spawn(move || {
            copy.ride_route();
            let _ = tell.send(copy);
            ctx.request_repaint();
        });
        self.rest.job = Some((self.rest.stamp, answer));
        None
    }

    /// Refused where the pointer rests: look for the nearest free place, and keep the one shown
    /// for as long as the pointer is near it.
    fn look_near(&mut self, ctx: &egui::Context) {
        let Some((_, _, blocked)) = self.r.pair().riding() else {
            (self.rest.faint, self.rest.search) = (None, None);
            return;
        };
        let (Some(_), Some(at)) = (blocked, self.cursor) else { return };
        if self.rest.faint.is_some_and(|f| f.0.distance(at) <= NEAREST as f64) {
            return;
        }
        self.rest.faint = None;
        if let Some(s) = self.rest.search.as_ref().filter(|s| s.stamp == self.rest.stamp) {
            if let Ok(found) = s.answer.try_recv() {
                self.rest.faint = found;
            }
            return;
        }
        let still = self.rest.moved.map_or(REST, |m| m.elapsed());
        if still < REST {
            ctx.request_repaint_after(REST - still);
            return;
        }
        let (tell, answer) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (copy, flag, ctx) = (self.r.copy(), stop.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tell.send(copy.ride_nearest(&flag));
            ctx.request_repaint();
        });
        self.rest.search = Some(Search { stamp: self.rest.stamp, stop, answer });
    }

    /// The faint vias to draw.
    pub(in crate::shell) fn faint_vias(&self) -> Option<[Point; 2]> {
        let (_, _, blocked) = self.r.pair().riding()?;
        blocked.and(self.rest.faint).map(|f| f.1)
    }

    /// The tracks to the riding vias are still to come.
    pub(in crate::shell) fn routing_vias(&self) -> bool {
        !self.r.pair().ride_ready()
    }
}

impl Shell {
    /// Every frame: lead the tracks to vias at rest, and finish a click that waited for them.
    pub(super) fn pair_rest(&mut self) {
        let ctx = self.jobs.ctx().clone();
        let Some(l) = self.live_pair.as_mut().filter(|l| !l.sent && self.tool == Tool::Pair) else { return };
        match l.rest(&ctx) {
            Some(Some(why)) => self.pair_refused(why),
            Some(None) => self.opts.pair.refused = None,
            None => return,
        }
        self.pair_layer_shown();
    }
}
