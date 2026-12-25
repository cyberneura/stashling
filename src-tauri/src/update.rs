//! Check for Updates… in the menu bar icon's menu (tauri-plugin-updater, all in Rust: the web view
//! has no updater permission). There is no automatic check.

use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::Arc;
use std::time::Duration;

use tauri::menu::MenuItem;
use tauri::{AppHandle, Manager, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_updater::UpdaterExt;

pub const MENU_ID: &str = "check_for_updates";
const IDLE_LABEL: &str = "Check for Updates…";
// The plugin has no timeout by default, so a stalled connection leaves the menu disabled for good.
// reqwest's timeout covers the whole request until the body is read, so the download one is long
// enough to finish on a slow line
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// The menu item doubles as the progress display: nothing else is on screen during the download,
/// and keeping it disabled stops a second run from starting
struct UpdateMenu {
    item: MenuItem<tauri::Wry>,
    busy: AtomicBool,
}

impl UpdateMenu {
    fn show(&self, text: &str, enabled: bool) {
        let _ = self.item.set_text(text);
        let _ = self.item.set_enabled(enabled);
    }
}

pub fn menu_item(app: &AppHandle) -> tauri::Result<MenuItem<tauri::Wry>> {
    let item = MenuItem::with_id(app, MENU_ID, IDLE_LABEL, true, None::<&str>)?;
    app.manage(UpdateMenu {
        item: item.clone(),
        busy: AtomicBool::new(false),
    });
    Ok(item)
}

/// The dialogs go where quit.rs puts the ⌘Q question: a sheet on the normal window the user is in,
/// otherwise a free-standing alert. Never the history panel (an NSPanel that hides when it loses
/// the focus, so it cannot carry a sheet), and never a window that already shows a sheet (a save
/// panel), where this one would wait unseen behind it
#[cfg(target_os = "macos")]
fn pick_parent(app: &AppHandle) -> Option<WebviewWindow> {
    app.webview_windows()
        .into_values()
        .filter(|window| window.label() != crate::MAIN)
        .find(|window| {
            window.is_visible().unwrap_or(false) && window.is_focused().unwrap_or(false)
        })
        .filter(|window| !crate::quit::has_sheet(window))
}

/// rfd on Windows creates the dialog on a worker thread from the owner's HWND, so an owner window
/// closed in between makes the dialog fail, which rfd reports as Cancel. The tray icon's menu
/// leaves no window focused anyway
#[cfg(not(target_os = "macos"))]
fn pick_parent(_: &AppHandle) -> Option<WebviewWindow> {
    None
}

/// The parent is picked and the dialog started in one main-thread closure: AppKit's attachedSheet
/// may only be read there, and the dialog keeps the parent's raw handle, so the window must not get
/// a chance to close (or to begin another sheet) in between. On the main thread the dialog plugin
/// and rfd begin the dialog before `show` returns
pub fn present(
    app: &AppHandle,
    text: String,
    title: &str,
    kind: MessageDialogKind,
    buttons: MessageDialogButtons,
    answered: impl FnOnce(bool) + Send + 'static,
) {
    let handle = app.clone();
    let title = title.to_string();
    let _ = app.run_on_main_thread(move || {
        let mut dialog = handle
            .dialog()
            .message(text)
            .title(title)
            .kind(kind)
            .buttons(buttons);
        if let Some(window) = pick_parent(&handle) {
            dialog = dialog.parent(&window);
        }
        dialog.show(answered);
    });
}

pub fn inform(app: &AppHandle, text: String, title: &str, kind: MessageDialogKind) {
    present(app, text, title, kind, MessageDialogButtons::Ok, |_| {});
}

pub fn check(app: &AppHandle) {
    let Some(state) = app.try_state::<UpdateMenu>() else {
        return;
    };
    // Clicks queued before the item was disabled must not start a second run
    if state.busy.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let outcome = run(&app).await;
        let state = app.state::<UpdateMenu>();
        state.show(IDLE_LABEL, true);
        state.busy.store(false, Ordering::Release);
        if let Err(failure) = outcome {
            let quit = failure.quit;
            let quitting = app.clone();
            present(
                &app,
                failure.message,
                "Could not update Stashling",
                MessageDialogKind::Error,
                MessageDialogButtons::Ok,
                move |_| {
                    if quit {
                        quitting.exit(0);
                    }
                },
            );
        }
    });
}

struct Failure {
    message: String,
    /// The app has already been torn down for the installer (Windows), so it cannot go on
    quit: bool,
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Failure {
            message,
            quit: false,
        }
    }
}

/// For an executable outside `<name>.app/Contents/MacOS` (`pnpm tauri dev`), the plugin would
/// replace the executable's directory (target/debug) with the new app bundle
#[cfg(target_os = "macos")]
fn in_app_bundle() -> bool {
    let Ok(exe) = tauri::utils::platform::current_exe() else {
        return false;
    };
    let macos = exe.parent();
    let contents = macos.and_then(|p| p.parent());
    let bundle = contents.and_then(|p| p.parent());
    macos.and_then(|p| p.file_name()).is_some_and(|n| n == "MacOS")
        && contents.and_then(|p| p.file_name()).is_some_and(|n| n == "Contents")
        && bundle.and_then(|p| p.extension()).is_some_and(|e| e == "app")
}

async fn run(app: &AppHandle) -> Result<(), Failure> {
    let state = app.state::<UpdateMenu>();
    state.show("Checking for Updates…", false);

    let builder = app.updater_builder().timeout(CHECK_TIMEOUT);
    // The plugin tears the app down (tray icon, single-instance lock) before it starts the
    // installer. If starting it then fails, the app cannot carry on, so it has to quit.
    // The plugin calls this on the download's worker thread, but the tray icon's window and the
    // single-instance mutex belong to the main thread, where Windows lets them be destroyed and
    // released
    #[cfg(windows)]
    let torn_down = Arc::new(AtomicBool::new(false));
    #[cfg(windows)]
    let builder = {
        let handle = app.clone();
        let torn_down = torn_down.clone();
        builder.on_before_exit(move || {
            torn_down.store(true, Ordering::SeqCst);
            let (tx, rx) = std::sync::mpsc::channel();
            let app = handle.clone();
            let dispatched = handle.run_on_main_thread(move || {
                app.cleanup_before_exit();
                let _ = tx.send(());
            });
            if dispatched.is_ok() {
                let _ = rx.recv();
            } else {
                handle.cleanup_before_exit();
            }
        })
    };
    let update = builder
        .build()
        .map_err(|e| format!("Could not check for updates: {e}"))?
        .check()
        .await
        .map_err(|e| format!("Could not check for updates: {e}"))?;
    let Some(mut update) = update else {
        let current = app.package_info().version.to_string();
        inform(
            app,
            format!("Stashling {current} is the newest version."),
            "You're up to date",
            MessageDialogKind::Info,
        );
        return Ok(());
    };

    #[cfg(target_os = "macos")]
    if !in_app_bundle() {
        return Err(format!(
            "Stashling {} is available, but this copy does not run from Stashling.app, so it cannot be replaced.",
            update.version
        )
        .into());
    }

    let question = format!(
        "Stashling {} is available. You have {}.\n\nDownload it, install it and restart Stashling now?",
        update.version, update.current_version
    );
    let (tx, rx) = tokio::sync::oneshot::channel();
    present(
        app,
        question,
        "A new version of Stashling is available",
        MessageDialogKind::Info,
        MessageDialogButtons::OkCancelCustom("Install and Restart".into(), "Later".into()),
        move |install| {
            let _ = tx.send(install);
        },
    );
    if !rx.await.unwrap_or(false) {
        return Ok(());
    }

    update.timeout = Some(DOWNLOAD_TIMEOUT);
    state.show("Downloading Update…", false);
    let mut received: u64 = 0;
    let mut shown_percent = None;
    // On Windows this does not return once the installer has started: the plugin exits the process
    // and the NSIS installer starts Stashling again when it is done
    let installed = update
        .download_and_install(
            |chunk, total| {
                received += chunk as u64;
                let Some(total) = total.filter(|t| *t > 0) else {
                    return;
                };
                let percent = (received * 100 / total).min(100);
                if shown_percent != Some(percent) {
                    shown_percent = Some(percent);
                    state.show(&format!("Downloading Update… {percent}%"), false);
                }
            },
            || state.show("Installing Update…", false),
        )
        .await;
    if let Err(e) = installed {
        #[cfg(windows)]
        let quit = torn_down.load(Ordering::SeqCst);
        #[cfg(not(windows))]
        let quit = false;
        let mut message = format!("Could not install Stashling {}: {e}", update.version);
        if quit {
            message.push_str("\n\nStashling quits now. Start it again to go on using it.");
        }
        return Err(Failure { message, quit });
    }

    // Stashling opens nothing that a relaunch would have to bring back, so the launch arguments
    // are right. restart() runs the RunEvent::Exit cleanup and releases the single-instance lock
    // before starting the new process, which would otherwise hand itself to this one and exit
    app.restart();
}
