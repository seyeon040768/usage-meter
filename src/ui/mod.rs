//! Widget rendering. CONTRACT (orchestrator): the public API of `UsageWidget` and
//! `widget_size` is fixed; the `ui` agent implements the internals (may add files under src/ui/).

use crate::config::Config;
use crate::model::{ServiceId, UsageSnapshot};
use gpui::{Context, IntoElement, Pixels, Render, Size, Window, div, prelude::*, px, size};

pub struct UsageWidget {
    config: Config,
    snapshots: Vec<UsageSnapshot>,
    dark: bool,
}

impl UsageWidget {
    pub fn new(config: &Config, dark: bool) -> Self {
        Self {
            config: config.clone(),
            snapshots: ServiceId::ALL.iter().map(|s| UsageSnapshot::pending(*s)).collect(),
            dark,
        }
    }

    pub fn set_config(&mut self, config: &Config, cx: &mut Context<Self>) {
        self.config = config.clone();
        cx.notify();
    }

    pub fn set_snapshot(&mut self, snapshot: UsageSnapshot, cx: &mut Context<Self>) {
        if let Some(s) = self.snapshots.iter_mut().find(|s| s.service == snapshot.service) {
            *s = snapshot;
        }
        cx.notify();
    }

    /// `true` when the taskbar is dark (light text), `false` for a light taskbar.
    pub fn set_dark(&mut self, dark: bool, cx: &mut Context<Self>) {
        self.dark = dark;
        cx.notify();
    }
}

/// Logical size of the whole widget for the given config (before Windows DPI scaling).
pub fn widget_size(config: &Config) -> Size<Pixels> {
    let n = config.services.len().max(1) as f32;
    let s = config.appearance.scale;
    size(px((84.0 * n + 6.0 * (n - 1.0)) * s), px(44.0 * s))
}

impl Render for UsageWidget {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // STUB — replaced by the `ui` agent.
        div().size_full().child(format!("{} services", self.snapshots.len()))
    }
}
