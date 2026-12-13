#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod platform;
mod providers;
mod tray;
mod ui;

// Shared with the settings app; re-exported so `crate::config` / `crate::model` paths work.
pub(crate) use usage_meter_core::{config, model};

use config::Config;
use gpui::{
    App, AsyncApp, Bounds, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind,
    WindowOptions, point, prelude::*, px,
};
use gpui_platform::application;
use model::{ServiceId, now_unix};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;
use ui::UsageWidget;

const TICK: Duration = Duration::from_millis(500);

fn main() {
    // `usage-meter.exe --claude-statusline`: Claude Code's statusLine command. Handled before
    // logging starts, because stdout is the status line text.
    if std::env::args().nth(1).as_deref() == Some("--claude-statusline") {
        providers::claude_statusline::run_command();
        return;
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("USAGE_METER_LOG")
                .unwrap_or_else(|_| "usage_meter=info".into()),
        )
        .init();

    // `usage-meter.exe --set-autostart on|off`: used by the installer. Writes the config file
    // (the source of truth, see below) and the Run key for this exe, then exits without a UI.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [flag, value] = args.as_slice()
        && flag == "--set-autostart"
    {
        let on = match value.as_str() {
            "on" => true,
            "off" => false,
            other => {
                tracing::error!("--set-autostart expects on|off, got {other:?}");
                std::process::exit(2);
            }
        };
        let result = config::set_autostart(on).and_then(|()| platform::autostart::set_enabled(on));
        if let Err(e) = result {
            tracing::error!("--set-autostart {value}: {e:#}");
            std::process::exit(1);
        }
        return;
    }

    // Sharp rendering at >100% scaling; gpui does not opt in by itself. Must precede any window.
    // SAFETY: plain Win32 call with a constant argument; failure only means we stay DPI-unaware.
    unsafe {
        use windows::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
        };
        if let Err(e) = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) {
            tracing::debug!("DPI awareness unchanged (already set by manifest?): {e}");
        }
    }

    let Some(_instance) = platform::single_instance::acquire() else {
        tracing::info!("another instance is already running");
        return;
    };

    let config = config::load_or_create();
    if config.autostart != platform::autostart::is_enabled()
        && let Err(e) = platform::autostart::set_enabled(config.autostart)
    {
        tracing::warn!("autostart: {e:#}");
    }

    application().run(move |cx: &mut App| {
        let size = ui::widget_size(&config);
        let dark = effective_dark(&config);
        let widget_config = config.clone();
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size))),
                titlebar: None,
                kind: WindowKind::PopUp,
                focus: false,
                show: true,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            move |_, cx| cx.new(|_| UsageWidget::new(&widget_config, dark)),
        );
        let config = config.clone();
        cx.spawn(async move |cx| {
            let handle = match opened.await {
                Ok(h) => h,
                Err(e) => {
                    tracing::error!("cannot open widget window: {e:#}");
                    cx.update(|cx| cx.quit());
                    return;
                }
            };
            let overlay = handle
                .update(cx, |_, window, _| platform::taskbar::Overlay::attach(window))
                .ok()
                .flatten();
            if overlay.is_none() {
                tracing::warn!("overlay styling unavailable; widget behaves as a normal popup");
            }
            AppState::new(config, handle, overlay, dark).run(cx).await;
        })
        .detach();
    });
}

/// Main-thread state driven by a single 500 ms tick.
struct AppState {
    config: Config,
    handle: WindowHandle<UsageWidget>,
    overlay: Option<platform::taskbar::Overlay>,
    providers: Arc<Vec<Box<dyn providers::Provider>>>,
    config_rx: mpsc::Receiver<Config>,
    _watcher: Option<notify::RecommendedWatcher>,
    tray: Option<tray::Tray>,
    /// Services whose fetch is running. Each service is fetched on its own, so a slow one
    /// (agy takes about 5 s) never delays the others.
    fetch_in_flight: Rc<RefCell<HashSet<ServiceId>>>,
    /// When each service is next due, in Unix seconds. No entry means due now.
    next_fetch_at: HashMap<ServiceId, i64>,
    dark: bool,
    /// Last size applied when there is no overlay (it resizes the window itself).
    size: gpui::Size<gpui::Pixels>,
}

impl AppState {
    fn new(
        config: Config,
        handle: WindowHandle<UsageWidget>,
        overlay: Option<platform::taskbar::Overlay>,
        dark: bool,
    ) -> Self {
        let (tx, config_rx) = mpsc::channel();
        let watcher = config::watch(tx)
            .inspect_err(|e| tracing::warn!("config hot-reload disabled: {e:#}"))
            .ok();
        let tray = tray::Tray::new(config.autostart)
            .inspect_err(|e| tracing::warn!("tray icon unavailable: {e:#}"))
            .ok();
        Self {
            size: ui::widget_size(&config),
            config,
            handle,
            overlay,
            providers: Arc::new(providers::all()),
            config_rx,
            _watcher: watcher,
            tray,
            fetch_in_flight: Rc::new(RefCell::new(HashSet::new())),
            next_fetch_at: HashMap::new(),
            dark,
        }
    }

    async fn run(mut self, cx: &mut AsyncApp) {
        while self.tick(cx) {
            cx.background_executor().timer(TICK).await;
        }
        cx.update(|cx| cx.quit());
    }

    /// One iteration; returns false to quit. Never blocks: fetches run on a background thread.
    fn tick(&mut self, cx: &mut AsyncApp) -> bool {
        if let Some(tray) = &self.tray {
            for action in tray.poll() {
                match action {
                    tray::Action::OpenSettings => open_settings_app(),
                    tray::Action::Refresh => self.next_fetch_at.clear(),
                    tray::Action::OpenConfig => open_config_file(),
                    tray::Action::ToggleAutostart(on) => {
                        // The config file is the source of truth; the reload it triggers is a no-op.
                        self.config.autostart = on;
                        if let Err(e) = config::set_autostart(on) {
                            tracing::warn!("cannot save autostart to config: {e:#}");
                        }
                        if let Err(e) = platform::autostart::set_enabled(on) {
                            tracing::warn!("autostart: {e:#}");
                        }
                    }
                    tray::Action::Quit => return false,
                }
            }
        }

        if let Some(cfg) = self.config_rx.try_iter().last() {
            tracing::info!("config reloaded");
            if cfg.refresh != self.config.refresh || cfg.agy != self.config.agy || cfg.services != self.config.services {
                self.next_fetch_at.clear();
            }
            if cfg.autostart != self.config.autostart {
                if let Err(e) = platform::autostart::set_enabled(cfg.autostart) {
                    tracing::warn!("autostart: {e:#}");
                }
                if let Some(tray) = &self.tray {
                    tray.set_autostart_checked(cfg.autostart);
                }
            }
            self.config = cfg;
            let c = self.config.clone();
            let _ = self.handle.update(cx, |w, _, cx| w.set_config(&c, cx));
        }

        let dark = effective_dark(&self.config);
        if dark != self.dark {
            self.dark = dark;
            let _ = self.handle.update(cx, |w, _, cx| w.set_dark(dark, cx));
        }

        let size = ui::widget_size(&self.config);
        match &self.overlay {
            Some(overlay) => {
                if !overlay.update(size, &self.config.placement) {
                    // A hidden widget gets no hover-leave, so close its tooltip here.
                    let _ = self.handle.update(cx, |w, _, cx| w.hide_tooltip(cx));
                }
            }
            None if size != self.size => {
                let _ = self.handle.update(cx, |_, window, _| window.resize(size));
            }
            None => {}
        }
        self.size = size;

        let now = now_unix();
        for index in 0..self.providers.len() {
            let id = self.providers[index].id();
            let due = self.next_fetch_at.get(&id).copied().unwrap_or(0);
            if !self.config.services.contains(&id)
                || self.fetch_in_flight.borrow().contains(&id)
                || now < due
            {
                continue;
            }
            self.next_fetch_at
                .insert(id, now + self.config.refresh.secs(id) as i64);
            self.start_fetch(cx, index);
        }
        true
    }

    /// Fetches one service on a background thread and applies its snapshot when it arrives.
    fn start_fetch(&self, cx: &mut AsyncApp, index: usize) {
        let id = self.providers[index].id();
        self.fetch_in_flight.borrow_mut().insert(id);
        let providers = self.providers.clone();
        let cfg = self.config.clone();
        let handle = self.handle;
        let in_flight = self.fetch_in_flight.clone();
        let task = cx
            .background_executor()
            .spawn(async move { providers[index].fetch(&cfg) });
        cx.spawn(async move |cx| {
            let snapshot = task.await;
            tracing::debug!(service = %snapshot.service, status = ?snapshot.status, "fetched");
            let _ = handle.update(cx, |w, _, cx| w.set_snapshot(snapshot, cx));
            in_flight.borrow_mut().remove(&id);
        })
        .detach();
    }
}

/// Dark text-on-light or light-on-dark, from the config override or the taskbar theme.
fn effective_dark(config: &Config) -> bool {
    match config.appearance.theme {
        config::ThemeMode::Auto => !platform::theme::taskbar_is_light(),
        config::ThemeMode::Light => false,
        config::ThemeMode::Dark => true,
    }
}

/// Starts `usage-meter-settings.exe` from the widget's own folder. It edits config.toml,
/// which this process hot-reloads. The settings app keeps itself to a single window.
fn open_settings_app() {
    let exe = std::env::current_exe()
        .map(|p| p.with_file_name("usage-meter-settings.exe"))
        .unwrap_or_default();
    if !exe.is_file() {
        tracing::warn!("settings app not found at {}; opening config file instead", exe.display());
        open_config_file();
        return;
    }
    if let Err(e) = std::process::Command::new(&exe).spawn() {
        tracing::warn!("cannot start {}: {e}", exe.display());
    }
}

fn open_config_file() {
    let path = config::path();
    if let Err(e) = std::process::Command::new("explorer.exe").arg(&path).spawn() {
        tracing::warn!("cannot open {}: {e}", path.display());
    }
}
