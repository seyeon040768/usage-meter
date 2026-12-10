//! User configuration: `%APPDATA%\usage-meter\config.toml`.
//!
//! CONTRACT (owned by orchestrator): the types below are shared by every module.
//! Implementation of loading / default file / watching is filled in by the `docs` agent.

use crate::model::ServiceId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Seconds between usage fetches (min 30).
    pub refresh_secs: u64,
    /// Remaining % below which a bar and its number turn red.
    pub warn_threshold: f32,
    /// Services to show, left to right. Omit one to hide it.
    pub services: Vec<ServiceId>,
    pub appearance: Appearance,
    pub placement: Placement,
    pub agy: AgyConfig,
    /// Start with Windows (HKCU Run key).
    pub autostart: bool,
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
    /// Model whose quota fills the top ("5h") bar. Empty = server's default agent model.
    pub model: String,
    /// Model whose quota fills the bottom ("1w") bar. Empty = tiered "pro" model; "none" = show '—'.
    pub week_model: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            refresh_secs: 60,
            warn_threshold: 10.0,
            services: ServiceId::ALL.to_vec(),
            appearance: Appearance::default(),
            placement: Placement::default(),
            agy: AgyConfig::default(),
            autostart: false,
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

impl Default for AgyConfig {
    fn default() -> Self {
        Self { model: String::new(), week_model: String::new() }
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

impl Config {
    /// Clamps out-of-range values (refresh_secs >= 30, scale 0.75..=1.5, threshold 0..=100,
    /// drops duplicate services). STUB — implemented by the `docs` agent.
    pub fn sanitized(self) -> Self {
        self
    }
}

/// `%APPDATA%\usage-meter\config.toml`. STUB — implemented by the `docs` agent.
pub fn path() -> std::path::PathBuf {
    dirs::config_dir().unwrap_or_default().join("usage-meter").join("config.toml")
}

/// Loads the config, writing a commented default file first if none exists.
/// Parse errors are logged and the defaults are returned. STUB — implemented by the `docs` agent.
pub fn load_or_create() -> Config {
    Config::default()
}

/// Watches the config file and sends the freshly loaded, sanitized config on every change
/// (debounced ~300 ms). Keep the returned watcher alive. STUB — implemented by the `docs` agent.
pub fn watch(_tx: std::sync::mpsc::Sender<Config>) -> anyhow::Result<notify::RecommendedWatcher> {
    anyhow::bail!("not implemented")
}
