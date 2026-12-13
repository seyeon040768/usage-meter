//! agy (Antigravity CLI) quota from `agy usage --json`, with an on-disk cache for when agy
//! cannot be run. See claudedocs/data-sources.md.

use super::Provider;
use crate::config::{AgyConfig, Config};
use crate::model::{
    FetchStatus, ServiceId, UnixSecs, UsageSnapshot, UsageWindow, now_unix, parse_rfc3339,
};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(15);
const NO_USAGE: &str = "사용량 정보 없음";
const UNAVAILABLE: &str = "agy 실행 필요";
/// `CREATE_NO_WINDOW`: keeps a console window from flashing up for each refresh.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The two quota groups `agy usage` reports; the config's `group` names one of them.
pub const GROUP_GEMINI: &str = "gemini";
pub const GROUP_CLAUDE_GPT: &str = "claude-gpt";

#[derive(Default)]
pub struct AgyProvider {}

impl Provider for AgyProvider {
    fn id(&self) -> ServiceId {
        ServiceId::Agy
    }

    fn fetch(&self, config: &Config) -> UsageSnapshot {
        let cache = cache_path();
        let now = now_unix();
        match run_usage() {
            Ok(output) => snapshot_from_output(&output, cache.as_deref(), &config.agy, now),
            Err(reason) => fall_back(&reason, cache.as_deref(), &config.agy, now),
        }
    }
}

/// Runs `agy usage --json`. Returns its stdout, or a short reason when agy cannot be asked.
fn run_usage() -> Result<String, String> {
    let mut command = Command::new("agy");
    command
        .args(["usage", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(|_| UNAVAILABLE.to_string())?;
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        return Err(UNAVAILABLE.into());
    };
    // Read on another thread so a full pipe cannot block the wait below.
    let reader = thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        text
    });
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("agy 응답 시간 초과".into());
            }
            Err(_) => return Err(UNAVAILABLE.into()),
        }
    }
    // The exit code is not checked: a failed run prints no usage JSON, which fails to parse.
    reader.join().map_err(|_| UNAVAILABLE.to_string())
}

/// Turns agy's output into a snapshot, falling back to the cache when it is unusable.
fn snapshot_from_output(
    output: &str,
    cache: Option<&Path>,
    config: &AgyConfig,
    now: UnixSecs,
) -> UsageSnapshot {
    let Some(quotas) = parse_usage(output) else {
        return fall_back(NO_USAGE, cache, config, now);
    };
    let (five_hour, week) = quotas.windows(&config.group);
    if five_hour.is_none() && week.is_none() {
        return fall_back(NO_USAGE, cache, config, now);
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

/// The last good values for the configured group, shown dimmed; an error when there are none.
fn fall_back(reason: &str, cache: Option<&Path>, config: &AgyConfig, now: UnixSecs) -> UsageSnapshot {
    match cached(cache, config, now) {
        Some(snapshot) => UsageSnapshot {
            status: FetchStatus::Stale { reason: reason.to_string() },
            ..snapshot
        },
        None => UsageSnapshot::error(ServiceId::Agy, reason),
    }
}

/// Both groups' windows, as agy reported them.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Quotas {
    groups: Vec<GroupDto>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct GroupDto {
    id: String,
    five_hour: Option<WindowDto>,
    week: Option<WindowDto>,
}

impl Quotas {
    /// Returns `(five_hour, week)` of the group named `group`.
    fn windows(&self, group: &str) -> (Option<UsageWindow>, Option<UsageWindow>) {
        self.groups
            .iter()
            .find(|g| g.id == group)
            .map_or((None, None), |g| {
                (
                    g.five_hour.as_ref().map(UsageWindow::from),
                    g.week.as_ref().map(UsageWindow::from),
                )
            })
    }
}

/// Reads the `command.data.groups` of `agy usage --json`. Groups other than Gemini and
/// Claude/GPT are ignored.
fn parse_usage(json: &str) -> Option<Quotas> {
    #[derive(Deserialize)]
    struct Output {
        command: Command,
    }
    #[derive(Deserialize)]
    struct Command {
        data: Data,
    }
    #[derive(Deserialize)]
    struct Data {
        groups: Vec<Group>,
    }
    #[derive(Deserialize)]
    struct Group {
        name: String,
        buckets: Vec<Bucket>,
    }
    #[derive(Deserialize)]
    struct Bucket {
        window: String,
        remaining_fraction: Option<f64>,
        reset_time: Option<String>,
    }

    let output: Output = serde_json::from_str(json).ok()?;
    let groups = output
        .command
        .data
        .groups
        .into_iter()
        .filter_map(|group| {
            let id = group_id(&group.name)?;
            let mut dto = GroupDto { id: id.into(), five_hour: None, week: None };
            for bucket in group.buckets {
                let window = window_of(&bucket.remaining_fraction, &bucket.reset_time);
                match bucket.window.as_str() {
                    "5h" => dto.five_hour = Some(window),
                    "weekly" => dto.week = Some(window),
                    _ => {}
                }
            }
            Some(dto)
        })
        .collect::<Vec<_>>();
    (!groups.is_empty()).then_some(Quotas { groups })
}

fn group_id(name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    if lower.contains("gemini") {
        Some(GROUP_GEMINI)
    } else if lower.contains("claude") || lower.contains("gpt") {
        Some(GROUP_CLAUDE_GPT)
    } else {
        None
    }
}

fn window_of(remaining_fraction: &Option<f64>, reset_time: &Option<String>) -> WindowDto {
    let Some(reset_time) = reset_time else {
        // No reset time: the bucket is not limited.
        return WindowDto::from(&UsageWindow::from_remaining_fraction(1.0, None));
    };
    // The API omits zero values, so a missing fraction means the quota is used up.
    WindowDto::from(&UsageWindow::from_remaining_fraction(
        remaining_fraction.unwrap_or(0.0),
        parse_rfc3339(reset_time),
    ))
}

#[derive(Serialize, Deserialize)]
struct CacheDto {
    fetched_at: UnixSecs,
    quotas: Quotas,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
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

/// The last good windows of the configured group, or `None` when there are none.
fn cached(path: Option<&Path>, config: &AgyConfig, now: UnixSecs) -> Option<UsageSnapshot> {
    let text = std::fs::read_to_string(path?).ok()?;
    let dto: CacheDto = serde_json::from_str(&text).ok()?;
    let (five_hour, week) = dto.quotas.windows(&config.group);
    if five_hour.is_none() && week.is_none() {
        return None;
    }
    Some(UsageSnapshot {
        service: ServiceId::Agy,
        five_hour: five_hour.map(|w| w.assume_reset(now)),
        week: week.map(|w| w.assume_reset(now)),
        fetched_at: dto.fetched_at,
        status: FetchStatus::Stale {
            reason: UNAVAILABLE.into(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../tests/fixtures/agy_usage.json");

    fn config(group: &str) -> AgyConfig {
        AgyConfig { group: group.into() }
    }

    /// A cache file in a fresh temp directory, removed on drop.
    struct TempCache(PathBuf);

    impl TempCache {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("usage-meter-agy-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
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

    #[test]
    fn parses_both_groups_from_fixture() {
        let quotas = parse_usage(FIXTURE).unwrap();
        let (five, week) = quotas.windows(GROUP_GEMINI);
        assert_eq!(five.unwrap().remaining_pct, 100.0);
        assert!((week.unwrap().remaining_pct - 1.2224).abs() < 0.001);
        let (five, week) = quotas.windows(GROUP_CLAUDE_GPT);
        assert_eq!(five.unwrap().remaining_pct, 100.0);
        assert!((week.unwrap().remaining_pct - 5.718).abs() < 0.001);
    }

    #[test]
    fn missing_fraction_counts_as_used_up_and_no_reset_as_unlimited() {
        let json = r#"{"command":{"data":{"groups":[{"name":"Claude and GPT models","buckets":[
            {"window":"5h","reset_time":"2026-12-13T15:00:00Z"},
            {"window":"weekly"}]}]}}}"#;
        let quotas = parse_usage(json).unwrap();
        let (five, week) = quotas.windows(GROUP_CLAUDE_GPT);
        assert_eq!(five.unwrap().remaining_pct, 0.0);
        assert_eq!(week.unwrap().remaining_pct, 100.0);
    }

    #[test]
    fn rejects_unusable_output() {
        assert!(parse_usage("").is_none());
        assert!(parse_usage("Fetching available models...").is_none());
        assert!(parse_usage(r#"{"command":{"data":{"groups":[]}}}"#).is_none());
        let other = r#"{"command":{"data":{"groups":[{"name":"Other","buckets":[]}]}}}"#;
        assert!(parse_usage(other).is_none());
    }

    #[test]
    fn output_becomes_snapshot_and_fills_cache() {
        let cache = TempCache::new("ok");
        let snapshot = snapshot_from_output(FIXTURE, Some(&cache.file()), &config("gemini"), 500);
        assert_eq!(snapshot.status, FetchStatus::Ok);
        assert!(snapshot.week.is_some());
        // Switching the group later uses the cache written here.
        let stale = fall_back("x", Some(&cache.file()), &config("claude-gpt"), 600);
        assert!(matches!(stale.status, FetchStatus::Stale { .. }));
        assert_eq!(stale.fetched_at, 500);
    }

    #[test]
    fn falls_back_to_cache_then_to_error() {
        let cache = TempCache::new("fallback");
        let none = fall_back(UNAVAILABLE, Some(&cache.file()), &config("gemini"), 10);
        assert_eq!(none.status, FetchStatus::Error { reason: UNAVAILABLE.into() });

        snapshot_from_output(FIXTURE, Some(&cache.file()), &config("gemini"), 20);
        let stale = fall_back(UNAVAILABLE, Some(&cache.file()), &config("gemini"), 30);
        assert_eq!(stale.status, FetchStatus::Stale { reason: UNAVAILABLE.into() });
        assert!(stale.five_hour.is_some());
    }

    #[test]
    fn cache_without_a_matching_group_is_not_used() {
        let quotas = parse_usage(FIXTURE).unwrap();
        let mut only_gemini = quotas.clone();
        only_gemini.groups.retain(|g| g.id == GROUP_GEMINI);
        let cache = TempCache::new("group");
        save_cache(&cache.file(), 1, &only_gemini).unwrap();
        let snapshot = fall_back("x", Some(&cache.file()), &config(GROUP_CLAUDE_GPT), 2);
        assert_eq!(snapshot.status, FetchStatus::Error { reason: "x".into() });
    }
}
