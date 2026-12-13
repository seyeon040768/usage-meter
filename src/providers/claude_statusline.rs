//! Claude usage from Claude Code's status line, so the rate-limited usage endpoint is
//! rarely asked. See claudedocs/data-sources.md.
//!
//! Claude Code runs its `statusLine` command after each reply and passes JSON on stdin; for
//! Pro/Max subscribers it holds `rate_limits.five_hour` / `seven_day` with `used_percentage`
//! (0-100) and `resets_at` (unix seconds). `usage-meter.exe --claude-statusline` is that
//! command: it saves the windows here and prints a short status line.

use crate::model::{UnixSecs, UsageWindow, now_unix};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Status line data older than this is not used; the usage endpoint is asked instead.
pub const FRESH_SECS: UnixSecs = 15 * 60;
/// Claude Code's payload is a few KiB; anything past this is not read.
const MAX_INPUT: u64 = 256 * 1024;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
struct Window {
    used_percentage: f64,
    resets_at: Option<UnixSecs>,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Saved {
    captured_at: UnixSecs,
    five_hour: Option<Window>,
    seven_day: Option<Window>,
}

#[derive(Deserialize)]
struct Payload {
    model: Option<Model>,
    rate_limits: Option<RateLimits>,
}

#[derive(Deserialize)]
struct Model {
    display_name: Option<String>,
}

#[derive(Deserialize)]
struct RateLimits {
    five_hour: Option<Window>,
    seven_day: Option<Window>,
}

pub fn path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("usage-meter").join("claude-statusline.json"))
}

/// `--claude-statusline`: reads Claude Code's payload from stdin, saves its rate limits and
/// prints the status line. Never fails loudly: a broken status line must not disturb Claude Code.
pub fn run_command() {
    let mut input = String::new();
    let _ = std::io::stdin().take(MAX_INPUT).read_to_string(&mut input);
    if let Some(path) = path() {
        print!("{}", capture(&input, &path, now_unix()));
    }
}

/// Saves the payload's windows (if any) and returns the status line text.
fn capture(input: &str, path: &Path, now: UnixSecs) -> String {
    let Ok(payload) = serde_json::from_str::<Payload>(input) else {
        return String::new();
    };
    let model = payload.model.and_then(|m| m.display_name).unwrap_or_default();
    let Some(limits) = payload.rate_limits.filter(|l| l.five_hour.is_some() || l.seven_day.is_some()) else {
        // Before the session's first reply, or not a subscription: nothing to save.
        return model;
    };
    // Claude Code drops a window once it resets: keep the saved one, which reads as reset.
    let previous = load(path);
    let saved = Saved {
        captured_at: now,
        five_hour: limits.five_hour.or(previous.as_ref().and_then(|p| p.five_hour)),
        seven_day: limits.seven_day.or(previous.as_ref().and_then(|p| p.seven_day)),
    };
    if let Err(e) = save(path, &saved) {
        tracing::warn!("cannot save the Claude status line data: {e}");
    }
    status_text(&model, &saved, now)
}

fn status_text(model: &str, saved: &Saved, now: UnixSecs) -> String {
    let left = |w: Option<Window>| {
        w.map(|w| format!("{:.0}%", to_window(w).assume_reset(now).remaining_pct))
            .unwrap_or_else(|| "—".into())
    };
    let usage = format!("5h {} · 1w {} 남음", left(saved.five_hour), left(saved.seven_day));
    if model.is_empty() { usage } else { format!("{model} · {usage}") }
}

fn to_window(w: Window) -> UsageWindow {
    UsageWindow::from_used_pct(w.used_percentage, w.resets_at)
}

/// The saved `(five_hour, week)` windows and when they were captured, if captured within
/// `FRESH_SECS` of `now`. Windows whose reset time has passed read as full.
pub fn read_fresh(path: &Path, now: UnixSecs) -> Option<(Option<UsageWindow>, Option<UsageWindow>, UnixSecs)> {
    let saved = load(path)?;
    if now - saved.captured_at > FRESH_SECS || saved.captured_at > now + 60 {
        return None;
    }
    let window = |w: Option<Window>| w.map(|w| to_window(w).assume_reset(now));
    Some((window(saved.five_hour), window(saved.seven_day), saved.captured_at))
}

fn load(path: &Path) -> Option<Saved> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn save(path: &Path, saved: &Saved) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Write then rename, so the widget never reads a half-written file. The temp name is per
    // process: two Claude Code sessions may run this at the same time.
    let temp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    std::fs::write(&temp, serde_json::to_string(saved)?)?;
    std::fs::rename(&temp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("usage-meter-statusline-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn file(&self) -> PathBuf {
            self.0.join("claude-statusline.json")
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const PAYLOAD: &str = r#"{
        "model": {"id": "claude-opus-5-5", "display_name": "Opus 5.5"},
        "rate_limits": {
            "five_hour": {"used_percentage": 23.0, "resets_at": 1500},
            "seven_day": {"used_percentage": 41.2, "resets_at": 9000}
        }
    }"#;

    #[test]
    fn saves_windows_and_prints_remaining() {
        let dir = TempDir::new("save");
        let text = capture(PAYLOAD, &dir.file(), 1000);
        assert_eq!(text, "Opus 5.5 · 5h 77% · 1w 59% 남음");
        let (five_hour, week, at) = read_fresh(&dir.file(), 1000).unwrap();
        assert_eq!(at, 1000);
        assert_eq!(five_hour.unwrap().remaining_pct, 77.0);
        assert_eq!(week.unwrap().resets_at, Some(9000));
    }

    #[test]
    fn stale_or_missing_data_is_not_used() {
        let dir = TempDir::new("stale");
        assert!(read_fresh(&dir.file(), 1000).is_none());
        capture(PAYLOAD, &dir.file(), 1000);
        assert!(read_fresh(&dir.file(), 1000 + FRESH_SECS).is_some());
        assert!(read_fresh(&dir.file(), 1000 + FRESH_SECS + 1).is_none());
    }

    #[test]
    fn passed_reset_reads_as_full() {
        let dir = TempDir::new("reset");
        capture(PAYLOAD, &dir.file(), 1000);
        let (five_hour, _, _) = read_fresh(&dir.file(), 1500).unwrap();
        assert_eq!(five_hour.unwrap().remaining_pct, 100.0);
    }

    #[test]
    fn a_dropped_window_keeps_the_saved_one() {
        let dir = TempDir::new("drop");
        capture(PAYLOAD, &dir.file(), 1000);
        let only_week = r#"{"rate_limits": {"seven_day": {"used_percentage": 50, "resets_at": 9000}}}"#;
        assert_eq!(capture(only_week, &dir.file(), 3000), "5h 100% · 1w 50% 남음");
        let (five_hour, week, at) = read_fresh(&dir.file(), 3000).unwrap();
        assert_eq!(at, 3000);
        assert_eq!(five_hour.unwrap().remaining_pct, 100.0);
        assert_eq!(week.unwrap().remaining_pct, 50.0);
    }

    #[test]
    fn no_rate_limits_saves_nothing() {
        let dir = TempDir::new("none");
        let text = capture(r#"{"model": {"display_name": "Sonnet 5.5"}}"#, &dir.file(), 1000);
        assert_eq!(text, "Sonnet 5.5");
        assert!(!dir.file().exists());
        assert_eq!(capture("not json", &dir.file(), 1000), "");
        assert!(!dir.file().exists());
    }
}
