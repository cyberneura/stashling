# Icon sources

- `app-icon.svg`: The app icon. It has transparent padding outside the background (for macOS)
- `app-icon-small.svg`: For macOS 16pt / 32pt (@1x). The background extends to the edges and the artwork is enlarged.
  Small lists such as System Settings use this size on non-Retina screens
- `tray-template.svg`: Template image for the macOS menu bar

The Windows `icon.ico` (exe, taskbar) and `tray-win.png` (notification area) have no transparent padding.
Windows does not add padding itself, so padding makes the icon look small. Crop `app-icon.svg` to the bounds of its
background rectangle (the artwork stays):

```shell
sed 's/width="1024" height="1024" viewBox="0 0 1024 1024"/viewBox="100 100 824 824"/' app-icon.svg | rsvg-convert -w 1024 -h 1024 -o /tmp/stashling-icon-windows.png
pnpm tauri icon /tmp/stashling-icon-windows.png -o /tmp/stashling-icons-windows
cp /tmp/stashling-icons-windows/icon.ico src-tauri/icons/
cp /tmp/stashling-icons-windows/64x64.png src-tauri/icons/tray-win.png
```

The macOS `icon.icns` / `Assets.car` / `IconInfo.plist` are made with `macos-icon.swift` from the app-icon-sizing
skill (needs Xcode and `rsvg-convert`). The `icon.icns` from `pnpm tauri icon` is not used. Without `Assets.car`,
the icon shows up shrunk inside a light platter in the small lists on macOS 27:

```shell
ICON_SKILL=~/.claude/skills/app-icon-sizing scripts/build-macos-icon.sh
```
