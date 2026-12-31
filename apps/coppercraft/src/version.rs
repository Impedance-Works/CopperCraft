//! The version and build time in the words the app shows.

use crate::built::run_time;
pub use coppercraft_update::version::{NUMBER, identity, label};
use jiff::{Timestamp, tz::TimeZone};

/// "Built 31 December 2026, 9:05 pm", in the viewer's own time zone.
pub fn built_line() -> Option<String> {
    let at = option_env!("COPPERCRAFT_BUILT")?.parse().ok()?;
    line(at, TimeZone::system())
}

fn line(at: i64, zone: TimeZone) -> Option<String> {
    let at = Timestamp::from_second(at).ok()?.to_zoned_datetime(zone);
    Some(format!("Built {}", at.strftime("%-d %B %Y, %-I:%M %P")))
}

/// An offered version's name, and when it was built where two can share the name: ("0.3.0", None)
/// for a release, ("0.3.0 beta", Some("31 December, 9:05 pm")) for a beta.
///
/// `offered` is what the updaters report: the build's identity, after "version+" when the feed also
/// says which version it is.
pub fn offered(offered: &str) -> (String, Option<String>) {
    offered_in(offered, TimeZone::system())
}

/// [`offered`] as one phrase: "0.3.0 beta, built 31 December, 9:05 pm".
pub fn offered_full(offered_version: &str) -> String {
    match offered(offered_version) {
        (name, Some(built)) => format!("{name}, built {built}"),
        (name, None) => name,
    }
}

fn offered_in(offered: &str, zone: TimeZone) -> (String, Option<String>) {
    let (number, build) = offered.rsplit_once('+').unwrap_or((offered, offered));
    let parts: Vec<u32> = build.split('.').filter_map(|p| p.parse().ok()).collect();
    let [year, month, day, run] = parts[..] else { return (number.into(), None) };
    // Feeds from before betas had a version give a date in its place.
    let number = number.split_once('.').filter(|(first, rest)| first.parse::<u32>().is_ok_and(|n| n < 2000) && rest.contains('.'));
    let name = number.map_or_else(|| "Beta".into(), |(first, rest)| format!("{first}.{rest} beta"));
    let timed = run_time(run).and_then(|at| Timestamp::from_second(at).ok());
    let built = match timed {
        Some(at) => Some(at.to_zoned_datetime(zone).strftime("%-d %B, %-I:%M %P").to_string()),
        None => i16::try_from(year).ok().zip(i8::try_from(month).ok()).zip(i8::try_from(day).ok())
            .and_then(|((y, m), d)| jiff::civil::Date::new(y, m, d).ok())
            .map(|date| date.strftime("%-d %B").to_string()),
    };
    (name, built)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::built::run_time;

    fn zone(hours: i8) -> TimeZone {
        TimeZone::fixed(jiff::tz::offset(hours))
    }

    #[test]
    fn the_build_line_is_in_the_viewers_own_time() {
        // 31 December 2026, 23:05 UTC.
        let at = "2026-12-31T23:05:00Z".parse::<Timestamp>().unwrap().as_second();
        assert_eq!(line(at, zone(0)).unwrap(), "Built 31 December 2026, 11:05 pm");
        assert_eq!(line(at, zone(10)).unwrap(), "Built 1 January 2027, 9:05 am");
        assert_eq!(line(at, zone(-12)).unwrap(), "Built 31 December 2026, 11:05 am");
        assert_eq!(line(at - 23 * 3600, zone(0)).unwrap(), "Built 31 December 2026, 12:05 am");
    }

    #[test]
    fn a_build_number_counts_the_minutes_of_utc() {
        assert_eq!(run_time(100_000), Some("2026-01-01T00:00:00Z".parse::<Timestamp>().unwrap().as_second()));
        assert_eq!(run_time(3876), None);
    }

    #[test]
    fn an_offered_build_is_named_by_its_version_and_time() {
        // 30 December 2026, 21:05 UTC is 100000 + 523_985 minutes.
        let beta = "0.3.0+2026.12.30.623985";
        assert_eq!(offered_in(beta, zone(0)), ("0.3.0 beta".into(), Some("30 December, 9:05 pm".into())));
        assert_eq!(offered_in(beta, zone(10)).1.unwrap(), "31 December, 7:05 am");
        assert_eq!(offered_in("0.3.0", zone(0)), ("0.3.0".into(), None));
        assert_eq!(offered_in("0.3.0+0.3.0", zone(0)), ("0.3.0".into(), None));
        // Older feeds: a date for the version, a small run number, or the build alone.
        assert_eq!(offered_in("2026.12.30+2026.12.30.3876", zone(0)), ("Beta".into(), Some("30 December".into())));
        assert_eq!(offered_in("2026.12.30.3876", zone(0)), ("Beta".into(), Some("30 December".into())));
    }
}
