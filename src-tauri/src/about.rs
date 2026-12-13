//! Version and build time for the About pane.

use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AboutInfo {
    version: String,
    /// Seconds since 1970 (UTC); the page formats it in local time.
    built_at: i64,
    /// Time zone abbreviation at `built_at` from the system tz data. `Intl` in WebKit
    /// gives `GMT+9` instead of `JST` when the display language is English.
    zone: Option<String>,
}

pub fn info(version: String) -> AboutInfo {
    let built_at = env!("STASHLING_BUILT_AT").parse().unwrap_or(0);
    AboutInfo {
        version,
        built_at,
        zone: zone_abbreviation(built_at),
    }
}

/// The C runtime on Windows has no abbreviations (its names are like "Tokyo Standard Time"),
/// so the page falls back to `Intl`.
#[cfg(not(unix))]
fn zone_abbreviation(_epoch: i64) -> Option<String> {
    None
}

#[cfg(unix)]
fn zone_abbreviation(epoch: i64) -> Option<String> {
    let time = epoch as libc::time_t;
    // SAFETY: `tm` is plain data for which all zeroes is valid, and `localtime_r` only writes to it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the call.
    if unsafe { libc::localtime_r(&time, &mut tm) }.is_null() || tm.tm_zone.is_null() {
        return None;
    }
    // SAFETY: `tm_zone` is a NUL-terminated name in the C library's time zone data.
    let name = unsafe { std::ffi::CStr::from_ptr(tm.tm_zone) }.to_str().ok()?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn zone_abbreviation_is_short_and_has_no_spaces() {
        // Act
        let zone = zone_abbreviation(1_796_000_000).unwrap();
        // Assert
        assert!(!zone.is_empty() && zone.len() <= 6, "{zone}");
        assert!(!zone.contains(' '));
    }
}
