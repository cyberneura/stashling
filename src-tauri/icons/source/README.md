# アイコンの元

- `app-icon.svg`: アプリのアイコン。背景の外側に透明な余白がある (macOS 用)
- `tray-template.svg`: macOS のメニューバー用のテンプレート画像

Windows 用の `icon.ico` (exe・タスクバー) と `tray-win.png` (タスクトレイ) は、透明な余白を付けない。
Windows は余白を足さないので、余白があるとアイコンが小さく見える。`app-icon.svg` の背景の矩形だけを描く:

```shell
sed 's/width="1024" height="1024" viewBox="0 0 1024 1024"/viewBox="100 100 824 824"/' app-icon.svg | rsvg-convert -w 1024 -h 1024 -o /tmp/stashling-icon-windows.png
pnpm tauri icon /tmp/stashling-icon-windows.png -o /tmp/stashling-icons-windows
cp /tmp/stashling-icons-windows/icon.ico src-tauri/icons/
cp /tmp/stashling-icons-windows/64x64.png src-tauri/icons/tray-win.png
```
