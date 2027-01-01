//! A net's length worked out on a thread of its own, while the window keeps drawing.

use super::super::jobs::Job;
use coppercraft_model::geom::Coord;
use coppercraft_model::Shared;
use coppercraft_model::pcb::{Board, NetId};
use egui::Context;
use std::time::{Duration, Instant};

/// How long the first frame waits for a net's length before showing the pads alone. Tests may run on
/// a busy machine, so they wait longer.
const WAIT: Duration = Duration::from_millis(if cfg!(test) { 5000 } else { 15 });

/// The net and the state of the board it is measured on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub board: usize,
    pub net: NetId,
    pub edits: u64,
    pub project: u64,
    /// The drag preview offset while one is held: the length must follow it too.
    pub drag: Option<(Coord, Coord)>,
}

/// One length calculation at a time: a newer choice waits for the old one to end.
#[derive(Default)]
pub struct NetLen {
    want: Option<Key>,
    answer: Option<(Key, Option<Coord>)>,
    run: Option<(Key, Job<Option<Coord>>)>,
}

impl NetLen {
    /// The length for `key` on `board`, if ready. Starts a job for it otherwise, waiting a
    /// moment first so that small nets show their length in the first frame.
    pub fn get(&mut self, ctx: &Context, key: Key, board: &Shared<Board>) -> Option<Coord> {
        if self.want != Some(key) {
            self.want = Some(key);
            self.answer = None;
        }
        if let Some((k, done)) = self.answer
            && k == key
        {
            return done;
        }
        if let Some((running, mut job)) = self.run.take() {
            match job.poll_done() {
                Some(result) => {
                    let result = result.ok().flatten();
                    if running == key {
                        self.answer = Some((key, result));
                        return result;
                    }
                }
                None => {
                    self.run = Some((running, job));
                    return None;
                }
            }
        }
        let (board, net) = (board.clone(), key.net);
        let mut job = Job::start("Measuring the net", ctx, move |_| Some(coppercraft_drc::net_length(&board, net)));
        let start = Instant::now();
        loop {
            if let Some(result) = job.poll_done() {
                let done = result.ok().flatten();
                self.answer = Some((key, done));
                return done;
            }
            if start.elapsed() >= WAIT {
                self.run = Some((key, job));
                return None;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The panel no longer shows a net: stop keeping its length.
    pub fn hide(&mut self) {
        self.want = None;
        self.answer = None;
        if let Some((key, mut job)) = self.run.take()
            && job.poll_done().is_none()
        {
            self.run = Some((key, job));
        }
    }

    /// Whether a calculation is still running.
    pub fn busy(&self) -> bool {
        self.run.is_some()
    }

    /// Hold a calculation for `key` open until the test finishes its worker.
    #[cfg(test)]
    pub(super) fn hold(&mut self, ctx: &Context, key: Key) -> super::super::jobs::Worker<Option<Coord>> {
        let (worker, job) = Job::pair("test", ctx);
        self.want = Some(key);
        self.answer = None;
        self.run = Some((key, job));
        worker
    }
}
