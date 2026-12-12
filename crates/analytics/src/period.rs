//! Time windows of the usage analysis tab, in local time. The windows start at local midnight
//! for the calendar presets, so "오늘" and "이번 달" follow the clock the user sees.
//! Times are Unix seconds, so callers do not need the date library.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan, ZonedDateTime};
use usage_meter_core::model::UnixSecs;

const DAY_SECS: i64 = 86_400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period {
    Today,
    ThisWeek,
    ThisMonth,
    /// The last N days counted back from now.
    Days(i64),
    All,
}

impl Period {
    /// Presets in the order the tab shows them, with their labels.
    pub const PRESETS: [(Period, &'static str); 7] = [
        (Period::Today, "오늘"),
        (Period::ThisWeek, "이번 주"),
        (Period::ThisMonth, "이번 달"),
        (Period::Days(7), "7일"),
        (Period::Days(30), "30일"),
        (Period::Days(90), "90일"),
        (Period::All, "전체"),
    ];

    /// Short, file-name-safe label: `today`, `week`, `month`, `7d`, `all`.
    pub fn file_label(self) -> String {
        match self {
            Period::Today => "today".to_owned(),
            Period::ThisWeek => "week".to_owned(),
            Period::ThisMonth => "month".to_owned(),
            Period::Days(days) => format!("{days}d"),
            Period::All => "all".to_owned(),
        }
    }

    /// Start of the window when `now` is the current time. `None` means no lower bound.
    pub fn since(self, now: UnixSecs) -> Option<UnixSecs> {
        let today = local_date(now);
        match self {
            Period::Today => start_of_day(today),
            Period::ThisWeek => {
                let offset = i64::from(today.weekday().to_monday_zero_offset());
                start_of_day(today.checked_sub(offset.days()).ok()?)
            }
            Period::ThisMonth => start_of_day(today.first_of_month()),
            Period::Days(days) => Some(now - days * DAY_SECS),
            Period::All => None,
        }
    }
}

/// The window of the same length right before `since`, used for the comparison.
pub fn previous_window(since: UnixSecs, now: UnixSecs) -> (UnixSecs, UnixSecs) {
    (since - (now - since), since)
}

/// The local calendar date of a Unix timestamp.
fn local_date(ts: UnixSecs) -> Date {
    let timestamp = Timestamp::from_second(ts).unwrap_or(Timestamp::UNIX_EPOCH);
    TimeZone::system().to_datetime(timestamp).date()
}

/// Local midnight of `date` as a Unix timestamp.
fn start_of_day(date: Date) -> Option<UnixSecs> {
    jiff::civil::DateTime::from(date)
        .to_zoned_datetime(TimeZone::system())
        .ok()
        .map(|zoned| zoned.timestamp().as_second())
}

/// Current local time as `YYYYMMDD-HHMMSS`, for file names.
pub fn stamp_now() -> String {
    ZonedDateTime::now().strftime("%Y%m%d-%H%M%S").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> UnixSecs {
        Timestamp::now().as_second()
    }

    #[test]
    fn all_time_has_no_start() {
        assert_eq!(Period::All.since(now()), None);
    }

    #[test]
    fn day_window_is_exact_count_of_days() {
        let now = now();
        assert_eq!(now - Period::Days(7).since(now).unwrap(), 7 * DAY_SECS);
    }

    #[test]
    fn calendar_presets_start_at_local_midnight() {
        let now = now();
        let today = Period::Today.since(now).unwrap();
        let week = Period::ThisWeek.since(now).unwrap();
        let month = Period::ThisMonth.since(now).unwrap();
        assert!(
            today >= week && week >= month,
            "{month} <= {week} <= {today}"
        );
        assert!(now >= today);
        let local = TimeZone::system().to_datetime(Timestamp::from_second(today).unwrap());
        assert_eq!((local.hour(), local.minute(), local.second()), (0, 0, 0));
    }

    #[test]
    fn previous_window_is_adjacent_and_same_length() {
        let now = 1_800_000_000;
        let since = now - 30 * DAY_SECS;
        let (start, end) = previous_window(since, now);
        assert_eq!(end, since);
        assert_eq!(end - start, 30 * DAY_SECS);
    }

    #[test]
    fn file_labels_are_safe() {
        assert_eq!(Period::Days(30).file_label(), "30d");
        assert_eq!(Period::All.file_label(), "all");
    }
}
