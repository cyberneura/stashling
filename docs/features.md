# What Stashling can do

Stashling keeps the text and images you copy. Press **⌥⌘V** (Ctrl+Alt+V on Windows), choose an item, and it is
pasted into the app you were using. This page shows what else you can do with it. Unless a section says otherwise,
it works on macOS and Windows.

![Searching the history, unindenting a code snippet in the editor and showing a URL as a QR code](images/demo.gif)

- [Paste from the history into the app you were using](#paste-from-the-history-into-the-app-you-were-using)
- [Pin the items you use often](#pin-the-items-you-use-often)
- [Find an item with several words](#find-an-item-with-several-words)
- [Show only links, images, or one app's copies](#show-only-links-images-or-one-apps-copies)
- [Fix the text before you paste it](#fix-the-text-before-you-paste-it)
- [Actions on each item, with AI ones marked](#actions-on-each-item-with-ai-ones-marked)
- [Run your own commands on an item](#run-your-own-commands-on-an-item)
- [Send an item to another machine's clipboard over SSH](#send-an-item-to-another-machines-clipboard-over-ssh)
- [Split an item into lines](#split-an-item-into-lines)
- [Show an item as a QR code](#show-an-item-as-a-qr-code)
- [Type an item key by key where paste does not work](#type-an-item-key-by-key-where-paste-does-not-work)
- [Copy several items one after another with ⌘B](#copy-several-items-one-after-another-with-b)
- [A palette of copy buttons, also from the command line](#a-palette-of-copy-buttons-also-from-the-command-line)
- [Ask Claude Code, Codex or fm about an item](#ask-claude-code-codex-or-fm-about-an-item)
- [Copies from password managers are not kept](#copies-from-password-managers-are-not-kept)
- [Pause recording, or leave out an app](#pause-recording-or-leave-out-an-app)
- [Clear the history, or let it expire](#clear-the-history-or-let-it-expire)
- [Copy the text in a part of the screen](#copy-the-text-in-a-part-of-the-screen)
- [Copy the text in an image you copied](#copy-the-text-in-an-image-you-copied)
- [Update from the menu](#update-from-the-menu)

## Paste from the history into the app you were using

![The history window: copied items on the left, the selected item on the right](images/history.png)

The history opens in the middle of the screen the mouse pointer is on. Click an item or press ↵ and Stashling pastes it into the app that was
in front, so you do not have to switch back. ⌘1 to ⌘9 paste the first nine items, and ⌘↵ only copies. Each row shows
when the item was copied and from which app. Drag the handle on the left of a row to change the order.

Copying something that is already in the history moves it to the top instead of adding it twice.

On macOS, pasting needs Accessibility permission. Without it, Stashling copies the item and you paste it yourself.

## Pin the items you use often

Point at an item and click the pin (or press ⌘P). Pinned items stay at the top of the list with a pin mark, and
Stashling keeps them when the history is full and old items are removed. They stay pinned when you copy the same text
again or edit it. Drag the handle to put them in the order you want, and press ⌘1 to ⌘9 to paste them. Check
several pinned items and open the Palette to get a copy button for each.

When the history opens, the latest copy is still the selected item, so ↵ pastes that.

## Find an item with several words

![Typing "cyberneura stash" leaves the two items that contain both words](images/search.png)

Type in the search field to narrow the list. With several words separated by spaces, only items that contain all of
them stay, in any order.

## Show only links, images, or one app's copies

Press ⌘F (or click the funnel next to the search field) and choose a type (text, links or images) or the app the items
were copied from. Type to narrow the choices, then press ↵. Open it again to combine a type with an app, and use the
search field as usual within the result. A link is an item that is one http or https URL and nothing else; it also
counts as text. The funnel turns blue and names the filter while it is on, and × clears it. The next time the history
opens, it shows everything again.

## Fix the text before you paste it

![A Python snippet in the editor on the right, with Unindent, Join lines and Smart join above it](images/editor.png)

The preview on the right is an editor: click it (or press ⌘E) and change the text. Changes are saved as you type.
The buttons above it change the selection, or all the text when nothing is selected:

- **Unindent** removes the indent that all lines share, for code copied from the middle of a file
- **Join lines** joins lines that were broken by a narrow window, such as text copied from a PDF or a terminal
- **Smart join** joins the lines and then lets AI clean up the result (marked **AI**)

⌘Z undoes them.

## Actions on each item, with AI ones marked

![Pointing at an item shows its action buttons; the translate and chat buttons have a gold AI badge](images/actions.png)

Point at an item and its actions appear: run a command, split, type, show as a QR code, translate, chat, send via SSH,
pin and delete.

Without the mouse, press ⌘K for the same actions on the selected item. Your own commands and your SSH targets are listed
one by one. Type a part of the name, such as "upper", and press ↵ to run it, or Esc to go back.

Every action that sends the text to an AI service has a gold **AI** badge, so you do not send a password or a
private note by accident. Translate is Japanese ↔ English by default and needs an OpenAI or Anthropic API key in the
settings.

## Run your own commands on an item

![The command menu of an item lists Word count, Open URL and Upper case](images/commands.png)

Add commands to `~/.config/stashling/config.yaml` and they appear in the `>_` menu of each item. The text of the item
is passed as `$1`, and the output can be added to the history.

```yaml
commands:
  - name: Word count
    command: printf %s "$1" | wc
  - name: Open URL
    command: open
```

macOS only.

## Send an item to another machine's clipboard over SSH

The send action (paper plane) lists the machines in `ssh_targets` and puts the item, text or image, on the chosen
machine's clipboard. Nothing is installed there: Stashling runs `ssh` and a command the other machine already has.

```yaml
ssh_targets:
  - name: Office Mac
    host: me@office-mac
    os: macos        # osascript (JavaScript for Automation)
  - name: Dev box
    host: devbox
    os: linux        # wl-copy, xclip or xsel (xsel: text only)
ssh_send_max_bytes: 1048576   # items bigger than 1 MB are not sent; 0 = no limit
```

- `ssh` runs without prompts, so the machine needs key authentication (or an agent) and a host key that is already in
  `known_hosts`. Hosts from `~/.ssh/config` work.
- On a Mac, the user must be logged in on its screen. On Linux, Stashling finds the Wayland socket or uses X display
  `:0`; set `command` (and `image_command` for images) to use something else. The item comes on standard input.
- Windows is not built in: a program started over SSH on Windows does not reach the clipboard of the desktop session.
  A Windows machine can still send, to a Mac or Linux machine, with the OpenSSH Client that Windows includes
  (Settings > System > Optional features).

## Split an item into lines

![After "Split by line", apple, banana, cherry and dragon fruit are separate items at the top](images/split-result.png)

The ✂ action turns an item into one item per line, or one per paragraph (split by blank line). The new items go to the
top and the original stays.

## Show an item as a QR code

![The URL of the selected item shown as a large QR code](images/qr-code.png)

The ▦ action shows the text as a QR code, so you can move a URL or a short text to your phone. The code is made in the
app.

## Type an item key by key where paste does not work

Some windows do not accept a paste: a VNC viewer, a remote console, some password prompts. The ⌨ action types the
item one key at a time instead. After you press it, you have 3 seconds (shown in the menu bar) to bring the target
window to the front. Typing stops if you switch to another app, so the rest of a password does not end up in the
wrong place. The button is shown only for items made of keyboard characters, and you can slow the typing down for
slow connections.

## Copy several items one after another with ⌘B

![Four items checked; the bar above the list offers Revolver, Palette, Paste all and Delete](images/select-several.png)

Check several items and a bar appears with **Revolver**, **Palette**, **Paste all** and **Delete**.

![The Revolver window with five entries; the second one is the next to be copied](images/revolver.png)

**Revolver** is for filling in a form from a list. Each ⌘B, in any app, puts the next entry on the clipboard, and
⌘⇧B goes back. Click an entry to jump to it. If you check only one item, its lines become the entries.

## A palette of copy buttons, also from the command line

![The Palette window with five labelled entries: Staging site, Thanks reply, Top products (SQL), Deploy command and Test card number](images/palette.png)

**Palette** shows one copy button per entry. Entries can have labels when they come from the command line tool:

```sh
stashling palette --json --input snippets.json   # [{"label": "...", "text": "..."}]
stashling revolver one two three
stashling add "some text"                          # add to the history
```

Scripts and AI agents can use these commands (there is an agent skill for them in the repository). There is no
command that reads the history.

## Ask Claude Code, Codex or fm about an item

![A chat about a code snippet: asked to add type hints, Claude Code answers with the changed function and Copy and Add to history buttons](images/chat.png)

The 💬 action opens a chat about the item with Claude Code, Codex or fm (Apple's on-device model on macOS 27 and
later), using the command line tool already on your Mac. Answers and code blocks can be copied or added to the
history. By default the tool runs without your own settings, MCP servers or hooks, and Claude Code gets no tools.

macOS only.

## Copies from password managers are not kept

Password managers mark what they copy as private. Stashling does not record those copies, on macOS and on Windows.
The history is kept only on your computer.

## Pause recording, or leave out an app

Some apps do not mark private copies. Choose **Pause Recording** in the menu bar icon's menu before you handle something
that should not be kept. The history window shows **Paused · Resume** until you click it, also after a restart, and
nothing you copied meanwhile appears later.

To never record an app, add it under Settings → Privacy: pick it from the apps in your history, or type its name.

## Clear the history, or let it expire

Copied a password from an app that does not mark it, or about to share your screen? Choose **Clear History** in the
menu bar icon's menu (or Settings → General) and delete what you copied in the last 15 minutes, in the last 24 hours,
or everything. Stashling tells you how many items will go and asks first.

To clean up on its own, set **Keep history for** in Settings to 1, 7, 30 or 90 days. Items you copied longer ago are
then deleted. Pinned items are always kept.

## Copy the text in a part of the screen

Press ⇧⌘2 and select an area of the screen. The text in it (Japanese and English) is copied and added to the history,
and the screenshot is deleted right away. It is off by default (turn it on in Settings) and needs Screen Recording
permission. macOS only.

## Copy the text in an image you copied

Select an image in the history and press **Copy text** above its preview (or choose it in the ⌘K menu). The text in it
(Japanese and English) is added as a new item and selected, ready to paste, split, translate or search. The image stays.
It is read on your Mac and sent nowhere, and works without Screen Recording permission. macOS only.

## Update from the menu

Choose **Check for Updates…** in the menu bar icon's menu (the notification area icon's menu on Windows). If there is
a new version, Stashling asks first, then downloads it (the menu item shows the progress), installs it and restarts.
It never checks on its own.
