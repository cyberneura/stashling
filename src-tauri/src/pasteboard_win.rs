//! Windows clipboard access (read, write, sequence number) and paste simulation.
//! The counterpart of `pasteboard.rs`, with the same functions.

use crate::source_app::SourceApp;
use std::borrow::Cow;
use std::ffi::c_void;
use std::sync::atomic::{AtomicI32, AtomicPtr, Ordering};
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW,
};
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC,
    VK_CONTROL,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow,
};

/// Formats password managers add so clipboard tools do not keep secrets
/// (https://learn.microsoft.com/windows/win32/dataxchg/clipboard-formats#cloud-clipboard-and-clipboard-history-formats).
const SKIP_FORMATS: &[&str] = &["ExcludeClipboardContentFromMonitorProcessing", "Clipboard Viewer Ignore"];
/// A DWORD; 0 asks to be left out of clipboard histories.
const FORMAT_CAN_INCLUDE: &str = "CanIncludeInClipboardHistory";
const KEY_V: u16 = 0x56;

pub enum Content {
    Text(String),
    Png {
        bytes: Vec<u8>,
        width: i64,
        height: i64,
    },
}

/// The window that was in front the last time another app was, for `activate_pid`.
static TARGET_WINDOW: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static TARGET_PID: AtomicI32 = AtomicI32::new(-1);

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn change_count() -> isize {
    // SAFETY: takes no arguments.
    unsafe { GetClipboardSequenceNumber() as isize }
}

fn format_available(name: &str) -> Option<u32> {
    // SAFETY: `wide` is NUL-terminated and lives across the call.
    let format = unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) };
    // SAFETY: takes a format id only.
    (format != 0 && unsafe { IsClipboardFormatAvailable(format) } != 0).then_some(format)
}

/// Whether the copy asks not to be recorded. A marker that cannot be read counts as a yes.
fn marked_secret() -> bool {
    if SKIP_FORMATS.iter().any(|name| format_available(name).is_some()) {
        return true;
    }
    let Some(format) = format_available(FORMAT_CAN_INCLUDE) else {
        return false;
    };
    // SAFETY: the clipboard is closed again on every path, and the data is only read while
    // it is locked and within the size the system reports.
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return true;
        }
        let data = GetClipboardData(format);
        let mut include = 0u32;
        if !data.is_null() && GlobalSize(data) >= std::mem::size_of::<u32>() {
            let value = GlobalLock(data).cast::<u32>();
            if !value.is_null() {
                include = value.read_unaligned();
                GlobalUnlock(data);
            }
        }
        CloseClipboard();
        include == 0
    }
}

/// Reads the clipboard as of sequence number `expected`. Returns None for secrets,
/// empty content, unsupported types, or when the clipboard changed while reading
/// (the secret markers checked first might not belong to the data read later).
/// Text wins over images (rich text copies often carry both).
pub fn read(expected: isize) -> Option<Content> {
    let content = read_unchecked();
    if change_count() != expected {
        return None;
    }
    content
}

fn read_unchecked() -> Option<Content> {
    if marked_secret() {
        return None;
    }
    let mut clipboard = arboard::Clipboard::new().ok()?;
    if let Ok(text) = clipboard.get_text() {
        if !text.trim().is_empty() {
            return Some(Content::Text(text));
        }
    }
    let image = clipboard.get_image().ok()?;
    let (width, height) = (u32::try_from(image.width).ok()?, u32::try_from(image.height).ok()?);
    let bytes = encode_png(image.bytes.into_owned(), width, height)?;
    Some(Content::Png {
        bytes,
        width: width.into(),
        height: height.into(),
    })
}

fn encode_png(rgba: Vec<u8>, width: u32, height: u32) -> Option<Vec<u8>> {
    let image = image::RgbaImage::from_raw(width, height, rgba)?;
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

fn decode_png(bytes: &[u8]) -> Result<image::RgbaImage, String> {
    image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map(|image| image.into_rgba8())
        .map_err(|e| format!("Cannot read the stored image: {e}"))
}

/// Writes content and returns the new sequence number.
pub fn write(content: &Content) -> Result<isize, String> {
    let failed = |e: arboard::Error| format!("Could not write to the clipboard: {e}");
    let mut clipboard = arboard::Clipboard::new().map_err(failed)?;
    match content {
        Content::Text(text) => clipboard.set_text(text.as_str()),
        Content::Png { bytes, .. } => {
            let image = decode_png(bytes)?;
            clipboard.set_image(arboard::ImageData {
                width: image.width() as usize,
                height: image.height() as usize,
                bytes: Cow::Owned(image.into_raw()),
            })
        }
    }
    .map_err(failed)?;
    Ok(change_count())
}

fn foreground() -> (*mut c_void, i32) {
    // SAFETY: `pid` outlives the call; a null window is handled.
    unsafe {
        let window = GetForegroundWindow();
        if window.is_null() {
            return (window, -1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(window, &mut pid);
        (window, if pid == 0 { -1 } else { pid as i32 })
    }
}

/// The frontmost app (the copy source when called right after a change).
pub fn frontmost_app() -> Option<SourceApp> {
    let (_, pid) = foreground();
    if pid <= 0 {
        return None;
    }
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    // SAFETY: the handle is checked and closed; `path` holds `len` units.
    let found = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32);
        if process.is_null() {
            return None;
        }
        let found = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) != 0;
        CloseHandle(process);
        found
    };
    if !found {
        return None;
    }
    let path = std::path::PathBuf::from(String::from_utf16_lossy(&path[..len as usize]));
    Some(SourceApp {
        name: path.file_stem()?.to_string_lossy().into_owned(),
        id: path.file_name().map(|name| name.to_string_lossy().into_owned()),
    })
}

/// Process id of the frontmost app, or -1.
pub fn frontmost_pid() -> i32 {
    let (window, pid) = foreground();
    // The history panel takes the focus on Windows, so the window to paste into is the last
    // one that was in front before Stashling.
    if pid > 0 && pid as u32 != std::process::id() {
        TARGET_WINDOW.store(window, Ordering::SeqCst);
        TARGET_PID.store(pid, Ordering::SeqCst);
    }
    pid
}

/// Brings back the window of `pid` that `frontmost_pid` last saw in front.
pub fn activate_pid(pid: i32) {
    if TARGET_PID.load(Ordering::SeqCst) != pid {
        return;
    }
    // SAFETY: a window that no longer exists makes the call fail, nothing more.
    unsafe { SetForegroundWindow(TARGET_WINDOW.load(Ordering::SeqCst)) };
}

/// Windows asks for no permission to send keys.
pub fn accessibility_trusted(_prompt: bool) -> bool {
    true
}

/// One key press or release, as if typed on the keyboard.
pub fn send_key(key: u16, down: bool) -> Result<(), String> {
    // SAFETY: `input` is a complete keyboard INPUT and its size is passed.
    let sent = unsafe {
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: key,
                    // Remote desktop and VNC viewers read the scan code, not the virtual key.
                    wScan: MapVirtualKeyW(key.into(), MAPVK_VK_TO_VSC) as u16,
                    dwFlags: if down { 0 } else { KEYEVENTF_KEYUP },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        SendInput(1, &input, std::mem::size_of::<INPUT>() as i32)
    };
    if sent == 1 {
        Ok(())
    } else {
        Err("Windows blocked the key press".into())
    }
}

/// Sends Ctrl+V to the focused app.
pub fn send_paste_shortcut() -> Result<(), String> {
    let pressed = send_key(VK_CONTROL, true).and_then(|()| send_key(KEY_V, true));
    // Released even when a press failed, so Ctrl never stays held down.
    let released = send_key(KEY_V, false);
    let unheld = send_key(VK_CONTROL, false);
    pressed.and(released).and(unheld)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_survives_the_conversion_to_pixels_and_back() {
        // Arrange
        let pixels = vec![255, 0, 0, 255, 0, 255, 0, 128];
        // Act
        let png = encode_png(pixels.clone(), 2, 1).unwrap();
        let image = decode_png(&png).unwrap();
        // Assert
        assert_eq!((image.width(), image.height()), (2, 1));
        assert_eq!(image.into_raw(), pixels);
    }

    #[test]
    fn pixels_that_do_not_fill_the_size_are_refused() {
        assert!(encode_png(vec![0; 7], 2, 1).is_none());
    }
}
