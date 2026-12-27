//! Today's date, for everything that stamps one (reports, output names, part verification).

/// Today's date as `YYYY-MM-DD` on the user's clock (local time, as Altium dates its reports).
/// The system `date` knows the time zone; where it is missing the UTC date stands in. Asked once a
/// minute at most, as the app asks every frame.
pub fn today() -> String {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, String)>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, d)) = c.as_ref().filter(|(at, _)| at.elapsed() < Duration::from_secs(60)) {
        return d.clone();
    }
    let d = local_date(None).unwrap_or_else(utc_today);
    *c = Some((Instant::now(), d.clone()));
    d
}

/// The date the system `date` gives, in the user's time zone or in `tz` (a `TZ` value).
fn local_date(tz: Option<&str>) -> Option<String> {
    let mut cmd = std::process::Command::new("date");
    cmd.arg("+%Y-%m-%d");
    if let Some(tz) = tz {
        cmd.env("TZ", tz);
    }
    let out = cmd.output().ok().filter(|o| o.status.success())?;
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (s.len() == 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-').then_some(s)
}

/// Today's date as `YYYY-MM-DD` (UTC).
fn utc_today() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    date_from_epoch_days((secs / 86400) as i64)
}

/// Format a calendar day relative to the Unix epoch as `YYYY-MM-DD`.
pub fn date_from_epoch_days(days: i64) -> String {
    let z = i128::from(days) + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i128::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The calendar day (YYYY-MM-DD) of a Unix time in seconds, in UTC (add the zone's offset first
/// for a local day).
pub fn date_of(secs: i64) -> String {
    date_from_epoch_days(secs.div_euclid(86400))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// The date follows the time zone: two zones 26 hours apart never share one, so a date taken
    /// from UTC is the wrong day for part of every day somewhere.
    #[test]
    fn the_date_is_the_local_one() {
        let (west, east) = (local_date(Some("Etc/GMT+12")).expect("date"), local_date(Some("Etc/GMT-14")).expect("date"));
        assert!(west < east, "{west} {east}");
        // Whichever zone this machine is in, its date is one of the days now in use on Earth.
        let here = today();
        assert!(west <= here && here <= east, "{west} {here} {east}");
    }

    #[test]
    fn epoch_days() {
        assert_eq!(date_from_epoch_days(0), "1970-01-01");
        assert_eq!(date_from_epoch_days(11_016), "2000-02-29");
        assert_eq!(date_from_epoch_days(19_782), "2024-02-29");
        assert_eq!(date_from_epoch_days(20_814), "2026-12-27");
    }

    #[test]
    fn dates() {
        assert_eq!(date_of(0), "1970-01-01");
        assert_eq!(date_of(1_798_156_800), "2026-12-25");
        assert_eq!(date_of(951_782_400), "2000-02-29");
    }
}
