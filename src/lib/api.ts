import { invoke } from '@tauri-apps/api/core';
import { isWindows } from './platform';

export type Item = {
  id: number;
  kind: 'text' | 'image';
  text: string | null;
  imagePath: string | null;
  width: number | null;
  height: number | null;
  sourceApp: string | null;
  createdAt: number;
  updatedAt: number;
  /** Last copied or added; editing does not move it. */
  copiedAt: number;
  pinned: boolean;
};

/** `id`: bundle identifier on macOS, executable file name on Windows. */
export type AppName = { name: string; id?: string | null };
/** `text` includes links; a link is an item that is one http(s) URL as a whole. */
export type KindFilter = 'text' | 'link' | 'image';
/** What of the history to list; null: no limit. */
export type ItemFilter = { kind: KindFilter | null; app: AppName | null };
export type UserCommand = { name: string; command: string };
export type SshTarget = { name: string; host: string };
export type CommandOutput = { stdout: string; stderr: string; code: number | null };
export type PasteOutcome = { pasted: boolean; notice: string | null };
export type BufferState = { text: string; enabled: boolean };
export type BufferSave = { status: 'saved'; text: string } | { status: 'conflict'; current: string };
export type ToolsMode = 'revolver' | 'palette';
export type ToolsState = { mode: ToolsMode | ''; entries: string[]; labels: (string | null)[]; generation: number; index: number | null };
export type SettingsForm = {
  hotkey: string;
  maxItems: number;
  /** 0: forever. */
  keepDays: number;
  ignoredApps: AppName[];
  ocrCopyEnabled: boolean;
  ocrCopyHotkey: string;
  typeDelaySeconds: number;
  typeIntervalMs: number;
  revolverNextHotkey: string;
  revolverPrevHotkey: string;
  aiProvider: string;
  aiModel: string;
  aiTranslateTo: string;
  commands: UserCommand[];
};
export type ClearRange = 'minutes15' | 'hours24' | 'all';
export type LoginStatus = { enabled: boolean; requiresApproval: boolean };
export type SettingsPage = {
  form: SettingsForm;
  revision: string;
  error: string | null;
  configPath: string;
  login: LoginStatus;
  permissions: { accessibility: boolean; screenRecording: boolean };
};
export type SaveResult = { page: SettingsPage; problem: string | null };
export type AboutInfo = { version: string; builtAt: number; zone: string | null };
export type AppInfo = { hotkey: string; revolverNextHotkey: string; revolverPrevHotkey: string; accessibility: boolean; version: string };

export const api = {
  listItems: (query: string, filter: ItemFilter, offset: number, limit: number) =>
    invoke<Item[]>('list_items', { query, filter, offset, limit }),
  getItem: (id: number) => invoke<Item | null>('get_item', { id }),
  pasteItem: (id: number, paste: boolean) => invoke<PasteOutcome>('paste_item', { id, paste }),
  deleteItem: (id: number) => invoke<void>('delete_item', { id }),
  updateItemText: (id: number, text: string) => invoke<void>('update_item_text', { id, text }),
  moveItem: (id: number, aboveId: number | null) => invoke<void>('move_item', { id, aboveId }),
  pinItem: (id: number, pinned: boolean) => invoke<void>('pin_item', { id, pinned }),
  addText: (text: string) => invoke<Item>('add_text', { text }),
  splitItem: (id: number, mode: 'lines' | 'paragraphs') => invoke<{ count: number; firstId: number }>('split_item', { id, mode }),
  reflowText: (text: string) => invoke<string>('reflow_text', { text }),
  unindentText: (text: string) => invoke<string>('unindent_text', { text }),
  smartJoinText: (text: string) => invoke<string>('smart_join_text', { text }),
  qrCodeSvg: (id: number) => invoke<string>('qr_code_svg', { id }),
  translateItem: (id: number) => invoke<Item>('translate_item', { id }),
  /** Adds the text in an image as a new item (macOS only). */
  imageTextItem: (id: number) => invoke<Item>('image_text_item', { id }),
  chatItem: (id: number) => invoke<void>('chat_item', { id }),
  settingsLoad: () => invoke<SettingsPage>('settings_load'),
  settingsSave: (form: SettingsForm, revision: string) => invoke<SaveResult>('settings_save', { form, revision }),
  settingsReload: () => invoke<SaveResult>('settings_reload'),
  settingsOpenFile: () => invoke<void>('settings_open_file'),
  loginSet: (enabled: boolean) => invoke<LoginStatus>('login_set', { enabled }),
  openPermission: (kind: 'accessibility' | 'screen_recording') => invoke<void>('open_permission', { kind }),
  aboutInfo: () => invoke<AboutInfo>('about_info'),
  openLicenses: () => invoke<void>('open_licenses'),
  listCommands: () => invoke<UserCommand[]>('list_commands'),
  runCommand: (id: number, index: number, name: string) =>
    invoke<CommandOutput>('run_command', { id, index, name }),
  listSshTargets: () => invoke<SshTarget[]>('list_ssh_targets'),
  /** Resolves to the notice to show ("Sent to …"). */
  sendViaSsh: (id: number, index: number, target: SshTarget) =>
    invoke<string>('send_via_ssh', { id, index, name: target.name, host: target.host }),
  typeItem: (id: number) => invoke<void>('type_item', { id }),
  pasteItems: (ids: number[], paste: boolean) => invoke<PasteOutcome>('paste_items', { ids, paste }),
  deleteItems: (ids: number[]) => invoke<void>('delete_items', { ids }),
  /** Asks in a native dialog; does not wait for the answer. */
  clearHistory: (range: ClearRange) => invoke<void>('clear_history', { range }),
  openTools: (mode: ToolsMode, ids: number[]) => invoke<number>('open_tools', { mode, ids }),
  toolsState: () => invoke<ToolsState>('tools_state'),
  toolsPick: (index: number, generation: number) => invoke<void>('tools_pick', { index, generation }),
  toolsSetMode: (mode: ToolsMode) => invoke<void>('tools_set_mode', { mode }),
  revolverStep: (forward: boolean) => invoke<void>('revolver_step_command', { forward }),
  stopRevolver: () => invoke<void>('stop_revolver'),
  revolverStatus: () => invoke<string | null>('revolver_status'),
  recordingPaused: () => invoke<boolean>('recording_paused'),
  recordingSetPaused: (paused: boolean) => invoke<void>('recording_set_paused', { paused }),
  sourceApps: () => invoke<AppName[]>('source_apps'),
  openBuffer: () => invoke<void>('open_buffer'),
  closePanel: () => invoke<void>('close_panel'),
  bufferGet: () => invoke<BufferState>('buffer_get'),
  thirdPartyNotices: () => invoke<string>('third_party_notices'),
  bufferSave: (base: string, text: string, force: boolean) =>
    invoke<BufferSave>('buffer_save', { base, text, force }),
  bufferSetEnabled: (enabled: boolean) => invoke<void>('buffer_set_enabled', { enabled }),
  bufferExport: (defaultName: string) => invoke<string | null>('buffer_export', { defaultName }),
  bufferCopy: () => invoke<void>('buffer_copy'),
  appInfo: () => invoke<AppInfo>('app_info'),
  openUrl: (url: string) => invoke<void>('open_url', { url }),
};

const MAC_KEYS: Record<string, string> = { alt: '⌥', option: '⌥', command: '⌘', cmd: '⌘', super: '⌘', shift: '⇧', control: '⌃', ctrl: '⌃' };
const WINDOWS_KEYS: Record<string, string> = { alt: 'Alt', option: 'Alt', command: 'Win', cmd: 'Win', super: 'Win', shift: 'Shift', control: 'Ctrl', ctrl: 'Ctrl' };

/** `Alt+Command+V` → `⌥⌘V` on macOS; `Alt+Control+V` → `Alt+Ctrl+V` on Windows. */
export function formatHotkey(spec: string, windows = isWindows): string {
  const map = windows ? WINDOWS_KEYS : MAC_KEYS;
  return spec
    .split('+')
    .map((k) => map[k.trim().toLowerCase()] ?? k.trim().toUpperCase())
    .join(windows ? '+' : '');
}

/** Text made only of keys on a US keyboard; mirrors `keytype::typeable` in Rust. */
export function isTypeable(text: string | null): boolean {
  return !!text && /^[\x20-\x7e\t\r\n]+$/.test(text);
}

export function errorText(e: unknown): string {
  return typeof e === 'string' ? e : e instanceof Error ? e.message : String(e);
}

export function relativeTime(ms: number): string {
  const s = Math.max(0, Math.round((Date.now() - ms) / 1000));
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h`;
  return `${Math.floor(s / 86400)}d`;
}
