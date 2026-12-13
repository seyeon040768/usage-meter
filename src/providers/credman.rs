//! Read-only access to Windows Credential Manager (generic credentials).
//! Declared by hand because the `Win32_Security_Credentials` feature is not enabled.

use std::ffi::c_void;

const CRED_TYPE_GENERIC: u32 = 1;

/// `CREDENTIALW`; only the blob fields are read.
#[repr(C)]
struct Credential {
    flags: u32,
    kind: u32,
    target_name: *const u16,
    comment: *const u16,
    last_written: [u32; 2],
    blob_size: u32,
    blob: *const u8,
    persist: u32,
    attribute_count: u32,
    attributes: *const c_void,
    target_alias: *const u16,
    user_name: *const u16,
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn CredReadW(
        target_name: *const u16,
        kind: u32,
        flags: u32,
        credential: *mut *mut Credential,
    ) -> i32;
    fn CredFree(buffer: *const c_void);
}

/// The secret blob of the generic credential `target`, if it exists.
pub fn read_generic(target: &str) -> Option<Vec<u8>> {
    let target: Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
    let mut credential: *mut Credential = std::ptr::null_mut();
    // SAFETY: `target` is NUL-terminated and `credential` is a valid out pointer.
    let found = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) };
    if found == 0 || credential.is_null() {
        return None;
    }
    // SAFETY: on success the pointer refers to a CREDENTIALW whose blob holds `blob_size`
    // bytes, valid until `CredFree`, which is called exactly once after copying.
    unsafe {
        let c = &*credential;
        let blob = (!c.blob.is_null())
            .then(|| std::slice::from_raw_parts(c.blob, c.blob_size as usize).to_vec());
        CredFree(credential.cast());
        blob
    }
}
