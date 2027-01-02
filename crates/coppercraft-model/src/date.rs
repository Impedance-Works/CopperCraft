//! Today's date, for everything that stamps one (reports, output names, part verification).

/// Today's date as `YYYY-MM-DD` on the user's clock (local time, as Altium dates its reports).
pub fn today() -> String {
    jiff::ZonedDateTime::now().date().to_string()
}

/// The seconds this computer's time zone is ahead of UTC at Unix time `secs`.
pub fn local_offset(secs: i64) -> i64 {
    jiff::Timestamp::from_second(secs).map_or(0, |t| i64::from(jiff::tz::TimeZone::system().to_offset(t).seconds()))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn today_is_the_local_date_without_the_date_program() {
        if let Ok(hours) = std::env::var("COPPERCRAFT_DATE_CHILD") {
            let there = || {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
                date_of(now + hours.parse::<i64>().unwrap() * 3600)
            };
            // Midnight may pass between the two.
            let (before, got, after) = (there(), today(), there());
            assert!(got == before || got == after, "{hours} hours from UTC: {got}, not {before}");
            return;
        }
        let empty = std::env::temp_dir().join(format!("cc-date-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&empty);
        std::fs::create_dir_all(&empty).unwrap();
        // Two zones 26 hours apart never share a date, so the UTC date is wrong in one of them.
        for (tz, hours) in [("Etc/GMT+12", "-12"), ("Etc/GMT-14", "14")] {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("--nocapture")
                .arg("today_is_the_local_date_without_the_date_program")
                .env("COPPERCRAFT_DATE_CHILD", hours)
                .env("TZ", tz)
                .env("PATH", &empty)
                .current_dir(&empty)
                .output()
                .unwrap();
            assert!(out.status.success(), "{tz}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        }
        std::fs::remove_dir_all(&empty).unwrap();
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
