//! Windows integration. CONTRACT (orchestrator): public signatures are fixed;
//! the `platform` agent implements the bodies (STUBs below).

pub mod taskbar {
    use crate::config::Placement;
    use gpui::{Pixels, Size, Window};

    /// Handle to the widget's HWND, styled as a topmost, non-activating tool window over the taskbar.
    pub struct Overlay {
        _private: (),
    }

    impl Overlay {
        /// Applies window styles (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | topmost, no DWM rounding/border,
        /// click-through off). Returns None if the HWND cannot be obtained.
        pub fn attach(_window: &Window) -> Option<Self> {
            None // STUB
        }

        /// Called every 500 ms on the UI thread. Cheap and idempotent: positions the window
        /// (logical `size`, scaled by the taskbar monitor DPI) right-aligned against the tray
        /// area minus `placement.offset_x`, vertically centered in the taskbar; re-asserts
        /// topmost; hides while a fullscreen app is foreground (if enabled) or the taskbar is
        /// auto-hidden/missing; shows again afterwards.
        pub fn update(&self, _size: Size<Pixels>, _placement: &Placement) {}
    }
}

pub mod theme {
    /// True when the Windows taskbar uses the light theme
    /// (HKCU\...\Themes\Personalize\SystemUsesLightTheme == 1).
    pub fn taskbar_is_light() -> bool {
        false // STUB
    }
}

pub mod autostart {
    /// Adds/removes `usage-meter` under HKCU\Software\Microsoft\Windows\CurrentVersion\Run.
    pub fn set_enabled(_enabled: bool) -> anyhow::Result<()> {
        Ok(()) // STUB
    }

    pub fn is_enabled() -> bool {
        false // STUB
    }
}

pub mod single_instance {
    /// Holds a named mutex for the process lifetime.
    pub struct Guard {
        _private: (),
    }

    /// Returns None if another instance already runs.
    pub fn acquire() -> Option<Guard> {
        Some(Guard { _private: () }) // STUB
    }
}
