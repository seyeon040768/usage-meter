//! agy (Antigravity CLI) quota, with an on-disk cache for when its token has expired.
//! See claudedocs/data-sources.md.

use super::Provider;
use super::http::{self, HttpError};
use crate::config::{AgyConfig, Config};
use crate::model::{
    FetchStatus, ServiceId, UnixSecs, UsageSnapshot, UsageWindow, now_unix, parse_rfc3339,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const URL: &str = "https://daily-cloudcode-pa.googleapis.com/v1internal:fetchAvailableModels";
/// The endpoint answers 403 to other user agents.
const AGY_USER_AGENT: &str = "antigravity/1.5.27 windows/amd64";
const CREDENTIAL_TARGET: &str = "gemini:antigravity";
const REFRESH_HINT: &str = "agy 실행 시 갱신";

#[derive(Default)]
pub struct AgyProvider {}

impl Provider for AgyProvider {
    fn id(&self) -> ServiceId {
        ServiceId::Agy
    }

    fn fetch(&self, config: &Config) -> UsageSnapshot {
        let Some(token) = load_token() else {
            return UsageSnapshot::error(self.id(), "agy 로그인 필요");
        };
        let cache = cache_path();
        let now = now_unix();
        if token.is_expired(now) {
            return cached(cache.as_deref(), &config.agy, now);
        }
        let body = match request(&token.access_token) {
            Ok(body) => body,
            Err(HttpError::Status(401)) => return cached(cache.as_deref(), &config.agy, now),
            // Offline or server trouble: keep showing the last known values (dimmed).
            Err(e) => {
                let snapshot = cached(cache.as_deref(), &config.agy, now);
                return match snapshot.status {
                    FetchStatus::Stale { .. } => UsageSnapshot {
                        status: FetchStatus::Stale { reason: e.reason().to_string() },
                        ..snapshot
                    },
                    _ => UsageSnapshot::error(self.id(), e.reason()),
                };
            }
        };
        let Some((five_hour, week)) = parse_models(&body, &config.agy) else {
            return UsageSnapshot::error(self.id(), "모델 사용량 없음");
        };
        let snapshot = UsageSnapshot {
            service: self.id(),
            five_hour,
            week,
            fetched_at: now,
            status: FetchStatus::Ok,
        };
        if let Some(path) = &cache
            && let Err(e) = save_cache(path, &snapshot)
        {
            tracing::warn!("cannot write the agy cache: {e}");
        }
        snapshot
    }
}

type Windows = (Option<UsageWindow>, Option<UsageWindow>);

struct Token {
    access_token: String,
    expiry: Option<UnixSecs>,
}

impl Token {
    fn is_expired(&self, now: UnixSecs) -> bool {
        self.expiry.is_some_and(|t| t <= now)
    }
}

fn load_token() -> Option<Token> {
    parse_token(&super::credman::read_generic(CREDENTIAL_TARGET)?)
}

fn parse_token(blob: &[u8]) -> Option<Token> {
    #[derive(Deserialize)]
    struct Blob {
        token: Inner,
    }
    #[derive(Deserialize)]
    struct Inner {
        access_token: String,
        expiry: Option<String>,
    }
    let inner = serde_json::from_slice::<Blob>(blob).ok()?.token;
    Some(Token {
        expiry: inner.expiry.as_deref().and_then(parse_rfc3339),
        access_token: inner.access_token,
    })
}

fn request(token: &str) -> Result<String, HttpError> {
    http::post(
        URL,
        &[
            ("Authorization", &format!("Bearer {token}")),
            ("Content-Type", "application/json"),
            ("User-Agent", AGY_USER_AGENT),
        ],
        "{}",
    )
}

/// Returns `(five_hour, week)` of the configured models; `None` when neither is available.
fn parse_models(json: &str, config: &AgyConfig) -> Option<Windows> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Response {
        models: HashMap<String, Model>,
        default_agent_model_id: Option<String>,
        tiered_model_ids: Option<Tiers>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Model {
        quota_info: Option<Quota>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Quota {
        remaining_fraction: Option<f64>,
        reset_time: Option<String>,
    }
    #[derive(Deserialize)]
    struct Tiers {
        pro: Option<Vec<String>>,
    }

    let response: Response = serde_json::from_str(json).ok()?;
    let window = |id: &str| {
        let quota = response.models.get(id)?.quota_info.as_ref()?;
        let Some(reset_time) = &quota.reset_time else {
            // No reset time: the model is not limited.
            return Some(UsageWindow::from_remaining_fraction(1.0, None));
        };
        // The API omits zero values, so a missing fraction means the quota is used up.
        Some(UsageWindow::from_remaining_fraction(
            quota.remaining_fraction.unwrap_or(0.0),
            parse_rfc3339(reset_time),
        ))
    };

    let five_hour_id = Some(config.model.as_str())
        .filter(|m| !m.is_empty())
        .or(response.default_agent_model_id.as_deref());
    let week_id = match config.week_model.as_str() {
        "none" => None,
        "" => response
            .tiered_model_ids
            .as_ref()
            .and_then(|t| t.pro.as_ref()?.first())
            .map(String::as_str),
        id => Some(id),
    };
    let windows = (five_hour_id.and_then(window), week_id.and_then(window));
    (windows.0.is_some() || windows.1.is_some()).then_some(windows)
}

#[derive(Serialize, Deserialize)]
struct CacheDto {
    fetched_at: UnixSecs,
    five_hour: Option<WindowDto>,
    week: Option<WindowDto>,
}

#[derive(Serialize, Deserialize)]
struct WindowDto {
    remaining_pct: f32,
    resets_at: Option<UnixSecs>,
}

impl From<&UsageWindow> for WindowDto {
    fn from(w: &UsageWindow) -> Self {
        Self {
            remaining_pct: w.remaining_pct,
            resets_at: w.resets_at,
        }
    }
}

impl From<WindowDto> for UsageWindow {
    fn from(w: WindowDto) -> Self {
        Self {
            remaining_pct: w.remaining_pct,
            resets_at: w.resets_at,
        }
    }
}

fn cache_path() -> Option<PathBuf> {
    Some(
        dirs::config_dir()?
            .join("usage-meter")
            .join("agy-cache.json"),
    )
}

fn save_cache(path: &Path, snapshot: &UsageSnapshot) -> std::io::Result<()> {
    let dto = CacheDto {
        fetched_at: snapshot.fetched_at,
        five_hour: snapshot.five_hour.as_ref().map(WindowDto::from),
        week: snapshot.week.as_ref().map(WindowDto::from),
    };
    let json = serde_json::to_string(&dto)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Write then rename, so a crash cannot leave a half-written cache.
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, json)?;
    std::fs::rename(&temp, path)
}

/// The last good snapshot, for when agy's token can no longer be used.
fn cached(path: Option<&Path>, config: &AgyConfig, now: UnixSecs) -> UsageSnapshot {
    let dto = path
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| serde_json::from_str::<CacheDto>(&text).ok());
    let Some(dto) = dto else {
        return UsageSnapshot::error(ServiceId::Agy, REFRESH_HINT);
    };
    let restore = |w: WindowDto| UsageWindow::from(w).assume_reset(now);
    UsageSnapshot {
        service: ServiceId::Agy,
        five_hour: dto.five_hour.map(restore),
        week: dto
            .week
            .filter(|_| config.week_model != "none")
            .map(restore),
        fetched_at: dto.fetched_at,
        status: FetchStatus::Stale {
            reason: REFRESH_HINT.into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../tests/fixtures/agy_fetch_available_models.json");

    fn config(model: &str, week_model: &str) -> AgyConfig {
        AgyConfig {
            model: model.into(),
            week_model: week_model.into(),
        }
    }

    #[test]
    fn default_models() {
        let (five_hour, week) = parse_models(FIXTURE, &AgyConfig::default()).unwrap();
        // claude-opus-5-5-low
        let five_hour = five_hour.unwrap();
        assert_eq!(five_hour.remaining_pct, 100.0);
        assert_eq!(five_hour.resets_at, parse_rfc3339("2026-12-10T23:24:19Z"));
        // gemini-3.8-flash-tiered
        let week = week.unwrap();
        assert!((week.remaining_pct - 2.835).abs() < 0.001);
        assert!(week.is_low(10.0));
        assert_eq!(week.resets_at, parse_rfc3339("2026-12-13T15:05:31Z"));
    }

    #[test]
    fn configured_models() {
        let (five_hour, week) = parse_models(
            FIXTURE,
            &config("gemini-3.8-flash-tiered", "tab_flash_lite_preview"),
        )
        .unwrap();
        assert!(five_hour.unwrap().is_low(10.0));
        assert_eq!(
            week,
            Some(UsageWindow {
                remaining_pct: 100.0,
                resets_at: None
            })
        );

        let (_, week) = parse_models(FIXTURE, &config("", "none")).unwrap();
        assert_eq!(week, None);
        assert_eq!(parse_models(FIXTURE, &config("unknown", "none")), None);
    }

    #[test]
    fn missing_and_null_fields() {
        let json = r#"{"models":{
            "low":{"quotaInfo":{"remainingFraction":0.085,"resetTime":"2026-12-10T23:00:00Z"}},
            "empty":{"quotaInfo":{"resetTime":"2026-12-10T23:00:00Z"}},
            "bare":{"quotaInfo":null}},"defaultAgentModelId":"low","tieredModelIds":null}"#;
        let (five_hour, week) = parse_models(json, &AgyConfig::default()).unwrap();
        let five_hour = five_hour.unwrap();
        assert_eq!(five_hour.remaining_pct, 8.5);
        assert!(five_hour.is_low(10.0));
        assert_eq!(week, None);

        let (five_hour, week) = parse_models(json, &config("empty", "bare")).unwrap();
        assert_eq!(five_hour.unwrap().remaining_pct, 0.0);
        assert_eq!(week, None);

        assert_eq!(
            parse_models(r#"{"models":{}}"#, &AgyConfig::default()),
            None
        );
        assert_eq!(parse_models("{}", &AgyConfig::default()), None);
        assert_eq!(parse_models("garbage", &AgyConfig::default()), None);
    }

    #[test]
    fn token_expiry() {
        let token = parse_token(
            br#"{"token":{"access_token":"x","expiry":"1970-01-01T09:01:00.5+09:00"}}"#,
        )
        .unwrap();
        assert!(!token.is_expired(59));
        assert!(token.is_expired(60));
        assert!(parse_token(b"nope").is_none());
        assert!(parse_token(br#"{"token":{}}"#).is_none());
    }

    #[test]
    fn cache_round_trip_assumes_reset() {
        let dir = std::env::temp_dir().join(format!("usage-meter-agy-{}", std::process::id()));
        let path = dir.join("agy-cache.json");
        let snapshot = UsageSnapshot {
            service: ServiceId::Agy,
            five_hour: Some(UsageWindow {
                remaining_pct: 8.5,
                resets_at: Some(100),
            }),
            week: Some(UsageWindow {
                remaining_pct: 40.0,
                resets_at: Some(1000),
            }),
            fetched_at: 50,
            status: FetchStatus::Ok,
        };
        save_cache(&path, &snapshot).unwrap();
        save_cache(&path, &snapshot).unwrap(); // overwriting works

        let before = cached(Some(&path), &AgyConfig::default(), 99);
        let after = cached(Some(&path), &AgyConfig::default(), 100);
        let no_week = cached(Some(&path), &config("", "none"), 99);
        std::fs::write(&path, "garbage").unwrap();
        let corrupt = cached(Some(&path), &AgyConfig::default(), 99);
        std::fs::remove_dir_all(&dir).unwrap();

        let stale = FetchStatus::Stale {
            reason: REFRESH_HINT.into(),
        };
        assert_eq!(
            before,
            UsageSnapshot {
                status: stale.clone(),
                ..snapshot.clone()
            }
        );
        assert_eq!(after.status, stale);
        assert_eq!(
            after.five_hour,
            Some(UsageWindow {
                remaining_pct: 100.0,
                resets_at: None
            })
        );
        assert_eq!(after.week, snapshot.week);
        assert_eq!(no_week.week, None);
        assert!(matches!(corrupt.status, FetchStatus::Error { .. }));
        assert!(matches!(
            cached(None, &AgyConfig::default(), 0).status,
            FetchStatus::Error { .. }
        ));
    }
}
