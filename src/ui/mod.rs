//! Widget rendering. CONTRACT (orchestrator): the public API of `UsageWidget` and
//! `widget_size` is fixed; the `ui` agent implements the internals (may add files under src/ui/).
//!
//! Debug builds started with `USAGE_METER_DEMO=1` show sample data (see `demo.rs`).

#[cfg(debug_assertions)]
mod demo;
mod format;
mod tooltip;

use crate::config::{Config, parse_hex_color};
use crate::model::{FetchStatus, ServiceId, UsageSnapshot, UsageWindow, now_unix};
use gpui::{
    Context, Div, FontFeatures, IntoElement, MouseMoveEvent, Pixels, Render, Rgba, Size, Window,
    WindowHandle, div, img, prelude::*, px, rgb, rgba, size, Image, ImageFormat,
};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tooltip::{Anchor, TooltipView};

// Logical px at scale 1.0.
const BLOCK_WIDTH: f32 = 104.0;
const BLOCK_GAP: f32 = 6.0;
const HEIGHT: f32 = 44.0;
const ROW_HEIGHT: f32 = 12.0;
const ICON_SIZE: f32 = 20.0;
/// Space between the bar column and the icon.
const ICON_GAP: f32 = 4.0;
/// Opacity of the icon while a service has no data yet.
const NO_DATA_ICON_OPACITY: f32 = 0.45;
const TOOLTIP_DELAY: Duration = Duration::from_millis(400);
const STALE_OPACITY: f32 = 0.6;
/// Used when a configured color does not parse.
const FALLBACK_COLOR: u32 = 0x8A8A8A;

pub struct UsageWidget {
    config: Config,
    snapshots: Vec<UsageSnapshot>,
    dark: bool,
    /// Index into `config.services` of the block under the pointer.
    hovered: Option<usize>,
    /// Bumped whenever the hover target changes, to drop outdated tooltip requests.
    hover_generation: u64,
    tooltip: Option<WindowHandle<TooltipView>>,
    #[cfg(debug_assertions)]
    demo: bool,
}

impl UsageWidget {
    pub fn new(config: &Config, dark: bool) -> Self {
        let widget = Self {
            config: config.clone(),
            snapshots: ServiceId::ALL.iter().map(|s| UsageSnapshot::pending(*s)).collect(),
            dark,
            hovered: None,
            hover_generation: 0,
            tooltip: None,
            #[cfg(debug_assertions)]
            demo: false,
        };
        #[cfg(debug_assertions)]
        if let Some(snapshots) = demo::snapshots() {
            return Self { snapshots, demo: true, ..widget };
        }
        widget
    }

    pub fn set_config(&mut self, config: &Config, cx: &mut Context<Self>) {
        self.set_hovered(None, None, cx);
        self.config = config.clone();
        cx.notify();
    }

    pub fn set_snapshot(&mut self, snapshot: UsageSnapshot, cx: &mut Context<Self>) {
        #[cfg(debug_assertions)]
        if self.demo {
            return;
        }
        if let Some(s) = self.snapshots.iter_mut().find(|s| s.service == snapshot.service) {
            *s = keep_last_values(s, snapshot, now_unix());
        }
        cx.notify();
    }

    /// Closes the tooltip (e.g. when the overlay hides the widget).
    pub fn hide_tooltip(&mut self, cx: &mut Context<Self>) {
        self.set_hovered(None, None, cx);
    }

    /// `true` when the taskbar is dark (light text), `false` for a light taskbar.
    pub fn set_dark(&mut self, dark: bool, cx: &mut Context<Self>) {
        self.set_hovered(None, None, cx);
        self.dark = dark;
        cx.notify();
    }

    fn snapshot(&self, service: ServiceId) -> Option<&UsageSnapshot> {
        self.snapshots.iter().find(|s| s.service == service)
    }

    /// Closes the current tooltip and, if a block is hovered, opens its tooltip after a delay.
    fn set_hovered(&mut self, index: Option<usize>, anchor: Option<Anchor>, cx: &mut Context<Self>) {
        if self.hovered == index {
            return;
        }
        self.hovered = index;
        self.hover_generation += 1;
        let was_open = self.tooltip.is_some();
        if let Some(tooltip) = self.tooltip.take() {
            // Fails only if the window is already gone.
            let _ = tooltip.update(cx, |_, window, _| window.remove_window());
        }
        let (Some(index), Some(anchor)) = (index, anchor) else {
            return;
        };
        let generation = self.hover_generation;
        // Moving between blocks while a tooltip is up switches it without waiting again.
        let delay = if was_open { Duration::ZERO } else { TOOLTIP_DELAY };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let Ok(Some(opening)) = this.update(cx, |this, cx| {
                if this.hover_generation != generation {
                    return None;
                }
                let snapshot = this.snapshot(*this.config.services.get(index)?)?;
                let lines =
                    format::tooltip_lines(snapshot, now_unix(), &jiff::tz::TimeZone::system());
                let scale = this.config.appearance.scale;
                Some(tooltip::open(anchor, lines, this.dark, scale, cx))
            }) else {
                return;
            };
            match opening.await {
                Ok(handle) => {
                    let current = this.update(cx, |this, _| {
                        let current = this.hover_generation == generation;
                        if current {
                            this.tooltip = Some(handle);
                        }
                        current
                    });
                    if !matches!(current, Ok(true)) {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    }
                }
                Err(e) => tracing::warn!("cannot open tooltip: {e:#}"),
            }
        })
        .detach();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let s = self.config.appearance.scale;
        let index = block_at(f32::from(event.position.x) / s, self.config.services.len());
        let anchor = index.map(|i| Anchor {
            widget: window.bounds(),
            center_x: px((i as f32 * (BLOCK_WIDTH + BLOCK_GAP) + BLOCK_WIDTH / 2.) * s),
            display: window.display(cx).map(|d| (d.id(), d.bounds())),
        });
        self.set_hovered(index, anchor, cx);
    }

    fn block(&self, service: ServiceId) -> Div {
        let appearance = &self.config.appearance;
        let s = appearance.scale;
        let pending;
        let snapshot = match self.snapshot(service) {
            Some(snapshot) => snapshot,
            None => {
                pending = UsageSnapshot::pending(service);
                &pending
            }
        };
        let color = color_or_fallback(appearance.color_for(service));
        let has_data = snapshot.five_hour.is_some() || snapshot.week.is_some();
        let dimmed = has_data && snapshot.status != FetchStatus::Ok;

        // [ 5h bar / 1w bar ] [icon]
        div()
            .w(px(BLOCK_WIDTH * s))
            .h_full()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(ICON_GAP * s))
            .when(dimmed, |d| d.opacity(STALE_OPACITY))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(4. * s))
                    .child(self.row("5h", snapshot.five_hour.as_ref(), color))
                    .child(self.row("1w", snapshot.week.as_ref(), color)),
            )
            .child(
                div()
                    .flex_none()
                    .size(px(ICON_SIZE * s))
                    .when(!has_data, |d| d.opacity(NO_DATA_ICON_OPACITY))
                    .child(img(icon(service)).size_full()),
            )
    }

    /// Label, bar and remaining percentage of one window.
    fn row(&self, label: &'static str, window: Option<&UsageWindow>, color: Rgba) -> Div {
        let appearance = &self.config.appearance;
        let s = appearance.scale;
        let low = window.is_some_and(|w| w.is_low(self.config.warn_threshold));
        let warn = color_or_fallback(&appearance.warn_color);
        let fill = if low { warn } else { color };
        let text = match window {
            Some(_) if low => warn,
            Some(_) => self.text_color(0.9),
            None => self.text_color(0.4),
        };
        let track = if self.dark { rgba(0xffffff38) } else { rgba(0x0000002e) };
        let ratio = window.map_or(0., |w| (w.remaining_pct / 100.).clamp(0., 1.));

        div()
            .w_full()
            .h(px(ROW_HEIGHT * s))
            .flex()
            .items_center()
            .gap(px(3. * s))
            .text_size(px(10. * s))
            .line_height(px(ROW_HEIGHT * s))
            .when(appearance.show_window_labels, |d| {
                d.child(
                    div()
                        .w(px(12. * s))
                        .flex_none()
                        .text_size(px(9. * s))
                        .text_color(self.text_color(0.6))
                        .child(label),
                )
            })
            .child(
                div()
                    .flex_1()
                    .h(px(4. * s))
                    .rounded_full()
                    .bg(track)
                    // A sliver stays visible as long as anything is left.
                    .when(ratio > 0., |d| {
                        d.child(
                            div()
                                .h_full()
                                .w(gpui::relative(ratio))
                                .min_w(px(4. * s))
                                .rounded_full()
                                .bg(fill),
                        )
                    }),
            )
            .child(
                div()
                    .w(px(31. * s))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .whitespace_nowrap()
                    .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])))
                    .text_color(text)
                    .child(format::percent(window)),
            )
    }

    fn text_color(&self, alpha: f32) -> Rgba {
        let base = if self.dark { rgb(0xffffff) } else { rgb(0x1b1b1b) };
        Rgba { a: alpha, ..base }
    }
}

/// Full-color app icons (the same SVGs Herdr shows for these agents), decoded once.
fn icon(service: ServiceId) -> Arc<Image> {
    static ICONS: OnceLock<[Arc<Image>; 3]> = OnceLock::new();
    let icons = ICONS.get_or_init(|| {
        let svg = |bytes: &[u8]| Arc::new(Image::from_bytes(ImageFormat::Svg, bytes.to_vec()));
        [
            svg(include_bytes!("../../assets/icons/claude.svg")),
            svg(include_bytes!("../../assets/icons/codex.svg")),
            svg(include_bytes!("../../assets/icons/agy.svg")),
        ]
    });
    let index = match service {
        ServiceId::Claude => 0,
        ServiceId::Codex => 1,
        ServiceId::Agy => 2,
    };
    icons[index].clone()
}

fn color_or_fallback(hex: &str) -> Rgba {
    rgb(parse_hex_color(hex).unwrap_or(FALLBACK_COLOR))
}

/// Index of the block at horizontal position `x` (logical px at scale 1.0), if not in a gap.
fn block_at(x: f32, blocks: usize) -> Option<usize> {
    if x < 0. {
        return None;
    }
    let pitch = BLOCK_WIDTH + BLOCK_GAP;
    let index = (x / pitch) as usize;
    (index < blocks && x - index as f32 * pitch < BLOCK_WIDTH).then_some(index)
}

/// A failed fetch without data must not blank values we already had: keep the previous
/// windows (reset ones count as full again) and mark them stale with the error's reason.
fn keep_last_values(previous: &UsageSnapshot, next: UsageSnapshot, now: i64) -> UsageSnapshot {
    let next_empty = next.five_hour.is_none() && next.week.is_none();
    let had_data = previous.five_hour.is_some() || previous.week.is_some();
    match &next.status {
        FetchStatus::Error { reason } if next_empty && had_data => UsageSnapshot {
            service: next.service,
            five_hour: previous.five_hour.as_ref().map(|w| w.assume_reset(now)),
            week: previous.week.as_ref().map(|w| w.assume_reset(now)),
            fetched_at: previous.fetched_at,
            status: FetchStatus::Stale { reason: reason.clone() },
        },
        _ => next,
    }
}

/// Logical size of the whole widget for the given config (before Windows DPI scaling).
pub fn widget_size(config: &Config) -> Size<Pixels> {
    let n = config.services.len().max(1) as f32;
    let s = config.appearance.scale;
    size(px((BLOCK_WIDTH * n + BLOCK_GAP * (n - 1.0)) * s), px(HEIGHT * s))
}

impl Render for UsageWidget {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Windows reports leaving the window only as a hover status change (which redraws),
        // not as a mouse event.
        if self.hovered.is_some() && !window.is_window_hovered() {
            cx.defer_in(window, |this, _, cx| this.set_hovered(None, None, cx));
        }
        div()
            .id("usage-widget")
            .size_full()
            .flex()
            .gap(px(BLOCK_GAP * self.config.appearance.scale))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .children(self.config.services.iter().map(|service| self.block(*service)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_testing_blocks() {
        assert_eq!(block_at(0., 3), Some(0));
        assert_eq!(block_at(103.9, 3), Some(0));
        assert_eq!(block_at(106., 3), None);
        assert_eq!(block_at(112., 3), Some(1));
        assert_eq!(block_at(323., 3), Some(2));
        assert_eq!(block_at(112., 1), None);
        assert_eq!(block_at(-1., 3), None);
    }

    #[test]
    fn size_follows_services_and_scale() {
        let mut config = Config::default();
        assert_eq!(widget_size(&config), size(px(324.), px(44.)));
        config.services.truncate(1);
        config.appearance.scale = 1.5;
        assert_eq!(widget_size(&config), size(px(156.), px(66.)));
    }

    #[test]
    fn failed_fetch_keeps_previous_values_as_stale() {
        let prev = UsageSnapshot {
            service: ServiceId::Claude,
            five_hour: Some(UsageWindow { remaining_pct: 40.0, resets_at: Some(100) }),
            week: Some(UsageWindow { remaining_pct: 70.0, resets_at: Some(1000) }),
            fetched_at: 50,
            status: FetchStatus::Ok,
        };
        let kept = keep_last_values(&prev, UsageSnapshot::error(ServiceId::Claude, "timeout"), 200);
        assert_eq!(kept.status, FetchStatus::Stale { reason: "timeout".into() });
        assert_eq!(kept.five_hour.unwrap().remaining_pct, 100.0); // reset passed
        assert_eq!(kept.week.unwrap().remaining_pct, 70.0);
        // Fresh data and errors without history pass through unchanged.
        let pending = UsageSnapshot::pending(ServiceId::Claude);
        let err = UsageSnapshot::error(ServiceId::Claude, "x");
        assert_eq!(keep_last_values(&pending, err.clone(), 0), err);
        assert_eq!(keep_last_values(&prev, prev.clone(), 0), prev);
    }
}
