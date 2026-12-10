//! Shared data contract between providers, poller and UI.

use std::fmt;

/// Seconds since the Unix epoch (UTC).
pub type UnixSecs = i64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServiceId {
    Claude,
    Codex,
    Agy,
}

impl ServiceId {
    pub const ALL: [ServiceId; 3] = [ServiceId::Claude, ServiceId::Codex, ServiceId::Agy];

    pub fn label(self) -> &'static str {
        match self {
            ServiceId::Claude => "Claude",
            ServiceId::Codex => "Codex",
            ServiceId::Agy => "agy",
        }
    }
}

impl fmt::Display for ServiceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// One rate-limit window (5h or 1w).
#[derive(Clone, Debug, PartialEq)]
pub struct UsageWindow {
    /// Remaining share of the limit, 0.0..=100.0.
    pub remaining_pct: f32,
    /// When the window resets, if known.
    pub resets_at: Option<UnixSecs>,
}

impl UsageWindow {
    /// Builds a window from a "used" percentage, clamping to 0..=100.
    pub fn from_used_pct(used_pct: f64, resets_at: Option<UnixSecs>) -> Self {
        Self {
            remaining_pct: (100.0 - used_pct).clamp(0.0, 100.0) as f32,
            resets_at,
        }
    }

    /// Builds a window from a remaining fraction (0.0..=1.0).
    pub fn from_remaining_fraction(fraction: f64, resets_at: Option<UnixSecs>) -> Self {
        Self {
            remaining_pct: (fraction * 100.0).clamp(0.0, 100.0) as f32,
            resets_at,
        }
    }

    /// If the window has already reset, the limit is full again.
    pub fn assume_reset(&self, now: UnixSecs) -> Self {
        match self.resets_at {
            Some(t) if t <= now => Self { remaining_pct: 100.0, resets_at: None },
            _ => self.clone(),
        }
    }

    pub fn is_low(&self, threshold_pct: f32) -> bool {
        self.remaining_pct < threshold_pct
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum FetchStatus {
    /// Fresh data from the source.
    Ok,
    /// Source unavailable; showing the last good data (e.g. agy token expired).
    Stale { reason: String },
    /// No usable data at all.
    Error { reason: String },
    /// Waiting for the first fetch.
    Pending,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UsageSnapshot {
    pub service: ServiceId,
    pub five_hour: Option<UsageWindow>,
    pub week: Option<UsageWindow>,
    pub fetched_at: UnixSecs,
    pub status: FetchStatus,
}

impl UsageSnapshot {
    pub fn pending(service: ServiceId) -> Self {
        Self { service, five_hour: None, week: None, fetched_at: 0, status: FetchStatus::Pending }
    }

    pub fn error(service: ServiceId, reason: impl Into<String>) -> Self {
        Self {
            service,
            five_hour: None,
            week: None,
            fetched_at: now_unix(),
            status: FetchStatus::Error { reason: reason.into() },
        }
    }
}

pub fn now_unix() -> UnixSecs {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Parses an RFC 3339 timestamp such as `2026-12-10T22:59:59.9+00:00` into Unix seconds.
pub fn parse_rfc3339(s: &str) -> Option<UnixSecs> {
    s.parse::<jiff::Timestamp>().ok().map(|t| t.as_second())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn used_to_remaining() {
        let w = UsageWindow::from_used_pct(91.5, None);
        assert_eq!(w.remaining_pct, 8.5);
        assert!(w.is_low(10.0));
        assert!(!UsageWindow::from_used_pct(90.0, None).is_low(10.0));
    }

    #[test]
    fn clamps_and_resets() {
        assert_eq!(UsageWindow::from_used_pct(130.0, None).remaining_pct, 0.0);
        let w = UsageWindow::from_remaining_fraction(0.02, Some(100));
        assert_eq!(w.assume_reset(101).remaining_pct, 100.0);
        assert_eq!(w.assume_reset(99).remaining_pct, 2.0);
    }

    #[test]
    fn parses_rfc3339() {
        assert_eq!(parse_rfc3339("1970-01-01T00:01:00Z"), Some(60));
        assert_eq!(parse_rfc3339("2026-12-10T22:59:59.903231+00:00"), Some(1796943599));
        assert_eq!(parse_rfc3339("nope"), None);
    }
}
