//! Types text as individual key presses, for targets that do not accept a paste
//! (VNC viewers, password prompts). Ported from the `pbtype` script
//! (`~/home-files/python/keystoroke-paste/slow_typer.py`).
//!
//! Slow VNC links can turn upper case into lower case when Shift is released
//! before the character key arrives, so Shift is pressed first, held across the
//! key, released last, and the key events also carry the Shift flag.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Hold time between key down and key up.
const KEY_HOLD: Duration = Duration::from_millis(50);
/// Gap between Shift and the character key.
const MODIFIER_GAP: Duration = Duration::from_millis(30);
#[cfg(target_os = "macos")]
const SHIFT: u16 = 56;

/// macOS virtual key code (US layout) and whether Shift is needed.
/// On Windows only the set of characters is used (`typeable`); the keys come from the active layout.
pub fn key_for(c: char) -> Option<(u16, bool)> {
    let plain = |code| Some((code, false));
    let shifted = |code| Some((code, true));
    match c {
        'a' => plain(0),
        's' => plain(1),
        'd' => plain(2),
        'f' => plain(3),
        'h' => plain(4),
        'g' => plain(5),
        'z' => plain(6),
        'x' => plain(7),
        'c' => plain(8),
        'v' => plain(9),
        'b' => plain(11),
        'q' => plain(12),
        'w' => plain(13),
        'e' => plain(14),
        'r' => plain(15),
        'y' => plain(16),
        't' => plain(17),
        'o' => plain(31),
        'u' => plain(32),
        'i' => plain(34),
        'p' => plain(35),
        'l' => plain(37),
        'j' => plain(38),
        'k' => plain(40),
        'n' => plain(45),
        'm' => plain(46),
        'A'..='Z' => key_for(c.to_ascii_lowercase()).map(|(code, _)| (code, true)),
        '1' => plain(18),
        '2' => plain(19),
        '3' => plain(20),
        '4' => plain(21),
        '6' => plain(22),
        '5' => plain(23),
        '=' => plain(24),
        '9' => plain(25),
        '7' => plain(26),
        '-' => plain(27),
        '8' => plain(28),
        '0' => plain(29),
        ']' => plain(30),
        '[' => plain(33),
        '\'' => plain(39),
        ';' => plain(41),
        '\\' => plain(42),
        ',' => plain(43),
        '/' => plain(44),
        '.' => plain(47),
        '`' => plain(50),
        ' ' => plain(49),
        '\n' => plain(36),
        '\t' => plain(48),
        '!' => shifted(18),
        '@' => shifted(19),
        '#' => shifted(20),
        '$' => shifted(21),
        '^' => shifted(22),
        '%' => shifted(23),
        '+' => shifted(24),
        '(' => shifted(25),
        '&' => shifted(26),
        '_' => shifted(27),
        '*' => shifted(28),
        ')' => shifted(29),
        '}' => shifted(30),
        '{' => shifted(33),
        '"' => shifted(39),
        ':' => shifted(41),
        '|' => shifted(42),
        '<' => shifted(43),
        '?' => shifted(44),
        '>' => shifted(47),
        '~' => shifted(50),
        _ => None,
    }
}

/// Whether every character can be typed (CR is typed as Return, see `normalize`).
pub fn typeable(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c == '\r' || key_for(c).is_some())
}

/// CRLF and lone CR become one Return each.
pub fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(target_os = "macos")]
fn event(code: u16, down: bool, shift: bool) -> Result<core_graphics::event::CGEvent, String> {
    use core_graphics::event::{CGEvent, CGEventFlags};
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState)
        .map_err(|_| "CGEventSource failed".to_string())?;
    let event = CGEvent::new_keyboard_event(source, code, down)
        .map_err(|_| "CGEvent failed".to_string())?;
    event.set_flags(if shift {
        CGEventFlags::CGEventFlagShift
    } else {
        CGEventFlags::CGEventFlagNull
    });
    Ok(event)
}

#[cfg(target_os = "macos")]
fn type_char(c: char) -> Result<(), String> {
    use core_graphics::event::CGEventTapLocation::HID;
    let Some((code, shift)) = key_for(c) else {
        return Ok(());
    };
    // Every event is built before the first is posted: a failure halfway would
    // otherwise leave Shift or the key held down in the target.
    let key_down = event(code, true, shift)?;
    let key_up = event(code, false, shift)?;
    let shift_events = if shift {
        Some((event(SHIFT, true, true)?, event(SHIFT, false, false)?))
    } else {
        None
    };
    if let Some((down, _)) = &shift_events {
        down.post(HID);
        std::thread::sleep(MODIFIER_GAP);
    }
    key_down.post(HID);
    std::thread::sleep(KEY_HOLD);
    key_up.post(HID);
    if let Some((_, up)) = &shift_events {
        std::thread::sleep(MODIFIER_GAP);
        up.post(HID);
    }
    Ok(())
}

/// The key for `c` on the active keyboard layout, and whether it needs Shift.
#[cfg(windows)]
fn windows_key(c: char) -> Result<(u16, bool), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VkKeyScanW, VK_RETURN, VK_TAB};
    match c {
        '\n' => return Ok((VK_RETURN, false)),
        '\t' => return Ok((VK_TAB, false)),
        _ => {}
    }
    // SAFETY: takes a UTF-16 unit and reads the thread's keyboard layout.
    let scanned = unsafe { VkKeyScanW(c as u16) };
    // The high byte holds the modifiers: 1 is Shift; Ctrl and Alt (AltGr) cannot be typed here.
    let (key, modifiers) = (scanned & 0xff, scanned >> 8);
    if scanned == -1 || modifiers & !1 != 0 {
        return Err(format!("The keyboard layout has no plain key for {c:?}"));
    }
    Ok((key as u16, modifiers & 1 != 0))
}

#[cfg(windows)]
fn type_char(c: char) -> Result<(), String> {
    use crate::pasteboard::send_key;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT;
    let (key, shift) = windows_key(c)?;
    if shift {
        send_key(VK_SHIFT, true)?;
        std::thread::sleep(MODIFIER_GAP);
    }
    // Shift and the key are released even when a step fails, so nothing stays held down.
    let typed = send_key(key, true).map(|()| std::thread::sleep(KEY_HOLD));
    let released = send_key(key, false);
    let unshifted = if shift {
        std::thread::sleep(MODIFIER_GAP);
        send_key(VK_SHIFT, false)
    } else {
        Ok(())
    };
    typed.and(released).and(unshifted)
}

/// Sleeps for `duration` unless `cancel` is set first. Returns false when cancelled.
pub fn wait(duration: Duration, cancel: &AtomicBool) -> bool {
    let deadline = Instant::now() + duration;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return false;
        }
        let now = Instant::now();
        if now >= deadline {
            return true;
        }
        std::thread::sleep((deadline - now).min(Duration::from_millis(50)));
    }
}

pub enum Typed {
    Done,
    Cancelled,
    /// `still_on_target` returned false: focus moved away, the rest was not typed.
    FocusLost,
}

/// Types `text` (see `normalize`), one character per `interval`. Before each
/// character `still_on_target` is asked, so keys stop as soon as the focus moves
/// to another app (the rest of a password must not land in a chat box).
pub fn type_text(
    text: &str,
    interval: Duration,
    cancel: &AtomicBool,
    still_on_target: impl Fn() -> bool,
) -> Result<Typed, String> {
    let text = normalize(text);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if cancel.load(Ordering::SeqCst) {
            return Ok(Typed::Cancelled);
        }
        if !still_on_target() {
            return Ok(Typed::FocusLost);
        }
        let started = Instant::now();
        type_char(c)?;
        if chars.peek().is_some() {
            if let Some(rest) = interval.checked_sub(started.elapsed()) {
                if !wait(rest, cancel) {
                    return Ok(Typed::Cancelled);
                }
            }
        }
    }
    Ok(Typed::Done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_printable_ascii_character_has_a_key() {
        // Arrange
        let printable: Vec<char> = (0x20u8..=0x7e).map(char::from).collect();
        // Act
        let missing: Vec<char> = printable.iter().copied().filter(|&c| key_for(c).is_none()).collect();
        // Assert
        assert!(missing.is_empty(), "no key for {missing:?}");
    }

    #[test]
    fn shift_is_used_for_upper_case_and_shifted_symbols_only() {
        assert_eq!(key_for('a'), Some((0, false)));
        assert_eq!(key_for('A'), Some((0, true)));
        assert_eq!(key_for('1'), Some((18, false)));
        assert_eq!(key_for('!'), Some((18, true)));
        assert_eq!(key_for('/'), Some((44, false)));
        assert_eq!(key_for('?'), Some((44, true)));
    }

    #[test]
    fn carriage_returns_become_single_returns() {
        assert_eq!(normalize("a\r\nb\rc\nd"), "a\nb\nc\nd");
    }

    #[test]
    fn wait_returns_early_when_cancelled() {
        // Arrange
        let cancel = AtomicBool::new(true);
        let started = Instant::now();
        // Act
        let finished = wait(Duration::from_secs(30), &cancel);
        // Assert
        assert!(!finished);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn non_ascii_text_is_not_typeable() {
        assert!(typeable("P@ssw0rd!\r\nnext\tline"));
        assert!(!typeable("パスワード"));
        assert!(!typeable("café"));
        assert!(!typeable(""));
    }
}
