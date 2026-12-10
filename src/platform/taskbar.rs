use super::dwm;
use super::geometry::{self, Rect};
use crate::config::Placement;
use gpui::{Pixels, Size, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::Cell;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_UNAWARE, GetAwarenessFromDpiAwarenessContext, GetDpiForWindow,
    GetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Shell::{ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GW_HWNDPREV, GetClientRect, GWL_EXSTYLE, GetClassNameW, GetForegroundWindow,
    GetWindow, GetWindowLongPtrW, GetWindowRect, HWND_TOPMOST, IsWindowVisible, SW_HIDE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_SHOWWINDOW,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};
use windows::core::w;

/// Upper bound on the z-order walk when checking whether something covers the widget.
const MAX_Z_WALK: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Applied {
    rect: Option<Rect>,
    visible: bool,
}

/// Handle to the widget's HWND, styled as a topmost, non-activating tool window over the taskbar.
pub struct Overlay {
    hwnd: HWND,
    applied: Cell<Applied>,
}

impl Overlay {
    /// Applies window styles (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | topmost, no DWM rounding/border,
    /// click-through off). Returns None if the HWND cannot be obtained.
    pub fn attach(window: &Window) -> Option<Self> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(h) = handle.as_raw() else {
            return None;
        };
        let hwnd = HWND(h.hwnd.get() as *mut _);

        // SAFETY: `hwnd` is the live gpui window owned by this thread.
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let ex = (ex & !WS_EX_APPWINDOW.0)
                | WS_EX_TOOLWINDOW.0
                | WS_EX_NOACTIVATE.0
                | WS_EX_TOPMOST.0;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
        }
        dwm::make_plain(hwnd);
        // SAFETY: as above; applies the frame/style change and topmost.
        if let Err(e) = unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )
        } {
            tracing::warn!("overlay: SetWindowPos(styles) failed: {e}");
        }
        Some(Self {
            hwnd,
            applied: Cell::new(Applied {
                rect: None,
                visible: true,
            }),
        })
    }

    /// Called every 500 ms on the UI thread. Cheap and idempotent: positions the window
    /// (logical `size`, scaled by the taskbar monitor DPI) right-aligned against the tray
    /// area minus `placement.offset_x`, vertically centered in the taskbar; re-asserts
    /// topmost; hides while a fullscreen app is foreground (if enabled) or the taskbar is
    /// auto-hidden/missing; shows again afterwards. Returns whether the widget is visible.
    pub fn update(&self, size: Size<Pixels>, placement: &Placement) -> bool {
        let target = self.target_rect(size, placement);
        let prev = self.applied.get();
        let next = match target {
            None => {
                if prev.visible {
                    // SAFETY: valid HWND.
                    let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
                }
                Applied {
                    rect: prev.rect,
                    visible: false,
                }
            }
            Some(rect) => {
                let moved = prev.rect != Some(rect) || !prev.visible;
                if moved || self.is_covered(rect) {
                    let mut flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW;
                    if !moved {
                        flags |= SWP_NOMOVE | SWP_NOSIZE;
                    }
                    // `rect` is where the drawn (client) area must be; grow it by the
                    // window's invisible frame so the client area lands exactly there.
                    let outer = with_frame(self.hwnd, rect);
                    // SAFETY: valid HWND.
                    if let Err(e) = unsafe {
                        SetWindowPos(
                            self.hwnd,
                            Some(HWND_TOPMOST),
                            outer.left,
                            outer.top,
                            outer.width(),
                            outer.height(),
                            flags,
                        )
                    } {
                        tracing::debug!("overlay: SetWindowPos failed: {e}");
                        return prev.visible; // retry next tick
                    }
                }
                Applied {
                    rect: Some(rect),
                    visible: true,
                }
            }
        };
        self.applied.set(next);
        next.visible
    }

    /// Where the widget should be, or None when it must be hidden.
    fn target_rect(&self, size: Size<Pixels>, placement: &Placement) -> Option<Rect> {
        // SAFETY: lookups by class name; failures mean explorer is (re)starting.
        let taskbar = unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.ok()?;
        let tb_rect = window_rect(taskbar)?;
        let monitor = monitor_rect(taskbar)?;
        if taskbar_auto_hides(taskbar) || !geometry::taskbar_on_screen(tb_rect, monitor) {
            return None;
        }
        if placement.hide_on_fullscreen && self.fullscreen_app_on(monitor) {
            return None;
        }
        // SAFETY: child lookup on a live window.
        let tray_left = unsafe { FindWindowExW(Some(taskbar), None, w!("TrayNotifyWnd"), None) }
            .ok()
            .and_then(window_rect)
            .map(|r| r.left);
        geometry::widget_rect(
            tb_rect,
            tray_left,
            coordinate_dpi(taskbar),
            placement.offset_x,
            f32::from(size.width),
            f32::from(size.height),
        )
    }

    /// True when the foreground window (other than the desktop/shell or us) covers `monitor`.
    fn fullscreen_app_on(&self, monitor: Rect) -> bool {
        // SAFETY: plain query.
        let fg = unsafe { GetForegroundWindow() };
        if fg.is_invalid() || fg == self.hwnd {
            return false;
        }
        if matches!(
            class_name(fg).as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return false;
        }
        match (window_rect(fg), monitor_rect(fg)) {
            (Some(win), Some(fg_monitor)) => {
                fg_monitor == monitor && geometry::is_fullscreen(win, monitor)
            }
            _ => false,
        }
    }

    /// True when a visible window above ours in z-order overlaps `rect` (e.g. the taskbar
    /// after it was clicked), so topmost must be re-asserted.
    fn is_covered(&self, rect: Rect) -> bool {
        let mut cur = self.hwnd;
        for _ in 0..MAX_Z_WALK {
            // SAFETY: z-order walk; errors end the walk.
            let Ok(above) = (unsafe { GetWindow(cur, GW_HWNDPREV) }) else {
                return false;
            };
            if above.is_invalid() {
                return false;
            }
            // SAFETY: plain query.
            let visible = unsafe { IsWindowVisible(above) }.as_bool();
            if visible
                && !dwm::is_cloaked(above)
                && window_rect(above).is_some_and(|r| r.intersects(&rect))
            {
                return true;
            }
            cur = above;
        }
        false
    }
}

/// Expands a desired client-area rect into the outer window rect, using the current
/// difference between the window rect and its client rect (gpui windows keep a frame).
fn with_frame(hwnd: HWND, client_target: Rect) -> Rect {
    let Some(outer) = window_rect(hwnd) else {
        return client_target;
    };
    let mut client = RECT::default();
    let mut origin = POINT::default();
    // SAFETY: out pointers valid; HWND is live.
    let ok = unsafe { GetClientRect(hwnd, &mut client).is_ok() && ClientToScreen(hwnd, &mut origin).as_bool() };
    if !ok {
        return client_target;
    }
    geometry::outer_for_client(
        outer,
        Rect::new(origin.x, origin.y, origin.x + client.right, origin.y + client.bottom),
        client_target,
    )
}

fn window_rect(hwnd: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    // SAFETY: out pointer valid.
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    Some(r.into())
}

fn monitor_rect(hwnd: HWND) -> Option<Rect> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: cbSize set; out pointer valid.
    let ok =
        unsafe { GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) };
    ok.as_bool().then(|| info.rcMonitor.into())
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    // SAFETY: buffer valid.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn taskbar_auto_hides(taskbar: HWND) -> bool {
    let mut data = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: taskbar,
        ..Default::default()
    };
    // SAFETY: cbSize set; struct valid for the call.
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) } as u32;
    state & ABS_AUTOHIDE != 0
}

/// DPI that maps logical px into the coordinate space our GetWindowRect calls return.
/// A DPI-unaware thread sees virtualized 96-DPI coordinates, so no scaling applies there.
fn coordinate_dpi(taskbar: HWND) -> u32 {
    // SAFETY: plain queries.
    unsafe {
        if GetAwarenessFromDpiAwarenessContext(GetThreadDpiAwarenessContext())
            == DPI_AWARENESS_UNAWARE
        {
            return 96;
        }
        match GetDpiForWindow(taskbar) {
            0 => 96,
            dpi => dpi,
        }
    }
}
