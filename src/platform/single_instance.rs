use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::core::{PCWSTR, w};

// Declared here because the windows crate gates CreateMutexW behind `Win32_Security`.
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(
        attributes: *const std::ffi::c_void,
        initial_owner: i32,
        name: PCWSTR,
    ) -> HANDLE;
}

/// Holds a named mutex for the process lifetime.
pub struct Guard {
    handle: HANDLE,
}

impl Drop for Guard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            // SAFETY: handle came from CreateMutexW and is closed exactly once.
            let _ = unsafe { CloseHandle(self.handle) };
        }
    }
}

/// Returns None if another instance already runs.
pub fn acquire() -> Option<Guard> {
    // SAFETY: plain FFI call; GetLastError is read immediately after.
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, w!("Local\\usage-meter-singleton")) };
    let last_error = unsafe { GetLastError() };
    if handle.is_invalid() {
        // Cannot tell; better to run than to silently refuse.
        tracing::warn!(
            "single-instance mutex unavailable: {}",
            last_error.to_hresult().message()
        );
        return Some(Guard { handle });
    }
    if last_error == ERROR_ALREADY_EXISTS {
        // SAFETY: we own this handle reference.
        let _ = unsafe { CloseHandle(handle) };
        return None;
    }
    Some(Guard { handle })
}
