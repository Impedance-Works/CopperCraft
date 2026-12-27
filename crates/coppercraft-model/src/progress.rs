//! How far slow work has come, for a window that shows it. The one that waits says where to with
//! [`watch`]; the work calls [`report`] and need not know whether anybody listens. It belongs to
//! the thread: work that splits up over threads takes [`sink`] along.

use std::cell::RefCell;
use std::sync::Arc;

/// Gets the step in the user's words and how many of how many pieces are done (0 of 0 when the
/// amount is not known). False: the result is not wanted any more, so the work may stop.
pub type Sink = Arc<dyn Fn(&str, usize, usize) -> bool + Send + Sync>;

thread_local! {
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

/// Run `work` with its reports going to `to`.
pub fn watch<T>(to: Sink, work: impl FnOnce() -> T) -> T {
    let before = SINK.replace(Some(to));
    let out = work();
    SINK.set(before);
    out
}

/// Where this thread's reports go.
pub fn sink() -> Option<Sink> {
    SINK.with_borrow(Clone::clone)
}

/// [`report`] for work that ends with an error when it may stop.
pub fn go_on(step: &str, done: usize, total: usize) -> Result<(), String> {
    if report(step, done, total) { Ok(()) } else { Err("cancelled".into()) }
}

/// `step` begins, with `done` of `total` pieces behind it. False when the work may stop.
pub fn report(step: &str, done: usize, total: usize) -> bool {
    sink().is_none_or(|to| to(step, done, total))
}
