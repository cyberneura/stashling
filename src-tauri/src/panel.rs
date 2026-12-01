//! macOS: turns the history window into a nonactivating NSPanel.
//!
//! A hotkey cannot make an app frontmost, and if Stashling did become frontmost, the
//! synthesized ⌘V would land in Stashling itself. A nonactivating panel receives
//! keyboard input while the previous app stays active, so hiding the panel returns
//! input to that app and the paste goes where the user expects.
//! Tauri cannot create an NSPanel, so the NSWindow's class is swapped at runtime
//! (same approach as Flintkey).

use objc2::ffi::{class_getInstanceSize, object_setClass};
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
use objc2::{class, msg_send, sel};
use std::ffi::c_void;
use std::sync::OnceLock;

const STYLE_NONACTIVATING_PANEL: usize = 1 << 7;
/// All Spaces | stationary in Mission Control | above full-screen apps.
const COLLECTION_BEHAVIOR: usize = (1 << 0) | (1 << 4) | (1 << 8);
/// NSMainMenuWindowLevel + 1.
const LEVEL: isize = 25;

extern "C-unwind" fn can_become_key_window(_: &AnyObject, _: Sel) -> Bool {
    Bool::YES
}

fn panel_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| {
        let mut builder = ClassBuilder::new(c"StashlingHistoryPanel", class!(NSPanel))
            .expect("the class name is not taken");
        // SAFETY: `canBecomeKeyWindow` takes no arguments and returns BOOL.
        unsafe {
            builder.add_method(
                sel!(canBecomeKeyWindow),
                can_become_key_window as extern "C-unwind" fn(_, _) -> _,
            );
        }
        builder.register()
    })
}

/// Turns the window into a panel. Returns `true` on success.
///
/// # Safety
/// `ns_window` must be a live NSWindow; call on the main thread.
pub unsafe fn convert(ns_window: *mut c_void) -> bool {
    let window = ns_window.cast::<AnyObject>();
    // tao appends its own ivars to NSWindow; swapping is only safe if NSPanel adds none.
    let same_layout = unsafe {
        class_getInstanceSize(std::ptr::from_ref(class!(NSPanel)).cast())
            == class_getInstanceSize(std::ptr::from_ref(class!(NSWindow)).cast())
    };
    if !same_layout {
        return false;
    }
    unsafe {
        object_setClass(window.cast(), std::ptr::from_ref(panel_class()).cast());
        let style: usize = msg_send![window, styleMask];
        let _: () = msg_send![window, setStyleMask: style | STYLE_NONACTIVATING_PANEL];
        // NSPanel sets this flag only in its initializer, and setStyleMask: does not
        // touch it, so after the class swap a click on the panel would still activate
        // Stashling (and the ⌘V would land in it). Private, hence the check.
        let prevents_activation = sel!(_setPreventsActivation:);
        let responds: Bool = msg_send![window, respondsToSelector: prevents_activation];
        if responds.as_bool() {
            let _: () = msg_send![window, _setPreventsActivation: Bool::YES];
        }
        let _: () = msg_send![window, setCollectionBehavior: COLLECTION_BEHAVIOR];
        let _: () = msg_send![window, setLevel: LEVEL];
        // A panel hides when its app deactivates by default; this app never activates.
        let _: () = msg_send![window, setHidesOnDeactivate: false];
    }
    true
}

/// Shows the panel as the key window without activating the app.
///
/// # Safety
/// `ns_window` must have been passed to `convert`; call on the main thread.
pub unsafe fn show(ns_window: *mut c_void) {
    let window = ns_window.cast::<AnyObject>();
    unsafe {
        let _: () = msg_send![window, orderFrontRegardless];
        let _: () = msg_send![window, makeKeyWindow];
        // A key window whose first responder is not the web view drops key presses.
        let content: *mut AnyObject = msg_send![window, contentView];
        if let Some(web_view) = web_view_in(content) {
            let _: Bool = msg_send![window, makeFirstResponder: web_view];
        }
    }
}

unsafe fn web_view_in(view: *mut AnyObject) -> Option<*mut AnyObject> {
    if view.is_null() {
        return None;
    }
    let class = AnyClass::get(c"WKWebView")?;
    unsafe {
        let matches: Bool = msg_send![view, isKindOfClass: class];
        if matches.as_bool() {
            return Some(view);
        }
        let subviews: *mut AnyObject = msg_send![view, subviews];
        let count: usize = msg_send![subviews, count];
        (0..count).find_map(|index| {
            let child: *mut AnyObject = msg_send![subviews, objectAtIndex: index];
            web_view_in(child)
        })
    }
}
