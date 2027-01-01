//! OCR exists only on macOS (it uses `screencapture` and Vision). These keep the callers free of
//! platform checks. The hotkey is never registered and the panel has no button for either.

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

pub fn recognize_text(_path: &Path) -> Result<Vec<String>, String> {
    Err("Reading text from an image is available on macOS only".into())
}

pub fn stop_capture() {}
