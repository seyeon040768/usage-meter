//! Claude Code usage: from Claude Code's status line when it is fresh, otherwise from the
//! OAuth usage endpoint. See claudedocs/data-sources.md.

use super::Provider;
use super::http::{self, HttpError};
use crate::config::Config;
use crate::model::{FetchStatus, ServiceId, UsageSnapshot, UsageWindow, now_unix, parse_rfc3339};
use serde::Deserialize;
use std::path::Path;
use std::sync::Mutex;

const URL: &str = "https://api.anthropic.com/api/oauth/usage";
const LOGIN_REQUIRED: &str = "Claude Code 로그인 필요";
/// First wait after a 429; it doubles on each further 429 up to `MAX_BACKOFF_SECS`.
const MIN_BACKOFF_SECS: i64 = 120;
const MAX_BACKOFF_SECS: i64 = 30 * 60;

#[derive(Default)]
pub struct ClaudeProvider {
    backoff: Mutex<Backoff>,
}

/// The usage endpoint rate-limits (429) hard; asking again every refresh keeps it limited.
/// After a 429 we skip requests until `until`, doubling the wait on each further 429.
#[derive(Default)]
struct Backoff {
    until: i64,
    strikes: u32,
}

impl Backoff {
    fn waiting(&self, now: i64) -> bool {
        now < self.until
    }

    fn record(&mut self, result: &Result<Windows, String>, rate_limited: bool, now: i64) {
        if rate_limited {
            let wait = (MIN_BACKOFF_SECS << self.strikes.min(10)).min(MAX_BACKOFF_SECS);
            self.strikes += 1;
            self.until = now + wait;
        } else if result.is_ok() {
            *self = Self::default();
        }
    }

    fn reason(&self, now: i64) -> String {
        let minutes = (self.until - now + 59) / 60;
        format!("요청 제한, {minutes}분 후 재시도")
    }
}

impl Provider for ClaudeProvider {
    fn id(&self) -> ServiceId {
        ServiceId::Claude
    }

    fn fetch(&self, _config: &Config) -> UsageSnapshot {
        let now = now_unix();
        // Free and never rate-limited: Claude Code saved it after its latest reply.
        if let Some((five_hour, week, captured_at)) = super::claude_statusline::path()
            .and_then(|path| super::claude_statusline::read_fresh(&path, now))
        {
            return UsageSnapshot {
                service: self.id(),
                five_hour,
                week,
                fetched_at: captured_at,
                status: FetchStatus::Ok,
            };
        }
        let mut backoff = self.backoff.lock().unwrap_or_else(|e| e.into_inner());
        if backoff.waiting(now) {
            return UsageSnapshot::error(self.id(), backoff.reason(now));
        }
        let (result, rate_limited) = fetch_windows();
        backoff.record(&result, rate_limited, now);
        let result = if rate_limited { Err(backoff.reason(now)) } else { result };
        match result {
            Ok((five_hour, week)) => UsageSnapshot {
                service: self.id(),
                five_hour,
                week,
                fetched_at: now_unix(),
                status: FetchStatus::Ok,
            },
            Err(reason) => UsageSnapshot::error(self.id(), reason),
        }
    }
}

type Windows = (Option<UsageWindow>, Option<UsageWindow>);

/// The windows or an error reason, and whether the endpoint answered 429.
fn fetch_windows() -> (Result<Windows, String>, bool) {
    let Some(token) = dirs::home_dir()
        .and_then(|home| load_token(&home.join(".claude").join(".credentials.json")))
    else {
        return (Err(LOGIN_REQUIRED.into()), false);
    };
    match request(&token) {
        Ok(body) => (parse_usage(&body).ok_or_else(|| "응답 형식 오류".into()), false),
        Err(e) => (Err(error_reason(&e)), matches!(e, HttpError::Status(429))),
    }
}

fn load_token(path: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct File {
        #[serde(rename = "claudeAiOauth")]
        oauth: Oauth,
    }
    #[derive(Deserialize)]
    struct Oauth {
        #[serde(rename = "accessToken")]
        access_token: String,
    }
    let text = std::fs::read_to_string(path).ok()?;
    let file: File = serde_json::from_str(&text).ok()?;
    Some(file.oauth.access_token).filter(|t| !t.is_empty())
}

fn request(token: &str) -> Result<String, HttpError> {
    http::get(
        URL,
        &[
            ("Authorization", &format!("Bearer {token}")),
            ("anthropic-beta", "oauth-2025-04-20"),
            ("User-Agent", http::USER_AGENT),
        ],
    )
}

fn error_reason(error: &HttpError) -> String {
    match error {
        HttpError::Status(401) => LOGIN_REQUIRED.into(),
        other => other.reason(),
    }
}

/// Returns `(five_hour, week)`; `None` when the text holds neither window.
fn parse_usage(json: &str) -> Option<Windows> {
    #[derive(Deserialize)]
    struct Response {
        five_hour: Option<Window>,
        seven_day: Option<Window>,
    }
    #[derive(Deserialize)]
    struct Window {
        utilization: Option<f64>,
        resets_at: Option<String>,
    }
    fn convert(window: Option<Window>) -> Option<UsageWindow> {
        let window = window?;
        let resets_at = window.resets_at.as_deref().and_then(parse_rfc3339);
        Some(UsageWindow::from_used_pct(window.utilization?, resets_at))
    }

    let response: Response = serde_json::from_str(json).ok()?;
    let windows = (convert(response.five_hour), convert(response.seven_day));
    (windows.0.is_some() || windows.1.is_some()).then_some(windows)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../tests/fixtures/claude_oauth_usage.json");

    #[test]
    fn parses_fixture() {
        let (five_hour, week) = parse_usage(FIXTURE).unwrap();
        let five_hour = five_hour.unwrap();
        assert_eq!(five_hour.remaining_pct, 76.0);
        assert_eq!(five_hour.resets_at, Some(1796943599));
        assert!(!five_hour.is_low(10.0));
        let week = week.unwrap();
        assert_eq!(week.remaining_pct, 8.5);
        assert!(week.is_low(10.0));
        assert!(week.resets_at.is_some());
    }

    #[test]
    fn tolerates_missing_and_null_fields() {
        let (five_hour, week) =
            parse_usage(r#"{"five_hour":{"utilization":0,"resets_at":null},"seven_day":null}"#)
                .unwrap();
        assert_eq!(
            five_hour,
            Some(UsageWindow {
                remaining_pct: 100.0,
                resets_at: None
            })
        );
        assert_eq!(week, None);
        assert_eq!(parse_usage(r#"{"five_hour":{"utilization":null}}"#), None);
        assert_eq!(parse_usage("{}"), None);
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(parse_usage("<html>"), None);
        assert_eq!(parse_usage(""), None);
        assert_eq!(parse_usage("[1,2]"), None);
    }

    #[test]
    fn rate_limit_backs_off_and_doubles() {
        let mut b = Backoff::default();
        let limited = Err("HTTP 429".to_string());
        b.record(&limited, true, 1000);
        assert!(b.waiting(1000 + MIN_BACKOFF_SECS - 1));
        assert!(!b.waiting(1000 + MIN_BACKOFF_SECS));
        assert_eq!(b.reason(1000), "요청 제한, 2분 후 재시도");
        b.record(&limited, true, 2000);
        assert_eq!(b.until, 2000 + 2 * MIN_BACKOFF_SECS);
        for _ in 0..20 {
            b.record(&limited, true, 3000);
        }
        assert_eq!(b.until, 3000 + MAX_BACKOFF_SECS);
    }

    #[test]
    fn success_clears_backoff_but_other_errors_keep_it() {
        let mut b = Backoff::default();
        b.record(&Err("HTTP 429".into()), true, 0);
        b.record(&Err("네트워크 오류".into()), false, 500);
        assert_eq!(b.strikes, 1);
        b.record(&Ok((None, None)), false, 500);
        assert_eq!((b.until, b.strikes), (0, 0));
    }

    #[test]
    fn unauthorized_asks_for_login() {
        assert_eq!(error_reason(&HttpError::Status(401)), LOGIN_REQUIRED);
        assert_eq!(error_reason(&HttpError::Status(500)), "HTTP 500");
    }
}
