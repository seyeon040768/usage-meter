//! Fixed sample data for looking at the widget without credentials or network.
//! Enabled in debug builds only, with the environment variable `USAGE_METER_DEMO=1`;
//! fetched snapshots are ignored while it is on.

use crate::model::{FetchStatus, ServiceId, UsageSnapshot, UsageWindow, now_unix};

pub fn snapshots() -> Option<Vec<UsageSnapshot>> {
    if std::env::var("USAGE_METER_DEMO").as_deref() != Ok("1") {
        return None;
    }
    let now = now_unix();
    let window = |remaining_pct, secs| Some(UsageWindow { remaining_pct, resets_at: Some(now + secs) });
    let snapshot = |service, five_hour, week, status| UsageSnapshot {
        service,
        five_hour,
        week,
        fetched_at: now,
        status,
    };
    Some(vec![
        snapshot(ServiceId::Claude, window(82.0, 7980), window(74.0, 273_600), FetchStatus::Ok),
        snapshot(
            ServiceId::Codex,
            window(61.0, 3600),
            window(81.0, 500_000),
            FetchStatus::Stale { reason: "demo: showing the last good data".into() },
        ),
        snapshot(ServiceId::Agy, window(8.0, 900), None, FetchStatus::Ok),
    ])
}
