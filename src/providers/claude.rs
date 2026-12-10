//! Claude Code usage from the OAuth usage endpoint. See claudedocs/data-sources.md.

use super::Provider;
use super::http::{self, HttpError};
use crate::config::Config;
use crate::model::{FetchStatus, ServiceId, UsageSnapshot, UsageWindow, now_unix, parse_rfc3339};
use serde::Deserialize;
use std::path::Path;

const URL: &str = "https://api.anthropic.com/api/oauth/usage";
const LOGIN_REQUIRED: &str = "Claude Code 로그인 필요";

#[derive(Default)]
pub struct ClaudeProvider {}

impl Provider for ClaudeProvider {
    fn id(&self) -> ServiceId {
        ServiceId::Claude
    }

    fn fetch(&self, _config: &Config) -> UsageSnapshot {
        match fetch_windows() {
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

fn fetch_windows() -> Result<Windows, String> {
    let token = dirs::home_dir()
        .and_then(|home| load_token(&home.join(".claude").join(".credentials.json")))
        .ok_or(LOGIN_REQUIRED)?;
    let body = request(&token).map_err(|e| error_reason(&e))?;
    parse_usage(&body).ok_or_else(|| "응답 형식 오류".into())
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
    fn unauthorized_asks_for_login() {
        assert_eq!(error_reason(&HttpError::Status(401)), LOGIN_REQUIRED);
        assert_eq!(error_reason(&HttpError::Status(500)), "HTTP 500");
    }
}
