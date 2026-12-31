//! When a build was made, from the number scripts/ci/build_number.py gives it. build.rs reads this
//! file too.

/// The start of 2026 in Unix seconds, and the number a build made then would have.
const START: (i64, u32) = (1_767_225_600, 100_000);

/// The Unix time of build number `n`, which counts the minutes since 2026 began, in UTC. None for a
/// number from before that rule, which says nothing about the time.
pub fn run_time(n: u32) -> Option<i64> {
    Some(START.0 + i64::from(n.checked_sub(START.1)?) * 60)
}
