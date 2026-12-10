//! Pure text formatting for the widget and its tooltip.

use crate::model::{FetchStatus, UnixSecs, UsageSnapshot, UsageWindow};
use jiff::{Timestamp, tz::TimeZone};

/// Widest tooltip line, in half-width columns (Hangul and CJK count twice).
const LINE_COLUMNS: usize = 36;
const REASON_LINES: usize = 3;

/// Remaining percentage as shown next to a bar. Rounds down so that a value below the
/// warning threshold never reads as the threshold itself.
pub fn percent(window: Option<&UsageWindow>) -> String {
    match window {
        Some(w) => format!("{}%", w.remaining_pct.floor() as u32),
        None => "—".into(),
    }
}

/// Time left until a reset, e.g. "3일 4시간", "2h 13m", "13m".
fn duration(secs: i64) -> String {
    let minutes = (secs + 59) / 60;
    let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    if days > 0 {
        format!("{days}일 {hours}시간")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else {
        format!("{minutes}m")
    }
}

fn window_line(label: &str, window: Option<&UsageWindow>, now: UnixSecs) -> String {
    let mut line = format!("{label}: {}", percent(window));
    match window.and_then(|w| w.resets_at) {
        Some(t) if t > now => line += &format!(" · {} 후 리셋", duration(t - now)),
        Some(_) => line += " · 곧 리셋",
        None => {}
    }
    line
}

/// Splits `text` into at most `REASON_LINES` lines, ending with "…" when cut off.
fn wrap(text: &str) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut columns = 0;
    for c in text.chars().map(|c| if c.is_control() { ' ' } else { c }) {
        let width = if c.is_ascii() { 1 } else { 2 };
        if columns + width > LINE_COLUMNS {
            if lines.len() == REASON_LINES {
                let last = lines.last_mut().expect("never empty");
                last.pop();
                last.push('…');
                break;
            }
            lines.push(String::new());
            columns = 0;
        }
        lines.last_mut().expect("never empty").push(c);
        columns += width;
    }
    lines
}

/// Tooltip body: service name, both windows, status reason and fetch time.
pub fn tooltip_lines(snapshot: &UsageSnapshot, now: UnixSecs, tz: &TimeZone) -> Vec<String> {
    let mut lines = vec![
        snapshot.service.label().to_string(),
        window_line("5h", snapshot.five_hour.as_ref(), now),
        window_line("1w", snapshot.week.as_ref(), now),
    ];
    match &snapshot.status {
        FetchStatus::Ok => {}
        FetchStatus::Stale { reason } => lines.extend(wrap(&format!("이전 데이터: {reason}"))),
        FetchStatus::Error { reason } => lines.extend(wrap(&format!("오류: {reason}"))),
        FetchStatus::Pending => lines.push("불러오는 중".into()),
    }
    if snapshot.fetched_at > 0
        && let Ok(t) = Timestamp::from_second(snapshot.fetched_at)
    {
        lines.push(format!("갱신: {}", t.to_zoned_datetime(tz.clone()).strftime("%H:%M")));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ServiceId;

    fn window(remaining_pct: f32, resets_at: Option<UnixSecs>) -> UsageWindow {
        UsageWindow { remaining_pct, resets_at }
    }

    #[test]
    fn percent_rounds_down() {
        assert_eq!(percent(Some(&window(9.9, None))), "9%");
        assert_eq!(percent(Some(&window(100.0, None))), "100%");
        assert_eq!(percent(None), "—");
    }

    #[test]
    fn durations() {
        assert_eq!(duration(1), "1m");
        assert_eq!(duration(13 * 60), "13m");
        assert_eq!(duration(2 * 3600 + 13 * 60), "2h 13m");
        assert_eq!(duration(3 * 86400 + 4 * 3600 + 59), "3일 4시간");
    }

    #[test]
    fn ok_snapshot() {
        let snapshot = UsageSnapshot {
            service: ServiceId::Claude,
            five_hour: Some(window(82.0, Some(1000 + 2 * 3600 + 13 * 60))),
            week: Some(window(74.0, Some(900))),
            fetched_at: 3600 + 5 * 60,
            status: FetchStatus::Ok,
        };
        assert_eq!(
            tooltip_lines(&snapshot, 1000, &TimeZone::UTC),
            ["Claude", "5h: 82% · 2h 13m 후 리셋", "1w: 74% · 곧 리셋", "갱신: 01:05"]
        );
    }

    #[test]
    fn pending_and_error() {
        let pending = UsageSnapshot::pending(ServiceId::Agy);
        assert_eq!(
            tooltip_lines(&pending, 0, &TimeZone::UTC),
            ["agy", "5h: —", "1w: —", "불러오는 중"]
        );
        let mut error = UsageSnapshot::error(ServiceId::Codex, "로그인 필요");
        error.fetched_at = 0;
        assert_eq!(tooltip_lines(&error, 0, &TimeZone::UTC)[3], "오류: 로그인 필요");
    }

    #[test]
    fn long_reason_is_wrapped_and_cut() {
        assert_eq!(wrap(&"a".repeat(40)), ["a".repeat(36), "a".repeat(4)]);
        let lines = wrap(&"가".repeat(100));
        assert_eq!(lines.len(), REASON_LINES);
        assert!(lines[2].ends_with('…'));
    }
}
