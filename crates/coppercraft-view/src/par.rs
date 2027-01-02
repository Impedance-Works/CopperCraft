//! Work spread over the machine's cores.

use std::sync::atomic::{AtomicUsize, Ordering};

/// `f` of every item, in order, worked out on all cores: each worker takes the next item not yet
/// started, so a few very large items (the planes of a board) do not queue behind one another.
/// Short lists are done here, where starting threads would cost more than the work.
pub fn map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    spread(items, items.len() / 256, f)
}

/// [`map`] for a few items that are each much work.
pub fn each<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    spread(items, items.len(), f)
}

fn spread<T: Sync, R: Send>(items: &[T], most: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(most);
    if workers < 2 {
        return items.iter().map(f).collect();
    }
    let next = AtomicUsize::new(0);
    // Number each result as its item is taken: the workers finish out of step.
    let numbered = || {
        let mut done = vec![];
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(i) else { return done };
            done.push((i, f(item)));
        }
    };
    let mut all: Vec<(usize, R)> = std::thread::scope(|scope| {
        let others: Vec<_> = (1..workers).map(|_| scope.spawn(numbered)).collect();
        let mut all = numbered();
        for o in others {
            all.extend(o.join().expect("a worker of view::par::map panicked"));
        }
        all
    });
    all.sort_unstable_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, r)| r).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn results_come_back_in_the_order_of_the_items() {
        let items: Vec<u64> = (0..5_000).collect();
        // Uneven work, so the workers finish out of step.
        let slow = |n: &u64| {
            std::hint::black_box((0..(n % 7) * 2_000).sum::<u64>());
            *n
        };
        assert_eq!(super::map(&items, slow), items);
        assert_eq!(super::map(&items[..3], |n| n * 2), [0, 2, 4]);
        assert!(super::map(&[] as &[u64], |n| *n).is_empty());
    }
}
