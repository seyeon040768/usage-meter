use std::sync::Mutex;
use std::time::{Duration, Instant};

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const CACHE_FOR: Duration = Duration::from_secs(1);

static CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);

/// True when the Windows taskbar uses the light theme
/// (HKCU\...\Themes\Personalize\SystemUsesLightTheme == 1).
pub fn taskbar_is_light() -> bool {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, light)) = *cache
        && at.elapsed() < CACHE_FOR
    {
        return light;
    }
    let light = super::registry::read_dword(KEY, "SystemUsesLightTheme").is_some_and(|v| v != 0);
    *cache = Some((Instant::now(), light));
    light
}
