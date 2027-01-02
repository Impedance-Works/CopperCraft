//! Where the time of a `COPPERCRAFT_FPS` frame goes: `let _t = stages::time("view");` times the rest of
//! its block. Off until a timing run counts its first frame, and then it is one flag read a call, so
//! the calls stay in the code. UI thread only: work sent to other threads shows as the wait for it.
use std::cell::{Cell, RefCell};
use std::time::Instant;

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    static SUMS: RefCell<Vec<(&'static str, f64)>> = const { RefCell::new(Vec::new()) };
}

pub struct Stage(Option<(&'static str, Instant)>);

pub fn time(name: &'static str) -> Stage {
    Stage(ON.get().then(|| (name, Instant::now())))
}

impl Drop for Stage {
    fn drop(&mut self) {
        let Some((name, began)) = self.0 else { return };
        add(name, began.elapsed().as_secs_f64() * 1000.0);
    }
}

/// Count `ms` measured some other way to stage `name`.
pub fn add(name: &'static str, ms: f64) {
    if ON.get() {
        SUMS.with_borrow_mut(|sums| match sums.iter_mut().find(|s| s.0 == name) {
            Some(s) => s.1 += ms,
            None => sums.push((name, ms)),
        });
    }
}

/// Whether a timing run counts.
pub fn on() -> bool {
    ON.get()
}

/// Count from here.
pub fn start() {
    ON.set(true);
    SUMS.with_borrow_mut(Vec::clear);
}

/// "name 1.23 name 0.45": each stage's mean ms over `frames` frames, and stop counting.
pub fn take(frames: usize) -> String {
    ON.set(false);
    let each = |s: &(&str, f64)| format!("{} {:.2}", s.0, s.1 / frames.max(1) as f64);
    SUMS.with_borrow_mut(std::mem::take).iter().map(each).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    #[test]
    fn stages_add_up_only_while_a_run_counts() {
        drop(super::time("off"));
        super::start();
        for _ in 0..2 {
            let _t = super::time("view");
        }
        let said = super::take(2);
        assert!(said.starts_with("view ") && !said.contains("off"), "{said}");
        drop(super::time("after"));
        assert_eq!(super::take(1), "");
    }
}
