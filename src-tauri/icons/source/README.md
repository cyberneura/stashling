# アイコンの元

- `app-icon.svg`: アプリのアイコン。背景の外側に透明な余白がある (macOS 用)
- `app-icon-small.svg`: macOS の 16pt / 32pt (@1x) 用。背景を端まで広げ、図柄を大きくしている。
  システム設定などの小さい一覧は、非 Retina の画面でこの大きさを使う
- `tray-template.svg`: macOS のメニューバー用のテンプレート画像

Windows 用の `icon.ico` (exe・タスクバー) と `tray-win.png` (タスクトレイ) は、透明な余白を付けない。
Windows は余白を足さないので、余白があるとアイコンが小さく見える。`app-icon.svg` の背景の矩形だけを描く:

```shell
sed 's/width="1024" height="1024" viewBox="0 0 1024 1024"/viewBox="100 100 824 824"/' app-icon.svg | rsvg-convert -w 1024 -h 1024 -o /tmp/stashling-icon-windows.png
pnpm tauri icon /tmp/stashling-icon-windows.png -o /tmp/stashling-icons-windows
cp /tmp/stashling-icons-windows/icon.ico src-tauri/icons/
cp /tmp/stashling-icons-windows/64x64.png src-tauri/icons/tray-win.png
```

macOS 用の `icon.icns` / `Assets.car` / `IconInfo.plist` は、app-icon-sizing スキルの `macos-icon.swift` で作る
(Xcode と `rsvg-convert` が要る)。`pnpm tauri icon` の `icon.icns` は使わない。`Assets.car` を同梱しないと、
macOS 27 の小さい一覧でアイコンが明るい台座の中に縮んで出る:

```shell
ICON_SKILL=~/.claude/skills/app-icon-sizing scripts/build-macos-icon.sh
```
