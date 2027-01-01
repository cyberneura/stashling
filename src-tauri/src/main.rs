#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod ai;
mod chat_agent;
mod cli;
#[cfg(target_os = "macos")]
mod cli_install;
mod inbox;
mod config;
mod keytype;
mod licenses;
#[cfg(target_os = "macos")]
mod login_item;
#[cfg(windows)]
#[path = "login_item_win.rs"]
mod login_item;
#[cfg(target_os = "macos")]
mod panel;
#[cfg(target_os = "macos")]
mod ocr;
#[cfg(not(target_os = "macos"))]
#[path = "ocr_unsupported.rs"]
mod ocr;
mod qr;
#[cfg(target_os = "macos")]
mod quit;
#[cfg(target_os = "macos")]
mod pasteboard;
#[cfg(windows)]
#[path = "pasteboard_win.rs"]
mod pasteboard;
mod revolver;
mod settings;
mod source_app;
mod ssh_send;
mod store;
mod text_tools;
mod update;

use config::{Config, UserCommand};
use pasteboard::Content;
use revolver::Revolver;
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use source_app::SourceApp;
use store::{Item, NewContent, Store};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::TrayIconBuilder;
use tauri::{
    AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent, Wry,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

const MAIN: &str = "main";
/// The single chat window; `chat_agent` sends process output only here.
pub const CHAT_WINDOW: &str = "chat";
const EVENT_CHAT_ITEM: &str = "chat-item";
const PANEL_SIZE: (f64, f64) = (820.0, 520.0);
const EVENT_HISTORY_CHANGED: &str = "history-changed";
const EVENT_PANEL_SHOWN: &str = "panel-shown";
const EVENT_BUFFER_CHANGED: &str = "buffer-changed";
const EVENT_REVOLVER_CHANGED: &str = "revolver-changed";
const EVENT_PAUSED_CHANGED: &str = "paused-changed";
const KV_BUFFER: &str = "buffer";
const KV_BUFFER_ENABLED: &str = "buffer_enabled";
const KV_PAUSED: &str = "paused";
const OCR_CAPTURE_FILE: &str = "ocr-capture.png";

struct Hotkeys {
    main: Option<Shortcut>,
    revolver_next: Option<Shortcut>,
    revolver_prev: Option<Shortcut>,
    ocr: Option<Shortcut>,
}

struct AppState {
    store: Mutex<Store>,
    data_dir: PathBuf,
    images_dir: PathBuf,
    config: Mutex<Config>,
    /// Config including `config_override_command` output; resolved on first AI use.
    resolved_config: Mutex<Option<Config>>,
    /// Held while writing to the pasteboard so the watcher never sees our own
    /// write before `own_change` is updated.
    clip_lock: Mutex<()>,
    /// Change count produced by our own write; the watcher does not record it.
    own_change: AtomicIsize,
    buffer: Mutex<String>,
    buffer_enabled: AtomicBool,
    /// Copies are not recorded. Changed only while `clip_lock` is held.
    paused: AtomicBool,
    revolver: Mutex<Revolver>,
    tools: Mutex<Tools>,
    hotkeys: Mutex<Hotkeys>,
    panel: AtomicBool,
    has_key: AtomicBool,
    /// App that was frontmost when the panel opened; ⌘V is sent only if it still is.
    paste_target_pid: AtomicI32,
    /// Set while the "Type" action runs; setting `typing_cancel` stops it.
    typing: AtomicBool,
    typing_cancel: std::sync::Arc<AtomicBool>,
    /// Set from the OCR hotkey until the text is copied; a second press is ignored.
    ocr_running: AtomicBool,
}

struct TrayItems {
    pause: CheckMenuItem<Wry>,
    buffer: CheckMenuItem<Wry>,
    revolver_stop: MenuItem<Wry>,
    typing_stop: MenuItem<Wry>,
}

type CmdResult<T> = Result<T, String>;

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

// ---------------------------------------------------------------- pasteboard

fn write_clipboard(state: &AppState, content: &Content) -> CmdResult<isize> {
    let _guard = state.clip_lock.lock().unwrap();
    let count = pasteboard::write(content)?;
    state.own_change.store(count, Ordering::SeqCst);
    Ok(count)
}

fn item_content(item: &Item) -> CmdResult<Content> {
    match item.kind.as_str() {
        "image" => {
            let path = item.image_path.as_deref().ok_or("image path missing")?;
            let bytes = std::fs::read(path).map_err(err)?;
            Ok(Content::Png {
                bytes,
                width: item.width.unwrap_or(0),
                height: item.height.unwrap_or(0),
            })
        }
        _ => Ok(Content::Text(item.text.clone().unwrap_or_default())),
    }
}

fn record(app: &AppHandle, content: Content, source: Option<SourceApp>) {
    let state = app.state::<AppState>();
    let added = {
        let store = state.store.lock().unwrap();
        let result = match &content {
            Content::Text(text) => store.add(NewContent::Text(text), source.as_ref()),
            Content::Png {
                bytes,
                width,
                height,
            } => {
                let hash = store::sha256_hex(bytes);
                let path = state.images_dir.join(format!("{hash}.png"));
                if !path.exists() {
                    if let Err(e) = std::fs::write(&path, bytes) {
                        eprintln!("stashling: cannot save image: {e}");
                        return;
                    }
                }
                let path = path.to_string_lossy().into_owned();
                store.add(
                    NewContent::Image {
                        path: &path,
                        hash: &hash,
                        width: *width,
                        height: *height,
                    },
                    source.as_ref(),
                )
            }
        };
        let max = state.config.lock().unwrap().max_items.max(1);
        if let Ok(removed) = store.prune(max) {
            remove_unused_images(&store, removed);
        }
        result
    };
    if let Err(e) = added {
        eprintln!("stashling: cannot record: {e}");
        return;
    }
    if let Content::Text(text) = &content {
        if state.buffer_enabled.load(Ordering::SeqCst) {
            append_buffer(app, text);
        }
    }
    let _ = app.emit(EVENT_HISTORY_CHANGED, ());
}

fn remove_unused_images(store: &Store, paths: Vec<String>) {
    for p in paths {
        if !store.image_path_in_use(&p).unwrap_or(true) {
            let _ = std::fs::remove_file(&p);
        }
    }
}

/// Deletes the files in the images folder that no item uses, including any left by an
/// earlier deletion that failed. Compared by name, as the folder may have moved since the
/// path was stored. Call with the store locked: `record` writes the file before the row.
fn remove_orphan_images(store: &Store, images_dir: &Path) {
    let (Ok(used), Ok(files)) = (store.image_paths(), std::fs::read_dir(images_dir)) else {
        return;
    };
    let used: HashSet<_> = used
        .iter()
        .filter_map(|p| Path::new(p).file_name().map(ToOwned::to_owned))
        .collect();
    for file in files.flatten() {
        if !used.contains(&file.file_name()) {
            if let Err(e) = std::fs::remove_file(file.path()) {
                eprintln!("stashling: cannot delete an image: {e}");
            }
        }
    }
}

fn start_watcher(app: AppHandle) {
    std::thread::spawn(move || {
        let mut last = pasteboard::change_count();
        let mut expired_at = store::now_ms();
        loop {
            std::thread::sleep(Duration::from_millis(350));
            let state = app.state::<AppState>();
            // By the clock: a one-hour sleep would stand still while the computer sleeps.
            if (store::now_ms() - expired_at).abs() >= EXPIRY_INTERVAL_MS {
                expired_at = store::now_ms();
                expire_items(&app);
            }
            let pending = inbox::pending(&state.data_dir);
            if !pending.is_empty() {
                // Requests are handled on the main thread like clicks in the UI:
                // starting or stopping the revolver from this thread could
                // deadlock with the main thread over the hotkey lock.
                let handle = app.clone();
                let (done_tx, done_rx) = std::sync::mpsc::channel();
                let _ = app.run_on_main_thread(move || {
                    for path in pending {
                        let result = inbox::read_request(&path).and_then(|r| handle_request(&handle, r));
                        // Removed after handling, so a crash leaves it for the next start.
                        inbox::remove(&path);
                        if let Err(e) = result {
                            notify_error(&handle, format!("Command line request: {e}"));
                        }
                    }
                    let _ = done_tx.send(());
                });
                let _ = done_rx.recv_timeout(Duration::from_secs(30));
            }
            let count = {
                let _guard = state.clip_lock.lock().unwrap();
                let count = pasteboard::change_count();
                if count == last {
                    continue;
                }
                last = count;
                if count == state.own_change.load(Ordering::SeqCst) || state.paused.load(Ordering::SeqCst) {
                    continue;
                }
                count
            };
            let source = pasteboard::frontmost_app();
            let wanted = || {
                !state.paused.load(Ordering::SeqCst)
                    && !source_app::is_ignored(&state.config.lock().unwrap().ignored_apps, source.as_ref())
            };
            if !wanted() {
                continue;
            }
            if let Some(content) = pasteboard::read(count) {
                // Reading an image takes a while; it may have been paused or the app added meanwhile.
                if wanted() {
                    record(&app, content, source);
                }
            }
        }
    });
}

const EXPIRY_INTERVAL_MS: i64 = 60 * 60 * 1000;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// Deletes the items older than `keep_days`, if it is set.
fn expire_items(app: &AppHandle) {
    let state = app.state::<AppState>();
    let removed = {
        let store = state.store.lock().unwrap();
        // Held until the items are gone, so none is deleted by a limit that was just lifted.
        let cfg = state.config.lock().unwrap();
        let days = cfg.keep_days;
        if days <= 0 {
            return;
        }
        store
            .expire(store::now_ms().saturating_sub(days.saturating_mul(DAY_MS)))
            .map(|(count, images)| {
                remove_unused_images(&store, images);
                count
            })
    };
    match removed {
        Ok(0) => {}
        Ok(_) => {
            let _ = app.emit(EVENT_HISTORY_CHANGED, ());
        }
        Err(e) => eprintln!("stashling: cannot delete expired items: {e}"),
    }
}

#[derive(serde::Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum ClearRange {
    Minutes15,
    Hours24,
    All,
}

/// Asks, then deletes the history items of `range` except pinned ones. Only items counted
/// in the question are deleted, not what is copied (again) while it is open.
#[tauri::command]
fn clear_history(app: AppHandle, state: State<'_, AppState>, range: ClearRange) -> CmdResult<()> {
    use tauri_plugin_dialog::{MessageDialogButtons, MessageDialogKind};
    const TITLE: &str = "Clear History";
    let (since, scope) = match range {
        ClearRange::Minutes15 => (Some(15 * 60 * 1000), " copied in the last 15 minutes"),
        ClearRange::Hours24 => (Some(DAY_MS), " copied in the last 24 hours"),
        ClearRange::All => (None, ""),
    };
    let items = state
        .store
        .lock()
        .unwrap()
        .clearable(since.map(|ms| store::now_ms() - ms))
        .map_err(err)?;
    if items.is_empty() {
        let text = format!("There are no items{scope} to delete. Pinned items are kept.");
        update::inform(&app, text, TITLE, MessageDialogKind::Info);
        return Ok(());
    }
    let count = match (items.len(), range) {
        (1, _) => "1 item".to_string(),
        (n, ClearRange::All) => format!("all {n} items"),
        (n, _) => format!("{n} items"),
    };
    let handle = app.clone();
    update::present(
        &app,
        format!(
            "Delete {count}{scope}?\n\nThis cannot be undone. Only the history is cleared: pinned items, the copy buffer and the settings are kept."
        ),
        TITLE,
        MessageDialogKind::Warning,
        MessageDialogButtons::OkCancelCustom("Delete".into(), "Cancel".into()),
        move |confirmed| {
            if !confirmed {
                return;
            }
            // Rewriting the database can take a moment; keep it off the main thread.
            std::thread::spawn(move || {
                let state = handle.state::<AppState>();
                let cleared = {
                    let store = state.store.lock().unwrap();
                    store
                        .clear(&items)
                        .map(|()| remove_orphan_images(&store, &state.images_dir))
                };
                let _ = handle.emit(EVENT_HISTORY_CHANGED, ());
                if let Err(e) = cleared {
                    let text = format!("Could not clear the history: {e}");
                    update::inform(&handle, text, TITLE, MessageDialogKind::Error);
                }
            });
        },
    );
    Ok(())
}

fn clear_history_from_menu(app: &AppHandle, range: ClearRange) {
    if let Err(e) = clear_history(app.clone(), app.state(), range) {
        notify_error(app, format!("Could not clear the history: {e}"));
    }
}

/// Acts on a request from the `stashling` CLI.
fn handle_request(app: &AppHandle, request: inbox::Request) -> CmdResult<()> {
    let (labels, texts): (Vec<Option<String>>, Vec<String>) =
        request.entries.into_iter().map(|e| (e.label, e.text)).unzip();
    match request.action {
        inbox::Action::Add => {
            let state = app.state::<AppState>();
            add_texts(app, &state, &texts)?;
            // Repeated CLI adds would otherwise grow past max_items until the next
            // copy. Not done for split/join/translate results, whose source item
            // must stay even when the history is full.
            let store = state.store.lock().unwrap();
            let max = state.config.lock().unwrap().max_items.max(1);
            if let Ok(removed) = store.prune(max) {
                remove_unused_images(&store, removed);
            }
        }
        inbox::Action::Revolver => {
            open_tools_with(app, "revolver", texts, labels, false)?;
        }
        inbox::Action::Palette => {
            open_tools_with(app, "palette", texts, labels, false)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- pause

/// Stops or resumes recording copies; kept across restarts. What the user asks Stashling
/// itself to add (split, translate, OCR copy, the CLI) is still added. A copy counts as made
/// when the watcher notices it, so one made just before pausing may be left out too.
fn set_paused(app: &AppHandle, paused: bool) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let saved = state
        .store
        .lock()
        .unwrap()
        .kv_set(KV_PAUSED, if paused { "1" } else { "0" });
    // Without the saved state a restart would resume recording by itself, so pausing goes
    // ahead but the failure is reported.
    if paused || saved.is_ok() {
        let _guard = state.clip_lock.lock().unwrap();
        if !paused && state.paused.load(Ordering::SeqCst) {
            // The watcher may not have seen the last copy made while paused; treated as our
            // own change, it is not recorded now either.
            state.own_change.store(pasteboard::change_count(), Ordering::SeqCst);
        }
        state.paused.store(paused, Ordering::SeqCst);
    }
    let now = state.paused.load(Ordering::SeqCst);
    if let Some(items) = app.try_state::<TrayItems>() {
        let _ = items.pause.set_checked(now);
    }
    let _ = app.emit(EVENT_PAUSED_CHANGED, now);
    saved.map_err(|e| format!("Could not save whether recording is paused: {e}"))
}

#[tauri::command]
fn recording_paused(state: State<'_, AppState>) -> bool {
    state.paused.load(Ordering::SeqCst)
}

#[tauri::command]
fn recording_set_paused(app: AppHandle, paused: bool) -> CmdResult<()> {
    set_paused(&app, paused)
}

/// The apps in the history, to pick the ones not to record from.
#[tauri::command]
fn source_apps(state: State<'_, AppState>) -> CmdResult<Vec<SourceApp>> {
    state.store.lock().unwrap().source_apps().map_err(err)
}

// ---------------------------------------------------------------- copy buffer

fn append_buffer(app: &AppHandle, text: &str) {
    let state = app.state::<AppState>();
    {
        // Persist under the buffer lock so a concurrent save cannot be overtaken
        // by an older snapshot.
        let mut buf = state.buffer.lock().unwrap();
        if !buf.is_empty() && !buf.ends_with('\n') {
            buf.push('\n');
        }
        buf.push_str(text);
        if let Err(e) = state.store.lock().unwrap().kv_set(KV_BUFFER, &buf) {
            eprintln!("stashling: cannot save copy buffer: {e}");
        }
    }
    let _ = app.emit(EVENT_BUFFER_CHANGED, ());
}

fn set_buffer_enabled(app: &AppHandle, on: bool) {
    let state = app.state::<AppState>();
    state.buffer_enabled.store(on, Ordering::SeqCst);
    let _ = state
        .store
        .lock()
        .unwrap()
        .kv_set(KV_BUFFER_ENABLED, if on { "1" } else { "0" });
    if let Some(items) = app.try_state::<TrayItems>() {
        let _ = items.buffer.set_checked(on);
    }
    let _ = app.emit(EVENT_BUFFER_CHANGED, ());
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BufferState {
    text: String,
    enabled: bool,
}

#[tauri::command]
fn buffer_get(state: State<'_, AppState>) -> BufferState {
    BufferState {
        text: state.buffer.lock().unwrap().clone(),
        enabled: state.buffer_enabled.load(Ordering::SeqCst),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase", tag = "status")]
enum BufferSave {
    /// Saved; `text` is what was stored (edits plus copies that arrived meanwhile).
    Saved { text: String },
    /// The buffer was rewritten elsewhere since `base`; nothing was stored.
    Conflict { current: String },
}

/// Saves `text`, an edit of `base`. Copies appended since `base` are kept at the
/// end. The check and the write happen under the buffer lock so a copy that
/// arrives in between cannot be lost. `force` overwrites whatever is there.
#[tauri::command]
fn buffer_save(
    app: AppHandle,
    state: State<'_, AppState>,
    base: String,
    text: String,
    force: bool,
) -> CmdResult<BufferSave> {
    let result = {
        let mut buf = state.buffer.lock().unwrap();
        let merged = if force {
            Some(text)
        } else {
            text_tools::merge_appended(&base, &text, &buf)
        };
        match merged {
            Some(merged) => {
                state
                    .store
                    .lock()
                    .unwrap()
                    .kv_set(KV_BUFFER, &merged)
                    .map_err(err)?;
                *buf = merged.clone();
                BufferSave::Saved { text: merged }
            }
            None => BufferSave::Conflict {
                current: buf.clone(),
            },
        }
    };
    let _ = app.emit(EVENT_BUFFER_CHANGED, ());
    Ok(result)
}

#[tauri::command]
fn buffer_set_enabled(app: AppHandle, enabled: bool) {
    set_buffer_enabled(&app, enabled);
}

/// Asks for the destination here rather than taking a path from the WebView,
/// so the page cannot write anywhere the user did not pick.
#[tauri::command]
async fn buffer_export(app: AppHandle, default_name: String) -> CmdResult<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let picked = app
        .dialog()
        .file()
        .set_file_name(default_name)
        .blocking_save_file();
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    let text = app.state::<AppState>().buffer.lock().unwrap().clone();
    std::fs::write(&path, text).map_err(err)?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

#[tauri::command]
fn buffer_copy(state: State<'_, AppState>) -> CmdResult<()> {
    let text = state.buffer.lock().unwrap().clone();
    write_clipboard(&state, &Content::Text(text)).map(|_| ())
}

// ---------------------------------------------------------------- history commands

#[tauri::command]
fn list_items(
    state: State<'_, AppState>,
    query: String,
    filter: store::Filter,
    offset: i64,
    limit: i64,
) -> CmdResult<Vec<Item>> {
    state
        .store
        .lock()
        .unwrap()
        .list(&query, &filter, limit, offset)
        .map_err(err)
}

#[tauri::command]
fn get_item(state: State<'_, AppState>, id: i64) -> CmdResult<Option<Item>> {
    state.store.lock().unwrap().get(id).map_err(err)
}

fn load_item(state: &AppState, id: i64) -> CmdResult<Item> {
    state
        .store
        .lock()
        .unwrap()
        .get(id)
        .map_err(err)?
        .ok_or_else(|| "The item no longer exists".to_string())
}

/// Texts of the text items among `ids`, in that order. Images are skipped.
fn load_texts(state: &AppState, ids: &[i64]) -> CmdResult<Vec<String>> {
    let store = state.store.lock().unwrap();
    let mut texts = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(text) = store.get(*id).map_err(err)?.and_then(|item| item.text) {
            texts.push(text);
        }
    }
    if texts.is_empty() {
        return Err("None of the selected items is text".into());
    }
    Ok(texts)
}

fn load_text(state: &AppState, id: i64) -> CmdResult<String> {
    load_item(state, id)?
        .text
        .ok_or_else(|| "This action works on text items only".to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PasteOutcome {
    pasted: bool,
    notice: Option<String>,
}

/// Puts the item on the pasteboard and, for `paste`, types ⌘V into the app
/// that was frontmost before the panel appeared.
#[tauri::command]
fn paste_item(app: AppHandle, state: State<'_, AppState>, id: i64, paste: bool) -> CmdResult<PasteOutcome> {
    let item = load_item(&state, id)?;
    let count = write_clipboard(&state, &item_content(&item)?)?;
    let _ = state.store.lock().unwrap().move_item(id, None);
    let _ = app.emit(EVENT_HISTORY_CHANGED, ());
    finish_paste(&app, &state, count, paste)
}

/// Pastes the text items among `ids` as one text, one item per line, in the given order.
#[tauri::command]
fn paste_items(app: AppHandle, state: State<'_, AppState>, ids: Vec<i64>, paste: bool) -> CmdResult<PasteOutcome> {
    let texts = load_texts(&state, &ids)?;
    let count = write_clipboard(&state, &Content::Text(texts.join("\n")))?;
    finish_paste(&app, &state, count, paste)
}

/// After the clipboard holds what to paste (change count `count`): hides the
/// panel and, for `paste`, sends ⌘V to the app the panel was opened over.
fn finish_paste(app: &AppHandle, state: &AppState, count: isize, paste: bool) -> CmdResult<PasteOutcome> {
    if paste && !pasteboard::accessibility_trusted(false) {
        // Keep the panel open so the explanation can be read.
        pasteboard::accessibility_trusted(true);
        return Ok(PasteOutcome {
            pasted: false,
            notice: Some(
                "Copied. Allow Stashling in System Settings > Privacy & Security > Accessibility to paste automatically.".into(),
            ),
        });
    }
    hide_panel(app);
    if !paste {
        return Ok(PasteOutcome {
            pasted: false,
            notice: None,
        });
    }
    let target = state.paste_target_pid.load(Ordering::SeqCst);
    let app = app.clone();
    std::thread::spawn(move || {
        // Give the window server time to return key focus to the previous app.
        std::thread::sleep(Duration::from_millis(120));
        // Fallback for when the panel could not be made non-activating (see
        // panel::convert) and a click activated Stashling: hand activation back,
        // or the ⌘V would land in Stashling.
        if paste_target_lost_focus(target) && target > 0 {
            eprintln!("stashling: the paste target was not frontmost; activating pid {target}");
            let _ = app.run_on_main_thread(move || {
                // The user may have switched apps since the check above.
                if paste_target_lost_focus(target) {
                    pasteboard::activate_pid(target);
                }
            });
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(25));
                if pasteboard::frontmost_pid() == target {
                    // Key focus follows activation a little later.
                    std::thread::sleep(Duration::from_millis(50));
                    break;
                }
            }
        }
        // A ⌘V into a different app, or of different content, could leak the item.
        let (front, now) = (pasteboard::frontmost_pid(), pasteboard::change_count());
        if front != target || now != count {
            eprintln!(
                "stashling: paste skipped: frontmost pid {front} (expected {target}), clipboard change count {now} (expected {count})"
            );
            return;
        }
        if let Err(e) = pasteboard::send_paste_shortcut() {
            eprintln!("stashling: paste failed: {e}");
        }
    });
    Ok(PasteOutcome {
        pasted: true,
        notice: None,
    })
}

/// Whether focus has to be handed back to the app with pid `target` before the paste keys.
#[cfg(target_os = "macos")]
fn paste_target_lost_focus(_target: i32) -> bool {
    pasteboard::frontmost_pid() == std::process::id() as i32
}

/// The panel is an ordinary window on Windows and takes the focus itself; hiding it leaves
/// the choice of the next foreground window to the system, which may pick another one.
#[cfg(windows)]
fn paste_target_lost_focus(target: i32) -> bool {
    pasteboard::frontmost_pid() != target
}

#[tauri::command]
fn delete_items(app: AppHandle, state: State<'_, AppState>, ids: Vec<i64>) -> CmdResult<()> {
    let store = state.store.lock().unwrap();
    let images = store.delete_many(&ids).map_err(err)?;
    remove_unused_images(&store, images);
    drop(store);
    let _ = app.emit(EVENT_HISTORY_CHANGED, ());
    Ok(())
}

#[tauri::command]
fn delete_item(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let store = state.store.lock().unwrap();
    if let Some(path) = store.delete(id).map_err(err)? {
        remove_unused_images(&store, vec![path]);
    }
    drop(store);
    let _ = app.emit(EVENT_HISTORY_CHANGED, ());
    Ok(())
}

#[tauri::command]
fn update_item_text(app: AppHandle, state: State<'_, AppState>, id: i64, text: String) -> CmdResult<()> {
    state
        .store
        .lock()
        .unwrap()
        .update_text(id, &text)
        .map_err(err)?
        .ok_or("This item was deleted from the history. Copy the text to keep it.")?;
    let _ = app.emit(EVENT_HISTORY_CHANGED, ());
    Ok(())
}

#[tauri::command]
fn move_item(app: AppHandle, state: State<'_, AppState>, id: i64, above_id: Option<i64>) -> CmdResult<()> {
    state
        .store
        .lock()
        .unwrap()
        .move_item(id, above_id)
        .map_err(err)?;
    let _ = app.emit(EVENT_HISTORY_CHANGED, ());
    Ok(())
}

#[tauri::command]
fn pin_item(app: AppHandle, state: State<'_, AppState>, id: i64, pinned: bool) -> CmdResult<()> {
    {
        let store = state.store.lock().unwrap();
        if !store.set_pinned(id, pinned).map_err(err)? {
            return Err("The item no longer exists".into());
        }
        if !pinned {
            // The item counts toward the limit again.
            let max = state.config.lock().unwrap().max_items.max(1);
            if let Ok(removed) = store.prune(max) {
                remove_unused_images(&store, removed);
            }
        }
    }
    let _ = app.emit(EVENT_HISTORY_CHANGED, ());
    Ok(())
}

fn add_texts(app: &AppHandle, state: &AppState, texts: &[String]) -> CmdResult<Vec<Item>> {
    let items = state
        .store
        .lock()
        .unwrap()
        .add_many_at_top(texts)
        .map_err(err)?;
    let _ = app.emit(EVENT_HISTORY_CHANGED, ());
    Ok(items)
}

#[tauri::command]
fn add_text(app: AppHandle, state: State<'_, AppState>, text: String) -> CmdResult<Item> {
    add_texts(&app, &state, &[text])?
        .pop()
        .ok_or_else(|| "nothing added".into())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SplitResult {
    count: usize,
    /// The part that came first in the text, for the panel to select.
    first_id: i64,
}

#[tauri::command]
fn split_item(app: AppHandle, state: State<'_, AppState>, id: i64, mode: String) -> CmdResult<SplitResult> {
    let text = load_text(&state, id)?;
    let parts = match mode.as_str() {
        "paragraphs" => text_tools::split_paragraphs(&text),
        _ => text_tools::split_lines(&text),
    };
    if parts.len() < 2 {
        return Err("Nothing to split".into());
    }
    let items = add_texts(&app, &state, &parts)?;
    Ok(SplitResult {
        count: items.len(),
        first_id: items.first().ok_or("Nothing to split")?.id,
    })
}

/// Config with `config_override_command` applied, cached after the first load.
fn resolved_config(state: &AppState) -> CmdResult<Config> {
    if let Some(c) = state.resolved_config.lock().unwrap().clone() {
        return Ok(c);
    }
    let c = config::load_with_override(&config::config_path())?;
    *state.resolved_config.lock().unwrap() = Some(c.clone());
    Ok(c)
}

#[tauri::command]
fn reflow_text(text: String) -> String {
    text_tools::reflow(&text)
}

#[tauri::command]
fn unindent_text(text: String) -> String {
    text_tools::unindent(&text)
}

/// Joins wrapped lines locally, then lets the LLM clean up what reflow cannot judge.
#[tauri::command]
async fn smart_join_text(app: AppHandle, text: String) -> CmdResult<String> {
    let text = text_tools::reflow(&text);
    let cfg = tauri::async_runtime::spawn_blocking({
        let app = app.clone();
        move || resolved_config(&app.state::<AppState>())
    })
    .await
    .map_err(err)??;
    ai::complete(&cfg.ai, ai::JOIN_SYSTEM_PROMPT, &text).await
}

#[tauri::command]
fn qr_code_svg(state: State<'_, AppState>, id: i64) -> CmdResult<String> {
    qr::svg(&load_text(&state, id)?)
}

#[tauri::command]
async fn translate_item(app: AppHandle, id: i64) -> CmdResult<Item> {
    let state = app.state::<AppState>();
    let text = load_text(&state, id)?;
    let cfg = tauri::async_runtime::spawn_blocking({
        let app = app.clone();
        move || resolved_config(&app.state::<AppState>())
    })
    .await
    .map_err(err)??;
    let target = match cfg.ai.translate_to.as_deref() {
        Some(t) if !t.is_empty() && t != "auto" => t.to_string(),
        _ if text_tools::looks_japanese(&text) => "English".into(),
        _ => "Japanese".into(),
    };
    let out = ai::complete(&cfg.ai, &ai::translate_system_prompt(&target), &text).await?;
    add_texts(&app, &state, &[out])?
        .pop()
        .ok_or_else(|| "nothing added".into())
}

/// Adds the text in an image item as a new item. Only the stored file is read, so this needs
/// neither the Screen Recording permission nor `ocr_copy_enabled`.
#[tauri::command]
async fn image_text_item(app: AppHandle, id: i64) -> CmdResult<Item> {
    let state = app.state::<AppState>();
    let path = load_item(&state, id)?
        .image_path
        .ok_or("This action works on images only")?;
    let lines = tauri::async_runtime::spawn_blocking(move || {
        let path = Path::new(&path);
        if !path.exists() {
            return Err("The image file is no longer there".to_string());
        }
        ocr::recognize_text(path)
    })
    .await
    .map_err(err)??;
    let text = lines.join("\n");
    if text.trim().is_empty() {
        return Err("No text found in this image".into());
    }
    // Deleted meanwhile (e.g. by Clear History): its content must not come back as text.
    load_item(&state, id)?;
    add_texts(&app, &state, &[text])?
        .pop()
        .ok_or_else(|| "nothing added".into())
}

#[tauri::command]
fn chat_item(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    if cfg!(windows) {
        return Err("The AI chat is not available on Windows yet".into());
    }
    load_text(&state, id)?;
    // An open chat window switches to the new item instead of opening a second
    // one: the agent processes report to a single window.
    if let Some(window) = app.get_webview_window(CHAT_WINDOW) {
        window.emit_to(CHAT_WINDOW, EVENT_CHAT_ITEM, id).map_err(err)?;
    }
    open_aux_window(
        &app,
        CHAT_WINDOW.into(),
        format!("/chat/{id}"),
        "Stashling – Chat".into(),
        (620.0, 720.0),
    );
    Ok(())
}

/// Opens a link from a chat answer in the default browser. Only web links, so
/// a crafted answer cannot launch local files or apps.
#[tauri::command]
fn open_url(url: String) -> CmdResult<()> {
    let lower = url.to_ascii_lowercase();
    if !["https://", "http://", "mailto:"].iter().any(|p| lower.starts_with(p)) {
        return Err("Only web and mail links can be opened".into());
    }
    open_in_system(&url)
}

#[cfg(target_os = "macos")]
fn open_in_system(target: &str) -> CmdResult<()> {
    std::process::Command::new("open")
        .arg("--")
        .arg(target)
        .spawn()
        .map(|_| ())
        .map_err(err)
}

/// Through the shell API rather than `cmd /c start`, which would parse the link as a command line.
#[cfg(windows)]
fn open_in_system(target: &str) -> CmdResult<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(std::iter::once(0)).collect() };
    let (verb, target) = (wide("open"), wide(target));
    // SAFETY: both strings are NUL-terminated and live across the call.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecute reports success as a value above 32.
    if result as usize > 32 {
        Ok(())
    } else {
        Err("Windows could not open it".into())
    }
}

/// Commands are shell scripts for zsh, so Windows offers none.
#[tauri::command]
fn list_commands(state: State<'_, AppState>) -> Vec<UserCommand> {
    if cfg!(windows) {
        return Vec::new();
    }
    state.config.lock().unwrap().commands.clone()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CommandOutput {
    stdout: String,
    stderr: String,
    code: Option<i32>,
}

#[cfg(unix)]
fn command_script(command: &str) -> String {
    if command.contains("$1") {
        command.to_string()
    } else {
        format!("{command} \"$1\"")
    }
}

#[cfg(not(unix))]
#[tauri::command]
async fn run_command(_app: AppHandle, _id: i64, _index: usize, _name: String) -> CmdResult<CommandOutput> {
    Err("Commands are not available on Windows yet".into())
}

#[cfg(unix)]
#[tauri::command]
async fn run_command(app: AppHandle, id: i64, index: usize, name: String) -> CmdResult<CommandOutput> {
    let state = app.state::<AppState>();
    let text = load_text(&state, id)?;
    let cmd = state
        .config
        .lock()
        .unwrap()
        .commands
        .get(index)
        .filter(|c| c.name == name)
        .cloned()
        .ok_or("The command list changed. Reopen the panel and try again.")?;
    let child = tokio::process::Command::new("/bin/zsh")
        .arg("-lc")
        .arg(command_script(&cmd.command))
        .arg("stashling")
        .arg(text)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(60), child)
        .await
        .map_err(|_| "The command timed out after 60 s".to_string())?
        .map_err(err)?;
    Ok(CommandOutput {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        code: out.status.code(),
    })
}

// ---------------------------------------------------------------- send via SSH

#[tauri::command]
fn list_ssh_targets(state: State<'_, AppState>) -> Vec<ssh_send::TargetSummary> {
    state.config.lock().unwrap().ssh_targets.iter().map(Into::into).collect()
}

/// Puts the item on the clipboard of `ssh_targets[index]`; `name` and `host` must still match it.
#[tauri::command]
async fn send_via_ssh(app: AppHandle, id: i64, index: usize, name: String, host: String) -> CmdResult<String> {
    let state = app.state::<AppState>();
    let (target, max) = {
        let config = state.config.lock().unwrap();
        let target = ssh_send::pick(&config.ssh_targets, index, &name, &host)?.clone();
        (target, config.ssh_send_max_bytes)
    };
    let item = load_item(&state, id)?;
    let (kind, data) = match item.kind.as_str() {
        "image" => {
            let path = item.image_path.as_deref().ok_or("image path missing")?;
            // Checked before reading so a huge file is never loaded only to be refused.
            let len = std::fs::metadata(path).map_err(err)?.len();
            ssh_send::check_size(usize::try_from(len).unwrap_or(usize::MAX), max)?;
            (ssh_send::Kind::Png, std::fs::read(path).map_err(err)?)
        }
        _ => (ssh_send::Kind::Text, item.text.unwrap_or_default().into_bytes()),
    };
    ssh_send::check_size(data.len(), max)?;
    ssh_send::send(&target, kind, data).await?;
    Ok(format!("Sent to {}", target.name))
}

// ---------------------------------------------------------------- typing

fn set_tray_title(app: &AppHandle, title: Option<String>) {
    if let Some(tray) = app.tray_by_id("main") {
        // A Windows tray icon has no title; its tooltip carries the status instead.
        if cfg!(windows) {
            let tooltip = title.map_or("Stashling".to_string(), |t| format!("Stashling {t}"));
            let _ = tray.set_tooltip(Some(tooltip));
        } else {
            let _ = tray.set_title(title.as_deref());
        }
    }
}

/// Types the item key by key after a countdown, for windows that refuse a
/// paste (VNC, password prompts). Only items made of keyboard characters.
#[tauri::command]
fn type_item(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let text = load_text(&state, id)?;
    if !keytype::typeable(&text) {
        return Err("Only text made of keyboard (ASCII) characters can be typed".into());
    }
    if !pasteboard::accessibility_trusted(false) {
        pasteboard::accessibility_trusted(true);
        return Err(
            "Allow Stashling in System Settings > Privacy & Security > Accessibility to type.".into(),
        );
    }
    if state.typing.swap(true, Ordering::SeqCst) {
        let menu = if cfg!(windows) { "tray icon's menu" } else { "menu bar" };
        return Err(format!("Already typing. Stop it from the {menu} first."));
    }
    state.typing_cancel.store(false, Ordering::SeqCst);
    let (delay, interval) = {
        let cfg = state.config.lock().unwrap();
        // At least 1 s: the panel hides only after this command returns, and a
        // key sent before that would land in the panel itself.
        (cfg.type_delay_seconds.max(1), cfg.type_interval_ms.max(10))
    };
    set_typing_stop_enabled(&app, true);
    hide_panel(&app);
    let cancel = state.typing_cancel.clone();
    let worker = app.clone();
    let spawned = std::thread::Builder::new()
        .name("type".into())
        .spawn(move || run_typing(&worker, &text, delay, interval, &cancel));
    if let Err(e) = spawned {
        finish_typing(&app, None);
        return Err(format!("Cannot start typing: {e}"));
    }
    Ok(())
}

fn set_typing_stop_enabled(app: &AppHandle, enabled: bool) {
    if let Some(items) = app.try_state::<TrayItems>() {
        let _ = items.typing_stop.set_enabled(enabled);
    }
}

fn run_typing(app: &AppHandle, text: &str, delay: u64, interval: u64, cancel: &AtomicBool) {
    // The countdown leaves time to bring the target window to the front.
    for left in (1..=delay).rev() {
        set_tray_title(app, Some(format!("⌨ {left}")));
        if !keytype::wait(Duration::from_secs(1), cancel) {
            return finish_typing(app, Some("⌨ stopped"));
        }
    }
    set_tray_title(app, Some("⌨ typing".into()));
    let target = pasteboard::frontmost_pid();
    let result = keytype::type_text(text, Duration::from_millis(interval), cancel, || {
        pasteboard::frontmost_pid() == target
    });
    let outcome = match result {
        Ok(keytype::Typed::Done) => None,
        Ok(keytype::Typed::Cancelled) => Some("⌨ stopped"),
        Ok(keytype::Typed::FocusLost) => {
            notify_error(app, "Typing stopped: the focus moved to another app".into());
            Some("⌨ stopped")
        }
        Err(e) => {
            notify_error(app, format!("Typing failed: {e}"));
            Some("⌨ failed")
        }
    };
    finish_typing(app, outcome);
}

/// Shows `outcome` in the menu bar for a moment, then restores the menu and the
/// revolver status. The typing flag is cleared last so a new run cannot be
/// overwritten by this one's cleanup.
fn finish_typing(app: &AppHandle, outcome: Option<&str>) {
    if let Some(text) = outcome {
        set_tray_title(app, Some(text.into()));
        std::thread::sleep(Duration::from_secs(2));
    }
    set_typing_stop_enabled(app, false);
    let state = app.state::<AppState>();
    state.typing.store(false, Ordering::SeqCst);
    refresh_revolver_ui(app);
}

// ---------------------------------------------------------------- revolver

fn revolver_title(r: &Revolver) -> Option<String> {
    r.position().map(|(i, n)| match i {
        Some(i) => format!("↻ {}/{}", i + 1, n),
        None => format!("↻ –/{n}"),
    })
}

fn refresh_revolver_ui(app: &AppHandle) {
    let state = app.state::<AppState>();
    let title = revolver_title(&state.revolver.lock().unwrap());
    // While typing, the menu bar shows the countdown instead.
    if !state.typing.load(Ordering::SeqCst) {
        set_tray_title(app, title.clone());
    }
    if let Some(items) = app.try_state::<TrayItems>() {
        let _ = items.revolver_stop.set_enabled(title.is_some());
    }
    let _ = app.emit(EVENT_REVOLVER_CHANGED, title);
}

/// Starts the revolver over `lines` and registers its hotkeys.
fn start_revolver(app: &AppHandle, lines: Vec<String>) -> CmdResult<usize> {
    let state = app.state::<AppState>();
    if lines.is_empty() {
        return Err("Nothing to revolve".into());
    }
    let n = lines.len();
    {
        let cfg = state.config.lock().unwrap().clone();
        let mut hk = state.hotkeys.lock().unwrap();
        if hk.revolver_next.is_none() {
            let parse = |spec: &str| -> CmdResult<Shortcut> {
                spec.parse().map_err(|e| format!("{spec}: {e}"))
            };
            let next = parse(&cfg.revolver_next_hotkey)?;
            let prev = parse(&cfg.revolver_prev_hotkey)?;
            let gs = app.global_shortcut();
            gs.register(next)
                .map_err(|e| format!("{}: {e}", cfg.revolver_next_hotkey))?;
            if let Err(e) = gs.register(prev) {
                let _ = gs.unregister(next);
                return Err(format!("{}: {e}", cfg.revolver_prev_hotkey));
            }
            hk.revolver_next = Some(next);
            hk.revolver_prev = Some(prev);
        }
    }
    state.revolver.lock().unwrap().start(lines);
    refresh_revolver_ui(app);
    Ok(n)
}

/// Entries shown in the Tools window: revolver lines or palette buttons.
#[derive(Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Tools {
    mode: String,
    entries: Vec<String>,
    /// Optional caption per entry (from `stashling palette --json`).
    labels: Vec<Option<String>>,
    /// Bumped on every new set of entries; a click carries the one it saw, so
    /// it never copies an entry of a list that replaced the one on screen.
    generation: u64,
    /// Revolver position (the line last put on the clipboard).
    index: Option<usize>,
}

const TOOLS_WINDOW: &str = "tools";
const EVENT_TOOLS_CHANGED: &str = "tools-changed";

/// Opens the Tools window on `texts` in `mode` ("revolver" or "palette").
/// With `split`, a single multi-line text is split into lines, as clipboard-revolver
/// and clipboard-palette did; otherwise each text is one entry.
fn open_tools_with(
    app: &AppHandle,
    mode: &str,
    texts: Vec<String>,
    labels: Vec<Option<String>>,
    split: bool,
) -> CmdResult<usize> {
    let (entries, labels) = if split && texts.len() == 1 {
        let lines = text_tools::split_lines(&texts[0]);
        let n = lines.len();
        (lines, vec![None; n])
    } else {
        (texts, labels)
    };
    if entries.is_empty() {
        return Err("Nothing to show".into());
    }
    let state = app.state::<AppState>();
    let n = entries.len();
    match mode {
        "revolver" => {
            start_revolver(app, entries.clone())?;
        }
        "palette" => stop_revolver_inner(app),
        _ => return Err(format!("unknown mode {mode}")),
    }
    {
        let mut tools = state.tools.lock().unwrap();
        let generation = tools.generation + 1;
        *tools = Tools {
            mode: mode.to_string(),
            entries,
            labels,
            generation,
            index: None,
        };
    }
    let _ = app.emit_to(TOOLS_WINDOW, EVENT_TOOLS_CHANGED, ());
    open_aux_window(
        app,
        TOOLS_WINDOW.into(),
        "/tools".into(),
        "Stashling – Tools".into(),
        (480.0, 560.0),
    );
    Ok(n)
}

#[tauri::command]
fn open_tools(app: AppHandle, state: State<'_, AppState>, mode: String, ids: Vec<i64>) -> CmdResult<usize> {
    let texts = load_texts(&state, &ids)?;
    // Only a single selected item is split into lines; with an image also selected
    // the remaining text stays one entry.
    let labels = vec![None; texts.len()];
    open_tools_with(&app, &mode, texts, labels, ids.len() == 1)
}

#[tauri::command]
fn tools_state(state: State<'_, AppState>) -> Tools {
    let mut tools = state.tools.lock().unwrap().clone();
    if tools.mode == "revolver" {
        tools.index = state.revolver.lock().unwrap().position().and_then(|(i, _)| i);
    }
    tools
}

/// Puts entry `index` on the clipboard: a revolver jump or a palette button.
#[tauri::command]
fn tools_pick(app: AppHandle, state: State<'_, AppState>, index: usize, generation: u64) -> CmdResult<()> {
    let (mode, entry) = {
        let tools = state.tools.lock().unwrap();
        if tools.generation != generation {
            return Err("The list changed. Click the entry again.".into());
        }
        (tools.mode.clone(), tools.entries.get(index).cloned())
    };
    // A stopped revolver keeps its entries on screen; clicking one copies it like
    // the palette does, without restarting the revolver and its hotkeys.
    let running = mode == "revolver" && state.revolver.lock().unwrap().position().is_some();
    let text = if running {
        state.revolver.lock().unwrap().select(index)
    } else {
        entry
    }
    .ok_or("No such entry")?;
    write_clipboard(&state, &Content::Text(text))?;
    if running {
        refresh_revolver_ui(&app);
    }
    Ok(())
}

/// Switches the Tools window between revolver and palette on the same entries.
/// Choosing revolver (again) restarts it, e.g. after Stop from the menu bar.
#[tauri::command]
fn tools_set_mode(app: AppHandle, state: State<'_, AppState>, mode: String) -> CmdResult<()> {
    let entries = state.tools.lock().unwrap().entries.clone();
    match mode.as_str() {
        "revolver" => {
            start_revolver(&app, entries)?;
        }
        "palette" => stop_revolver_inner(&app),
        _ => return Err(format!("unknown mode {mode}")),
    }
    state.tools.lock().unwrap().mode = mode;
    let _ = app.emit_to(TOOLS_WINDOW, EVENT_TOOLS_CHANGED, ());
    Ok(())
}

#[tauri::command]
fn revolver_step_command(app: AppHandle, forward: bool) {
    revolver_step(&app, forward);
}

fn stop_revolver_inner(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.revolver.lock().unwrap().stop();
    let mut hk = state.hotkeys.lock().unwrap();
    let Hotkeys { revolver_next, revolver_prev, .. } = &mut *hk;
    for slot in [revolver_next, revolver_prev] {
        if let Some(sc) = slot.take() {
            let _ = app.global_shortcut().unregister(sc);
        }
    }
    drop(hk);
    refresh_revolver_ui(app);
}

#[tauri::command]
fn stop_revolver(app: AppHandle) {
    stop_revolver_inner(&app);
}

#[tauri::command]
fn revolver_status(state: State<'_, AppState>) -> Option<String> {
    revolver_title(&state.revolver.lock().unwrap())
}

fn revolver_step(app: &AppHandle, forward: bool) {
    let state = app.state::<AppState>();
    // Hold the revolver while writing so a stop or a switch to the palette (which
    // take this lock) cannot be overtaken by a step already in progress.
    let result = {
        let mut r = state.revolver.lock().unwrap();
        let line = if forward { r.next() } else { r.prev() };
        line.map(|line| write_clipboard(&state, &Content::Text(line)))
    };
    match result {
        Some(Ok(_)) => refresh_revolver_ui(app),
        Some(Err(e)) => notify_error(app, e),
        None => {}
    }
}

// ---------------------------------------------------------------- windows

/// Windows reports the cursor and the monitors in the same physical pixels.
#[cfg(windows)]
fn position_panel(app: &AppHandle, window: &WebviewWindow) {
    let (Ok(cursor), Ok(monitors)) = (app.cursor_position(), window.available_monitors()) else {
        return;
    };
    let inside = |m: &&tauri::Monitor| {
        let (p, z) = (m.position(), m.size());
        let (x, y) = (cursor.x - f64::from(p.x), cursor.y - f64::from(p.y));
        x >= 0.0 && x < f64::from(z.width) && y >= 0.0 && y < f64::from(z.height)
    };
    let Some(monitor) = monitors.iter().find(inside).or(monitors.first()) else {
        return;
    };
    let (p, z, scale) = (monitor.position(), monitor.size(), monitor.scale_factor());
    let x = f64::from(p.x) + (f64::from(z.width) - PANEL_SIZE.0 * scale) / 2.0;
    let y = f64::from(p.y) + ((f64::from(z.height) - PANEL_SIZE.1 * scale) * 0.22).max(24.0 * scale);
    let _ = window.set_position(tauri::PhysicalPosition::new(x.round() as i32, y.round() as i32));
}

#[cfg(target_os = "macos")]
fn position_panel(app: &AppHandle, window: &WebviewWindow) {
    let Ok(cursor) = app.cursor_position() else {
        return;
    };
    let Ok(monitors) = window.available_monitors() else {
        return;
    };
    // macOS reports the cursor in points × the primary monitor's scale and each
    // monitor in points × its own scale; convert both to points.
    let primary_scale = window
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| m.scale_factor())
        .unwrap_or(1.0);
    let (cx, cy) = (cursor.x / primary_scale, cursor.y / primary_scale);
    let rects: Vec<(f64, f64, f64, f64)> = monitors
        .iter()
        .map(|m| {
            let s = m.scale_factor();
            let p = m.position();
            let z = m.size();
            (
                p.x as f64 / s,
                p.y as f64 / s,
                z.width as f64 / s,
                z.height as f64 / s,
            )
        })
        .collect();
    let target = rects
        .iter()
        .find(|(x, y, w, h)| cx >= *x && cx < x + w && cy >= *y && cy < y + h)
        .or(rects.first());
    if let Some((x, y, w, h)) = target {
        let px = x + (w - PANEL_SIZE.0) / 2.0;
        let py = y + ((h - PANEL_SIZE.1) * 0.22).max(24.0);
        let _ = window.set_position(tauri::LogicalPosition::new(px, py));
    }
}

fn show_panel_on_main(app: &AppHandle) {
    let Some(window) = app.get_webview_window(MAIN) else {
        return;
    };
    position_panel(app, &window);
    let state = app.state::<AppState>();
    // The panel takes the keys without changing the frontmost app, so typing
    // would continue into its search field (and Return would paste).
    if state.typing.load(Ordering::SeqCst) {
        state.typing_cancel.store(true, Ordering::SeqCst);
    }
    // The panel does not activate Stashling, so this is still the user's app.
    state
        .paste_target_pid
        .store(pasteboard::frontmost_pid(), Ordering::SeqCst);
    if state.panel.load(Ordering::SeqCst) {
        #[cfg(target_os = "macos")]
        if let Ok(ns_window) = window.ns_window() {
            // SAFETY: converted at startup; this runs on the main thread.
            unsafe { panel::show(ns_window) };
        }
    } else {
        let _ = window.show();
        let _ = window.set_focus();
    }
    let _ = window.emit(EVENT_PANEL_SHOWN, ());
}

fn show_panel(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || show_panel_on_main(&handle));
}

fn hide_panel(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(MAIN) else {
            return;
        };
        handle
            .state::<AppState>()
            .has_key
            .store(false, Ordering::SeqCst);
        let _ = window.hide();
        // Without the panel conversion Stashling itself is frontmost; give
        // focus back so ⌘V reaches the previous app.
        #[cfg(target_os = "macos")]
        if !handle.state::<AppState>().panel.load(Ordering::SeqCst) && !aux_windows_open(&handle) {
            let _ = handle.hide();
        }
    });
}

fn toggle_panel(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let visible = handle
            .get_webview_window(MAIN)
            .is_some_and(|w| w.is_visible().unwrap_or(false));
        if visible {
            hide_panel(&handle);
        } else {
            show_panel_on_main(&handle);
        }
    });
}

#[tauri::command]
fn close_panel(app: AppHandle) {
    hide_panel(&app);
}

fn aux_windows_open(app: &AppHandle) -> bool {
    app.webview_windows().keys().any(|l| l != MAIN)
}

/// Opens (or focuses) a normal window. The app becomes a regular app while one
/// is open so it can take focus and show the Edit menu for ⌘C/⌘V.
fn open_aux_window(app: &AppHandle, label: String, route: String, title: String, size: (f64, f64)) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        hide_panel(&handle);
        #[cfg(target_os = "macos")]
        let _ = handle.set_activation_policy(tauri::ActivationPolicy::Regular);
        if let Some(w) = handle.get_webview_window(&label) {
            let _ = w.show();
            let _ = w.set_focus();
            return;
        }
        let built = WebviewWindowBuilder::new(
            &handle,
            &label,
            WebviewUrl::App(format!("index.html#{route}").into()),
        )
        .title(title)
        .inner_size(size.0, size.1)
        .min_inner_size(420.0, 300.0)
        .theme(Some(tauri::Theme::Dark))
        .background_color(tauri::window::Color(24, 24, 27, 255))
        .center()
        .build();
        match built {
            Ok(w) => {
                let _ = w.set_focus();
            }
            Err(e) => {
                eprintln!("stashling: cannot open window: {e}");
                // Without the window there is no way to see or stop the revolver.
                if label == TOOLS_WINDOW {
                    stop_revolver_inner(&handle);
                }
                notify_error(&handle, format!("Cannot open the window: {e}"));
            }
        }
    });
}

#[tauri::command]
fn open_buffer(app: AppHandle) {
    open_aux_window(
        &app,
        "buffer".into(),
        "/buffer".into(),
        "Stashling – Copy Buffer".into(),
        (720.0, 520.0),
    );
}

// ---------------------------------------------------------------- config / tray

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    hotkey: String,
    revolver_next_hotkey: String,
    revolver_prev_hotkey: String,
    accessibility: bool,
    version: String,
}

#[tauri::command]
fn app_info(app: AppHandle, state: State<'_, AppState>) -> AppInfo {
    let cfg = state.config.lock().unwrap().clone();
    AppInfo {
        hotkey: cfg.hotkey,
        revolver_next_hotkey: cfg.revolver_next_hotkey,
        revolver_prev_hotkey: cfg.revolver_prev_hotkey,
        accessibility: pasteboard::accessibility_trusted(false),
        version: app.package_info().version.to_string(),
    }
}

fn register_main_hotkey(app: &AppHandle) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let spec = state.config.lock().unwrap().hotkey.clone();
    let sc: Shortcut = spec.parse().map_err(|e| format!("hotkey {spec}: {e}"))?;
    let mut hk = state.hotkeys.lock().unwrap();
    if hk.main == Some(sc) {
        return Ok(());
    }
    // Register first so a conflicting new key keeps the old one working.
    app.global_shortcut()
        .register(sc)
        .map_err(|e| format!("hotkey {spec}: {e}"))?;
    if let Some(old) = hk.main.replace(sc) {
        let _ = app.global_shortcut().unregister(old);
    }
    Ok(())
}

/// OCR copy exists only on macOS; elsewhere its hotkey is left free for other apps.
fn ocr_copy_enabled(cfg: &Config) -> bool {
    cfg!(target_os = "macos") && cfg.ocr_copy_enabled
}

/// Registers, replaces or (when disabled) removes the OCR copy hotkey.
fn register_ocr_hotkey(app: &AppHandle) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let (enabled, spec) = {
        let cfg = state.config.lock().unwrap();
        (ocr_copy_enabled(&cfg), cfg.ocr_copy_hotkey.clone())
    };
    let mut hk = state.hotkeys.lock().unwrap();
    if !enabled {
        if let Some(old) = hk.ocr.take() {
            let _ = app.global_shortcut().unregister(old);
        }
        return Ok(());
    }
    let sc: Shortcut = spec
        .parse()
        .map_err(|e| format!("ocr_copy_hotkey {spec}: {e}"))?;
    if hk.ocr == Some(sc) {
        return Ok(());
    }
    app.global_shortcut()
        .register(sc)
        .map_err(|e| format!("ocr_copy_hotkey {spec}: {e}"))?;
    if let Some(old) = hk.ocr.replace(sc) {
        let _ = app.global_shortcut().unregister(old);
    }
    Ok(())
}

/// Moves the history, OCR and (while a revolver runs) revolver hotkeys to `cfg` as one change.
/// The old keys are released first (the new history key may be the old OCR key), and when a
/// new key cannot be registered the old ones are put back, so the keys in use always belong
/// to one config.
fn switch_hotkeys(app: &AppHandle, cfg: &config::Config) -> CmdResult<()> {
    let parse = |name: &str, spec: &str| -> CmdResult<Shortcut> {
        spec.parse().map_err(|e| format!("{name} {spec}: {e}"))
    };
    let state = app.state::<AppState>();
    let mut hk = state.hotkeys.lock().unwrap();
    let revolving = hk.revolver_next.is_some();
    let new = [
        Some(parse("hotkey", &cfg.hotkey)?),
        ocr_copy_enabled(cfg)
            .then(|| parse("ocr_copy_hotkey", &cfg.ocr_copy_hotkey))
            .transpose()?,
        revolving
            .then(|| parse("revolver_next_hotkey", &cfg.revolver_next_hotkey))
            .transpose()?,
        revolving
            .then(|| parse("revolver_prev_hotkey", &cfg.revolver_prev_hotkey))
            .transpose()?,
    ];
    let specs = [&cfg.hotkey, &cfg.ocr_copy_hotkey, &cfg.revolver_next_hotkey, &cfg.revolver_prev_hotkey];
    let old = [hk.main, hk.ocr, hk.revolver_next, hk.revolver_prev];
    if old == new {
        return Ok(());
    }
    let gs = app.global_shortcut();
    for sc in old.iter().flatten() {
        let _ = gs.unregister(*sc);
    }
    let mut registered = Vec::new();
    for (sc, spec) in new.iter().zip(specs) {
        let Some(sc) = *sc else { continue };
        if let Err(e) = gs.register(sc) {
            for done in registered {
                let _ = gs.unregister(done);
            }
            for sc in old.iter().flatten() {
                let _ = gs.register(*sc);
            }
            return Err(format!("{spec}: {e}"));
        }
        registered.push(sc);
    }
    [hk.main, hk.ocr, hk.revolver_next, hk.revolver_prev] = new;
    Ok(())
}

/// Puts `cfg` in use, or nothing of it when its hotkeys cannot be registered.
fn use_config(app: &AppHandle, cfg: config::Config) -> CmdResult<()> {
    switch_hotkeys(app, &cfg)?;
    let state = app.state::<AppState>();
    *state.config.lock().unwrap() = cfg;
    *state.resolved_config.lock().unwrap() = None;
    Ok(())
}

fn reload_config(app: &AppHandle) -> CmdResult<()> {
    use_config(app, config::load(&config::config_path())?)
}

fn notify_error(app: &AppHandle, message: String) {
    eprintln!("stashling: {message}");
    let _ = app.emit("notice", message);
}

fn on_shortcut(app: &AppHandle, shortcut: Shortcut) {
    let state = app.state::<AppState>();
    let (is_main, is_next, is_prev, is_ocr) = {
        let hk = state.hotkeys.lock().unwrap();
        (
            hk.main == Some(shortcut),
            hk.revolver_next == Some(shortcut),
            hk.revolver_prev == Some(shortcut),
            hk.ocr == Some(shortcut),
        )
    };
    if is_main {
        toggle_panel(app);
    } else if is_ocr {
        ocr_copy(app);
    } else if is_next {
        revolver_step(app, true);
    } else if is_prev {
        revolver_step(app, false);
    }
}

/// A Notification Center banner, for results of actions that open no window.
fn show_notification(message: &str) {
    eprintln!("stashling: {message}");
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg("on run argv\ndisplay notification (item 1 of argv) with title \"Stashling\"\nend run")
        .arg(message)
        .status();
}

struct ClearOnDrop<'a>(&'a AtomicBool);

impl Drop for ClearOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Runs on the shortcut handler's own thread; `screencapture -i` and the
/// notification block it, not the main thread.
fn ocr_copy(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.ocr_running.swap(true, Ordering::SeqCst) {
        return;
    }
    let result = {
        let _running = ClearOnDrop(&state.ocr_running);
        ocr_copy_inner(app)
    };
    match result {
        // The text itself is not shown: it may be a password that was on screen,
        // and banners stay in Notification Center.
        Ok(Some(chars)) => show_notification(&format!("Copied {chars} characters")),
        Ok(None) => {}
        Err(e) => show_notification(&e),
    }
}

/// Returns the number of characters copied, or None when the selection was cancelled.
fn ocr_copy_inner(app: &AppHandle) -> CmdResult<Option<usize>> {
    if !ocr::screen_capture_allowed() {
        return Err(
            "Allow Stashling in System Settings › Privacy & Security › Screen Recording, then restart it"
                .into(),
        );
    }
    let state = app.state::<AppState>();
    let Some(lines) = ocr::capture_text(&state.data_dir.join(OCR_CAPTURE_FILE))? else {
        return Ok(None);
    };
    let text = lines.join("\n");
    if text.trim().is_empty() {
        return Err("No text found in the selected area".into());
    }
    let chars = text.chars().count();
    let content = Content::Text(text);
    write_clipboard(&state, &content)?;
    record(app, content, pasteboard::frontmost_app());
    Ok(Some(chars))
}

// ---------------------------------------------------------------- settings window

const SETTINGS_WINDOW: &str = "settings";
const EVENT_SETTINGS_PANE: &str = "settings-pane";

/// Opens the Settings window on `pane`. A window that is already open is told to switch.
fn open_settings_pane(app: &AppHandle, pane: &str) {
    if app.get_webview_window(SETTINGS_WINDOW).is_some() {
        let _ = app.emit_to(SETTINGS_WINDOW, EVENT_SETTINGS_PANE, pane);
    }
    open_aux_window(
        app,
        SETTINGS_WINDOW.into(),
        format!("/settings/{pane}"),
        "Stashling Settings".into(),
        (760.0, 560.0),
    );
}

#[tauri::command]
fn open_licenses(app: AppHandle) {
    open_aux_window(
        &app,
        "licenses".into(),
        "/licenses".into(),
        "Third-Party Licenses".into(),
        (680.0, 600.0),
    );
}

#[tauri::command]
fn about_info(app: AppHandle) -> about::AboutInfo {
    about::info(app.package_info().version.to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LoginStatus {
    enabled: bool,
    /// Registered but turned off in System Settings; only the user can allow it there.
    requires_approval: bool,
}

fn login_status() -> LoginStatus {
    LoginStatus {
        enabled: login_item::is_enabled(),
        requires_approval: login_item::requires_approval(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Permissions {
    accessibility: bool,
    screen_recording: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsPage {
    form: settings::SettingsForm,
    /// sha256 of config.yaml as read. The text itself is not sent: it may hold an API key,
    /// which must not reach the WebView.
    revision: String,
    /// The error when config.yaml cannot be read; the form then shows the settings in use.
    error: Option<String>,
    config_path: String,
    login: LoginStatus,
    permissions: Permissions,
}

fn settings_page(app: &AppHandle) -> SettingsPage {
    let text = config::read(&config::config_path());
    let parsed = text.as_deref().map_err(Clone::clone).and_then(config::parse);
    let (form, error) = match parsed {
        Ok(c) => (settings::SettingsForm::from_config(&c), None),
        Err(e) => {
            let in_use = app.state::<AppState>().config.lock().unwrap().clone();
            (settings::SettingsForm::from_config(&in_use), Some(e))
        }
    };
    SettingsPage {
        form,
        // An unreadable file has no revision; saving reads it again and stops there.
        revision: text.map(|t| store::sha256_hex(t.as_bytes())).unwrap_or_default(),
        error,
        config_path: config::config_path().to_string_lossy().into_owned(),
        login: login_status(),
        permissions: Permissions {
            accessibility: pasteboard::accessibility_trusted(false),
            screen_recording: ocr::screen_capture_preflight(),
        },
    }
}

#[tauri::command]
fn settings_load(app: AppHandle) -> SettingsPage {
    settings_page(&app)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SaveResult {
    page: SettingsPage,
    /// The file could not be put in use (a hotkey another app holds, for example); the
    /// previous settings stay in use.
    problem: Option<String>,
}

/// Writes the form to config.yaml and puts it in use. The hotkeys are switched before the
/// file is written, so a key that cannot be registered leaves both the file and the running
/// settings as they were. Runs on the main thread (a sync command), where hotkeys are registered.
#[tauri::command]
fn settings_save(app: AppHandle, form: settings::SettingsForm, revision: String) -> CmdResult<SaveResult> {
    let problems = form.problems();
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    let path = config::config_path();
    let text = config::read(&path)?;
    if store::sha256_hex(text.as_bytes()) != revision {
        return Err("config.yaml was changed outside this window. Press Reload to load it (this discards your unsaved changes).".into());
    }
    let edited = settings::apply(&text, &form)?;
    let cfg = config::parse(&edited)?;
    let previous = app.state::<AppState>().config.lock().unwrap().clone();
    switch_hotkeys(&app, &cfg).map_err(|e| format!("Not saved: {e}"))?;
    if let Err(e) = config::write(&path, &edited) {
        let _ = switch_hotkeys(&app, &previous);
        return Err(e);
    }
    use_config(&app, cfg)?;
    Ok(SaveResult {
        page: settings_page(&app),
        problem: None,
    })
}

/// Applies config.yaml as it is on disk (after editing it by hand).
#[tauri::command]
fn settings_reload(app: AppHandle) -> SaveResult {
    let problem = reload_config(&app).err();
    SaveResult {
        page: settings_page(&app),
        problem,
    }
}

#[tauri::command]
fn settings_open_file() -> CmdResult<()> {
    let path = config::config_path();
    config::ensure_file(&path).map_err(err)?;
    // Windows has no default editor for .yaml files, so the shell would ask which app to use.
    let mut editor = std::process::Command::new(if cfg!(windows) { "notepad.exe" } else { "open" });
    #[cfg(not(windows))]
    editor.arg("-t");
    editor
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(err)
}

/// Turns Launch at Login on or off right away; the OS keeps the state, not config.yaml.
#[tauri::command]
fn login_set(enabled: bool) -> CmdResult<LoginStatus> {
    if login_item::requires_approval() {
        login_item::open_login_items_settings();
        return Ok(login_status());
    }
    login_item::set_enabled(enabled)?;
    if login_item::requires_approval() {
        login_item::open_login_items_settings();
    }
    Ok(login_status())
}

/// Windows asks for neither permission, so there is nothing to open.
#[cfg(not(target_os = "macos"))]
#[tauri::command]
fn open_permission(_kind: String) -> CmdResult<()> {
    Ok(())
}

#[cfg(target_os = "macos")]
#[tauri::command]
fn open_permission(kind: String) -> CmdResult<()> {
    let pane = match kind.as_str() {
        "accessibility" => {
            if pasteboard::accessibility_trusted(true) {
                return Ok(());
            }
            "Privacy_Accessibility"
        }
        "screen_recording" => {
            if ocr::screen_capture_allowed() {
                return Ok(());
            }
            "Privacy_ScreenCapture"
        }
        _ => return Err(format!("unknown permission {kind}")),
    };
    std::process::Command::new("open")
        .arg(format!("x-apple.systempreferences:com.apple.preference.security?{pane}"))
        .spawn()
        .map(|_| ())
        .map_err(err)
}

/// A modal alert from a menu bar action, where no window is open to show a notice.
#[cfg(target_os = "macos")]
fn show_dialog(message: &str) {
    eprintln!("stashling: {message}");
    let _ = std::process::Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg("on run argv\ndisplay dialog (item 1 of argv) buttons {\"OK\"} default button 1 with title \"Stashling\"\nend run")
        .arg(message)
        .spawn();
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let state = app.state::<AppState>();
    let show = MenuItem::with_id(app, "show", "Show History", true, None::<&str>)?;
    let buffer = CheckMenuItem::with_id(
        app,
        "buffer_toggle",
        "Save Copies to Copy Buffer",
        true,
        state.buffer_enabled.load(Ordering::SeqCst),
        None::<&str>,
    )?;
    let pause = CheckMenuItem::with_id(
        app,
        "pause",
        "Pause Recording",
        true,
        state.paused.load(Ordering::SeqCst),
        None::<&str>,
    )?;
    let buffer_open = MenuItem::with_id(app, "buffer_open", "Open Copy Buffer…", true, None::<&str>)?;
    let revolver_stop = MenuItem::with_id(app, "revolver_stop", "Stop Revolver", false, None::<&str>)?;
    let typing_stop = MenuItem::with_id(app, "typing_stop", "Stop Typing", false, None::<&str>)?;
    let clear = Submenu::with_items(
        app,
        "Clear History",
        true,
        &[
            &MenuItem::with_id(app, "clear_15m", "Last 15 Minutes…", true, None::<&str>)?,
            &MenuItem::with_id(app, "clear_24h", "Last 24 Hours…", true, None::<&str>)?,
            &MenuItem::with_id(app, "clear_all", "All…", true, None::<&str>)?,
        ],
    )?;
    let about = MenuItem::with_id(app, "about", "About Stashling", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Settings…", true, Some("CmdOrCtrl+,"))?;
    // The link in /usr/local/bin is a macOS convention; on Windows the installed exe is the command.
    #[cfg(target_os = "macos")]
    let cli_install = MenuItem::with_id(app, "cli_install", "Install Command Line Tool…", true, None::<&str>)?;
    let licenses = MenuItem::with_id(app, "licenses", "Third-Party Licenses…", true, None::<&str>)?;
    let check_for_updates = update::menu_item(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Stashling", true, None::<&str>)?;
    let sep = || PredefinedMenuItem::separator(app);
    let menu = Menu::with_items(
        app,
        &[
            &about,
            &licenses,
            &check_for_updates,
            &sep()?,
            &show,
            &pause,
            &clear,
            &sep()?,
            &buffer,
            &buffer_open,
            &revolver_stop,
            &typing_stop,
            &sep()?,
            &settings,
            #[cfg(target_os = "macos")]
            &cli_install,
            &sep()?,
            &quit,
        ],
    )?;
    app.manage(TrayItems {
        pause: pause.clone(),
        buffer: buffer.clone(),
        revolver_stop: revolver_stop.clone(),
        typing_stop: typing_stop.clone(),
    });
    // The template image is black on transparent for the macOS menu bar, which would
    // vanish on a dark Windows taskbar.
    #[cfg(target_os = "macos")]
    let tray = TrayIconBuilder::with_id("main")
        .icon(tauri::include_image!("icons/tray-template.png"))
        .icon_as_template(true);
    // A left click opens the history, as tray icons on Windows do; the menu is on the right button.
    #[cfg(not(target_os = "macos"))]
    let tray = TrayIconBuilder::with_id("main")
        .icon(tauri::include_image!("icons/tray-win.png"))
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_panel(tray.app_handle());
            }
        });
    tray.tooltip("Stashling")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => show_panel(app),
            "pause" => {
                let paused = !app.state::<AppState>().paused.load(Ordering::SeqCst);
                if let Err(e) = set_paused(app, paused) {
                    // The panel, which shows other errors, may be closed.
                    let kind = tauri_plugin_dialog::MessageDialogKind::Error;
                    update::inform(app, e, "Pause Recording", kind);
                }
            }
            "clear_15m" => clear_history_from_menu(app, ClearRange::Minutes15),
            "clear_24h" => clear_history_from_menu(app, ClearRange::Hours24),
            "clear_all" => clear_history_from_menu(app, ClearRange::All),
            "about" => open_settings_pane(app, "about"),
            "settings" => open_settings_pane(app, "general"),
            "buffer_toggle" => {
                let on = !app.state::<AppState>().buffer_enabled.load(Ordering::SeqCst);
                set_buffer_enabled(app, on);
            }
            "buffer_open" => open_buffer(app.clone()),
            "revolver_stop" => stop_revolver_inner(app),
            "typing_stop" => {
                app.state::<AppState>()
                    .typing_cancel
                    .store(true, Ordering::SeqCst);
            }
            #[cfg(target_os = "macos")]
            "cli_install" => {
                // The admin prompt blocks; keep it off the main thread.
                let app = app.clone();
                std::thread::spawn(move || {
                    let message = match cli_install::install() {
                        Ok(m) => m,
                        Err(e) => format!("Could not install the command line tool: {e}"),
                    };
                    show_dialog(&message);
                    let _ = app;
                });
            }
            "licenses" => open_licenses(app.clone()),
            update::MENU_ID => update::check(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    Ok(())
}

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = cli::run(&args) {
        return code;
    }
    let builder =
        tauri::Builder::default().plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_panel(app)
        }));
    // ⌘Q asks first (`quit.rs`): the default menu's Quit gives way to an item without the shortcut.
    #[cfg(target_os = "macos")]
    let builder = builder
        .menu(|app| {
            let menu = Menu::default(app)?;
            match menu
                .items()?
                .first()
                .and_then(|item| item.as_submenu().cloned())
            {
                Some(app_menu) => quit::replace_menu_item(app, &app_menu)?,
                None => eprintln!(
                    "stashling: the default menu has no app menu; its Quit quits without asking"
                ),
            }
            Ok(menu)
        })
        .on_menu_event(|app, event| {
            if event.id().as_ref() == quit::MENU_ID {
                app.exit(0);
            }
        });
    builder
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        // Handlers may (un)register shortcuts and touch windows;
                        // keep that off the plugin's event callback.
                        let app = app.clone();
                        let shortcut = *shortcut;
                        std::thread::spawn(move || on_shortcut(&app, shortcut));
                    }
                })
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            licenses::third_party_notices,
            list_items,
            get_item,
            paste_item,
            delete_item,
            update_item_text,
            move_item,
            pin_item,
            add_text,
            split_item,
            reflow_text,
            unindent_text,
            smart_join_text,
            qr_code_svg,
            translate_item,
            image_text_item,
            chat_item,
            list_commands,
            run_command,
            list_ssh_targets,
            send_via_ssh,
            paste_items,
            type_item,
            delete_items,
            clear_history,
            recording_paused,
            recording_set_paused,
            source_apps,
            open_tools,
            tools_state,
            tools_pick,
            tools_set_mode,
            revolver_step_command,
            stop_revolver,
            revolver_status,
            open_buffer,
            close_panel,
            buffer_get,
            buffer_save,
            buffer_set_enabled,
            buffer_export,
            buffer_copy,
            app_info,
            open_url,
            open_licenses,
            about_info,
            settings_load,
            settings_save,
            settings_reload,
            settings_open_file,
            login_set,
            open_permission,
            chat_agent::agent_reset,
            chat_agent::agent_start,
            chat_agent::agent_respond,
            chat_agent::agent_write,
            chat_agent::agent_stop,
        ])
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            app.manage(chat_agent::Agents::new(data_dir.join("chat-workspace")));
            std::fs::create_dir_all(&data_dir)?;
            // Lets the CLI tell whether its request will be picked up now.
            let _ = std::fs::write(data_dir.join(cli::PID_FILE), std::process::id().to_string());
            let images_dir = data_dir.join("images");
            std::fs::create_dir_all(&images_dir)?;
            // Left behind if the app quit during an OCR copy.
            let _ = std::fs::remove_file(data_dir.join(OCR_CAPTURE_FILE));
            let store = Store::open(&data_dir.join("history.sqlite3"))
                .map_err(|e| format!("cannot open history database: {e}"))?;
            let buffer = store.kv_get(KV_BUFFER).ok().flatten().unwrap_or_default();
            let buffer_enabled = store.kv_get(KV_BUFFER_ENABLED).ok().flatten().as_deref() == Some("1");
            // Unreadable counts as paused: the panel shows it, unlike a recording nobody wanted.
            let paused = store.kv_get(KV_PAUSED).map_or(true, |v| v.as_deref() == Some("1"));
            let cfg_path = config::config_path();
            if let Err(e) = config::ensure_file(&cfg_path) {
                eprintln!("stashling: cannot create {}: {e}", cfg_path.display());
            }
            let (cfg, cfg_error) = match config::load(&cfg_path) {
                Ok(c) => (c, None),
                Err(e) => (Config::default(), Some(e)),
            };
            app.manage(AppState {
                store: Mutex::new(store),
                data_dir: data_dir.clone(),
                images_dir,
                config: Mutex::new(cfg),
                resolved_config: Mutex::new(None),
                clip_lock: Mutex::new(()),
                own_change: AtomicIsize::new(-1),
                buffer: Mutex::new(buffer),
                buffer_enabled: AtomicBool::new(buffer_enabled),
                paused: AtomicBool::new(paused),
                revolver: Mutex::new(Revolver::default()),
                tools: Mutex::new(Tools::default()),
                hotkeys: Mutex::new(Hotkeys {
                    main: None,
                    revolver_next: None,
                    revolver_prev: None,
                    ocr: None,
                }),
                panel: AtomicBool::new(false),
                has_key: AtomicBool::new(false),
                paste_target_pid: AtomicI32::new(-1),
                typing: AtomicBool::new(false),
                typing_cancel: std::sync::Arc::new(AtomicBool::new(false)),
                ocr_running: AtomicBool::new(false),
            });

            #[cfg(target_os = "macos")]
            {
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
                let window = app.get_webview_window(MAIN).expect("main window is configured");
                // SAFETY: setup runs on the main thread and the window is alive.
                let converted = unsafe { panel::convert(window.ns_window()?) };
                app.state::<AppState>().panel.store(converted, Ordering::SeqCst);
                quit::watch_command_q(app.handle());
            }
            expire_items(app.handle());
            build_tray(app.handle())?;
            if let Some(e) = cfg_error {
                notify_error(app.handle(), e);
            }
            if let Err(e) = register_main_hotkey(app.handle()) {
                notify_error(app.handle(), e);
                show_panel(app.handle());
            }
            if let Err(e) = register_ocr_hotkey(app.handle()) {
                notify_error(app.handle(), e);
                show_panel(app.handle());
            }
            start_watcher(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != MAIN {
                if let WindowEvent::Destroyed = event {
                    if window.label() == CHAT_WINDOW {
                        window.state::<chat_agent::Agents>().close_all();
                    }
                    if window.label() == TOOLS_WINDOW {
                        stop_revolver_inner(window.app_handle());
                    }
                    let app = window.app_handle().clone();
                    let handle = app.clone();
                    let _ = app.run_on_main_thread(move || {
                        if !aux_windows_open(&handle) {
                            #[cfg(target_os = "macos")]
                            let _ = handle.set_activation_policy(tauri::ActivationPolicy::Accessory);
                        }
                    });
                }
                return;
            }
            match event {
                WindowEvent::Focused(true) => {
                    window.state::<AppState>().has_key.store(true, Ordering::SeqCst);
                }
                WindowEvent::Focused(false) => {
                    // macOS delivers focus events late; trust the current state.
                    let had_key = window.state::<AppState>().has_key.load(Ordering::SeqCst);
                    if had_key && !window.is_focused().unwrap_or(false) {
                        hide_panel(window.app_handle());
                    }
                }
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    hide_panel(window.app_handle());
                }
                _ => {}
            }
        })
        .build(tauri::generate_context!())
        .expect("Stashling starts")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                if let Some(dir) = cli::data_dir() {
                    let _ = std::fs::remove_file(dir.join(cli::PID_FILE));
                }
                ocr::stop_capture();
                if let Some(state) = app.try_state::<AppState>() {
                    let _ = std::fs::remove_file(state.data_dir.join(OCR_CAPTURE_FILE));
                }
                // Leaving agents to a later SIGKILL could strand the commands they run.
                app.state::<chat_agent::Agents>().stop_all_and_wait();
            }
        });
    std::process::ExitCode::SUCCESS
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn command_script_appends_quoted_argument_when_missing() {
        assert_eq!(command_script("wc -l"), "wc -l \"$1\"");
    }

    #[test]
    fn command_script_keeps_explicit_placeholder() {
        assert_eq!(
            command_script("printf %s \"$1\" | pbcopy"),
            "printf %s \"$1\" | pbcopy"
        );
    }
}
