//! One settings window per session, guarded by a named mutex.

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use windows::core::{HSTRING, PCWSTR, w};

pub struct Instance(Option<HANDLE>);

impl Drop for Instance {
    fn drop(&mut self) {
        if let Some(handle) = self.0 {
            // SAFETY: the handle came from `CreateMutexW` and is closed only here.
            let _ = unsafe { CloseHandle(handle) };
        }
    }
}

/// Returns `None` when another instance is running, after bringing its window (found by
/// `title`) to the front.
pub fn acquire(title: &str) -> Option<Instance> {
    // SAFETY: the name is a static NUL-terminated string; no security attributes are passed.
    let handle = unsafe { CreateMutexW(None, false, w!("Local\\usage-meter-settings")) };
    // SAFETY: reads the thread's last error, set by the call just above.
    let already_running = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let instance = Instance(handle.ok());
    if !already_running {
        return Some(instance);
    }
    focus_window(title);
    None
}

fn focus_window(title: &str) {
    let title = HSTRING::from(title);
    // SAFETY: `title` outlives the call; the returned window handle is only passed back to
    // user32, which tolerates a window that has since closed.
    unsafe {
        if let Ok(window) = FindWindowW(PCWSTR::null(), &title) {
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            }
            let _ = SetForegroundWindow(window);
        }
    }
}
