//! OCR copy: the user selects an area with the system `screencapture -i`, and the
//! text in it is read with the Vision framework. Images of the history are read the same way.

use objc2::rc::autoreleasepool;
use objc2::AnyThread;
use objc2_foundation::{NSArray, NSDictionary, NSString, NSURL};
use objc2_vision::{
    VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicI32, Ordering};

/// The running `screencapture`, so that quitting can stop it before it writes a file
/// nobody will delete. 0 when none.
static CAPTURE_PID: AtomicI32 = AtomicI32::new(0);

// Declared here because core-graphics 0.24 reads the C `bool` result as a 32-bit int.
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

/// Whether Screen Recording is allowed, without asking.
pub fn screen_capture_preflight() -> bool {
    // SAFETY: plain query with no arguments.
    unsafe { CGPreflightScreenCaptureAccess() }
}

/// Without Screen Recording permission `screencapture` still "succeeds" but the
/// image holds only the wallpaper, so OCR would silently find nothing.
/// The first call shows the system prompt; later calls only report.
pub fn screen_capture_allowed() -> bool {
    // SAFETY: plain queries with no arguments.
    unsafe { CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() }
}

/// The capture may show passwords that were on screen; it must not outlive the OCR.
struct RemoveOnDrop<'a>(&'a Path);

impl Drop for RemoveOnDrop<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0);
    }
}

/// Lets the user select an area, captured to `path` (deleted afterwards), and returns
/// the lines in it. None when the selection was cancelled (Esc).
pub fn capture_text(path: &Path) -> Result<Option<Vec<String>>, String> {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        // Otherwise a cancelled selection would OCR the previous capture.
        Err(e) => return Err(format!("Cannot remove the previous capture: {e}")),
    }
    let _cleanup = RemoveOnDrop(path);
    // -x: no shutter sound, -o: no window shadow when a window is picked with Space.
    let mut child = Command::new("/usr/sbin/screencapture")
        .args(["-i", "-x", "-o"])
        .arg(path)
        .spawn()
        .map_err(|e| format!("Cannot run screencapture: {e}"))?;
    CAPTURE_PID.store(child.id() as i32, Ordering::SeqCst);
    let status = child.wait();
    CAPTURE_PID.store(0, Ordering::SeqCst);
    let status = status.map_err(|e| format!("screencapture failed: {e}"))?;
    // A cancelled selection exits non-zero on some macOS versions and 0 with no file on others.
    if !status.success() || !path.exists() {
        return Ok(None);
    }
    recognize_text(path).map(Some)
}

/// Stops a capture in progress; it exits without writing the image.
pub fn stop_capture() {
    let pid = CAPTURE_PID.swap(0, Ordering::SeqCst);
    if pid > 0 {
        // SAFETY: plain signal; the pid is cleared as soon as the child is reaped,
        // so it still names our own child here.
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
}

/// Recognised lines, in the order Vision reports them (in practice top to bottom).
pub fn recognize_text(path: &Path) -> Result<Vec<String>, String> {
    let path = path.to_str().ok_or("The image path is not UTF-8")?;
    // Called from a plain thread, which has no autorelease pool of its own.
    autoreleasepool(|_| {
        let url = NSURL::fileURLWithPath(&NSString::from_str(path));
        // SAFETY: an empty options dictionary is valid for any image.
        let handler = unsafe {
            VNImageRequestHandler::initWithURL_options(
                VNImageRequestHandler::alloc(),
                &url,
                &NSDictionary::new(),
            )
        };
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        request.setUsesLanguageCorrection(true);
        request.setRecognitionLanguages(&NSArray::from_retained_slice(&[
            NSString::from_str("ja"),
            NSString::from_str("en"),
        ]));
        let as_request: &VNRequest = &request;
        handler
            .performRequests_error(&NSArray::from_slice(&[as_request]))
            .map_err(|e| format!("Text recognition failed: {}", e.localizedDescription()))?;
        let Some(results) = request.results() else {
            return Ok(Vec::new());
        };
        Ok(results
            .iter()
            .filter_map(|o| o.topCandidates(1).firstObject())
            .map(|c| c.string().to_string())
            .collect())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_english_and_japanese_lines_top_to_bottom() {
        // Arrange
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ocr-sample.png");
        // Act
        let lines = recognize_text(&path).unwrap();
        // Assert
        assert_eq!(lines, vec!["Hello Stashling", "クリップボード履歴"]);
    }

    #[test]
    fn unreadable_image_is_an_error() {
        // Act
        let r = recognize_text(Path::new("/nonexistent/stashling-ocr.png"));
        // Assert
        assert!(r.unwrap_err().starts_with("Text recognition failed"));
    }
}
