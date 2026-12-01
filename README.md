# Stashling

A clipboard history app that lives in the macOS menu bar.
Press **⌥⌘V** to open the history, then click an item (or press ↵) to paste it into the app you were using.

## Features

- Text and image history, stored locally (SQLite in `~/Library/Application Support/com.cyberneura.stashling/`).
  Copies marked as concealed or transient by password managers (the nspasteboard.org types) are not recorded.
- Copying something that is already in the history moves it to the top instead of adding a duplicate.
- Search (all space-separated terms must match), keyboard navigation and quick paste with ⌘1–⌘9.
- Drag the handle on the left of an item to reorder the history.
- Actions that appear in the bottom-right corner when you hover over an item:

| Icon | Action | Sends data outside? |
|---|---|---|
| ✎ | Edit the text in an editor window | No |
| `>_` | Run a command from `config.yaml` with the text as `$1` | Only if your command does |
| ✂ | Split into items by line, or by blank line | No |
| ¶ | Join wrapped lines (local), or **Smart join** (local join + AI cleanup) | Smart join: **AI** |
| ↻ | Revolver: each ⌘B copies the next line, ⌘⇧B the previous one | No |
| 文A | Translate (Japanese ↔ English by default) | **AI** |
| 💬 | Start a chat in Beckwell with the text prefilled | **AI** |
| 🗑 | Delete | No |

  Every action that sends the text to an AI provider has a gold **AI** badge, so you do not send secrets by accident.
  Results of split, join and translate are added at the top and the original is kept. As with copying, a result
  identical to an existing item moves that item to the top instead of adding a duplicate.

- **Copy buffer**: turn on "Save copies to the copy buffer" (menu bar or the panel header). Every text you copy is
  appended to the buffer, one per line. Open the buffer window to edit it, copy it all, or export it to a file.

## Keyboard shortcuts (history panel)

| Key | Action |
|---|---|
| ↑ / ↓ | Select |
| ↵ | Paste |
| ⌘↵ | Copy only |
| ⌘1 – ⌘9 | Paste the n-th item |
| ⌘E | Edit |
| ⌘⌫ | Delete |
| Esc | Close |

## Permissions

Pasting is done by sending ⌘V to the frontmost app, which needs **Accessibility** permission
(System Settings → Privacy & Security → Accessibility). Without it, Stashling copies the item and tells you to paste
yourself. The menu bar item "Accessibility Permission…" opens the setting.

## Configuration

`~/.config/stashling/config.yaml` is created on first launch. Edit it from the menu bar ("Edit Config…") and choose
"Reload Config".

```yaml
hotkey: Alt+Command+V
revolver_next_hotkey: Command+B       # registered only while the revolver runs
revolver_prev_hotkey: Command+Shift+B
max_items: 2000

commands:                             # the item text is passed as $1
  - name: Word count
    command: printf %s "$1" | wc
  - name: Open URL
    command: open -- "$1"

ai:
  provider: openai                    # openai | anthropic
  model: gpt-6-luna
  # api_key: sk-...                   # or OPENAI_API_KEY / ANTHROPIC_API_KEY
  translate_to: auto                  # auto = Japanese <-> English, or e.g. "Korean"

beckwell_path: /usr/local/bin/beckwell

# YAML printed by this command is merged over the file. It runs the first time an AI feature is used,
# so starting Stashling never triggers a 1Password prompt.
# config_override_command: op read "op://development/stashling/config-yaml"
```

Commands run with `/bin/zsh -lc`, time out after 60 seconds, and their output can be added to the history.

## Development

Requirements: macOS, Rust, Node.js 22.12+, pnpm.

```sh
pnpm install
pnpm tauri dev                     # run
cd src-tauri && cargo test         # Rust unit tests
cd src-tauri && cargo clippy --all-targets -- -D warnings
pnpm check                         # svelte-check
pnpm local-deploy                  # build, sign, notarize and install to /Applications
```

The development binary and the installed app are different programs for macOS, so each needs its own
Accessibility permission.

## License

MIT
