//! The two dwmapi functions we need (the `Win32_Graphics_Dwm` windows feature is not enabled).

use std::ffi::c_void;
use windows::Win32::Foundation::HWND;

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(hwnd: HWND, attr: u32, value: *const c_void, size: u32) -> i32;
    fn DwmGetWindowAttribute(hwnd: HWND, attr: u32, value: *mut c_void, size: u32) -> i32;
}

const DWMWA_NCRENDERING_POLICY: u32 = 2;
const DWMNCRP_DISABLED: u32 = 1;
const DWMWA_CLOAKED: u32 = 14;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWCP_DONOTROUND: u32 = 1;
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
const DWMSBT_NONE: u32 = 1;

fn set_u32(hwnd: HWND, attr: u32, value: u32) {
    // SAFETY: `value` outlives the call and the size matches.
    let hr = unsafe { DwmSetWindowAttribute(hwnd, attr, (&raw const value).cast(), 4) };
    if hr < 0 {
        // Attributes 33/34/38 are unsupported before Win11 / 22H2; that is expected.
        tracing::debug!("DwmSetWindowAttribute({attr}) failed: {hr:#x}");
    }
}

/// Square corners, no border, no system backdrop and no non-client shadow.
pub(crate) fn make_plain(hwnd: HWND) {
    set_u32(hwnd, DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED);
    set_u32(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND);
    set_u32(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
    set_u32(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_NONE);
}

/// Cloaked windows (other virtual desktops, suspended UWP frames) are "visible" but not drawn.
pub(crate) fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    // SAFETY: out pointer valid for 4 bytes.
    let hr = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4) };
    hr >= 0 && cloaked != 0
}
