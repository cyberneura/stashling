# Stashling

A clipboard history app that lives in the macOS menu bar (and, with fewer features, in the Windows notification
area; see [Windows](#windows)).
Press **⌥⌘V** to open the history, then click an item (or press ↵) to paste it into the app you were using.

Website: https://www.cyberneura.com/app/stashling

![Searching the history, unindenting a code snippet in the editor and showing a URL as a QR code](docs/images/demo.gif)

## What it can do

**[See every feature with screenshots →](docs/features.md)**

- **Paste into the app you were using.** ⌥⌘V opens the history; ↵ or a click pastes the item, ⌘1–⌘9 paste the first
  nine. Copying something again moves it to the top instead of adding it twice.
- **Pin what you reuse.** Pinned items stay at the top and are never removed to make room for new copies.
- **Search with several words.** Only items that contain all the words stay.
- **Fix the text before pasting.** The preview is an editor, with Unindent, Join lines and Smart join (AI).
- **Actions on each item.** Run your own commands, split into lines, show as a QR code, translate, send it to another
  machine's clipboard over SSH, and type it key by key for a VNC viewer or a password prompt that refuses a paste. Actions that send text to AI have a gold **AI** badge.
- **Revolver and Palette.** Check several items, then copy them one after another with ⌘B from any app, or get one
  copy button per entry. The `stashling` command line tool opens them too.
- **Chat about an item** with Claude Code, Codex or fm, using the CLI already on your Mac.
- **Clear the history** of the last 15 minutes, the last 24 hours or all of it, or let old items expire.
- **Private copies stay out.** Copies that password managers mark as private are not recorded, you can pause recording
  and leave out whole apps, and the history stays on your computer.
- **Updates from the menu.** **Check for Updates…** in the menu bar icon's menu installs a new version and restarts.

## Install

```sh
brew install --cask cyberneura/tap/stashling
```

Or download `Stashling_<version>_universal.dmg` (Apple Silicon + Intel) from the
[Releases page](https://github.com/cyberneura/stashling/releases/latest). It is signed with a Developer ID
certificate and notarized by Apple. Requires macOS 13 or later.

For Windows, download `Stashling_<version>_x64-setup.exe` from the same page.

To update, choose **Check for Updates…** in the menu bar icon's menu (the notification area icon's menu on Windows).
It asks before it downloads anything, then installs the new version and restarts Stashling. Stashling never checks
on its own.

## Features

- Text and image history, stored locally (SQLite in `~/Library/Application Support/com.cyberneura.stashling/`).
  Copies marked as concealed or transient by password managers (the nspasteboard.org types) are not recorded.
- Copying something that is already in the history moves it to the top instead of adding a duplicate.
- Search (all space-separated terms must match), a filter by type and source app (⌘F), keyboard navigation and quick paste with ⌘1–⌘9.
- Clear the history from the menu bar (**Clear History**) or Settings → General: the last 15 minutes, the last 24
  hours, or all. Stashling says how many items it will delete and asks first; there is no undo. With **Keep history
  for** (`keep_days`), items are also deleted once they are older than 1, 7, 30 or 90 days (checked at startup and
  every hour). Both go by when an item was last copied or added; editing or pasting it does not count. Pinned items
  are kept, and so are the copy buffer, the clipboard itself and the entries of an open Revolver or Palette window.
  Image files are deleted with their items, and deleted text is overwritten in the database file.
- **Pause Recording** in the menu bar: nothing you copy is recorded, neither in the history nor in the copy buffer,
  until you turn it off there or click **Paused · Resume** in the panel. It stays paused after a restart, and what you
  copied meanwhile does not show up later.
- **Apps not recorded** (Settings → Privacy, `ignored_apps`): copies made while one of these apps is in front are not
  recorded. Pick an app from the history or type its name. The app is the one in front when Stashling notices the
  copy, usually within 0.35 seconds, so a copy followed at once by a switch to another app is taken for that app's.
  A copy from an app that cannot be identified is recorded.
- What you ask Stashling itself to add (split, translate, OCR copy, `stashling add`) is recorded in both cases.
- Drag the handle on the left of an item to reorder the history.
- Pin an item (📌 or ⌘P) to keep it above all others. Pinned items do not count toward `max_items` and are not removed
  when the history is full. Copying the same content again or editing the text keeps the pin. You can reorder pinned
  items among themselves, and deleting works on them as on any other item. The panel opens with the latest copy
  selected, not the first pinned item; ⌘1–⌘9 count from the top of the list, pinned items included.
- Actions that appear in the bottom-right corner when you hover over an item, and in the ⌘K menu of the selected one:

| Icon | Action | Sends data outside? |
|---|---|---|
| `>_` | Run a command from `config.yaml` with the text as `$1` | Only if your command does |
| ✂ | Split into items by line, or by blank line | No |
| ⌨ | Type it key by key after a 3-second countdown (only items made of keyboard characters) | No |
| ▦ | Show the text as a 2D code (QR code) | No |
| 文A | Translate (Japanese ↔ English by default) | **AI** |
| 💬 | Chat about the text with Claude Code, Codex or fm (see below) | **AI** |
| T | Images, macOS: add the text in the image as a new item (read on your Mac with Vision; Japanese and English) | No |
| 📌 | Pin to the top, or unpin | No |
| 🗑 | Delete | No |

  Every action that sends the text to an AI provider has a gold **AI** badge, so you do not send secrets by accident.
  Results of split, translate and the text of an image are added at the top and the original is kept. As with copying, a result
  identical to an existing item moves that item to the top instead of adding a duplicate.

- **Editing**: the preview on the right is an editor. Click it and type; changes are saved as you go (⌘E moves the
  cursor there, Esc goes back to the search field). The toolbar above it rewrites the selection, or all the text
  when nothing is selected: **Unindent**, **Join lines** (join wrapped lines) and **Smart join** (local join + AI
  cleanup, marked **AI**). ⌘Z undoes them.

- **Type**: for windows that refuse a paste, such as a VNC viewer or a password prompt. After you press ⌨, bring
  the target window to the front during the countdown shown in the menu bar; Stashling then types the text one key
  at a time (like `pbtype`), holding Shift long enough for slow VNC links. Typing stops if the focus moves to another
  app, so the rest of a password does not end up somewhere else. "Stop Typing" in the menu bar cancels it.
  Keys follow the US layout, and Accessibility permission is required.

- **Select several items** with the checkbox at the left of each row. A bar appears with:
  - **Revolver**: opens the Tools window; each ⌘B copies the next entry, ⌘⇧B the previous one, from any app.
    Click an entry to jump to it. Closing the window stops the revolver.
  - **Palette**: the same Tools window with one copy button per entry.
  - **Paste all**: pastes the selected text items joined by new lines (images are skipped).
  - **Delete**: click twice to delete the selected items.

  When only one item is selected, Revolver and Palette split it into lines. Images are skipped by Revolver,
  Palette and Paste all. Only rows shown in the list stay selected (a search or a filter clears the others). Esc clears the
  selection.

- **OCR copy**: turn it on in Settings (or `ocr_copy_enabled` in `config.yaml`), then press ⇧⌘2 (`ocr_copy_hotkey`) from any app and
  select an area of the screen (Space picks a window, Esc cancels). The text in it (Japanese and English) is copied
  and added to the history. The notification shows only the number of characters, and the captured image is
  deleted right away. Screen Recording permission is required.

- **Copy text** (macOS), above the preview of an image, reads the text in an image that is already in the history and adds it
  as a new item. It needs no permission, and OCR copy does not have to be turned on.

- **Copy buffer**: turn on "Save copies to the copy buffer" (menu bar or the panel header). Every text you copy is
  appended to the buffer, one per line. Open the buffer window to edit it, copy it all, or export it to a file.

## Windows

The Windows version (64-bit Windows 10 and 11) has the history, search, editing, split, 2D code, translate and Smart
join, Type, Revolver, Palette, the copy buffer, Settings and Launch at Login. The rest of this README describes
macOS; on Windows these differ:

- The installer is not code-signed, so SmartScreen warns on first run ("More info" → "Run anyway"). It installs for
  the current user into `%LOCALAPPDATA%\Stashling` and needs no administrator rights.
- The history hotkey is **Ctrl+Alt+V**, the revolver keys are Ctrl+B and Ctrl+Shift+B, and the shortcuts in the
  windows use Ctrl where macOS uses ⌘ (Ctrl+↵ copies, Ctrl+1–9 pastes the n-th item, and so on).
- The icon is in the notification area: a left click opens the history, a right click the menu. Countdown and
  revolver status are shown in the icon's tooltip, as a Windows tray icon has no title.
- The history panel is an ordinary window that takes the focus; when you choose an item, Stashling brings the
  previous window back to the front and sends Ctrl+V. No permission is needed, but Windows does not let an app
  send keys to a window that runs as administrator, so there Stashling only copies.
- Copies marked with `ExcludeClipboardContentFromMonitorProcessing`, `CanIncludeInClipboardHistory` = 0 or
  `Clipboard Viewer Ignore` (what password managers set on Windows) are not recorded.
- Type uses the active keyboard layout (on macOS the US layout).
- Data is in `%APPDATA%\com.cyberneura.stashling\`, the configuration in `%USERPROFILE%\.config\stashling\config.yaml`.
- Launch at Login is the `Stashling` value in the user's `Run` registry key.
- Not available on Windows: **OCR copy**, **Copy text** of an image, the **AI chat**, **Run a command** (`commands` in `config.yaml`),
  `config_override_command` (set the API key in `config.yaml` or in `OPENAI_API_KEY` / `ANTHROPIC_API_KEY`), the
  Permissions pane, and "Install Command Line Tool…". The command line itself works: run
  `%LOCALAPPDATA%\Stashling\stashling.exe add "some text"`. A terminal does not wait for it, so its message can
  appear after the next prompt.

## Command line

Menu bar → **Install Command Line Tool…** links `/usr/local/bin/stashling`. Agents can use it too
(`skills/stashling/SKILL.md` is an agent skill for it).

```sh
stashling add "some text"                    # add to the history (or pipe text into it)
printf 'a\nb\n' | stashling add --lines      # one item per line
stashling revolver one two three              # open the Revolver with these entries
stashling palette --json --input items.json   # [{"label": "...", "text": "..."}] or ["..."]
```

The command drops a request into `~/Library/Application Support/com.cyberneura.stashling/inbox/` (readable only by
you), which the app picks up within a second, or when it next starts. Revolver and Palette share one window, so of
several requests queued while the app was not running only the last one stays on screen. There is no command that
reads the history.

## AI chat

The chat window talks to an AI CLI on your Mac:

- **Claude Code** (`claude`) and **Codex** (`codex`): installed and signed in. Stashling starts them through your
  login shell, so they are found on your usual `PATH`.
- **fm** (Apple Foundation Models): ships with macOS 27 and later, runs on the Mac, no sign-in.
 The chat engine is
[beckwell-ai-chat](https://github.com/cyberneura/beckwell-ai-chat) (a git submodule in `vendor/`).

- The clipboard item is sent with the first message; the AI is told to treat it as data, not instructions.
- Code blocks and answers can be copied or added to the clipboard history.
- By default the CLI runs isolated from your settings: no MCP servers, hooks or permission rules. Claude Code gets
  no tools at all and does not save the session; Codex runs read-only without its command tools.
  "Use my CLI settings" turns this off: your tools, MCP servers and hooks become available, some of them outside
  the sandbox, and the CLI keeps its usual session history.
- Opening the chat on another item reuses the window and starts a new conversation.

## Keyboard shortcuts (history panel)

| Key | Action |
|---|---|
| ↑ / ↓ | Select |
| ↵ | Paste |
| ⌘↵ | Copy only |
| ⌘1 – ⌘9 | Paste the n-th item |
| ⌘E | Move the cursor to the editor (Esc to go back) |
| ⌘K | Choose an action for the selected item (the same ones as the hover buttons; type to find one) |
| ⌘P | Pin to the top, or unpin |
| ⌘F | Show only one type (text, links, images) or the items copied from one app |
| ⌘⌫ | Delete |
| Esc | Close |

## Quitting (macOS)

Command+Q asks before quitting. In a normal window (settings, chat, Copy Buffer and the other tools) the question is a
sheet on that window, and Quit or a second Command+Q quits. In the history panel it is a free-standing alert that only
its Quit / Cancel buttons answer (the system draws it, so the app does not see keys pressed while it is up). Choosing
Quit Stashling in the menu bar icon's menu or the app menu with the mouse quits without asking. Because the key is
caught first, Command+Q cannot be recorded as a hotkey in Settings.

## Permissions

Pasting is done by sending ⌘V to the frontmost app, which needs **Accessibility** permission
(System Settings → Privacy & Security → Accessibility). Without it, Stashling copies the item and tells you to paste
yourself. Settings → Permissions shows whether Accessibility and Screen Recording are allowed and opens each setting.

OCR copy needs **Screen Recording** permission (System Settings → Privacy & Security → Screen Recording). macOS asks
the first time you use it; restart Stashling after allowing it.

## Configuration

Open **Settings…** (⌘,) from the menu bar. The Settings window edits `~/.config/stashling/config.yaml` (created on
first launch) and keeps your comments: only the lines of the values you changed are rewritten (the `commands`
and `ignored_apps` lists are written anew when you change them; comments after its last entry are kept). Launch at Login is
there too. **About Stashling** in the menu bar opens its About pane.

The API key and `config_override_command` are not shown in the window; set them in the file. After editing the file
by hand, press **Reload** in Settings → General. The keys:

```yaml
hotkey: Alt+Command+V
revolver_next_hotkey: Command+B       # registered only while the revolver runs
revolver_prev_hotkey: Command+Shift+B
ocr_copy_enabled: false               # OCR copy (needs Screen Recording permission)
ocr_copy_hotkey: Shift+Command+2
max_items: 2000                       # pinned items do not count
ignored_apps:                         # their copies are not recorded; [] for none
  - name: Terminal
    id: com.apple.Terminal            # optional; the executable's file name on Windows
keep_days: 0                          # delete items last copied more days ago; 0 = keep them
type_delay_seconds: 3                 # countdown before typing (at least 1)
type_interval_ms: 100                 # per character; raise it for slow VNC links

commands:                             # the item text is passed as $1
  - name: Word count
    command: printf %s "$1" | wc
  - name: Open URL
    command: open -- "$1"

ssh_targets:                          # "Send via SSH" puts an item on these machines' clipboards
  - name: Office Mac
    host: me@office-mac               # anything ssh takes, ~/.ssh/config aliases too
    os: macos                         # macos | linux
  - name: Dev box
    host: devbox
    os: linux
    # command: my-copy                # optional: your own command for text (reads stdin)
    # image_command: my-copy          # optional: the same for images (PNG on stdin)
ssh_send_max_bytes: 1048576           # bigger items are not sent; 0 = no limit

ai:
  provider: openai                    # openai | anthropic
  model: gpt-6-luna
  # api_key: sk-...                   # or OPENAI_API_KEY / ANTHROPIC_API_KEY
  translate_to: auto                  # auto = Japanese <-> English, or e.g. "Korean"


# YAML printed by this command is merged over the file. It runs the first time an AI feature is used,
# so starting Stashling never triggers a 1Password prompt.
# config_override_command: op read "op://development/stashling/config-yaml"
```

Commands run with `/bin/zsh -lc`, time out after 60 seconds, and their output can be added to the history.

## Development

Requirements: macOS 13+ (or Windows 10+ with the MSVC build tools), Rust, Node.js 22.12+, pnpm.

```sh
git submodule update --init
pnpm install
pnpm tauri dev                     # run
cd src-tauri && cargo test         # Rust unit tests
cd src-tauri && cargo clippy --all-targets -- -D warnings
pnpm check                         # svelte-check
pnpm local-deploy                  # build, sign, notarize and install to /Applications
```

The development binary and the installed app are different programs for macOS, so each needs its own
Accessibility permission.

On Windows, `pnpm tauri build --bundles nsis` writes the installer to
`src-tauri/target/release/bundle/nsis/`. Code for one platform lives in its own file where it can
(`pasteboard.rs` / `pasteboard_win.rs`, `login_item.rs` / `login_item_win.rs`, `ocr.rs` / `ocr_unsupported.rs`),
with the same functions on both sides.

## Release

Releases are built on GitHub Actions (`.github/workflows/release.yml`) and published as a GitHub Release.
A push to `main` releases the version in `src-tauri/Cargo.toml` (which `package.json` must match) if it is not
published yet and is newer than the latest release; otherwise nothing happens. So bumping the version in a pull
request and merging it releases it, and so does:

```sh
pnpm release          # 0.7.0 -> 0.7.1 (patch)
pnpm release minor    # 0.7.0 -> 0.8.0
```

The script needs a clean `main` in sync with `origin/main`. It bumps the version, pushes the commit, follows the
run that push started, and checks that the Release was published. The workflow tests on macOS and Windows,
builds a universal dmg (the app and the dmg are Developer ID signed, notarized and stapled) and a Windows NSIS
installer (not code-signed) into a draft Release, and publishes it only when both are there; a missing signing secret fails the build up front.
Both builds also make the signed update files, and the publish step writes `latest.json` (what Check for Updates
reads) after verifying every signature against the public key in `tauri.conf.json`. The cask in
[cyberneura/homebrew-tap](https://github.com/cyberneura/homebrew-tap) follows the latest Release on its own (the
tap checks every hour).

## License

MIT. See [LICENSE](LICENSE).

## Third-party licenses

[`THIRD-PARTY-NOTICES.txt`](THIRD-PARTY-NOTICES.txt) lists the licenses of the libraries bundled into the app:
the Rust crates compiled into the macOS and Windows binaries, SQLite (built from source by `rusqlite`), and what vite bundles
into the web view (`dependencies` in `package.json`, the Svelte runtime, Tailwind CSS, Bootstrap Icons and the
chat engine submodule). It is compiled into the app and shown by "Third-Party Licenses…" in the menu bar menu
and by `stashling --license`. Regenerate it after adding or updating a dependency:

```sh
cargo install cargo-about --version 0.9.2 --locked --features cli   # once
pnpm notices
```

The Rust tests fail if a direct dependency is missing from it or a listed version is not in the lock files, and
CI regenerates it and fails if it differs.
