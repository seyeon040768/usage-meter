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
const NO_USAGE: &str = "모델 사용량 없음";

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
            return cached(cache.as_deref(), &config.agy, now, None);
        }
        let response = request(&token.access_token);
        snapshot_from_response(response, cache.as_deref(), &config.agy, now)
    }
}

/// Turns the endpoint's answer into a snapshot, falling back to the cache when it is unusable.
fn snapshot_from_response(
    response: Result<String, HttpError>,
    cache: Option<&Path>,
    config: &AgyConfig,
    now: UnixSecs,
) -> UsageSnapshot {
    // Offline, server trouble or an unexpected answer: keep showing the last known values (dimmed).
    let fall_back = |reason: &str, live: Option<&Quotas>| {
        let snapshot = cached(cache, config, now, live);
        match snapshot.status {
            FetchStatus::Stale { .. } => UsageSnapshot {
                status: FetchStatus::Stale {
                    reason: reason.to_string(),
                },
                ..snapshot
            },
            _ => UsageSnapshot::error(ServiceId::Agy, reason),
        }
    };
    let body = match response {
        Ok(body) => body,
        Err(HttpError::Status(401)) => return cached(cache, config, now, None),
        Err(e) => return fall_back(&e.reason(), None),
    };
    let Some(quotas) = parse_quotas(&body) else {
        return fall_back(NO_USAGE, None);
    };
    let (five_hour, week) = quotas.windows(config);
    if five_hour.is_none() && week.is_none() {
        return fall_back(NO_USAGE, Some(&quotas));
    }
    if let Some(path) = cache
        && let Err(e) = save_cache(path, now, &quotas)
    {
        tracing::warn!("cannot write the agy cache: {e}");
    }
    UsageSnapshot {
        service: ServiceId::Agy,
        five_hour,
        week,
        fetched_at: now,
        status: FetchStatus::Ok,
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

/// Every model's quota, so the configured models are looked up by id, live or cached.
#[derive(Serialize, Deserialize)]
struct Quotas {
    default_id: Option<String>,
    pro_id: Option<String>,
    models: HashMap<String, WindowDto>,
}

impl Quotas {
    /// Returns `(five_hour, week)` of the configured models.
    fn windows(&self, config: &AgyConfig) -> Windows {
        let window = |id: &str| self.models.get(id).map(UsageWindow::from);
        let five_hour_id = Some(config.model.as_str())
            .filter(|m| !m.is_empty())
            .or(self.default_id.as_deref());
        let week_id = match config.week_model.as_str() {
            "none" => None,
            "" => self.pro_id.as_deref(),
            id => Some(id),
        };
        (five_hour_id.and_then(window), week_id.and_then(window))
    }
}

fn parse_quotas(json: &str) -> Option<Quotas> {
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
    let window = |quota: Quota| {
        let Some(reset_time) = &quota.reset_time else {
            // No reset time: the model is not limited.
            return UsageWindow::from_remaining_fraction(1.0, None);
        };
        // The API omits zero values, so a missing fraction means the quota is used up.
        UsageWindow::from_remaining_fraction(
            quota.remaining_fraction.unwrap_or(0.0),
            parse_rfc3339(reset_time),
        )
    };
    Some(Quotas {
        default_id: response.default_agent_model_id,
        pro_id: response
            .tiered_model_ids
            .and_then(|t| t.pro?.into_iter().next()),
        models: response
            .models
            .into_iter()
            .filter_map(|(id, model)| Some((id, WindowDto::from(&window(model.quota_info?)))))
            .collect(),
    })
}

#[derive(Serialize, Deserialize)]
struct CacheDto {
    fetched_at: UnixSecs,
    quotas: Quotas,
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

impl From<&WindowDto> for UsageWindow {
    fn from(w: &WindowDto) -> Self {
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

fn save_cache(path: &Path, fetched_at: UnixSecs, quotas: &Quotas) -> std::io::Result<()> {
    #[derive(Serialize)]
    struct Dto<'a> {
        fetched_at: UnixSecs,
        quotas: &'a Quotas,
    }
    let json = serde_json::to_string(&Dto { fetched_at, quotas })?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Write then rename, so a crash cannot leave a half-written cache.
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, json)?;
    std::fs::rename(&temp, path)
}

/// The last good snapshot, for when agy cannot be asked or its answer is unusable.
/// `live` is such an answer: its default model ids are newer than the cached ones.
fn cached(
    path: Option<&Path>,
    config: &AgyConfig,
    now: UnixSecs,
    live: Option<&Quotas>,
) -> UsageSnapshot {
    let dto = path
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| serde_json::from_str::<CacheDto>(&text).ok());
    let Some(mut dto) = dto else {
        return UsageSnapshot::error(ServiceId::Agy, REFRESH_HINT);
    };
    if let Some(live) = live {
        if live.default_id.is_some() {
            dto.quotas.default_id.clone_from(&live.default_id);
        }
        if live.pro_id.is_some() {
            dto.quotas.pro_id.clone_from(&live.pro_id);
        }
    }
    let (five_hour, week) = dto.quotas.windows(config);
    UsageSnapshot {
        service: ServiceId::Agy,
        five_hour: five_hour.map(|w| w.assume_reset(now)),
        week: week.map(|w| w.assume_reset(now)),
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

    fn parse_models(json: &str, config: &AgyConfig) -> Option<Windows> {
        let windows = parse_quotas(json)?.windows(config);
        (windows.0.is_some() || windows.1.is_some()).then_some(windows)
    }

    /// A cache directory removed on drop.
    struct TempCache(PathBuf);

    impl TempCache {
        fn new(name: &str) -> Self {
            let dir = format!("usage-meter-agy-{name}-{}", std::process::id());
            Self(std::env::temp_dir().join(dir))
        }

        fn file(&self) -> PathBuf {
            self.0.join("agy-cache.json")
        }
    }

    impl Drop for TempCache {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Models "a" (10%) and "b" (20%) are the defaults, "c" (30%) is not.
    const THREE_MODELS: &str = r#"{"models":{
        "a":{"quotaInfo":{"remainingFraction":0.1,"resetTime":"2026-12-10T23:00:00Z"}},
        "b":{"quotaInfo":{"remainingFraction":0.2,"resetTime":"2026-12-10T23:00:00Z"}},
        "c":{"quotaInfo":{"remainingFraction":0.3,"resetTime":"2026-12-10T23:00:00Z"}}},
        "defaultAgentModelId":"a","tieredModelIds":{"pro":["b"]}}"#;

    fn percents(s: &UsageSnapshot) -> (Option<f32>, Option<f32>) {
        let pct = |w: &Option<UsageWindow>| w.as_ref().map(|w| w.remaining_pct.round());
        (pct(&s.five_hour), pct(&s.week))
    }

    fn stale(reason: &str) -> FetchStatus {
        FetchStatus::Stale {
            reason: reason.into(),
        }
    }

    #[test]
    fn cache_follows_the_configured_model_ids() {
        let cache = TempCache::new("ids");
        let path = cache.file();
        let live =
            snapshot_from_response(Ok(THREE_MODELS.into()), Some(&path), &config("", "none"), 0);
        assert_eq!(percents(&live), (Some(10.0), None));

        let read = |model, week| percents(&cached(Some(&path), &config(model, week), 0, None));
        assert_eq!(read("", ""), (Some(10.0), Some(20.0)));
        assert_eq!(read("c", "a"), (Some(30.0), Some(10.0)));
        assert_eq!(read("gone", "none"), (None, None));
        assert_eq!(read("", "gone"), (Some(10.0), None));
    }

    #[test]
    fn cache_without_model_ids_is_ignored() {
        let cache = TempCache::new("old-format");
        std::fs::create_dir_all(&cache.0).unwrap();
        let old =
            r#"{"fetched_at":1,"five_hour":{"remaining_pct":5.0,"resets_at":null},"week":null}"#;
        std::fs::write(cache.file(), old).unwrap();
        let snapshot = cached(Some(&cache.file()), &AgyConfig::default(), 0, None);
        assert_eq!(
            snapshot,
            UsageSnapshot {
                fetched_at: snapshot.fetched_at,
                ..UsageSnapshot::error(ServiceId::Agy, REFRESH_HINT)
            }
        );
    }

    #[test]
    fn unusable_responses_fall_back_to_the_cache() {
        let cache = TempCache::new("fallback");
        let path = cache.file();
        let default = AgyConfig::default();
        let ask = |response: Result<&str, HttpError>, config: &AgyConfig| {
            snapshot_from_response(response.map(String::from), Some(&path), config, 5)
        };

        let without_cache = ask(Ok("{}"), &default);
        assert_eq!(
            without_cache.status,
            FetchStatus::Error {
                reason: NO_USAGE.into()
            }
        );

        ask(Ok(THREE_MODELS), &default);
        for body in ["{}", "garbage", r#"{"models":{}}"#] {
            let snapshot = ask(Ok(body), &default);
            assert_eq!(snapshot.status, stale(NO_USAGE), "{body}");
            assert_eq!(percents(&snapshot), (Some(10.0), Some(20.0)), "{body}");
        }
        let offline = ask(Err(HttpError::Status(500)), &default);
        assert_eq!(offline.status, stale(&HttpError::Status(500).reason()));
        assert_eq!(percents(&offline), (Some(10.0), Some(20.0)));

        // A configured model nobody knows gets no other model's numbers.
        let unknown = ask(Ok(THREE_MODELS), &config("gone", "none"));
        assert_eq!(unknown.status, stale(NO_USAGE));
        assert_eq!(percents(&unknown), (None, None));

        // Nor does a new server default that has no quota yet.
        let moved = r#"{"models":{},"defaultAgentModelId":"new","tieredModelIds":{"pro":["c"]}}"#;
        assert_eq!(percents(&ask(Ok(moved), &default)), (None, Some(30.0)));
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
        let cache = TempCache::new("round-trip");
        let path = cache.file();
        let window = |remaining_pct, resets_at| WindowDto {
            remaining_pct,
            resets_at: Some(resets_at),
        };
        let quotas = Quotas {
            default_id: Some("a".into()),
            pro_id: Some("b".into()),
            models: HashMap::from([
                ("a".into(), window(8.5, 100)),
                ("b".into(), window(40.0, 1000)),
            ]),
        };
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
        save_cache(&path, 50, &quotas).unwrap();
        save_cache(&path, 50, &quotas).unwrap(); // overwriting works

        let before = cached(Some(&path), &AgyConfig::default(), 99, None);
        let after = cached(Some(&path), &AgyConfig::default(), 100, None);
        let no_week = cached(Some(&path), &config("", "none"), 99, None);
        std::fs::write(&path, "garbage").unwrap();
        let corrupt = cached(Some(&path), &AgyConfig::default(), 99, None);

        let stale = stale(REFRESH_HINT);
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
            cached(None, &AgyConfig::default(), 0, None).status,
            FetchStatus::Error { .. }
        ));
    }
}
