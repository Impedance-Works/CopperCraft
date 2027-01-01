//! Riding vias are checked for room on every move; leading both tracks to them can take far
//! longer, so it is done on a copy of the pair, on a thread of its own, when the pointer rests.

use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use super::LivePair;
use crate::shell::Shell;
use crate::shell::tools::Tool;
use coppercraft_model::geom::Point;
use coppercraft_route::InteractivePair;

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
}

impl Rest {
    pub(super) fn changed(&mut self) {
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
        if self.cursor != Some(at) {
            self.cursor = Some(at);
            self.rest.changed();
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
