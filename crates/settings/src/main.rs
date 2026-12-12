//! `usage-meter-settings.exe`: a small window that edits `%APPDATA%\usage-meter\config.toml`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod analytics_view;
mod model;
mod settings_view;
mod single_instance;

use gpui_kit::*;
use settings_view::SettingsView;

const WINDOW_TITLE: &str = "Usage Meter 설정";

fn main() {
    // Held until the process exits; a second launch only raises the first window.
    let Some(_instance) = single_instance::acquire(WINDOW_TITLE) else {
        return;
    };

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some(WINDOW_TITLE.into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::centered(None, size(px(920.), px(680.)), cx)),
                window_min_size: Some(size(px(560.), px(420.))),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| SettingsView::new(window, cx))
            })
            .detach();
        });
}
