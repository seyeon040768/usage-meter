//! Codex usage from the ChatGPT backend, falling back to the local session logs.
//! See claudedocs/data-sources.md.

use super::Provider;
use super::http::{self, HttpError};
use crate::config::Config;
use crate::model::{FetchStatus, ServiceId, UnixSecs, UsageSnapshot, UsageWindow, now_unix};
use serde::Deserialize;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const URL: &str = "https://chatgpt.com/backend-api/wham/usage";
const FIVE_HOURS_SECS: i64 = 18_000;
const WEEK_SECS: i64 = 604_800;
/// How much of the end of a session log is scanned.
const TAIL_BYTES: u64 = 256 * 1024;
/// A just-started session has no rate limits yet, so look at a few older logs too.
const MAX_LOGS: usize = 5;
/// A resumed session stays in the folder of the day it started, so look this many days back.
const LOG_DAYS: usize = 7;

#[derive(Default)]
pub struct CodexProvider {}

impl Provider for CodexProvider {
    fn id(&self) -> ServiceId {
        ServiceId::Codex
    }

    fn fetch(&self, _config: &Config) -> UsageSnapshot {
        let Some(codex_dir) = dirs::home_dir().map(|h| h.join(".codex")) else {
            return UsageSnapshot::error(self.id(), "홈 폴더 없음");
        };
        match fetch_live(&codex_dir) {
            Ok((five_hour, week)) => UsageSnapshot {
                service: self.id(),
                five_hour,
                week,
                fetched_at: now_unix(),
                status: FetchStatus::Ok,
            },
            Err(reason) => fallback(&codex_dir.join("sessions"), reason, now_unix()),
        }
    }
}

type Windows = (Option<UsageWindow>, Option<UsageWindow>);

struct Credentials {
    access_token: String,
    account_id: String,
}

fn fetch_live(codex_dir: &Path) -> Result<Windows, String> {
    let credentials = load_credentials(&codex_dir.join("auth.json")).ok_or("Codex 로그인 필요")?;
    let body = request(&credentials).map_err(|e| match e {
        HttpError::Status(401) => "Codex 로그인 필요".into(),
        other => other.reason(),
    })?;
    parse_usage(&body).ok_or_else(|| "응답 형식 오류".into())
}

fn load_credentials(path: &Path) -> Option<Credentials> {
    #[derive(Deserialize)]
    struct Auth {
        tokens: Tokens,
    }
    #[derive(Deserialize)]
    struct Tokens {
        access_token: String,
        account_id: String,
    }
    let text = std::fs::read_to_string(path).ok()?;
    let auth: Auth = serde_json::from_str(&text).ok()?;
    Some(Credentials {
        access_token: auth.tokens.access_token,
        account_id: auth.tokens.account_id,
    })
}

fn request(credentials: &Credentials) -> Result<String, HttpError> {
    http::get(
        URL,
        &[
            (
                "Authorization",
                &format!("Bearer {}", credentials.access_token),
            ),
            ("ChatGPT-Account-Id", &credentials.account_id),
            ("User-Agent", http::USER_AGENT),
            ("Accept", "application/json"),
        ],
    )
}

/// Returns `(five_hour, week)` of the live response, choosing windows by their length.
fn parse_usage(json: &str) -> Option<Windows> {
    #[derive(Deserialize)]
    struct Response {
        rate_limit: RateLimit,
    }
    #[derive(Deserialize)]
    struct RateLimit {
        primary_window: Option<Window>,
        secondary_window: Option<Window>,
    }
    #[derive(Deserialize)]
    struct Window {
        used_percent: Option<f64>,
        limit_window_seconds: Option<i64>,
        reset_at: Option<UnixSecs>,
    }

    let limit = serde_json::from_str::<Response>(json).ok()?.rate_limit;
    by_length(
        [limit.primary_window, limit.secondary_window]
            .into_iter()
            .flatten()
            .filter_map(|w| {
                let window = UsageWindow::from_used_pct(w.used_percent?, w.reset_at);
                Some((w.limit_window_seconds?, window))
            }),
    )
}

/// Returns `(five_hour, week)` of one session log line.
fn parse_rollout_line(line: &str) -> Option<Windows> {
    #[derive(Deserialize)]
    struct Line {
        payload: Payload,
    }
    #[derive(Deserialize)]
    struct Payload {
        rate_limits: RateLimits,
    }
    #[derive(Deserialize)]
    struct RateLimits {
        primary: Option<Window>,
        secondary: Option<Window>,
    }
    #[derive(Deserialize)]
    struct Window {
        used_percent: Option<f64>,
        window_minutes: Option<i64>,
        resets_at: Option<UnixSecs>,
    }

    let limits = serde_json::from_str::<Line>(line).ok()?.payload.rate_limits;
    by_length(
        [limits.primary, limits.secondary]
            .into_iter()
            .flatten()
            .filter_map(|w| {
                let window = UsageWindow::from_used_pct(w.used_percent?, w.resets_at);
                Some((w.window_minutes?.checked_mul(60)?, window))
            }),
    )
}

/// Sorts `(length in seconds, window)` pairs into `(five_hour, week)`.
fn by_length(windows: impl Iterator<Item = (i64, UsageWindow)>) -> Option<Windows> {
    let (mut five_hour, mut week) = (None, None);
    for (seconds, window) in windows {
        match seconds {
            FIVE_HOURS_SECS => five_hour = Some(window),
            WEEK_SECS => week = Some(window),
            _ => {}
        }
    }
    (five_hour.is_some() || week.is_some()).then_some((five_hour, week))
}

/// The last rate limits recorded in a piece of a session log.
fn parse_rollout_tail(text: &str) -> Option<Windows> {
    text.lines()
        .rev()
        .filter(|line| line.contains("\"rate_limits\""))
        .find_map(parse_rollout_line)
}

/// Snapshot from the session logs, used when the live request failed with `reason`.
fn fallback(sessions: &Path, reason: String, now: UnixSecs) -> UsageSnapshot {
    let found = newest_logs(sessions).into_iter().find_map(|path| {
        let (text, modified) = read_tail(&path)?;
        Some((parse_rollout_tail(&text)?, modified))
    });
    match found {
        Some(((five_hour, week), modified)) => UsageSnapshot {
            service: ServiceId::Codex,
            five_hour: five_hour.map(|w| w.assume_reset(now)),
            week: week.map(|w| w.assume_reset(now)),
            fetched_at: modified,
            status: FetchStatus::Stale { reason },
        },
        None => UsageSnapshot::error(ServiceId::Codex, reason),
    }
}

/// The `MAX_LOGS` most recently modified `YYYY/MM/DD/rollout-*.jsonl` files of the newest
/// `LOG_DAYS` day folders.
fn newest_logs(sessions: &Path) -> Vec<PathBuf> {
    fn children_newest_first(dir: &Path) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .collect();
        paths.sort_unstable_by(|a, b| b.cmp(a));
        paths
    }
    fn is_rollout(path: &Path) -> bool {
        path.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(".jsonl"))
    }

    let mut logs: Vec<PathBuf> = children_newest_first(sessions)
        .into_iter()
        .flat_map(|year| children_newest_first(&year))
        .flat_map(|month| children_newest_first(&month))
        .take(LOG_DAYS)
        .flat_map(|day| children_newest_first(&day))
        .filter(|p| is_rollout(p))
        .collect();
    // A resumed session keeps its old name and folder, so order by modification time.
    logs.sort_by_cached_key(|p| {
        std::cmp::Reverse(std::fs::metadata(p).and_then(|m| m.modified()).ok())
    });
    logs.truncate(MAX_LOGS);
    logs
}

/// The last `TAIL_BYTES` of a file and its modification time.
fn read_tail(path: &Path) -> Option<(String, UnixSecs)> {
    let mut file = File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    file.seek(SeekFrom::Start(metadata.len().saturating_sub(TAIL_BYTES)))
        .ok()?;
    let mut bytes = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut bytes).ok()?;
    Some((String::from_utf8_lossy(&bytes).into_owned(), modified))
}

#[cfg(test)]
mod tests {
    use super::*;

    const USAGE: &str = include_str!("../../tests/fixtures/codex_wham_usage.json");
    const ROLLOUT: &str = include_str!("../../tests/fixtures/codex_rollout_tail.jsonl");

    fn window(remaining_pct: f32, resets_at: UnixSecs) -> Option<UsageWindow> {
        Some(UsageWindow {
            remaining_pct,
            resets_at: Some(resets_at),
        })
    }

    #[test]
    fn parses_live_fixture() {
        assert_eq!(
            parse_usage(USAGE),
            Some((window(76.0, 1796936764), window(81.0, 1797501415)))
        );
    }

    #[test]
    fn picks_windows_by_length_not_name() {
        let (five_hour, week) = parse_usage(
            r#"{"rate_limit":{
                "primary_window":{"used_percent":91.5,"limit_window_seconds":604800},
                "secondary_window":{"used_percent":10,"limit_window_seconds":18000}}}"#,
        )
        .unwrap();
        assert_eq!(five_hour.unwrap().remaining_pct, 90.0);
        assert!(week.unwrap().is_low(10.0));
    }

    #[test]
    fn tolerates_missing_and_null_fields() {
        let (five_hour, week) = parse_usage(
            r#"{"rate_limit":{"primary_window":{"used_percent":5,"limit_window_seconds":18000,"reset_at":null},
                "secondary_window":null}}"#,
        )
        .unwrap();
        assert_eq!(five_hour.unwrap().resets_at, None);
        assert_eq!(week, None);
        assert_eq!(parse_usage(r#"{"rate_limit":null}"#), None);
        assert_eq!(parse_usage(r#"{"rate_limit":{"primary_window":{}}}"#), None);
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(parse_usage("not json"), None);
        assert_eq!(parse_rollout_tail("\"rate_limits\" {{{\n"), None);
        assert_eq!(parse_rollout_tail(""), None);
    }

    #[test]
    fn parses_rollout_fixture() {
        assert_eq!(
            parse_rollout_tail(ROLLOUT),
            Some((window(79.0, 1796936764), window(81.0, 1797501415)))
        );
    }

    #[test]
    fn skips_truncated_and_null_lines() {
        let text = format!(
            "{{\"cut\n{}\n{{\"payload\":{{\"rate_limits\":null}}}}\n{{\"payload\":{{\"rate_li",
            ROLLOUT.trim()
        );
        assert!(parse_rollout_tail(&text).is_some());
    }

    #[test]
    fn falls_back_to_newest_log_with_limits() {
        let root = std::env::temp_dir().join(format!("usage-meter-codex-{}", std::process::id()));
        let old = root.join("2026").join("11").join("30");
        let new = root.join("2026").join("12").join("10");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(old.join("rollout-a.jsonl"), ROLLOUT.replace("21.0", "50.0")).unwrap();
        let padding = "x".repeat(TAIL_BYTES as usize);
        std::fs::write(new.join("rollout-b.jsonl"), format!("{padding}\n{ROLLOUT}")).unwrap();
        // A session that has not recorded any limits yet.
        std::fs::write(new.join("rollout-c.jsonl"), "{\"type\":\"session_meta\"}\n").unwrap();

        let snapshot = fallback(&root, "HTTP 500".into(), 1796936764);
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(
            snapshot.status,
            FetchStatus::Stale {
                reason: "HTTP 500".into()
            }
        );
        // The 5h window has reset by `now`; the weekly one has not.
        assert_eq!(snapshot.five_hour.unwrap().remaining_pct, 100.0);
        assert_eq!(snapshot.week, window(81.0, 1797501415));
    }

    #[test]
    fn resumed_session_in_an_older_folder_wins() {
        let root =
            std::env::temp_dir().join(format!("usage-meter-codex-resume-{}", std::process::id()));
        let write = |day: &str, used: &str, modified_secs: u64| {
            let dir = root.join("2026").join("12").join(day);
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(format!("rollout-{day}.jsonl"));
            std::fs::write(&path, ROLLOUT.replace("21.0", used)).unwrap();
            let modified = UNIX_EPOCH + std::time::Duration::from_secs(modified_secs);
            let file = File::options().write(true).open(&path).unwrap();
            file.set_modified(modified).unwrap();
        };
        write("09", "60.0", 2000); // started earlier, resumed last
        write("10", "30.0", 1000);
        // Beyond the day limit, however recently it was touched.
        write("01", "90.0", 3000);
        for day in 3..=8 {
            write(&format!("{day:02}"), "10.0", 500);
        }

        let snapshot = fallback(&root, "HTTP 500".into(), 0);
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(snapshot.five_hour.unwrap().remaining_pct, 40.0);
        assert_eq!(snapshot.fetched_at, 2000);
    }

    #[test]
    fn errors_without_logs() {
        let snapshot = fallback(Path::new("does-not-exist"), "HTTP 500".into(), 0);
        assert_eq!(
            snapshot.status,
            FetchStatus::Error {
                reason: "HTTP 500".into()
            }
        );
        assert_eq!(snapshot.five_hour, None);
    }
}
