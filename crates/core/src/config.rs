//! User configuration: `%APPDATA%\usage-meter\config.toml`.
//!
//! CONTRACT (owned by orchestrator): the types below are shared by every module.
//! Implementation of loading / default file / watching is filled in by the `docs` agent.

use crate::model::ServiceId;
use anyhow::Context;
use notify::Watcher;
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Seconds between usage fetches, per service.
    pub refresh: RefreshConfig,
    /// Remaining % below which a bar and its number turn red.
    pub warn_threshold: f32,
    /// Services to show, left to right. Omit one to hide it.
    pub services: Vec<ServiceId>,
    pub appearance: Appearance,
    pub placement: Placement,
    pub agy: AgyConfig,
    /// Start with Windows (HKCU Run key).
    pub autostart: bool,
    pub analytics: AnalyticsConfig,
}

/// Currency for the estimated costs of the usage analysis tab and its exports.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AnalyticsConfig {
    /// ISO 4217 code such as "USD", "KRW" or "EUR". Anything else falls back to "USD".
    pub currency: String,
    /// Units of `currency` per US dollar. Typed in by hand; no rate is fetched.
    pub usd_rate: f64,
}

impl Default for AnalyticsConfig {
    fn default() -> Self {
        Self {
            currency: "USD".into(),
            usd_rate: 1.0,
        }
    }
}

impl AnalyticsConfig {
    /// Keeps a 3-letter uppercase code and a positive finite rate; repairs anything else.
    fn sanitized(mut self) -> Self {
        let defaults = AnalyticsConfig::default();
        let code_ok =
            self.currency.len() == 3 && self.currency.bytes().all(|b| b.is_ascii_uppercase());
        if !code_ok {
            self.currency = defaults.currency;
        }
        if !(self.usd_rate.is_finite() && self.usd_rate > 0.0) {
            self.usd_rate = defaults.usd_rate;
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    /// "auto" follows the Windows taskbar theme; "light" or "dark" forces one.
    pub theme: ThemeMode,
    /// Bar colors per service, "#RRGGBB".
    pub claude_color: String,
    pub codex_color: String,
    pub agy_color: String,
    /// Color used below `warn_threshold`.
    pub warn_color: String,
    /// Extra UI scale on top of Windows DPI scaling (0.75..=1.5).
    pub scale: f32,
    /// Show "5h" / "1w" labels next to the bars.
    pub show_window_labels: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Auto,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Placement {
    /// Logical px between the widget's right edge and the tray (notification) area.
    pub offset_x: i32,
    /// Hide while a fullscreen app is in the foreground.
    pub hide_on_fullscreen: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgyConfig {
    /// Quota group whose 5h and weekly windows fill the bars: "claude-gpt" or "gemini".
    pub group: String,
}

impl Default for AgyConfig {
    fn default() -> Self {
        Self { group: "gemini".into() }
    }
}

impl AgyConfig {
    /// Keeps a known group; anything else falls back to the default.
    fn sanitized(mut self) -> Self {
        if !matches!(self.group.as_str(), "claude-gpt" | "gemini") {
            self.group = AgyConfig::default().group;
        }
        self
    }
}

/// Seconds between fetches of each service. 180 s for all: the Claude usage endpoint
/// rate-limits polling every minute, and `agy usage` takes about 5 s to run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RefreshConfig {
    pub claude: u64,
    pub codex: u64,
    pub agy: u64,
}

impl Default for RefreshConfig {
    fn default() -> Self {
        Self { claude: 180, codex: 180, agy: 180 }
    }
}

impl RefreshConfig {
    /// The interval for one service.
    pub fn secs(&self, service: ServiceId) -> u64 {
        match service {
            ServiceId::Claude => self.claude,
            ServiceId::Codex => self.codex,
            ServiceId::Agy => self.agy,
        }
    }

    /// Raises every interval to the minimum.
    fn sanitized(mut self) -> Self {
        self.claude = self.claude.max(MIN_REFRESH_SECS);
        self.codex = self.codex.max(MIN_REFRESH_SECS);
        self.agy = self.agy.max(MIN_REFRESH_SECS);
        self
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            refresh: RefreshConfig::default(),
            warn_threshold: 10.0,
            services: ServiceId::ALL.to_vec(),
            appearance: Appearance::default(),
            placement: Placement::default(),
            agy: AgyConfig::default(),
            autostart: false,
            analytics: AnalyticsConfig::default(),
        }
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Auto,
            claude_color: "#D97757".into(),
            codex_color: "#10A37F".into(),
            agy_color: "#4285F4".into(),
            warn_color: "#E5484D".into(),
            scale: 1.0,
            show_window_labels: true,
        }
    }
}

impl Default for Placement {
    fn default() -> Self {
        Self { offset_x: 8, hide_on_fullscreen: true }
    }
}


impl Appearance {
    pub fn color_for(&self, service: ServiceId) -> &str {
        match service {
            ServiceId::Claude => &self.claude_color,
            ServiceId::Codex => &self.codex_color,
            ServiceId::Agy => &self.agy_color,
        }
    }
}

/// Parses "#RRGGBB" (or "RRGGBB") into 0xRRGGBB.
pub fn parse_hex_color(s: &str) -> Option<u32> {
    let s = s.trim().trim_start_matches('#');
    (s.len() == 6).then(|| u32::from_str_radix(s, 16).ok()).flatten()
}

const MIN_REFRESH_SECS: u64 = 30;
const DEBOUNCE: Duration = Duration::from_millis(300);

/// Default file written on first run. Must parse back to exactly `Config::default()` (unit-tested).
/// Renders `config` as the commented config file (Korean comment above every key).
/// `render(&Config::default())` is the file written on first start.
pub fn render(config: &Config) -> String {
    let q = |s: &str| toml::Value::String(s.to_string()).to_string();
    let services = config
        .services
        .iter()
        .map(|s| q(match s {
            ServiceId::Claude => "claude",
            ServiceId::Codex => "codex",
            ServiceId::Agy => "agy",
        }))
        .collect::<Vec<_>>()
        .join(", ");
    let services = format!("[{services}]");
    let theme = match config.appearance.theme {
        ThemeMode::Auto => "auto",
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
    };
    let a = &config.appearance;
    format!(
        r##"# usage-meter 설정 파일
# 이 파일을 저장하면 실행 중인 위젯에 바로 반영됩니다.
# 허용 범위를 벗어난 값은 가장 가까운 허용 값으로 보정됩니다.

# 남은 사용량(%)이 이 값보다 작아지면 막대와 숫자를 경고 색으로 표시합니다. 0~100. 기본 10.
warn_threshold = {warn_threshold}

# 표시할 서비스를 왼쪽에서 오른쪽 순서로 적습니다. 숨기려면 목록에서 뺍니다.
# 사용 가능한 값: "claude", "codex", "agy". 같은 서비스가 여러 번 있으면 첫 번째만 사용합니다.
services = {services}

# Windows 시작 시 자동 실행 여부(true/false). 트레이 메뉴의 "Windows 시작 시 실행"과 같은 설정입니다.
autostart = {autostart}

[appearance]
# 테마. "auto"는 작업표시줄 색을 따르고, "light" 또는 "dark"는 고정합니다.
theme = {theme}

# Claude 막대 색. "#RRGGBB" 형식입니다.
claude_color = {claude_color}

# Codex 막대 색. "#RRGGBB" 형식입니다.
codex_color = {codex_color}

# agy 막대 색. "#RRGGBB" 형식입니다.
agy_color = {agy_color}

# 경고 색. warn_threshold보다 남은 양이 적을 때 쓰입니다. "#RRGGBB" 형식입니다.
warn_color = {warn_color}

# 위젯 크기 추가 배율. Windows 배율 위에 곱해집니다. 0.75~1.5. 기본 1.0.
scale = {scale}

# 막대 옆에 "5h", "1w" 라벨을 표시할지 여부(true/false).
show_window_labels = {show_window_labels}

[placement]
# 위젯 오른쪽 가장자리와 시스템 트레이 영역 사이 간격(논리 픽셀). 기본 8.
offset_x = {offset_x}

# 전체 화면 앱이 앞에 있을 때 위젯을 숨길지 여부(true/false).
hide_on_fullscreen = {hide_on_fullscreen}

[refresh]
# 서비스별 사용량 갱신 간격(초). 최소 30.
# 기본 180초. Claude 사용량 API는 1분마다 물으면 요청 제한(429)에 걸리고,
# agy는 `agy usage`를 실행해 값을 얻느라 약 5초 걸립니다.
claude = {refresh_claude}
codex = {refresh_codex}
agy = {refresh_agy}

[agy]
# 막대에 쓸 agy 사용량 그룹. "claude-gpt"(Claude·GPT 모델) 또는 "gemini"(Gemini 모델).
# 위쪽 "5h" 막대와 아래쪽 "1w" 막대가 이 그룹의 5시간 한도와 주간 한도를 보여 줍니다.
group = {group}

[analytics]
# 사용량 분석 탭과 내보내기에서 추정 비용을 표시할 통화 코드(ISO 4217, 예: "USD", "KRW", "EUR"). 기본 "USD".
currency = {analytics_currency}

# 1달러당 해당 통화 금액. 환율은 자동으로 가져오지 않으니 직접 입력합니다. 기본 1.0.
usd_rate = {analytics_rate}
"##,
        refresh_claude = config.refresh.claude,
        refresh_codex = config.refresh.codex,
        refresh_agy = config.refresh.agy,
        warn_threshold = float(config.warn_threshold),
        autostart = config.autostart,
        theme = q(theme),
        claude_color = q(&a.claude_color),
        codex_color = q(&a.codex_color),
        agy_color = q(&a.agy_color),
        warn_color = q(&a.warn_color),
        scale = float(a.scale),
        show_window_labels = a.show_window_labels,
        offset_x = config.placement.offset_x,
        hide_on_fullscreen = config.placement.hide_on_fullscreen,
        group = q(&config.agy.group),
        analytics_currency = q(&config.analytics.currency),
        analytics_rate = float64(config.analytics.usd_rate),
    )
}

/// TOML float literal that always has a decimal point (`10.0`, `9.5`).
fn float(v: f32) -> String {
    let s = format!("{v}");
    if s.contains(['.', 'e', 'E']) || !v.is_finite() { s } else { format!("{s}.0") }
}

/// `float` for an `f64` value, so that rates keep their full precision.
fn float64(v: f64) -> String {
    let s = format!("{v}");
    if s.contains(['.', 'e', 'E']) || !v.is_finite() { s } else { format!("{s}.0") }
}

/// Writes `config` (sanitized) to the config file atomically, in the commented format.
/// The running widget picks it up through its file watcher.
pub fn save(config: &Config) -> anyhow::Result<()> {
    save_at(&path(), config)
}

fn save_at(file: &Path, config: &Config) -> anyhow::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("toml.tmp");
    std::fs::write(&tmp, render(&config.clone().sanitized()))?;
    std::fs::rename(&tmp, file)?;
    Ok(())
}


impl Config {
    /// Clamps out-of-range values and repairs invalid ones so every consumer gets a usable config:
    /// Every refresh interval `>= 30`, `warn_threshold` in 0..=100, duplicate services removed (first wins).
    pub fn sanitized(mut self) -> Self {
        self.refresh = self.refresh.sanitized();
        self.warn_threshold = if self.warn_threshold.is_finite() {
            self.warn_threshold.clamp(0.0, 100.0)
        } else {
            Config::default().warn_threshold
        };
        self.services = dedup_services(self.services);
        self.appearance = self.appearance.sanitized();
        self.analytics = self.analytics.sanitized();
        self.agy = self.agy.sanitized();
        self
    }
}

impl Appearance {
    /// Clamps `scale` to 0.75..=1.5 and replaces invalid hex colors with their defaults.
    fn sanitized(mut self) -> Self {
        let defaults = Appearance::default();
        self.scale = if self.scale.is_finite() {
            self.scale.clamp(0.75, 1.5)
        } else {
            defaults.scale
        };
        self.claude_color = color_or(self.claude_color, &defaults.claude_color);
        self.codex_color = color_or(self.codex_color, &defaults.codex_color);
        self.agy_color = color_or(self.agy_color, &defaults.agy_color);
        self.warn_color = color_or(self.warn_color, &defaults.warn_color);
        self
    }
}

fn color_or(value: String, fallback: &str) -> String {
    if parse_hex_color(&value).is_some() { value } else { fallback.to_owned() }
}

fn dedup_services(services: Vec<ServiceId>) -> Vec<ServiceId> {
    let mut unique = Vec::with_capacity(services.len());
    for service in services {
        if !unique.contains(&service) {
            unique.push(service);
        }
    }
    unique
}

/// `%APPDATA%\usage-meter\config.toml`.
pub fn path() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("usage-meter").join("config.toml")
}

/// Loads the config, writing a commented default file first if none exists.
/// Parse errors are logged and the defaults are returned. Always sanitized.
pub fn load_or_create() -> Config {
    load_or_create_at(&path())
}

fn load_or_create_at(file: &Path) -> Config {
    if !file.exists() {
        match write_default(file) {
            Ok(()) => tracing::info!("created default config at {}", file.display()),
            Err(e) => tracing::warn!("cannot create default config {}: {e:#}", file.display()),
        }
        return Config::default();
    }
    match read_config(file) {
        Ok(config) => config,
        Err(e) => {
            tracing::warn!("config {} is invalid, using defaults: {e:#}", file.display());
            Config::default()
        }
    }
}

fn write_default(file: &Path) -> anyhow::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, render(&Config::default()))?;
    Ok(())
}

fn read_config(file: &Path) -> anyhow::Result<Config> {
    let text = std::fs::read_to_string(file)?;
    Ok(toml::from_str::<Config>(&text)?.sanitized())
}

/// Parses a file seen by the watcher. Empty text (a save in progress) is rejected, and a file
/// without an `autostart` key keeps `previous_autostart`, so a truncated write can never
/// silently remove the Run key.
fn parse_reload(text: &str, previous_autostart: bool) -> anyhow::Result<Config> {
    anyhow::ensure!(!text.trim().is_empty(), "config file is empty");
    let table: toml::Table = toml::from_str(text)?;
    let has_autostart = table.contains_key("autostart");
    let mut config = toml::from_str::<Config>(text)?.sanitized();
    if !has_autostart {
        config.autostart = previous_autostart;
    }
    Ok(config)
}

/// Writes `autostart = <on>` into the config file (replacing the existing line, keeping
/// comments), creating the default file first if needed. Used by the tray toggle so the
/// file stays the single source of truth.
pub fn set_autostart(on: bool) -> anyhow::Result<()> {
    let file = path();
    if !file.exists() {
        write_default(&file)?;
    }
    let text = std::fs::read_to_string(&file)?;
    let tmp = file.with_extension("toml.tmp");
    std::fs::write(&tmp, with_autostart(&text, on))?;
    std::fs::rename(&tmp, &file)?;
    Ok(())
}

/// Replaces the top-level `autostart = ...` line, or adds one before the first table header.
fn with_autostart(text: &str, on: bool) -> String {
    let line = format!("autostart = {on}");
    let mut out = Vec::new();
    let mut done = false;
    let mut in_table = false;
    for l in text.lines() {
        let t = l.trim_start();
        if t.starts_with('[') {
            if !done {
                out.push(line.clone());
                out.push(String::new());
                done = true;
            }
            in_table = true;
        }
        if !in_table && !done && t.starts_with("autostart") && t[9..].trim_start().starts_with('=') {
            out.push(line.clone());
            done = true;
            continue;
        }
        out.push(l.to_string());
    }
    if !done {
        out.push(line);
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

/// Watches the config file and sends the freshly loaded, sanitized config on every change
/// (debounced ~300 ms). Keep the returned watcher alive.
pub fn watch(tx: mpsc::Sender<Config>) -> anyhow::Result<notify::RecommendedWatcher> {
    watch_file(path(), tx)
}

/// Watches the directory containing `file` (editors often replace files atomically, which
/// a watch on the file itself would miss) and reloads `file` when it changes.
fn watch_file(file: PathBuf, tx: mpsc::Sender<Config>) -> anyhow::Result<notify::RecommendedWatcher> {
    let dir = file.parent().context("config path has no parent directory")?.to_path_buf();
    let name = file.file_name().context("config path has no file name")?.to_os_string();
    std::fs::create_dir_all(&dir)?;

    let (changed_tx, changed_rx) = mpsc::channel::<()>();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| match res {
        Ok(event) if is_content_change(&event, &name) => {
            let _ = changed_tx.send(());
        }
        Ok(_) => {}
        Err(e) => tracing::warn!("config watch error: {e}"),
    })?;
    watcher.watch(&dir, notify::RecursiveMode::NonRecursive)?;

    let mut last_autostart = read_config(&file).map(|c| c.autostart).unwrap_or_default();
    std::thread::Builder::new().name("config-watch".into()).spawn(move || {
        debounce(&changed_rx, DEBOUNCE, || match std::fs::read_to_string(&file)
            .map_err(anyhow::Error::from)
            .and_then(|text| parse_reload(&text, last_autostart))
        {
            Ok(config) => {
                tracing::info!("config changed on disk");
                last_autostart = config.autostart;
                let _ = tx.send(config);
            }
            // Keep the last good settings while the user is mid-edit with a broken file.
            Err(e) => tracing::warn!("config reload skipped, keeping current settings: {e:#}"),
        });
    })?;
    Ok(watcher)
}

fn is_content_change(event: &notify::Event, name: &OsStr) -> bool {
    !matches!(event.kind, notify::EventKind::Access(_))
        && event.paths.iter().any(|p| p.file_name() == Some(name))
}

/// Calls `on_settled` once per burst of events: after the first event, waits until `quiet`
/// passes with no further event. Returns when the sender side is dropped.
fn debounce(events: &mpsc::Receiver<()>, quiet: Duration, mut on_settled: impl FnMut()) {
    while events.recv().is_ok() {
        loop {
            match events.recv_timeout(quiet) {
                Ok(()) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    on_settled();
                    return;
                }
            }
        }
        on_settled();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Removes its directory when dropped, so tests leave no files behind.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("usage-meter-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }

        fn file(&self) -> PathBuf {
            self.0.join("config.toml")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn sanitize_clamps_refresh_and_threshold() {
        let refresh = RefreshConfig { claude: 5, codex: 5, agy: 5 };
        let cfg = Config { refresh, warn_threshold: 250.0, ..Config::default() }.sanitized();
        assert_eq!(cfg.refresh, RefreshConfig { claude: 30, codex: 30, agy: 30 });
        assert_eq!(cfg.warn_threshold, 100.0);

        let cfg = Config { warn_threshold: -3.0, ..Config::default() }.sanitized();
        assert_eq!(cfg.warn_threshold, 0.0);

        let cfg = Config { warn_threshold: f32::NAN, ..Config::default() }.sanitized();
        assert_eq!(cfg.warn_threshold, Config::default().warn_threshold);

        let refresh = RefreshConfig { claude: 90, ..RefreshConfig::default() };
        let cfg = Config { refresh, ..Config::default() }.sanitized();
        assert_eq!(cfg.refresh.claude, 90);
        assert_eq!(cfg.refresh.agy, 180);
    }

    #[test]
    fn refresh_defaults_are_180_and_per_service() {
        let refresh = RefreshConfig::default();
        assert_eq!(refresh.secs(ServiceId::Claude), 180);
        assert_eq!(refresh.secs(ServiceId::Codex), 180);
        assert_eq!(refresh.secs(ServiceId::Agy), 180);
    }

    #[test]
    fn sanitize_clamps_scale() {
        let with_scale = |scale: f32| {
            Config { appearance: Appearance { scale, ..Appearance::default() }, ..Config::default() }
                .sanitized()
                .appearance
                .scale
        };
        assert_eq!(with_scale(0.1), 0.75);
        assert_eq!(with_scale(9.0), 1.5);
        assert_eq!(with_scale(f32::INFINITY), 1.0);
        assert_eq!(with_scale(1.2), 1.2);
    }

    #[test]
    fn sanitize_removes_duplicate_services_keeping_first() {
        let cfg = Config {
            services: vec![ServiceId::Codex, ServiceId::Claude, ServiceId::Codex, ServiceId::Agy, ServiceId::Claude],
            ..Config::default()
        }
        .sanitized();
        assert_eq!(cfg.services, vec![ServiceId::Codex, ServiceId::Claude, ServiceId::Agy]);
    }

    #[test]
    fn sanitize_replaces_invalid_colors_with_defaults() {
        let appearance = Appearance {
            claude_color: "not-a-color".into(),
            codex_color: "#12345".into(),
            agy_color: "#GGGGGG".into(),
            warn_color: "".into(),
            ..Appearance::default()
        };
        let cfg = Config { appearance, ..Config::default() }.sanitized();
        assert_eq!(cfg.appearance, Appearance::default());
    }

    #[test]
    fn sanitize_keeps_valid_colors() {
        let appearance = Appearance {
            claude_color: "#00FF00".into(),
            codex_color: "123456".into(),
            ..Appearance::default()
        };
        let cfg = Config { appearance: appearance.clone(), ..Config::default() }.sanitized();
        assert_eq!(cfg.appearance, appearance);
    }

    #[test]
    fn sanitize_repairs_analytics_currency_and_rate() {
        let bad = AnalyticsConfig {
            currency: "krw".into(),
            usd_rate: -2.0,
        };
        let cfg = Config { analytics: bad, ..Config::default() }.sanitized();
        assert_eq!(cfg.analytics, AnalyticsConfig::default());

        let good = AnalyticsConfig {
            currency: "KRW".into(),
            usd_rate: 1380.5,
        };
        let cfg = Config { analytics: good.clone(), ..Config::default() }.sanitized();
        assert_eq!(cfg.analytics, good);
    }

    #[test]
    fn analytics_section_round_trips_through_render() {
        let config = Config {
            analytics: AnalyticsConfig {
                currency: "KRW".into(),
                usd_rate: 1380.5,
            },
            ..Config::default()
        };
        let parsed: Config = toml::from_str(&render(&config)).unwrap();
        assert_eq!(parsed.analytics, config.analytics);
    }

    #[test]
    fn path_is_usage_meter_config_toml() {
        let p = path();
        assert!(p.ends_with(Path::new("usage-meter").join("config.toml")), "{}", p.display());
    }

    #[test]
    fn default_file_parses_back_to_default_config() {
        let parsed: Config = toml::from_str(&render(&Config::default())).expect("default file must parse");
        assert_eq!(parsed, Config::default());
    }

    #[test]
    fn load_or_create_writes_default_file_when_missing() {
        let tmp = TempDir::new("create");
        let file = tmp.0.join("nested").join("config.toml");
        assert_eq!(load_or_create_at(&file), Config::default());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), render(&Config::default()));
    }

    #[test]
    fn load_or_create_reads_and_sanitizes_existing_file() {
        let tmp = TempDir::new("existing");
        let file = tmp.file();
        std::fs::write(&file, "[refresh]\nclaude = 1\n[appearance]\nscale = 3.0\n").unwrap();
        let cfg = load_or_create_at(&file);
        assert_eq!(cfg.refresh.claude, 30);
        assert_eq!(cfg.refresh.agy, 180, "unset services keep their default");
        assert_eq!(cfg.appearance.scale, 1.5);
        assert_eq!(cfg.services, Config::default().services);
        assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 4, "file must not be rewritten");
    }

    #[test]
    fn load_or_create_falls_back_to_defaults_on_parse_error_without_overwriting() {
        let tmp = TempDir::new("broken");
        let file = tmp.file();
        let broken = "[refresh]\nclaude = \"soon\"\n";
        std::fs::write(&file, broken).unwrap();
        assert_eq!(load_or_create_at(&file), Config::default());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), broken);
    }

    #[test]
    fn debounce_coalesces_bursts_into_one_call_per_burst() {
        let (tx, rx) = mpsc::channel::<()>();
        let producer = std::thread::spawn(move || {
            for _ in 0..3 {
                tx.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(Duration::from_millis(400));
            tx.send(()).unwrap();
        });
        let mut calls = 0;
        debounce(&rx, Duration::from_millis(150), || calls += 1);
        producer.join().unwrap();
        assert_eq!(calls, 2);
    }

    #[test]
    fn watch_sends_reloaded_config_after_file_change() {
        let tmp = TempDir::new("watch");
        let file = tmp.file();
        std::fs::write(&file, render(&Config::default())).unwrap();
        let (tx, rx) = mpsc::channel::<Config>();
        let watcher = watch_file(file.clone(), tx).expect("start watcher");

        std::fs::write(&file, "[refresh]\nclaude = 90\n").unwrap();
        let cfg = rx.recv_timeout(Duration::from_secs(10)).expect("reloaded config");
        assert_eq!(cfg.refresh.claude, 90);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "[refresh]\nclaude = 90\n", "watcher must not re-create the file");

        drop(watcher);
    }

    #[test]
    fn reload_rejects_empty_and_keeps_autostart_when_key_missing() {
        assert!(parse_reload("  \n", true).is_err());
        assert!(parse_reload("[refresh]\nclaude = 60\n", true).unwrap().autostart);
        assert!(!parse_reload("autostart = false\n", true).unwrap().autostart);
        assert!(parse_reload("autostart = true\n", false).unwrap().autostart);
    }

    #[test]
    fn with_autostart_replaces_top_level_line_only() {
        let text = "# c\nautostart = false\n\n[appearance]\nscale = 1.0\n";
        assert_eq!(with_autostart(text, true), "# c\nautostart = true\n\n[appearance]\nscale = 1.0\n");
        let no_key = "[refresh]\nclaude = 60\n[agy]\ngroup = \"gemini\"\n";
        let out = with_autostart(no_key, true);
        assert!(toml::from_str::<Config>(&out).unwrap().autostart);
        assert!(toml::from_str::<Config>(&with_autostart(&render(&Config::default()), true)).unwrap().autostart);
        assert_eq!(with_autostart("", false), "autostart = false\n");
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn render_round_trips_custom_values() {
        let mut c = Config::default();
        c.refresh = RefreshConfig { claude: 120, codex: 45, agy: 300 };
        c.warn_threshold = 12.5;
        c.services = vec![ServiceId::Agy, ServiceId::Claude];
        c.autostart = true;
        c.appearance.theme = ThemeMode::Dark;
        c.appearance.claude_color = "#112233".into();
        c.appearance.scale = 1.25;
        c.appearance.show_window_labels = false;
        c.placement.offset_x = -4;
        c.placement.hide_on_fullscreen = false;
        c.agy.group = "gemini".into();
        let text = render(&c);
        assert!(text.contains("[refresh]"));
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), c);
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn save_writes_sanitized_commented_file() {
        let dir = std::env::temp_dir().join(format!("usage-meter-save-{}", std::process::id()));
        let file = dir.join("config.toml");
        let mut c = Config::default();
        c.refresh.agy = 5; // below minimum
        save_at(&file, &c).unwrap();
        let back = read_config(&file).unwrap();
        assert_eq!(back.refresh.agy, 30);
        assert!(std::fs::read_to_string(&file).unwrap().starts_with("# usage-meter 설정 파일"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
