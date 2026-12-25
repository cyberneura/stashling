<script lang="ts">
  import { isWindows, modKey, trayName } from '../platform';
  import { onMount, untrack } from 'svelte';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { api, errorText, type AboutInfo, type AppName, type ClearRange, type SettingsForm, type SettingsPage } from '../api';
  import { builtLine } from '../built';
  import HotkeyInput from './HotkeyInput.svelte';
  import appIcon from '../../../src-tauri/icons/128x128.png';

  interface Props {
    initialPane: string;
  }
  let { initialPane }: Props = $props();

  // OCR copy and commands exist only on macOS, and Windows asks for no permissions.
  const MAC_ONLY = ['ocr', 'commands', 'permissions'];
  const allPanes = [
    { value: 'general', label: 'General', icon: 'bi-gear' },
    { value: 'privacy', label: 'Privacy', icon: 'bi-eye-slash' },
    { value: 'ocr', label: 'OCR Copy', icon: 'bi-textarea-t' },
    { value: 'type', label: 'Type & Revolver', icon: 'bi-keyboard' },
    { value: 'ai', label: 'AI', icon: 'bi-stars' },
    { value: 'commands', label: 'Commands', icon: 'bi-terminal' },
    { value: 'permissions', label: 'Permissions', icon: 'bi-shield-check' },
    { value: 'about', label: 'About', icon: 'bi-info-circle' },
  ] as const;
  type Pane = (typeof allPanes)[number]['value'];
  const panes = allPanes.filter((p) => !isWindows || !MAC_ONLY.includes(p.value));
  const isPane = (v: string): v is Pane => panes.some((p) => p.value === v);

  // Later switches arrive as `settings-pane` events; the route only picks the first pane.
  const firstPane = untrack(() => initialPane);
  let pane = $state<Pane>(isPane(firstPane) ? firstPane : 'general');
  let page = $state<SettingsPage | null>(null);
  let form = $state<SettingsForm | null>(null);
  let about = $state<AboutInfo | null>(null);
  let message = $state<{ text: string; error: boolean } | null>(null);
  let saving = $state(false);
  let historyApps = $state<AppName[]>([]);
  let typedApp = $state('');
  let clearRange = $state<ClearRange>('minutes15');

  const clone = (f: SettingsForm): SettingsForm => JSON.parse(JSON.stringify(f));
  const dirty = $derived(!!page && !!form && JSON.stringify(form) !== JSON.stringify(page.form));

  function take(next: SettingsPage) {
    page = next;
    form = clone(next.form);
  }

  async function refresh() {
    api.sourceApps().then((apps) => (historyApps = apps), () => {});
    try {
      const next = await api.settingsLoad();
      // Unsaved edits stay; only what the OS owns is brought up to date.
      if (dirty && page) {
        page.login = next.login;
        page.permissions = next.permissions;
      } else {
        take(next);
      }
    } catch (e) {
      message = { text: errorText(e), error: true };
    }
  }

  async function save() {
    if (!form || !page || !dirty || saving) return;
    saving = true;
    try {
      const r = await api.settingsSave($state.snapshot(form), page.revision);
      take(r.page);
      message = { text: 'Saved', error: false };
    } catch (e) {
      message = { text: errorText(e), error: true };
    } finally {
      saving = false;
    }
  }

  async function reload() {
    try {
      const r = await api.settingsReload();
      take(r.page);
      message = r.problem
        ? { text: `Not applied, the previous settings stay in use: ${r.problem}`, error: true }
        : { text: 'Reloaded config.yaml', error: false };
    } catch (e) {
      message = { text: errorText(e), error: true };
    }
  }

  function revert() {
    if (page) form = clone(page.form);
    message = null;
  }

  async function setLogin(enabled: boolean) {
    if (!page) return;
    try {
      page.login = await api.loginSet(enabled);
    } catch (e) {
      message = { text: `Could not change Launch at Login: ${errorText(e)}`, error: true };
    }
  }

  const sameText = (a: string, b: string) => a.trim().toLowerCase() === b.trim().toLowerCase();
  /** The entry for `app` in the list; as in `source_app.rs`, one with an id goes by it. */
  const isListed = (list: AppName[], app: AppName) =>
    list.some((i) => (i.id?.trim() ? sameText(i.id, app.id ?? '') : sameText(i.name, app.name) || sameText(i.name, app.id ?? '')));
  const pickableApps = $derived(form ? historyApps.filter((a) => !isListed(form!.ignoredApps, a)) : []);

  function ignoreApp(app: AppName) {
    if (form && app.name.trim() && !isListed(form.ignoredApps, app)) form.ignoredApps.push(app);
  }

  function ignoreTypedApp() {
    ignoreApp({ name: typedApp.trim() });
    typedApp = '';
  }

  function addCommand() {
    form?.commands.push({ name: '', command: '' });
  }

  function moveCommand(i: number, by: number) {
    if (!form) return;
    const j = i + by;
    if (j < 0 || j >= form.commands.length) return;
    [form.commands[i], form.commands[j]] = [form.commands[j], form.commands[i]];
  }

  onMount(() => {
    refresh();
    api.aboutInfo().then((a) => (about = a));
    const unlisten = [
      listen<string>('settings-pane', (e) => {
        if (isPane(e.payload)) pane = e.payload;
      }),
      // Permissions and Login Items change in System Settings while this window is open.
      getCurrentWindow().onFocusChanged(({ payload: focused }) => {
        if (focused) refresh();
      }),
    ];
    return () => unlisten.forEach((p) => p.then((f) => f()));
  });

  function onKeydown(e: KeyboardEvent) {
    if (!modKey(e)) return;
    const k = e.key.toLowerCase();
    if (k === 's') {
      e.preventDefault();
      save();
    } else if (k === 'w') {
      e.preventDefault();
      getCurrentWindow().close();
    }
  }

  const KEEP_DAYS = [0, 1, 7, 30, 90];
  /** With the value of a hand-edited config.yaml, so saving other settings does not change it. */
  const keepOptions = $derived(
    [...new Set([...KEEP_DAYS, page?.form.keepDays ?? 0])].sort((a, b) => a - b)
  );
  const modelPlaceholder = $derived(form?.aiProvider === 'anthropic' ? 'claude-haiku-4-5' : 'gpt-6-luna');
</script>

<svelte:window onkeydown={onKeydown} />

<div class="flex h-screen bg-zinc-900 text-sm">
  <nav class="flex w-44 flex-none flex-col gap-0.5 border-r border-zinc-800 p-2">
    {#each panes as p (p.value)}
      <button
        class="flex cursor-pointer items-center gap-2 rounded-md px-2.5 py-1.5 text-left {pane === p.value
          ? 'bg-zinc-700 text-white'
          : 'text-zinc-400 hover:bg-zinc-800 hover:text-zinc-200'}"
        onclick={() => (pane = p.value)}
      >
        <i class="bi {p.icon}" style={p.value === 'ai' ? 'color: var(--ai)' : ''}></i>{p.label}
      </button>
    {/each}
  </nav>

  <div class="flex min-w-0 flex-1 flex-col">
    <!-- Disabled while saving: the reply replaces the form, which would drop edits made meanwhile. -->
    <fieldset disabled={saving} class="scrollbar-thin min-h-0 min-w-0 flex-1 overflow-y-auto border-0 p-5">
      {#if page?.error}
        <p class="mb-4 rounded-md border border-red-900 bg-red-950/50 p-2 text-xs text-red-300">
          config.yaml cannot be read, so the settings in use are shown and cannot be saved. Fix the file, then press
          Reload.<br /><span class="font-mono">{page.error}</span>
        </p>
      {/if}

      {#if form && page}
        {#if pane === 'general'}
          <h2>General</h2>
          <div class="field">
            <span class="label">History hotkey</span>
            <HotkeyInput value={form.hotkey} onchange={(v) => form && (form.hotkey = v)} />
          </div>
          <label class="field">
            <span class="label">Items to keep</span>
            <input type="number" min="1" class="input w-28" bind:value={form.maxItems} />
            <span class="hint">Oldest items beyond this count are deleted. Pinned items do not count and stay.</span>
          </label>
          <label class="field">
            <span class="label">Keep history for</span>
            <select class="input w-28" bind:value={form.keepDays}>
              {#each keepOptions as days (days)}
                <option value={days}>{days === 0 ? 'Forever' : days === 1 ? '1 day' : `${days} days`}</option>
              {/each}
            </select>
            <span class="hint">
              Items last copied longer ago are deleted without asking, at startup and once an hour. Pinned items stay.
            </span>
          </label>
          <div class="field">
            <span class="label">Clear history</span>
            <select class="input w-40" aria-label="Range to clear" bind:value={clearRange}>
              <option value="minutes15">Last 15 minutes</option>
              <option value="hours24">Last 24 hours</option>
              <option value="all">All</option>
            </select>
            <button class="btn" onclick={() => api.clearHistory(clearRange).catch((e) => (message = { text: errorText(e), error: true }))}>
              Clear…
            </button>
            <span class="hint">Asks first. Pinned items, the copy buffer and the settings are kept.</span>
          </div>
          <label class="field">
            <span class="label">Launch at Login</span>
            <input type="checkbox" checked={page.login.enabled} onchange={(e) => setLogin(e.currentTarget.checked)} />
            <span class="hint">
              {#if page.login.requiresApproval}
                Turned off in System Settings › General › Login Items. Allow Stashling there.
              {:else}
                Applied right away.
              {/if}
            </span>
          </label>
          <div class="field">
            <span class="label">Config file</span>
            <div class="flex gap-2">
              <button class="btn" onclick={() => api.settingsOpenFile().catch((e) => (message = { text: errorText(e), error: true }))}>
                Open config.yaml
              </button>
              <button class="btn" onclick={reload}>Reload</button>
            </div>
            <span class="hint selectable font-mono">{page.configPath}</span>
            <span class="hint">After editing the file by hand, press Reload to apply it.</span>
          </div>
        {:else if pane === 'privacy'}
          <h2>Apps not recorded</h2>
          <p class="intro">
            Text and images copied while one of these apps is in front are kept out of the history and the copy buffer.
          </p>
          <div class="mb-3 flex max-w-md flex-col gap-1">
            {#each form.ignoredApps as app, i (i)}
              <div class="flex items-center gap-2 rounded-md bg-zinc-800 px-2.5 py-1">
                <span class="text-zinc-100">{app.name}</span>
                {#if app.id}<span class="min-w-0 truncate font-mono text-[11px] text-zinc-500">{app.id}</span>{/if}
                <button class="icon ml-auto hover:text-red-400!" aria-label={`Record ${app.name} again`} onclick={() => form?.ignoredApps.splice(i, 1)}>
                  <i class="bi bi-trash"></i>
                </button>
              </div>
            {:else}
              <p class="hint">None.</p>
            {/each}
          </div>
          <div class="field">
            <span class="label">Add from the history</span>
            <select
              class="input w-64"
              aria-label="Add an app from the history"
              disabled={pickableApps.length === 0}
              onchange={(e) => {
                const app = pickableApps[e.currentTarget.selectedIndex - 1];
                e.currentTarget.selectedIndex = 0;
                if (app) ignoreApp({ ...app });
              }}
            >
              <option>Choose an app…</option>
              {#each pickableApps as app (`${app.name}\n${app.id ?? ''}`)}
                <option>{app.name}{app.id ? ` (${app.id})` : ''}</option>
              {/each}
            </select>
          </div>
          <div class="field">
            <label class="label" for="ignored-app-name">Add by name</label>
            <input
              id="ignored-app-name"
              class="input w-64"
              placeholder={isWindows ? 'KeePass or KeePass.exe' : 'Terminal or com.apple.Terminal'}
              bind:value={typedApp}
              onkeydown={(e) => {
                if (e.key === 'Enter' && !e.isComposing) ignoreTypedApp();
              }}
            />
            <button class="btn" disabled={!typedApp.trim()} onclick={ignoreTypedApp}>Add</button>
            <span class="hint">
              {isWindows ? 'The name of the program file.' : "The app's name in the menu bar, or its bundle identifier."}
            </span>
          </div>
          <p class="hint mt-4">
            Stashling notices a copy about a third of a second later at most and takes the app that is in front then. If
            you switch to another app right after copying, the copy counts as made there and is recorded. So is a copy
            from an app that cannot be identified. Items already in the history stay. To stop recording altogether, choose Pause Recording in the {trayName} icon's menu.
          </p>
        {:else if pane === 'ocr'}
          <h2>OCR Copy</h2>
          <p class="intro">Select an area of the screen with the hotkey; the text in it is copied and added to the history.</p>
          <label class="field">
            <span class="label">Enable</span>
            <input type="checkbox" bind:checked={form.ocrCopyEnabled} />
          </label>
          <div class="field">
            <span class="label">Hotkey</span>
            <HotkeyInput value={form.ocrCopyHotkey} onchange={(v) => form && (form.ocrCopyHotkey = v)} />
          </div>
          <div class="field">
            <span class="label">Screen Recording</span>
            {#if page.permissions.screenRecording}
              <span class="text-emerald-400"><i class="bi bi-check-circle"></i> Allowed</span>
            {:else}
              <span class="text-amber-400"><i class="bi bi-exclamation-triangle"></i> Not allowed</span>
              <button class="btn" onclick={() => api.openPermission('screen_recording')}>Open Settings…</button>
            {/if}
          </div>
        {:else if pane === 'type'}
          <h2>Type</h2>
          <label class="field">
            <span class="label">Countdown</span>
            <input type="number" min="1" class="input w-24" bind:value={form.typeDelaySeconds} /> seconds
            <span class="hint">Time to bring the target window to the front.</span>
          </label>
          <label class="field">
            <span class="label">Interval</span>
            <input type="number" min="10" class="input w-24" bind:value={form.typeIntervalMs} /> ms per character
            <span class="hint">Slow links such as VNC may need a larger interval.</span>
          </label>
          <h2 class="mt-6">Revolver</h2>
          <p class="intro">Registered only while the revolver runs.</p>
          <div class="field">
            <span class="label">Next entry</span>
            <HotkeyInput value={form.revolverNextHotkey} onchange={(v) => form && (form.revolverNextHotkey = v)} />
          </div>
          <div class="field">
            <span class="label">Previous entry</span>
            <HotkeyInput value={form.revolverPrevHotkey} onchange={(v) => form && (form.revolverPrevHotkey = v)} />
          </div>
        {:else if pane === 'ai'}
          <h2><i class="bi bi-stars" style="color: var(--ai)"></i> AI</h2>
          <p class="intro">Smart join and translate send the item to this provider. Chat picks its agent in the chat window.</p>
          <label class="field">
            <span class="label">Provider</span>
            <select class="input w-40" bind:value={form.aiProvider}>
              <option value="openai">OpenAI</option>
              <option value="anthropic">Anthropic</option>
            </select>
          </label>
          <label class="field">
            <span class="label">Model</span>
            <input class="input w-64" placeholder={modelPlaceholder} bind:value={form.aiModel} />
            <span class="hint">Empty: {modelPlaceholder}</span>
          </label>
          <label class="field">
            <span class="label">Translate to</span>
            <input class="input w-64" placeholder="auto" bind:value={form.aiTranslateTo} />
            <span class="hint">Empty or "auto": Japanese ⇄ English.</span>
          </label>
          <p class="hint mt-4">
            The API key is not shown here. Set <code>ai.api_key</code> in config.yaml, the
            <code>OPENAI_API_KEY</code> / <code>ANTHROPIC_API_KEY</code> environment variable, or
            <code>config_override_command</code>.
          </p>
        {:else if pane === 'commands'}
          <h2>Commands</h2>
          <p class="intro">
            Offered from the "Run command" action. The item text is passed as <code>$1</code>; if the command does not
            contain <code>$1</code>, <code>"$1"</code> is appended.
          </p>
          <div class="flex flex-col gap-2">
            {#each form.commands as c, i (i)}
              <div class="flex items-center gap-2">
                <input class="input w-40" placeholder="Name" bind:value={c.name} />
                <textarea
                  class="input min-w-0 flex-1 resize-none font-mono text-xs"
                  rows={Math.max(1, c.command.split('\n').length)}
                  placeholder="Command"
                  bind:value={c.command}
                ></textarea>
                <button class="icon" aria-label="Move up" disabled={i === 0} onclick={() => moveCommand(i, -1)}><i class="bi bi-arrow-up"></i></button>
                <button class="icon" aria-label="Move down" disabled={i === form.commands.length - 1} onclick={() => moveCommand(i, 1)}
                  ><i class="bi bi-arrow-down"></i></button
                >
                <button class="icon hover:text-red-400!" aria-label="Delete" onclick={() => form?.commands.splice(i, 1)}><i class="bi bi-trash"></i></button>
              </div>
            {/each}
          </div>
          <button class="btn mt-3" onclick={addCommand}><i class="bi bi-plus"></i> Add command</button>
        {:else if pane === 'permissions'}
          <h2>Permissions</h2>
          <div class="field">
            <span class="label">Accessibility</span>
            {#if page.permissions.accessibility}
              <span class="text-emerald-400"><i class="bi bi-check-circle"></i> Allowed</span>
            {:else}
              <span class="text-amber-400"><i class="bi bi-exclamation-triangle"></i> Not allowed</span>
              <button class="btn" onclick={() => api.openPermission('accessibility')}>Open Settings…</button>
            {/if}
            <span class="hint">Needed to paste (⌘V) into the previous app and for Type.</span>
          </div>
          <div class="field">
            <span class="label">Screen Recording</span>
            {#if page.permissions.screenRecording}
              <span class="text-emerald-400"><i class="bi bi-check-circle"></i> Allowed</span>
            {:else}
              <span class="text-amber-400"><i class="bi bi-exclamation-triangle"></i> Not allowed</span>
              <button class="btn" onclick={() => api.openPermission('screen_recording')}>Open Settings…</button>
            {/if}
            <span class="hint">Needed for OCR copy. Restart Stashling after allowing it.</span>
          </div>
        {:else if pane === 'about'}
          <div class="flex flex-col items-center gap-2 pt-6 text-center">
            <img src={appIcon} alt="" class="h-24 w-24" />
            <h1 class="text-xl font-semibold text-zinc-100">Stashling</h1>
            {#if about}
              <p class="selectable text-xs leading-relaxed text-zinc-400">
                Version {about.version}<br />{builtLine(about.builtAt, about.zone)}
              </p>
            {/if}
            <p class="text-xs text-zinc-500">Clipboard history in the {isWindows ? `Windows ${trayName}` : `macOS ${trayName}`}</p>
            <div class="mt-3 flex gap-2">
              <button class="btn" onclick={() => api.openUrl('https://www.cyberneura.com/app/stashling')}>Website</button>
              <button class="btn" onclick={() => api.openLicenses()}>Third-Party Licenses</button>
            </div>
          </div>
        {/if}
      {/if}
    </fieldset>

    {#if pane !== 'about' && pane !== 'permissions'}
      <footer class="flex flex-none items-center gap-2 border-t border-zinc-800 px-4 py-2.5">
        <span class="min-w-0 flex-1 text-xs whitespace-pre-line {message?.error ? 'text-red-400' : 'text-zinc-400'}">
          {message?.text ?? (dirty ? 'Unsaved changes' : '')}
        </span>
        <button class="btn" disabled={!dirty || saving} onclick={revert}>Revert</button>
        <button class="btn bg-sky-600! hover:bg-sky-500!" disabled={!dirty || saving || !!page?.error} onclick={save}>Save</button>
      </footer>
    {/if}
  </div>
</div>

<style>
  @reference "tailwindcss";
  h2 {
    @apply mb-3 text-base font-semibold text-zinc-100;
  }
  .intro {
    @apply -mt-1 mb-4 text-xs text-zinc-400;
  }
  .field {
    @apply mb-4 flex flex-wrap items-center gap-x-3 gap-y-1;
  }
  .label {
    @apply w-36 flex-none text-zinc-300;
  }
  .hint {
    @apply text-xs text-zinc-500;
  }
  .field > .hint {
    @apply basis-full pl-39;
  }
  .input {
    @apply rounded-md border border-zinc-700 bg-zinc-800 px-2 py-1 text-zinc-100 outline-none focus:border-sky-500;
  }
  .btn {
    @apply cursor-pointer rounded-md bg-zinc-700 px-3 py-1 text-xs text-zinc-100 hover:bg-zinc-600 disabled:cursor-default disabled:opacity-40;
  }
  .icon {
    @apply cursor-pointer rounded-md px-1.5 py-1 text-zinc-400 hover:bg-zinc-800 hover:text-zinc-200 disabled:cursor-default disabled:opacity-30;
  }
  code {
    @apply rounded bg-zinc-800 px-1 font-mono text-[11px] text-zinc-300;
  }
</style>
