//! The board made ready for the next pair while the pointer is still on its way to it. On a big board
//! that takes longer than a click may, so it has a thread of its own.

use super::super::Shell;
use super::super::jobs::Job;
use super::super::tools::Tool;
use coppercraft_model::Shared;
use coppercraft_model::pcb::Board;
use coppercraft_route::Ready;

/// A board made ready, or on its way, with the board it was made from. That one is held here, so any
/// change, also an undo or another project, leaves the design with another.
#[derive(Default)]
pub struct Ahead {
    job: Option<(Shared<Board>, Job<Ready>)>,
    have: Option<(Shared<Board>, Ready)>,
}

impl Ahead {
    /// Whether `board` as it is now is ready.
    pub(super) fn ready_for(&self, board: &Shared<Board>) -> bool {
        self.have.as_ref().is_some_and(|(of, _)| Shared::same(of, board))
    }
}

impl Shell {
    /// Each frame: with the pair tool in hand and no pair begun, have the board ready as it is now.
    pub(super) fn pair_ahead(&mut self) {
        let Some(board) = self.board_index().filter(|_| self.tool == Tool::Pair) else {
            self.pair_ahead = Ahead::default();
            return;
        };
        let ahead = &mut self.pair_ahead;
        if let Some(done) = ahead.job.as_mut().and_then(|(_, job)| job.poll_done()) {
            ahead.have = ahead.job.take().and_then(|(of, _)| Some((of, done.ok()?)));
        }
        let now = &self.session.project.boards[board];
        // One at a time, and not while an edit is under way.
        if self.live_pair.is_some() || self.pair_ahead.job.is_some() || self.job_running() || self.pair_ahead.ready_for(now) {
            return;
        }
        let (now, b) = (now.clone(), now.clone());
        self.pair_ahead = Ahead { job: Some((now, Job::start("Getting the board ready", self.jobs.ctx(), move |_| Ready::new(&b)))), have: None };
    }

    /// The board ready for a pair: made ahead when that is how it is now, else made here.
    pub(super) fn pair_ready(&mut self, board: usize) -> Ready {
        let now = &self.session.project.boards[board];
        let Ahead { job, have } = std::mem::take(&mut self.pair_ahead);
        let have = have.filter(|(of, _)| Shared::same(of, now)).map(|(_, r)| r);
        let coming = || job.filter(|(of, _)| Shared::same(of, now)).and_then(|(_, job)| job.wait().ok());
        have.or_else(coming).unwrap_or_else(|| Ready::new(now))
    }

    /// Keep `ready`, which no pair took, for the next click.
    pub(super) fn pair_keep_ready(&mut self, board: usize, ready: Option<Ready>) {
        self.pair_ahead.have = ready.map(|r| (self.session.project.boards[board].clone(), r));
    }
}
