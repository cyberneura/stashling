//! "Launch at Login" through the user's `Run` registry key.
//!
//! As on macOS the OS owns the state, so it is read back instead of being stored by the app.

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE: &str = "Stashling";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn is_enabled() -> bool {
    // SAFETY: the strings are NUL-terminated and no data is requested.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(RUN_KEY).as_ptr(),
            wide(VALUE).as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    status == ERROR_SUCCESS
}

/// Windows has no state that waits for the user's approval.
pub fn requires_approval() -> bool {
    false
}

pub fn set_enabled(on: bool) -> Result<(), String> {
    let (key, value) = (wide(RUN_KEY), wide(VALUE));
    let status = if on {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let command = wide(&format!("\"{}\"", exe.display()));
        // SAFETY: the strings are NUL-terminated and the byte count matches `command`.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                REG_SZ,
                command.as_ptr().cast(),
                std::mem::size_of_val(command.as_slice()) as u32,
            )
        }
    } else if is_enabled() {
        // SAFETY: the strings are NUL-terminated.
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) }
    } else {
        ERROR_SUCCESS
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("Cannot change the startup setting (error {status})"))
    }
}

pub fn open_login_items_settings() {}
