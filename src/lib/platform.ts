/** WebView2 (Windows) and WKWebView (macOS) both name their platform in the user agent. */
export const isWindows = navigator.userAgent.includes('Windows');

/** The key held for in-window shortcuts: ⌘ on macOS, Ctrl on Windows. */
export function modKey(e: KeyboardEvent | MouseEvent): boolean {
  return isWindows ? e.ctrlKey : e.metaKey;
}

/** `⌘` + key on macOS, `Ctrl+` + key on Windows, for labels of in-window shortcuts. */
export function modLabel(key: string): string {
  return isWindows ? `Ctrl+${key}` : `⌘${key}`;
}

/** Where the tray icon lives. */
export const trayName = isWindows ? 'notification area' : 'menu bar';
