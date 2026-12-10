//! Notification-area icon and its menu. Events are polled from the UI tick.

use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    OpenSettings,
    Refresh,
    OpenConfig,
    ToggleAutostart(bool),
    Quit,
}

pub struct Tray {
    _icon: TrayIcon,
    settings: MenuItem,
    refresh: MenuItem,
    open_config: MenuItem,
    autostart: CheckMenuItem,
    quit: MenuItem,
}

impl Tray {
    pub fn new(autostart_on: bool) -> anyhow::Result<Self> {
        let settings = MenuItem::new("설정…", true, None);
        let refresh = MenuItem::new("지금 새로고침", true, None);
        let open_config = MenuItem::new("설정 파일 열기", true, None);
        let autostart = CheckMenuItem::new("Windows 시작 시 실행", true, autostart_on, None);
        let quit = MenuItem::new("종료", true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &settings,
            &PredefinedMenuItem::separator(),
            &refresh,
            &open_config,
            &PredefinedMenuItem::separator(),
            &autostart,
            &PredefinedMenuItem::separator(),
            &quit,
        ])?;
        let icon = TrayIconBuilder::new()
            .with_tooltip("Usage Meter")
            .with_icon(make_icon()?)
            .with_menu(Box::new(menu))
            .build()?;
        Ok(Self { _icon: icon, settings, refresh, open_config, autostart, quit })
    }

    pub fn poll(&self) -> Vec<Action> {
        MenuEvent::receiver()
            .try_iter()
            .filter_map(|ev| {
                let id = ev.id();
                if id == self.settings.id() {
                    Some(Action::OpenSettings)
                } else if id == self.refresh.id() {
                    Some(Action::Refresh)
                } else if id == self.open_config.id() {
                    Some(Action::OpenConfig)
                } else if id == self.autostart.id() {
                    Some(Action::ToggleAutostart(self.autostart.is_checked()))
                } else if id == self.quit.id() {
                    Some(Action::Quit)
                } else {
                    None
                }
            })
            .collect()
    }

    pub fn set_autostart_checked(&self, on: bool) {
        self.autostart.set_checked(on);
    }
}

/// 32×32 icon drawn in code: three short horizontal meter bars on a transparent background.
fn make_icon() -> anyhow::Result<Icon> {
    const N: u32 = 32;
    let colors = [[0xD9, 0x77, 0x57], [0x10, 0xA3, 0x7F], [0x42, 0x85, 0xF4]];
    let lengths = [26u32, 18, 10];
    let mut rgba = vec![0u8; (N * N * 4) as usize];
    for (i, (c, len)) in colors.iter().zip(lengths).enumerate() {
        let y0 = 5 + i as u32 * 9;
        for y in y0..y0 + 6 {
            for x in 3..3 + len {
                let p = ((y * N + x) * 4) as usize;
                rgba[p..p + 4].copy_from_slice(&[c[0], c[1], c[2], 0xFF]);
            }
        }
    }
    Ok(Icon::from_rgba(rgba, N, N)?)
}
