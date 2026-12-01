---
name: stashling
description: "Put text into the user's Stashling clipboard history, or hand it over as a Revolver (each ⌘B copies the next entry) or a Palette (one copy button per entry), with the `stashling` CLI (macOS). Use when the user has to paste several values somewhere themselves (form fields, a VNC session, a DB client), asks for text to be added to the clipboard history, or says Stashling / リボルバー / パレット. Japanese triggers: 履歴に追加して, ストラッシュリングに入れて, 順番に貼れるようにして, パレットで出して."
---

# stashling

`stashling` is the command line of Stashling, the menu bar clipboard history app.
It hands text to the running app; it never prints anything from the history
(there is no command to read it, on purpose: it holds passwords).

Check it is installed with `stashling --version`. If the command is missing, the
user installs it from the menu bar: Stashling → Install Command Line Tool… (links
`/usr/local/bin/stashling`).

## Commands

```sh
stashling add "TEXT"                          # one history item
stashling add --input /path/file.txt          # the file as one item (one trailing newline dropped)
stashling add --lines --input /path/file.txt  # one item per non-empty line
stashling revolver "first" "second" "third"   # each ⌘B (configurable) copies the next one
stashling palette --json --input /path/palette.json
```

- `revolver` and `palette` take one entry per argument, or one per non-empty line
  of `--input FILE`, or with `--json` a JSON array of strings or of
  `{"label": "...", "text": "..."}` objects (`label` is optional and is shown
  above the text, like clipboard-palette).
- Put `--` before texts that start with `-`. `--json` reads only from `--input` or
  stdin; arguments and `--input` cannot be combined.
- Revolver and Palette share one window: a new request replaces what it shows.
- The first `add`ed entry ends up on top of the history.
- Limits: 2000 entries, 4 MB.

## How to call it

- Write longer or multi-line text, and JSON, to a file in your scratch directory
  with a file-writing tool and pass it with `--input`, instead of a heredoc,
  pipe or `$(...)` (quotes, `$` and backslashes break in shells, and a sandbox
  only lets a call out when the whole call matches its allow-list). Delete the
  file afterwards; it may hold secrets.
- The call writes a request into
  `~/Library/Application Support/com.cyberneura.stashling/inbox/`. A sandbox that
  limits writes to the project (Claude Code's) can refuse it: run that one call
  outside the sandbox (the Bash tool's sandbox override). Adding `stashling *` to
  `sandbox.excludedCommands` instead lets every later call out too; that is the
  user's decision.
- The output confirms the request was queued, e.g. `Sent 3 entries for the Palette.`
  When it says `Stashling is not running`, nothing appears until the user starts
  Stashling; tell them. Exit status 2 means the request was refused (the message
  says why).
- Then tell the user what to do: for a Revolver, focus the target field and press
  ⌘B for each value (⌘⇧B goes back; closing the Tools window stops it); for a
  Palette, click an entry to copy it.
- Entries are shown on screen and copied to the clipboard in plain text. Say so
  when handing over secrets, and prefer the Revolver/Palette over `add` for
  one-off secrets: `add` keeps them in the history.
