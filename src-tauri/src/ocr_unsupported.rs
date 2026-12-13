//! OCR copy exists only on macOS (it uses `screencapture` and Vision). These keep the callers
//! free of platform checks; the hotkey is never registered, so `capture_text` is not reached.

use std::path::Path;

pub fn screen_capture_preflight() -> bool {
    false
}

pub fn screen_capture_allowed() -> bool {
    false
}

pub fn capture_text(_path: &Path) -> Result<Option<Vec<String>>, String> {
    Err("OCR copy is available on macOS only".into())
}

pub fn stop_capture() {}
