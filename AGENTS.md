# Stashling

A clipboard history app that lives in the macOS menu bar. ⌥⌘V opens the history panel, and a click pastes into the
previously active app. There is also a Windows version (lives in the notification area, Ctrl+Alt+V). OCR copy, AI
chat and command execution are macOS only.

## Tech stack

- Tauri 2 (Rust) + Svelte 5 (plain Vite, not SvelteKit) + Tailwind CSS 4 + bootstrap-icons
- pnpm (`minimumReleaseAge: 10080` = 7 days in `pnpm-workspace.yaml`). Versions that are too new are not installed,
  so keep the Rust-side Tauri plugins on the same minor as the npm side (a mismatch makes `tauri dev` warn about a
  version mismatch)
- SQLite (rusqlite bundled)

## Layout

```
src/                      Frontend (one index.html, routed by hash)
  App.svelte              #/buffer → BufferView, anything else → HistoryPanel
  lib/HistoryPanel.svelte History panel (search, list, hover actions, drag reordering, preview doubling as editor)
  lib/Picker.svelte       List picked from with the keyboard, over the panel. Takes every key while open, so the panel's `onKeydown` returns early
  lib/BufferView.svelte   Copy buffer window
  lib/api.ts              invoke wrappers and types
src-tauri/src/
  main.rs                 State, Tauri commands, tray, hotkeys, window control, clipboard watcher thread
  store.rs                SQLite persistence (items / kv). Pinned items first, then sort_key (REAL), descending
  pasteboard.rs           NSPasteboard read/write, sending ⌘V (CGEvent), Accessibility check
  pasteboard_win.rs       Windows version of the above (same functions). Reads/writes with arboard, sends Ctrl+V with SendInput, remembers and restores the foreground window
  panel.rs                Swaps the main window for a nonactivating NSPanel (same technique as flintkey)
  config.rs               ~/.config/stashling/config.yaml and config_override_command
  ai.rs                   OpenAI / Anthropic calls (API keys are never passed to the WebView)
  text_tools.rs           Split, reflow (ported from home-files/rust/reflow-clipboard-text), Japanese detection
  ocr.rs                  OCR copy (lets the user pick a region with `screencapture -i` and reads the text with Vision (objc2-vision)), and the text in images of the history ("Copy text")
  qr.rs                   QR code SVG (non-ASCII uses UTF-8 ECI + byte mode; `QrCode::new` puts Japanese in Kanji mode and garbles it)
  ssh_send.rs             "Send via SSH": runs `ssh` with the item on stdin and a command the other machine already has (osascript JXA / wl-copy / xclip / xsel)
  source_app.rs           The app a copy came from and matching it against `ignored_apps`
  revolver.rs             clipboard-revolver (copies entries one after another)
  keytype.rs              Type feature that sends keystrokes one character at a time (ported from pbtype; US layout key code table)
  cli.rs                  `stashling add / revolver / palette` (handled and exits before Tauri is built)
  inbox.rs                Handoff from the CLI to the app (puts JSON in inbox/ in the app data; the watcher loop picks it up and deletes it)
  cli_install.rs          Creates the link at /usr/local/bin/stashling (ported from queryfolio)
  login_item.rs           "Launch at Login" in the settings window (SMAppService; the OS holds the state, the app does not store it)
  login_item_win.rs       Windows version of the above (HKCU Run key)
  ocr_unsupported.rs      ocr for non-macOS (does nothing; never called because the hotkey is not registered and the panel has no button)
  settings.rs             Settings window form and writing back to config.yaml (line-based editing)
  about.rs                Version, build date/time (STASHLING_BUILT_AT from build.rs) and time zone abbreviation for the About pane
  licenses.rs             Embeds its own LICENSE and THIRD-PARTY-NOTICES.txt and shows them via the Third-Party Licenses… menu item and `--license`
  update.rs               Check for Updates… in the menu bar icon's menu (tauri-plugin-updater, Rust only)
  chat_agent.rs           Starts the chat AI (Claude Code / Codex / fm) as a child process and relays stdin/stdout to the chat window
src/lib/chat/             Chat screen (ChatView / ChatLog / ChatQuestion) and conversation state (chat.svelte.ts)
src/lib/ToolsView.svelte Tools window (reused by switching between Revolver / Palette)
src/lib/settings/         Settings window (SettingsView: General / Privacy / OCR / Type & Revolver / AI / Commands / Permissions / About, HotkeyInput)
src/lib/platform.ts       Windows detection (userAgent) and the modifier key for in-window shortcuts (⌘ / Ctrl)
src/lib/tooltip.ts        Custom tooltip (`use:tooltip`). The title attribute is not used because it shows up slowly
vendor/beckwell-ai-chat/  Chat engine (git submodule). Imported as `$ai-chat/...`
skills/stashling/         Agent skill (linked from ~/.claude/skills/stashling)
```

## Key design decisions

- The panel is a nonactivating NSPanel. It does not activate the app, so hiding the panel returns keyboard input to
  the previous app, and a CGEvent ⌘V can be sent there. With a normal window, ⌘V would go to Stashling itself
- After swapping the NSWindow for an NSPanel, adding the styleMask alone does not make "clicking does not activate"
  work (the internal flag `_preventsActivation` is only set in NSPanel's init). `panel::convert` calls the private
  `_setPreventsActivation:`. If this does not take effect, click-to-paste stops at the check that the target app is frontmost
- Launch at Login uses `SMAppService.mainAppService`. The OS holds the state, so it is not stored. It cannot be
  registered from a dev binary (not a .app)
- The clipboard watcher polls `changeCount` every 350ms. Changes the app wrote itself are excluded via `own_change`
  (writing and updating `own_change` are serialized against the watcher thread with `clip_lock`)
- Copies carrying the nspasteboard.org Concealed / Transient / AutoGenerated types are not recorded (to protect
  passwords)
- Features that use AI (Smart join, translation, chat) must always carry the gold AI mark
- Results of split, translate and "Copy text" of an image are added at the top as new items, and the original item is kept. Join (Join lines /
  Smart join) and Unindent rewrite the selection (or the whole text if nothing is selected) in place from the toolbar
  above the editor. They replace it with `execCommand('insertText')`, so ⌘Z undoes them
- Pinned items (`items.pinned`) form their own group above the others: moving stays within the group and `prune` skips
  them. Results that the panel should show are selected by id (`reveal`), not as row 0, which may be a pinned item
- What can be done with an item is defined once, in `actionsFor` (HistoryPanel.svelte). The hover buttons and the ⌘K menu
  are both made from it, so add an action there, with `ai: true` if it sends the item to an AI provider
- The history filter (`store::Filter`) is applied in SQL before LIMIT / OFFSET; paging breaks if rows are dropped in the
  frontend. An app is matched by `source_app_id`, and by name only for items recorded before ids were stored
- Pause Recording is state (`kv`), not config: the watcher keeps advancing `last` while paused, and resuming marks the
  current change as `own_change`, so the last copy made while paused is never picked up. `ignored_apps` is checked
  before the clipboard is read. An entry goes by `id` (bundle identifier / executable name) because names are localized
- Clear History and `keep_days` go by `items.copied_at`, not `updated_at`, which editing also moves. They skip pinned
  items. Clearing deletes only what the question counted, then runs VACUUM and truncates the WAL so the text
  does not stay in the files (`secure_delete` is on for every other delete)
- Send via SSH (`ssh_targets`, `ssh_send_max_bytes`): `ssh` runs with `BatchMode=yes` (the app cannot answer a
  password or host key prompt), `-x -a -o ClearAllForwardings=yes` (an X11 forward from the user's ssh config would make
  the Linux command set this machine's clipboard) and a 60 s timeout; the host is refused if it starts with `-`, and
  the panel's pick must still match both name and host. macOS text goes through JXA, not pbcopy (pbcopy needs a locale
  and files RTF-looking text as RTF). The remote command goes
  through the login shell there (zsh, bash or fish), so built-in commands keep to words and single-quoted strings with
  no backslash or single quote inside; the Linux one is wrapped in `sh -c '...'`. wl-copy / xclip stay in the
  background, so their output must go to /dev/null or ssh waits for them. xclip gets no type for text (`-t` would offer only
  that one target); wl-copy gets `text/plain;charset=utf-8` (it adds the other text types itself). The panel gets only names and hosts; the commands stay in Rust. Windows as a target is
  not built in (an SSH session there cannot reach the desktop clipboard)
- 2D codes (QR) are generated as SVG with the Rust `qrcode` crate and shown in a dialog inside the panel
- Text is edited directly in the preview area (textarea) on the right of the panel and saved 400ms after input, and
  before switching items or running an action.
  While editing, hovering does not change the selection (so the edit target does not change when the mouse crosses
  the list).
  The source of truth for the text being edited is local (`localEdits`, versioned per item id). Refetching the list
  flushes the save queue before reading, and input newer than the start of the fetch is layered over the response. A
  failed save is retried while the item still exists, and actions that use the item's text are blocked until a save succeeds.
  The frontend has no test infrastructure, so if you change this, check the race paths in a local review
- The copy buffer is a normal window. The ActivationPolicy is Regular only while it is open
  (for focus and ⌘C/⌘V in the Edit menu)
- Items selected with the checkboxes in the list support Revolver / Palette / bulk paste / bulk delete. Revolver and
  Palette reuse a single `tools` window, and closing it also stops the revolver. When only one item is selected, it is
  split into lines
- Type (⌨) is shown only for items that are ASCII (keyboard characters) only. During the countdown the user brings the
  input target to the front, and the text is typed into whatever app is frontmost at that moment (the destination is
  not checked). Shift is pressed first and held a little longer, and the Shift flag is also set on the key events
  (prevents uppercase turning into lowercase over a slow VNC; same as pbtype)
- OCR copy is enabled in the settings (`ocr_copy_enabled` in config.yaml) and started with `ocr_copy_hotkey` (default
  ⇧⌘2). Vision is called directly through objc2-vision rather than a swift script (no Command Line Tools needed, and
  since the process is resident, the model is already loaded from the second run on, so it is fast). The recognized
  text goes into the clipboard and the history, and the notification shows only the character count
  (so passwords on screen do not stay in Notification Center). Without the Screen Recording permission only the
  wallpaper is captured, so this is checked before capturing
- The settings window rewrites config.yaml line by line (yaml-edit is not used because its dependencies are heavy). It
  edits only the lines of keys that changed (commands and ignored_apps are rewritten as a whole), reads the result back, and does not
  write if it does not match the form or a key outside the form changed.
  Hotkeys are switched before the file is written; if one cannot be registered, it is reverted to the previous key and
  nothing is saved (keeping the file and the running settings in sync).
  config.yaml load errors do not include values (serde's messages quote the value, which would put api_key on
  screen). The body of config.yaml is never passed to the WebView
  (it may contain api_key); external changes are detected by the sha256 of the body. Launch at Login is toggled on the
  spot because the OS holds the state
- Do not add a CLI command that reads out the history (it contains passwords too; agents must not read the real user's history — check the CLI against a test DB)
- `config_override_command` runs only the first time an AI feature is used (do not hit 1Password at startup)
- Command+Q asks before quitting (macOS, `src-tauri/src/quit.rs`, ported from cyberneura/flintkey). An NSEvent local
  key monitor installed in `setup` catches it: a sheet on the normal window it was sent to, or a free-standing alert
  from the history panel (`MAIN`, an NSPanel that cannot carry a sheet). The default menu's Quit is replaced by an
  item without the shortcut (`quit::replace_menu_item`). Keep it in step with flintkey's `quit.rs`.

## Updates

- Check for Updates… sits in the menu bar icon's menu (the notification area icon's on Windows) after About and
  Third-Party Licenses. It is the only check: there is no automatic one. `update.rs` does it all in Rust, so the web
  view has no updater permission and there is no npm package. It reads `plugins.updater.endpoints` in
  `tauri.conf.json` (`releases/latest/download/latest.json`), asks "Install and Restart / Later", downloads with the
  progress in the menu item's own label (disabled while it runs, plus an `AtomicBool` for clicks queued before that),
  verifies against `plugins.updater.pubkey`, installs and calls `app.restart()` (Stashling opens nothing that the
  launch arguments would lose; restart releases the single-instance lock before starting the new process). On Windows
  the plugin tears the app down (tray icon, single-instance lock; `update.rs` moves that to the main thread, which
  owns them), runs the NSIS installer, which starts the app again, and exits the process; if the installer cannot be
  started, the error dialog quits the app, which cannot go on without them. The check times out after 30 s and the download after 15 min (the plugin has no timeout of its
  own, and a stalled connection would leave the menu item disabled)
- On macOS an update is refused when the executable is not inside `<name>.app/Contents/MacOS` (`pnpm tauri dev`):
  the plugin would replace the executable's directory (`target/debug`) with the new bundle
- `requireSignedVersion` is on: the plugin refuses a signature whose trusted comment has no `version:` or another
  version than `latest.json` (no rollback with an older signed file)
- On macOS the dialogs go where the ⌘Q question goes: a sheet on the focused normal window, otherwise (the menu bar
  icon clicked from another app) a free-standing alert. Never on the history panel, and not on a window that already
  has a sheet (it would wait unseen behind it). The parent is picked and the dialog begun in one main-thread closure,
  so the window cannot close in between. On Windows they have no owner: rfd creates the dialog on a worker thread from
  the owner's HWND, and an owner closed in between turns the dialog into a silent Cancel
- Only release builds make the signed update files: `src-tauri/tauri.release.conf.json` (passed with `--config` in
  CI) turns on `bundle.createUpdaterArtifacts`. It stays out of `tauri.conf.json` because the bundler then requires
  `TAURI_SIGNING_PRIVATE_KEY`, and local builds (`pnpm local-deploy` too) would fail. On macOS the update file is
  `Stashling.app.tar.gz`, made only when `app` is in `--bundles`
- The updater key is the repository secrets `TAURI_SIGNING_PRIVATE_KEY` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, kept
  in 1Password. Losing it means installed apps can no longer be updated. Do not replace `pubkey` and the key after a
  release: installed apps verify with the old public key. A key that does not match `pubkey` is only a build warning;
  the publish job's check is what stops such a release
- The publish job downloads `Stashling_<version>_universal.app.tar.gz`, `Stashling_<version>_x64-setup.exe` and their
  `.sig`s from the draft, and `scripts/make-latest-json.sh` verifies each signature against `plugins.updater.pubkey`
  (key id, Ed25519 over the file, trusted comment, signed `version:`) before writing `latest.json`. It is attached to
  the draft before publishing. `scripts/release-decide.sh` refuses a version older than the latest release, so the
  latest release (which Check for Updates follows) never moves back
- To try it locally, generate a throwaway key (`pnpm tauri signer generate --ci -p <pw> -w <file>`), build the new
  version with `TAURI_SIGNING_PRIVATE_KEY=<file>`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD=<pw>`,
  `--bundles app --config src-tauri/tauri.release.conf.json` and a `--config` file that sets that key's `pubkey`, and
  the old one with a lower version, an `http://127.0.0.1:<port>/latest.json` endpoint and
  `dangerousInsecureTransportProtocol: true`. Serve a hand-written `latest.json` (`darwin-aarch64` / `darwin-x86_64`
  with the `.app.tar.gz` URL and the `.sig` contents) and the `.app.tar.gz`

## Windows

- OS-dependent code is split into `foo.rs` / `foo_win.rs` and loaded under the same module name with `#[path]` in
  `main.rs`. Both define the same functions so the caller (`main.rs`) does not need more `cfg`
- Windows has no nonactivating panel (a `WS_EX_NOACTIVATE` window cannot take keyboard input in the search field). The
  history panel takes focus normally; `pasteboard_win` remembers the foreground window from just before it opened, and
  on paste brings it back with `SetForegroundWindow` before sending Ctrl+V. Input cannot be sent to elevated
  (administrator) windows (UIPI)
- Clipboard change detection uses `GetClipboardSequenceNumber` (used the same way as macOS's `changeCount`)
- Default hotkeys map `Command` to `Control` (`config::default_config`). On Windows, `Command` is the Windows key
- The frontend uses `isWindows` from `platform.ts` to hide features Windows does not have (OCR, chat, commands,
  Permissions)
- Windows is tested on real hardware (it cannot be cross-built from macOS: rusqlite and ring need the MSVC C
  compiler). Run `cargo test` and `pnpm tauri build --bundles nsis` on Windows. The CI test job runs on both OSes

## AI chat

- beckwell-ai-chat is an engine without a UI. It was ported from Kayoiji's textpad (the Rust `agent.rs` and
  `src/lib/chat/*`). The comments in `chat_agent.rs` and `chat.svelte.ts` have been translated into English, so
  compare with the port source by code rather than by comments
- There is only one chat window, `chat`. `chat_agent` sends events only to this window. Opening chat for another item
  restarts the conversation in the same window via the `chat-item` event
- By default the CLI is started isolated from the user's settings (no MCP, hooks or permission rules are loaded;
  Claude Code gets no tools with `--tools ""` and runs with `--no-session-persistence`, Codex runs read-only with the
  command execution tools turned off). This is so that instructions planted in the clipboard cannot make it read
  local files. The child process is started in its own process group and stopped as a whole group. The working
  folder is `~/Library/Application Support/com.cyberneura.stashling/chat-workspace` (empty), and writing is forbidden
- After cloning, `git submodule update --init` is required

## Release and license notices

- If the version in `src-tauri/Cargo.toml` on main (keep it equal to package.json) has not been released, a push
  makes GitHub Actions build the macOS dmg (signed and notarized) and the Windows NSIS installer (unsigned), with the
  signed update files and `latest.json` (see Updates), and publish a Release (`.github/workflows/release.yml`). Fix
  PRs also bump the version before merging
- After adding or upgrading dependencies, regenerate THIRD-PARTY-NOTICES.txt with `pnpm notices` and commit it (CI
  checks it with `--check`).
  The generator stops when a new package ends up in vite's JS bundle, so add it to `BUNDLED`.
  Packages that only add CSS or fonts (like bootstrap-icons) cannot be detected, so add them to `BUNDLED` by hand
- The generator also stops when a new `*-sys` crate with a bundled C library appears. Check its license and add it to
  `NATIVE`
- cargo-about resolves all targets together and can list a crate that no single target ships (`zip` is Windows-only
  for the updater, its `nix` dependency Unix-only); the generator drops crates that the per-target `cargo metadata`
  walk of normal dependencies does not reach
- The macOS icon ships `Assets.car` (an asset catalog) in addition to `icon.icns`, referenced by `CFBundleIconName` in
  Info.plist. With ICNS alone, it shows up shrunk inside a light platter in the System Settings lists on macOS 27.
  Rebuild with `scripts/build-macos-icon.sh` (`src-tauri/icons/source/README.md`)

## Development

```sh
pnpm tauri dev
cd src-tauri && cargo test
cd src-tauri && cargo clippy --all-targets -- -D warnings
pnpm check
pnpm local-deploy   # sign, notarize and install to /Applications
```

- Take screenshots for manual checks with `screencapture -x -o -l <windowid>`. The dev process name is `stashling`
- Normal windows (Chat / Tools / Buffer) can be operated in the background with orca computer-use
  (`--app pid:<pid> --window-id <id>`). Background clicks do not reach the history panel (nonactivating NSPanel).
  Open the panel with ⌥⌘V via `osascript keystroke` and check it with key operations (↓, ⌘↵, etc.)
- To check the CLI, run `src-tauri/target/debug/stashling add ...` directly and inspect the DB
  (`~/Library/Application Support/com.cyberneura.stashling/history.sqlite3`) with `sqlite3`
- Type (⌨) and ⌘V paste send keys to the frontmost app, so they are not tested automatically
- Sending ⌘V needs the Accessibility permission. The dev binary and the app in /Applications are treated separately
  and each needs its own permission

## Coding rules

- Everything in the repository is in English: documentation, code comments, doc comments, log / error messages and
  UI text. The only exceptions are test data, quoted UI labels, and the literal Japanese the app handles (e.g. Japanese inputs and
  expected values in tests, and Japanese trigger phrases in the skill description)
- Code comments explain only the non-obvious WHY
- Dark theme only
