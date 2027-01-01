<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { listen } from '@tauri-apps/api/event';
  import { convertFileSrc } from '@tauri-apps/api/core';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { tooltip } from './tooltip';
  import { isWindows, modKey, modLabel } from './platform';
  import { api, errorText, formatHotkey, isTypeable, relativeTime, type AppName, type CommandOutput, type Item, type ItemFilter, type KindFilter, type SshTarget, type UserCommand } from './api';
  import Picker, { type PickerEntry } from './Picker.svelte';

  const PAGE = 100;

  let items = $state<Item[]>([]);
  let query = $state('');
  let filter = $state<ItemFilter>({ kind: null, app: null });
  const filtering = $derived(filter.kind !== null || filter.app !== null);
  /** The list open over the panel; it takes the keys while shown. */
  let picker = $state<'filter' | 'actions' | null>(null);
  /** The item the action menu was opened for. By id: a new copy moves the rows meanwhile. */
  let actionId = $state<number | null>(null);
  let apps = $state<AppName[]>([]);
  let selected = $state(0);
  let hasMore = $state(true);
  /** The item that shows the spinner. Actions on two items can overlap; `running` counts them. */
  let busyId = $state<number | null>(null);
  let running = $state(0);
  let notice = $state<{ text: string; error: boolean } | null>(null);
  let menu = $state<{ id: number; kind: string; below: boolean } | null>(null);
  let commands = $state<UserCommand[]>([]);
  let sshTargets = $state<SshTarget[]>([]);
  let output = $state<CommandOutput | null>(null);
  let revolver = $state<string | null>(null);
  let bufferOn = $state(false);
  let paused = $state(false);
  let hotkey = $state('');
  let drag = $state<{ id: number; target: number } | null>(null);
  /** Checked item ids. Bulk actions use them in list order. */
  let checked = $state<Set<number>>(new Set());
  /** Ids the Delete button was armed for; a second click deletes exactly these. */
  let armedDelete = $state<number[] | null>(null);
  let revolverKeys = $state(isWindows ? 'Ctrl+B / Ctrl+Shift+B' : '⌘B / ⌘⇧B');
  const checkedIds = $derived(items.filter((i) => checked.has(i.id)).map((i) => i.id));
  const confirmDelete = $derived(
    armedDelete !== null && armedDelete.join(',') === checkedIds.join(',')
  );

  let searchEl: HTMLInputElement | undefined = $state();
  let editorEl: HTMLTextAreaElement | undefined = $state();
  /** Text typed into the preview editor; wins over the list copy until another item is selected. */
  let draft = $state<{ id: number; text: string } | null>(null);
  /** Item the editor has focus on. Reloads re-select it by id, since its row can move. */
  let editingId = $state<number | null>(null);
  const editing = $derived(editingId !== null);
  let transforming = $state<string | null>(null);
  let qr = $state<string | null>(null);
  let qrCloseEl: HTMLButtonElement | undefined = $state();
  /** Bumped by closeQr, so a QR still being made is not shown after the dialog was closed. */
  let qrGen = 0;
  /** Text not yet stored, per item. A failed save stays here and is retried. */
  const unsaved = new Map<number, { text: string; seq: number; failed?: boolean }>();
  let saveTimer: ReturnType<typeof setTimeout> | undefined;
  let saveChain: Promise<void> = Promise.resolve();
  let saveFailures = 0;
  /**
   * Last typed text per item, with a sequence number. A list fetch can start before an
   * edit and finish after it; edits newer than the fetch are laid over its rows.
   */
  const localEdits = new Map<number, { text: string; seq: number }>();
  let editSeq = 0;
  /** Bumped each time the panel opens, so a reply to an older request is dropped. */
  let panelGen = 0;
  let listEl: HTMLDivElement | undefined = $state();
  let noticeTimer: ReturnType<typeof setTimeout> | undefined;
  let searchTimer: ReturnType<typeof setTimeout> | undefined;

  const current = $derived(items[selected] ?? null);
  const currentId = $derived(current?.id ?? null);
  /** Null while the menu is open when the item left the list. The menu stays, empty: closing it
   * would let the ↵ meant for it paste another item. */
  const actionItem = $derived((picker === 'actions' && items.find((i) => i.id === actionId)) || null);

  $effect(() => {
    if (draft && draft.id !== currentId) {
      flushSave();
      draft = null;
    }
    // The keyed textarea was replaced, and a removed element fires no blur.
    if (editingId !== null && editingId !== currentId) editingId = null;
  });

  function onEditorInput(e: Event) {
    if (!current) return;
    const text = (e.currentTarget as HTMLTextAreaElement).value;
    const id = current.id;
    const edit = { text, seq: ++editSeq };
    localEdits.set(id, edit);
    draft = { id, text };
    unsaved.set(id, edit);
    // Coming back to this item before the reload must show what was typed.
    const row = items.find((i) => i.id === id);
    if (row) row.text = text;
    clearTimeout(saveTimer);
    saveTimer = setTimeout(flushSave, 400);
  }

  /**
   * Saves typed text, after any save already in flight. Resolves false when a save
   * that was pending at the call failed, so the action waiting on it does not run
   * on the old text. A counter, not a flag: the blur that starts the save and the
   * click that follows both wait on it, and both must see the failure.
   */
  async function flushSave(forIds?: number[]): Promise<boolean> {
    clearTimeout(saveTimer);
    const pending = [...unsaved];
    unsaved.clear();
    const failuresBefore = saveFailures;
    if (pending.length > 0) {
      saveChain = saveChain.then(async () => {
        for (const [id, edit] of pending) {
          try {
            await api.updateItemText(id, edit.text);
          } catch (e) {
            saveFailures++;
            showNotice(errorText(e), true);
            // Retry later (e.g. the database was locked by another process), unless the
            // item is gone: then no retry can succeed, and it would block every action.
            // A newer edit, queued or already saved, must not be overwritten by this one.
            const exists = await api.getItem(id).then((i) => i !== null, () => true);
            const latest = localEdits.get(id)?.seq === edit.seq;
            if (exists && latest && !unsaved.has(id)) unsaved.set(id, { ...edit, failed: true });
          }
        }
      });
    }
    await saveChain;
    // A failure counted before this call can still be waiting for its retry. Only the
    // items the caller uses count, so one unsavable item does not block the others.
    const retrying = [...unsaved].some(([id, e]) => e.failed && (!forIds || forIds.includes(id)));
    return saveFailures === failuresBefore && !retrying;
  }

  function focusEditor() {
    if (current?.kind !== 'text' || !editorEl) return;
    editorEl.focus();
    editorEl.setSelectionRange(editorEl.value.length, editorEl.value.length);
  }

  type ActionRun = { label: string; icon: string; tooltip?: string; run: () => unknown };
  type ItemAction = {
    id: string;
    icon: string;
    /** Background of the hover button under the pointer. */
    hover: string;
    tooltip: string;
    /** Sends the item to an AI provider, which must show. */
    ai?: boolean;
  } & (
    | { label: string; run: () => unknown }
    /** The button opens a menu of these; `empty` is shown when there are none. */
    | { choices: ActionRun[]; empty?: { text: string; key: string } }
  );

  const IMAGE_TEXT_TOOLTIP = 'Add the text in this image as a new item (read on this Mac, nothing is sent)';

  /** What can be done with an item: the hover buttons and the ⌘K menu are both made from this. */
  function actionsFor(item: Item): ItemAction[] {
    const isText = item.kind === 'text';
    const all: (ItemAction | false)[] = [
      isText && !isWindows && {
        id: 'command',
        icon: 'bi-terminal',
        hover: 'hover:bg-green-400!',
        tooltip: 'Run a command with this text',
        choices: commands.map((cmd, i) => ({
          label: cmd.name,
          icon: 'bi-terminal',
          tooltip: cmd.command,
          run: () => runCommand(item, i),
        })),
        empty: { text: 'No commands.', key: 'commands:' },
      },
      isText && {
        id: 'split',
        icon: 'bi-scissors',
        hover: 'hover:bg-violet-400!',
        tooltip: 'Split',
        choices: [
          { label: 'Split by line', icon: 'bi-list', run: () => split(item, 'lines') },
          { label: 'Split by blank line', icon: 'bi-paragraph', run: () => split(item, 'paragraphs') },
        ],
      },
      isText && {
        id: 'qr',
        icon: 'bi-qr-code',
        hover: 'hover:bg-teal-400!',
        tooltip: 'Create 2D Code',
        label: 'Create 2D Code (QR code)',
        run: () => showQr(item),
      },
      isText && isTypeable(item.text) && {
        id: 'type',
        icon: 'bi-keyboard',
        hover: 'hover:bg-orange-300!',
        tooltip: 'Type it key by key after a countdown (for VNC, password prompts)',
        label: 'Type key by key',
        run: () => typeIt(item),
      },
      isText && {
        id: 'translate',
        icon: 'bi-translate',
        hover: 'hover:bg-yellow-300!',
        tooltip: 'Translate (sends the text to the AI provider)',
        ai: true,
        label: 'Translate',
        run: () => translate(item),
      },
      isText && !isWindows && {
        id: 'chat',
        icon: 'bi-chat-dots',
        hover: 'hover:bg-indigo-300!',
        tooltip: 'Chat with AI about this text (Claude Code / Codex / fm)',
        ai: true,
        label: 'Chat about this text',
        run: () => chat(item),
      },
      !isText && !isWindows && {
        id: 'image-text',
        icon: 'bi-body-text',
        hover: 'hover:bg-lime-300!',
        tooltip: IMAGE_TEXT_TOOLTIP,
        label: 'Copy text from the image',
        run: () => copyImageText(item),
      },
      {
        id: 'ssh',
        icon: 'bi-send',
        hover: 'hover:bg-sky-300!',
        tooltip: "Send to another machine's clipboard via SSH",
        choices: sshTargets.map((target, i) => ({
          label: target.name,
          icon: 'bi-send',
          tooltip: target.host,
          run: () => sendViaSsh(item, i),
        })),
        empty: { text: 'No SSH targets.', key: 'ssh_targets:' },
      },
      {
        id: 'pin',
        icon: item.pinned ? 'bi-pin-angle-fill' : 'bi-pin-angle',
        hover: 'hover:bg-amber-300!',
        tooltip: `${item.pinned ? 'Unpin' : 'Pin to the top'} (${modLabel('P')})`,
        label: item.pinned ? 'Unpin' : 'Pin to the top',
        run: () => togglePin(item),
      },
      {
        id: 'delete',
        icon: 'bi-trash',
        hover: 'hover:bg-red-400!',
        tooltip: `Delete (${modLabel('⌫')})`,
        label: 'Delete',
        run: () => remove(item),
      },
    ];
    return all.filter((a) => a !== false);
  }

  /** In the ⌘K menu every choice is an entry, named so that it can be told from the others. */
  const CHOICE_PREFIX: Record<string, string> = { command: 'Run ', ssh: 'Send via SSH to ' };
  const actionEntries = $derived(
    (actionItem ? actionsFor(actionItem) : []).flatMap((a): (PickerEntry & { run: () => unknown })[] =>
      'run' in a
        ? [{ id: a.id, label: a.label, icon: a.icon, ai: a.ai, run: a.run }]
        : a.choices.map((c, i) => ({
            id: `${a.id}:${i}`,
            label: (CHOICE_PREFIX[a.id] ?? '') + c.label,
            detail: c.tooltip,
            icon: c.icon,
            ai: a.ai,
            run: c.run,
          }))
    )
  );

  /// Rough height of the tallest action menu; used to decide whether it fits above the row.
  const MENU_SPACE = 150;

  // The list clips its overflow, so a menu above a row near the top would be cut off.
  function openMenu(e: MouseEvent, item: Item, kind: string) {
    const row = (e.currentTarget as HTMLElement).closest('[data-index]');
    const space = row && listEl ? row.getBoundingClientRect().top - listEl.getBoundingClientRect().top : 0;
    menu = { id: item.id, kind, below: space < MENU_SPACE };
  }

  function showNotice(text: string, error = false) {
    notice = { text, error };
    clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => (notice = null), error ? 6000 : 2500);
  }

  // Responses to superseded requests are dropped so pages from an old query
  // or an old list are never appended to the current one.
  let loadSeq = 0;
  let loadingMore = false;
  /** Resets not finished yet. Until then `fetched` counts rows of the list being replaced. */
  let resets = 0;
  /** The list was emptied and its replacement is not there yet (or could not be read). */
  let unread = $state(false);
  /** Rows the server returned; differs from items.length when an edited row is kept. */
  let fetched = 0;

  /** `keepLoaded` reloads as many rows as are shown, so rows past the first page stay. */
  async function load(reset = true, keepLoaded = false) {
    if (!reset && (loadingMore || resets > 0)) return;
    const seq = reset ? ++loadSeq : loadSeq;
    if (reset) resets++;
    else loadingMore = true;
    try {
      // Edits up to `seenSeq` are saved before the read; later ones, and ones whose
      // save failed, are laid over it.
      const seenSeq = editSeq;
      await flushSave();
      const offset = reset ? 0 : fetched;
      const limit = reset && keepLoaded ? Math.max(PAGE, fetched) : PAGE;
      const page = await api.listItems(query, filter, offset, limit);
      if (seq !== loadSeq) return;
      // The item to select is the first one below the pinned ones, or pinned itself, so
      // read on while the rows so far are all pinned and do not include it.
      let last = page;
      while (reset && wanted && last.length === limit && !page.some((i) => !i.pinned || i.id === wanted)) {
        last = await api.listItems(query, filter, page.length, limit);
        if (seq !== loadSeq) return;
        page.push(...last);
      }
      fetched = (reset ? 0 : fetched) + page.length;
      hasMore = last.length === limit;
      for (const row of page) {
        const edit = localEdits.get(row.id);
        if (edit && (edit.seq > seenSeq || unsaved.has(row.id))) row.text = edit.text;
      }
      if (reset) {
        // Only a reset prunes: a pending older reset could still apply a read that
        // predates edits a finished page load has seen saved.
        for (const [id, edit] of localEdits) {
          if (edit.seq <= seenSeq && !unsaved.has(id)) localEdits.delete(id);
        }
        // Keep the edited item selected by id: a new copy at the top or a search that
        // no longer matches would otherwise put another item under the typing cursor.
        const keep = editingId ?? actionItem?.id ?? draft?.id ?? null;
        if (keep !== null && !page.some((i) => i.id === keep)) {
          // An edit can make the item stop matching the search; keep it while it has focus.
          const old = items.findIndex((i) => i.id === keep);
          if (keep === editingId && old >= 0) page.splice(Math.min(old, page.length), 0, items[old]);
          else editorEl?.blur();
        }
        items = page;
        unread = false;
        const at = keep === null ? -1 : page.findIndex((i) => i.id === keep);
        if (at >= 0) selected = at;
        if (wanted !== null) {
          // Not found when a search or a filter hides it; the first match is selected then.
          const target = wanted;
          wanted = null;
          if (!editing && !actionItem) {
            selected = Math.max(0, target === 'newest' ? newestIndex(page) : page.findIndex((i) => i.id === target));
            scrollSelectedIntoView();
          }
        }
        // Only rows on screen stay checked, so a bulk action never touches items
        // the user cannot see (hidden by a search or pushed out by new copies).
        const visible = new Set(page.map((i) => i.id));
        if ([...checked].some((id) => !visible.has(id))) {
          checked = new Set([...checked].filter((id) => visible.has(id)));
        }
      } else {
        const seen = new Set(items.map((i) => i.id));
        items = [...items, ...page.filter((i) => !seen.has(i.id))];
      }
      if (selected >= items.length) selected = Math.max(0, items.length - 1);
    } catch (e) {
      // Not left for a later, unrelated reload to act on.
      if (reset && seq === loadSeq) wanted = null;
      showNotice(errorText(e), true);
    } finally {
      if (!reset) loadingMore = false;
      // Scrolling to the end was ignored during the reset.
      else if (--resets === 0) tick().then(onListScroll);
    }
  }

  async function refreshStatus() {
    const [buf, rev, info, isPaused] = await Promise.all([
      api.bufferGet(),
      api.revolverStatus(),
      api.appInfo(),
      api.recordingPaused(),
    ]);
    paused = isPaused;
    bufferOn = buf.enabled;
    revolver = rev;
    hotkey = info.hotkey;
    revolverKeys = `${formatHotkey(info.revolverNextHotkey)} / ${formatHotkey(info.revolverPrevHotkey)}`;
  }

  onMount(() => {
    wanted = 'newest';
    load();
    refreshStatus();
    api.listCommands().then((c) => (commands = c));
    api.listSshTargets().then((t) => (sshTargets = t));
    const unlisten = [
      listen('history-changed', () => load(true, true)),
      listen('panel-shown', async () => {
        panelGen++;
        closeQr();
        editorEl?.blur();
        await flushSave();
        draft = null;
        query = '';
        filter = { kind: null, app: null };
        picker = null;
        selected = 0;
        menu = null;
        output = null;
        wanted = 'newest';
        await load();
        await refreshStatus();
        commands = await api.listCommands();
        sshTargets = await api.listSshTargets();
        listEl?.scrollTo({ top: 0 });
        scrollSelectedIntoView();
        await tick();
        if (!picker) searchEl?.focus();
      }),
      listen('buffer-changed', () => api.bufferGet().then((b) => (bufferOn = b.enabled))),
      listen<boolean>('paused-changed', (e) => (paused = e.payload)),
      listen<string | null>('revolver-changed', (e) => (revolver = e.payload)),
      listen<string>('notice', (e) => showNotice(e.payload, true)),
      getCurrentWindow().onFocusChanged(async ({ payload: focused }) => {
        // macOS delivers focus events late; trust the current state (as main.rs does).
        if (focused || (await getCurrentWindow().isFocused())) return;
        closeQr();
      }),
    ];
    return () => unlisten.forEach((p) => p.then((f) => f()));
  });

  /**
   * What to select once the list has been read again, by whichever reload gets there. An
   * item goes by id: new ones are below the pinned items, or among them when the same text
   * is already pinned. `newest` is the latest copy rather than the first pinned item, so ↵
   * right after opening still pastes it.
   */
  let wanted: number | 'newest' | null = null;

  /** The first unpinned row, or the pinned one whose content was copied (again) after all others. */
  function newestIndex(rows: Item[]): number {
    const latest = rows.reduce((at, row, i) => (row.copiedAt > rows[at].copiedAt ? i : at), 0);
    return rows[latest]?.pinned ? latest : rows.findIndex((i) => !i.pinned);
  }

  /** Selects the item unless that would pull the editor away from its own. */
  function reveal(id: number) {
    wanted = id;
    // The reload for the change may have finished before the command returned.
    return load(true, true);
  }

  /** Shows the text an action made. `gen` is `panelGen` from before the action. */
  async function revealResult(id: number, gen: number) {
    // The panel was closed and opened again meanwhile, so what is selected is for something else.
    if (gen !== panelGen) return;
    // The result is text with no source app. A filter would hide it, and ↵ would act on another item.
    filter = { kind: null, app: null };
    await reveal(id);
  }

  function onQueryInput() {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(relist, 120);
  }

  /** Reads the list for what is searched and filtered now. */
  function relist() {
    clearTimeout(searchTimer);
    if (!editing && picker !== 'actions') selected = 0;
    wanted = query || filtering ? null : 'newest';
    return load();
  }

  const KINDS: { kind: KindFilter | null; label: string; icon: string }[] = [
    { kind: null, label: 'All', icon: 'bi-collection' },
    { kind: 'text', label: 'Text', icon: 'bi-text-left' },
    { kind: 'link', label: 'Links', icon: 'bi-link-45deg' },
    { kind: 'image', label: 'Images', icon: 'bi-image' },
  ];
  const sameApp = (a: AppName | null, b: AppName | null) =>
    a === b || (!!a && !!b && a.id === b.id && a.name === b.name);
  /** Different apps can share a name; the id tells them apart. */
  const appLabel = (app: AppName) =>
    app.id && apps.some((a) => a.name === app.name && a.id !== app.id) ? `${app.name} (${app.id})` : app.name;
  const filterLabel = $derived(
    [filter.kind && KINDS.find((k) => k.kind === filter.kind)?.label, filter.app && appLabel(filter.app)].filter(Boolean).join(' · ')
  );
  const filterEntries: PickerEntry[] = $derived([
    ...KINDS.map((k) => ({
      id: `kind:${k.kind ?? ''}`,
      section: 'Type',
      label: k.label,
      icon: k.icon,
      checked: filter.kind === k.kind,
    })),
    { id: 'app:', section: 'Copied from', label: 'Any app', icon: 'bi-window', checked: filter.app === null },
    ...apps.map((app, i) => ({
      id: `app:${i}`,
      section: 'Copied from',
      label: appLabel(app),
      icon: 'bi-window',
      checked: sameApp(filter.app, app),
    })),
  ]);

  /** A running action can end with a dialog over the picker, and a transform moves the focus to the editor. */
  const canOpenPicker = () => !output && !qr && !picker && running === 0 && !transforming;

  function openActions() {
    if (!current || !canOpenPicker()) return;
    menu = null;
    actionId = current.id;
    picker = 'actions';
  }

  function pickAction({ id }: PickerEntry) {
    const entry = actionEntries.find((a) => a.id === id);
    closePicker();
    entry?.run();
  }

  async function openFilter() {
    if (!canOpenPicker()) return;
    menu = null;
    // Opened before the apps are read, so Esc and a second ⌘F find it open.
    picker = 'filter';
    try {
      apps = await api.sourceApps();
    } catch (e) {
      // Filtering by type still works.
      showNotice(errorText(e), true);
    }
  }

  function closePicker() {
    picker = null;
    searchEl?.focus();
  }

  function pickFilter({ id }: PickerEntry) {
    const value = id.slice(id.indexOf(':') + 1);
    if (id.startsWith('kind:')) setFilter({ ...filter, kind: (value || null) as KindFilter | null });
    else setFilter({ ...filter, app: value ? apps[Number(value)] : null });
  }

  function setFilter(next: ItemFilter) {
    filter = next;
    // Emptied at once: a key pressed before the new list is there must not act on the old one.
    items = [];
    fetched = 0;
    hasMore = false;
    unread = true;
    clearChecked();
    closePicker();
    relist();
  }

  function scrollSelectedIntoView() {
    tick().then(() => {
      listEl?.querySelector(`[data-index="${selected}"]`)?.scrollIntoView({ block: 'nearest' });
    });
  }

  /** `readsText` false: the action does not use the text, so an unsaved edit does not stop it. */
  async function run<T>(id: number, action: () => Promise<T>, readsText = true): Promise<T | undefined> {
    busyId = id;
    running++;
    menu = null;
    try {
      // Actions read the item from the database, so typed text must be stored first.
      if (!(await flushSave([id])) && readsText) return undefined;
      return await action();
    } catch (e) {
      showNotice(errorText(e), true);
      return undefined;
    } finally {
      running--;
      if (busyId === id) busyId = null;
    }
  }

  async function paste(item: Item, pasteIt = true) {
    const r = await run(item.id, () => api.pasteItem(item.id, pasteIt));
    if (r?.notice) showNotice(r.notice, true);
  }

  async function remove(item: Item) {
    await run(item.id, () => api.deleteItem(item.id), false);
  }

  async function togglePin(item: Item) {
    const pinned = !item.pinned;
    await run(
      item.id,
      async () => {
        await api.pinItem(item.id, pinned);
        // A second ⌘P must undo this one even if it comes before the reload.
        const row = items.find((i) => i.id === item.id);
        if (row) row.pinned = pinned;
        await reveal(item.id);
      },
      false
    );
  }

  async function split(item: Item, mode: 'lines' | 'paragraphs') {
    const gen = panelGen;
    const r = await run(item.id, async () => {
      const r = await api.splitItem(item.id, mode);
      await revealResult(r.firstId, gen);
      return r;
    });
    if (r) showNotice(`Split into ${r.count} items`);
  }

  function closeQr() {
    qrGen++;
    qr = null;
  }

  async function showQr(item: Item) {
    const gen = ++qrGen;
    const svg = await run(item.id, () => api.qrCodeSvg(item.id));
    if (svg && gen === qrGen) {
      qr = svg;
      await tick();
      qrCloseEl?.focus();
    }
  }

  type Transform = (text: string) => Promise<string>;

  /**
   * Rewrites the editor's selection (or all of it) in place. execCommand keeps the
   * change on the textarea's undo stack, so ⌘Z restores the text.
   */
  async function transformEditor(name: string, fn: Transform, wholeLines = false) {
    const el = editorEl;
    const item = current;
    if (!el || item?.kind !== 'text' || transforming) return;
    let start = el.selectionStart;
    let end = el.selectionEnd;
    if (start === end) {
      start = 0;
      end = el.value.length;
    } else if (wholeLines) {
      // A selection of whole lines ends at the start of the next line; leave that line out.
      if (el.value[end - 1] === '\n') end -= 1;
      start = el.value.lastIndexOf('\n', start - 1) + 1;
      const nl = el.value.indexOf('\n', end);
      end = nl === -1 ? el.value.length : nl;
    }
    const before = el.value;
    transforming = name;
    try {
      const out = await fn(before.slice(start, end));
      // An AI call takes a while; drop the result if the text moved under it.
      // The keyed textarea is replaced when the selection moves away and back.
      if (editorEl !== el || current?.id !== item.id || el.value !== before) {
        showNotice('The text changed while waiting, so the result was not applied.', true);
        return;
      }
      if (out === before.slice(start, end)) return;
      el.focus();
      el.setSelectionRange(start, end);
      if (!document.execCommand('insertText', false, out)) {
        el.setRangeText(out, start, end, 'select');
        el.dispatchEvent(new Event('input', { bubbles: true }));
      }
    } catch (e) {
      showNotice(errorText(e), true);
    } finally {
      transforming = null;
    }
  }

  async function translate(item: Item) {
    const gen = panelGen;
    const done = await run(item.id, async () => {
      await revealResult((await api.translateItem(item.id)).id, gen);
      return true;
    });
    if (done) showNotice('Translated as a new item');
  }

  async function copyImageText(item: Item) {
    // The spinner that covers a busy row goes away when an action starts on another row.
    if (running > 0) {
      showNotice('Another action is still running', true);
      return;
    }
    const gen = panelGen;
    const done = await run(
      item.id,
      async () => {
        await revealResult((await api.imageTextItem(item.id)).id, gen);
        return true;
      },
      false
    );
    if (done) showNotice('Added the text as a new item');
  }

  async function typeIt(item: Item) {
    await run(item.id, () => api.typeItem(item.id));
  }

  async function chat(item: Item) {
    await run(item.id, () => api.chatItem(item.id));
  }

  function toggleChecked(item: Item) {
    const next = new Set(checked);
    if (next.has(item.id)) next.delete(item.id);
    else next.add(item.id);
    checked = next;
    armedDelete = null;
  }

  function clearChecked() {
    checked = new Set();
    armedDelete = null;
  }

  async function bulk<T>(ids: number[], action: () => Promise<T>, readsText = true): Promise<T | undefined> {
    try {
      if (!(await flushSave(ids)) && readsText) return undefined;
      return await action();
    } catch (e) {
      showNotice(errorText(e), true);
      return undefined;
    }
  }

  async function openTools(mode: 'revolver' | 'palette') {
    // Taken now: the checks can change while a save is awaited.
    const ids = checkedIds;
    const n = await bulk(ids, () => api.openTools(mode, ids));
    if (n) clearChecked();
  }

  async function pasteChecked() {
    const ids = checkedIds;
    const r = await bulk(ids, () => api.pasteItems(ids, true));
    if (!r) return;
    clearChecked();
    if (r.notice) showNotice(r.notice, true);
  }

  // Two clicks: the first arms the button, so a stray click deletes nothing.
  async function deleteChecked() {
    // Re-arm whenever the selection changed since the first click.
    if (!confirmDelete) {
      armedDelete = checkedIds;
      return;
    }
    const ids = armedDelete ?? [];
    const done = await bulk(ids, () => api.deleteItems(ids).then(() => true), false);
    if (done) clearChecked();
  }

  async function runCommand(item: Item, index: number) {
    // Taken now: the commands can be read again while a save is awaited.
    const { name } = commands[index];
    const r = await run(item.id, () => api.runCommand(item.id, index, name));
    if (r) {
      closeQr();
      output = r;
    }
  }

  async function sendViaSsh(item: Item, index: number) {
    const target = sshTargets[index];
    const notice = await run(item.id, () => api.sendViaSsh(item.id, index, target));
    if (notice) showNotice(notice);
  }

  async function saveOutput() {
    if (!output) return;
    const text = output.stdout.replace(/\n$/, '');
    output = null;
    if (!text) return;
    try {
      reveal((await api.addText(text)).id);
    } catch (e) {
      showNotice(errorText(e), true);
    }
  }

  async function toggleBuffer() {
    bufferOn = !bufferOn;
    await api.bufferSetEnabled(bufferOn);
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.isComposing) return;
    const plainMod = modKey(e) && !e.shiftKey && !e.altKey;
    // Also while a picker is open: WebView2 would open its find bar for Ctrl+F.
    if (plainMod && e.key.toLowerCase() === 'f') {
      e.preventDefault();
      if (!e.repeat) openFilter();
      return;
    }
    if (plainMod && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      if (!e.repeat) openActions();
      return;
    }
    if (picker) {
      // The picker handles its keys; Ctrl+P must still not reach WebView2, which would print.
      if (plainMod && e.key.toLowerCase() === 'p') e.preventDefault();
      return;
    }
    if (qr && e.key === 'Escape') {
      e.preventDefault();
      closeQr();
      return;
    }
    // Before the editor's own keys: WebView2 would open its print dialog for Ctrl+P.
    if (plainMod && e.key.toLowerCase() === 'p') {
      e.preventDefault();
      if (current && !e.repeat && !output && !qr && running === 0) togglePin(current);
      return;
    }
    if (e.target === editorEl) {
      if (e.key === 'Escape') {
        e.preventDefault();
        flushSave();
        searchEl?.focus();
      }
      return;
    }
    // The same key press may have closed the picker, the editor or a dialog.
    if (e.repeat && (e.key === 'Enter' || e.key === 'Escape')) {
      e.preventDefault();
      return;
    }
    const item = current;
    if (e.key === 'Escape') {
      e.preventDefault();
      if (output) output = null;
      else if (menu) menu = null;
      else if (checkedIds.length > 0) clearChecked();
      else {
        closeQr();
        flushSave().then(() => api.closePanel());
      }
      return;
    }
    if (output || qr) return;
    // A focused control (menu entry, action button) handles Enter itself.
    const target = e.target as HTMLElement | null;
    if (e.key === 'Enter' && target !== searchEl && target?.closest('button, a, select, textarea, input')) return;
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      selected = Math.min(items.length - 1, selected + 1);
      scrollSelectedIntoView();
      if (hasMore && selected > items.length - 10) load(false);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      selected = Math.max(0, selected - 1);
      scrollSelectedIntoView();
    } else if (e.key === 'Enter' && item) {
      e.preventDefault();
      paste(item, !modKey(e));
    } else if (modKey(e) && /^[1-9]$/.test(e.key)) {
      const target = items[Number(e.key) - 1];
      if (target) {
        e.preventDefault();
        paste(target);
      }
    } else if (modKey(e) && e.key === 'Backspace' && item) {
      e.preventDefault();
      remove(item);
    } else if (modKey(e) && e.key.toLowerCase() === 'e' && item?.kind === 'text') {
      e.preventDefault();
      focusEditor();
    }
  }

  const pointerAt = (e: MouseEvent) => `${e.screenX},${e.screenY}`;
  let pointer = '';

  // Scrolling to the selected row puts another one under a pointer that did not move; that
  // must not select it, or ↵ would paste it.
  function onRowEnter(e: MouseEvent, index: number) {
    if (!drag && !editing && pointerAt(e) !== pointer) selected = index;
  }

  function onListScroll() {
    if (!listEl || !hasMore) return;
    if (listEl.scrollTop + listEl.clientHeight > listEl.scrollHeight - 200) {
      load(false);
    }
  }

  // Reorder with pointer events: HTML5 drag-and-drop is swallowed by the
  // webview's native file-drop handling.
  function startDrag(e: PointerEvent, item: Item) {
    e.preventDefault();
    e.stopPropagation();
    const index = items.findIndex((i) => i.id === item.id);
    drag = { id: item.id, target: index };
    window.addEventListener('pointermove', onDragMove);
    window.addEventListener('pointerup', endDrag, { once: true });
  }

  function onDragMove(e: PointerEvent) {
    if (!drag || !listEl) return;
    const rows = Array.from(listEl.querySelectorAll<HTMLElement>('[data-index]'));
    let target = rows.length;
    for (const row of rows) {
      const r = row.getBoundingClientRect();
      if (e.clientY < r.top + r.height / 2) {
        target = Number(row.dataset.index);
        break;
      }
    }
    // An item stays among the pinned ones or among the others.
    const firstUnpinned = items.findIndex((i) => !i.pinned);
    const boundary = firstUnpinned === -1 ? items.length : firstUnpinned;
    const pinned = items.find((i) => i.id === drag?.id)?.pinned;
    target = pinned ? Math.min(target, boundary) : Math.max(target, boundary);
    drag = { ...drag, target };
    const lr = listEl.getBoundingClientRect();
    if (e.clientY < lr.top + 30) listEl.scrollBy(0, -12);
    else if (e.clientY > lr.bottom - 30) listEl.scrollBy(0, 12);
  }

  async function endDrag() {
    window.removeEventListener('pointermove', onDragMove);
    if (!drag) return;
    const { id, target } = drag;
    drag = null;
    const from = items.findIndex((i) => i.id === id);
    if (target === from || target === from + 1) return;
    // `target` is the gap index in the current list (0 = above the first row).
    const above = target === 0 ? null : items[target - 1];
    const moved = items[from];
    const next = items.filter((i) => i.id !== id);
    const insertAt = above ? next.findIndex((i) => i.id === above.id) + 1 : 0;
    next.splice(insertAt, 0, moved);
    items = next;
    selected = insertAt;
    try {
      await api.moveItem(id, above ? above.id : null);
    } catch (e) {
      showNotice(errorText(e), true);
      load();
    }
  }

  function preview(item: Item): string {
    return (item.text ?? '').replace(/\s+/g, ' ').trim().slice(0, 300);
  }

  function lineCount(text: string | null): number {
    return text ? text.replace(/\n+$/, '').split('\n').length : 0;
  }
</script>

<svelte:window onkeydown={onKeydown} onpointermove={(e) => (pointer = pointerAt(e))} />

<div class="relative flex h-screen flex-col overflow-hidden rounded-xl border border-zinc-700 bg-zinc-900/97 shadow-2xl">
  <!-- header -->
  <div class="flex items-center gap-2 border-b border-zinc-800 px-3 py-2" inert={!!qr}>
    <i class="bi bi-clipboard2-data text-lg text-zinc-400"></i>
    <input
      bind:this={searchEl}
      bind:value={query}
      oninput={onQueryInput}
      class="flex-1 rounded-md border border-zinc-700 bg-zinc-800 px-3 py-1.5 text-sm outline-none focus:border-sky-500"
      placeholder="Search clipboard history"
      spellcheck="false"
      autocomplete="off"
    />
    <div class="flex items-center rounded-md text-xs {filtering ? 'bg-sky-700 text-white' : 'bg-zinc-800 text-zinc-300'}">
      <button
        class="flex items-center gap-1 rounded-md px-2 py-1 {filtering ? 'hover:bg-sky-600' : 'hover:bg-zinc-700'}"
        use:tooltip={`Filter by type or app (${modLabel('F')})`} aria-label={`Filter by type or app (${modLabel('F')})`}
        aria-haspopup="dialog"
        onclick={openFilter}
      >
        <i class="bi {filtering ? 'bi-funnel-fill' : 'bi-funnel'}"></i>{#if filtering}<span class="max-w-40 truncate">{filterLabel}</span>{/if}
      </button>
      {#if filtering}
        <button
          class="rounded-md py-1 pr-2 pl-1 hover:bg-sky-600"
          use:tooltip={"Show everything again"} aria-label="Clear the filter"
          onclick={() => setFilter({ kind: null, app: null })}
        >
          <i class="bi bi-x-lg"></i>
        </button>
      {/if}
    </div>
    {#if paused}
      <button
        class="flex items-center gap-1 rounded-md bg-red-700 px-2 py-1 text-xs whitespace-nowrap text-white hover:bg-red-600"
        use:tooltip={"Copies are not recorded. Click to resume."} aria-label="Recording is paused. Click to resume."
        onclick={() => api.recordingSetPaused(false).catch((e) => showNotice(errorText(e), true))}
      >
        <i class="bi bi-pause-fill"></i>Paused · Resume
      </button>
    {/if}
    {#if revolver}
      <button
        class="flex items-center gap-1 rounded-md bg-amber-600/80 px-2 py-1 text-xs hover:bg-amber-500"
        use:tooltip={"Revolver running. Click to stop."} aria-label="Revolver running. Click to stop."
        onclick={() => api.stopRevolver()}
      >
        <i class="bi bi-arrow-repeat"></i>{revolver}<i class="bi bi-x"></i>
      </button>
    {/if}
    <button
      class="flex items-center gap-1 rounded-md px-2 py-1 text-xs {bufferOn ? 'bg-emerald-700 text-white' : 'bg-zinc-800 text-zinc-400'}"
      use:tooltip={"Save every copy to the copy buffer"} aria-label="Save every copy to the copy buffer"
      onclick={toggleBuffer}
    >
      <i class="bi bi-inboxes"></i>Buffer {bufferOn ? 'ON' : 'OFF'}
    </button>
    <button
      class="rounded-md bg-zinc-800 px-2 py-1 text-xs text-zinc-300 hover:bg-zinc-700"
      use:tooltip={"Open the copy buffer"} aria-label="Open the copy buffer"
      onclick={() => api.openBuffer()}
    >
      <i class="bi bi-box-arrow-up-right"></i>
    </button>
  </div>

  {#if checkedIds.length > 0}
    <div class="flex items-center gap-1.5 border-b border-zinc-800 bg-sky-950/60 px-3 py-1.5 text-xs" inert={!!qr}>
      <span class="mr-1 text-sky-200">{checkedIds.length} selected</span>
      <button class="sel" use:tooltip={`Copy them one by one with ${revolverKeys}`} onclick={() => openTools('revolver')}>
        <i class="bi bi-arrow-repeat"></i>Revolver
      </button>
      <button class="sel" use:tooltip={"A window with one copy button per item"} onclick={() => openTools('palette')}>
        <i class="bi bi-grid-3x2-gap"></i>Palette
      </button>
      <button class="sel" use:tooltip={"Paste the text items joined by new lines"} onclick={pasteChecked}>
        <i class="bi bi-clipboard-check"></i>Paste all
      </button>
      <button class="sel {confirmDelete ? 'bg-red-600! text-white' : ''}" onclick={deleteChecked}>
        <i class="bi bi-trash"></i>{confirmDelete ? `Delete ${checkedIds.length}?` : 'Delete'}
      </button>
      <button class="sel ml-auto" onclick={clearChecked}>Clear</button>
    </div>
  {/if}

  <div class="flex min-h-0 flex-1" inert={!!qr}>
    <!-- list -->
    <div
      bind:this={listEl}
      onscroll={onListScroll}
      class="scrollbar-thin w-[470px] shrink-0 overflow-y-auto border-r border-zinc-800"
      class:cursor-grabbing={drag}
    >
      {#each items as item, index (item.id)}
        {#if drag && drag.target === index}
          <div class="mx-2 h-0.5 rounded bg-sky-400"></div>
        {/if}
        <div
          data-index={index}
          class="row group relative flex min-h-[56px] cursor-pointer items-stretch gap-1 border-b border-zinc-800/70 py-1.5 pr-2 {selected === index ? 'bg-sky-700/60' : 'hover:bg-zinc-800'}"
          class:opacity-40={drag?.id === item.id}
          onclick={() => paste(item)}
          onpointerenter={(e) => onRowEnter(e, index)}
          role="button"
          tabindex="-1"
          onkeydown={() => {}}
        >
          <div
            class="flex w-4 shrink-0 cursor-grab items-center justify-center text-zinc-600 hover:text-zinc-300"
            use:tooltip={"Drag to reorder"} aria-label="Drag to reorder"
            role="presentation"
            onpointerdown={(e) => startDrag(e, item)}
            onclick={(e) => e.stopPropagation()}
          >
            <i class="bi bi-grip-vertical"></i>
          </div>
          <!-- A missed click pastes and closes the panel, so the label's hit area reaches over
               the gaps, the row's vertical padding and the number column. Negative margins
               cancel the padding, so the layout does not move. Its click must not reach the row. -->
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
          <label
            class="relative z-[1] -my-1.5 -mr-6 -ml-1 flex shrink-0 cursor-pointer items-center justify-center py-1.5 pr-6 pl-1"
            onclick={(e) => e.stopPropagation()}
          >
            <input
              type="checkbox"
              class="h-3.5 w-3.5 cursor-pointer accent-sky-500"
              aria-label="Select for bulk actions"
              checked={checked.has(item.id)}
              onchange={() => toggleChecked(item)}
            />
          </label>
          <div class="w-4 shrink-0 pt-0.5 text-right text-[10px] text-zinc-500">
            {index < 9 ? index + 1 : ''}
          </div>
          <div class="min-w-0 flex-1 pl-1">
            {#if item.kind === 'image' && item.imagePath}
              <img
                src={convertFileSrc(item.imagePath)}
                alt=""
                class="max-h-16 max-w-[200px] rounded border border-zinc-700 object-contain"
                loading="lazy"
              />
            {:else}
              <div class="line-clamp-2 text-[13px] leading-snug break-all">{preview(item)}</div>
            {/if}
            <div class="mt-0.5 truncate text-[10px] text-zinc-500">
              {#if item.pinned}<i class="bi bi-pin-angle-fill mr-1 text-amber-400" role="img" aria-label="Pinned"></i>{/if}{relativeTime(item.updatedAt)}{item.sourceApp ? ` · ${item.sourceApp}` : ''}
              {#if item.kind === 'text' && lineCount(item.text) > 1}· {lineCount(item.text)} lines{/if}
              {#if item.kind === 'image'}· {item.width}×{item.height}{/if}
            </div>
          </div>

          <!-- hover actions -->
          <div class="hover-menu absolute right-2 bottom-1.5 z-10 gap-1.5" onclick={(e) => e.stopPropagation()} role="presentation">
            {#each actionsFor(item) as a (a.id)}
              <button
                class="fn {a.hover}"
                class:ai={a.ai}
                use:tooltip={a.tooltip}
                aria-label={a.tooltip}
                onclick={(e) => ('run' in a ? a.run() : openMenu(e, item, a.id))}
              >
                <i class="bi {a.icon}"></i>{#if a.ai}<span class="ai-mark">AI</span>{/if}
              </button>
            {/each}
          </div>

          {#if menu?.id === item.id}
            <div
              class="absolute right-2 {menu.below ? 'top-full -mt-1' : 'bottom-7'} z-30 min-w-52 rounded-lg border border-zinc-600 bg-zinc-800 py-1 text-sm shadow-xl"
              onclick={(e) => e.stopPropagation()}
              role="menu"
              tabindex="-1"
              onkeydown={() => {}}
            >
              {#each actionsFor(item).filter((a) => a.id === menu?.kind) as a (a.id)}
                {#if 'choices' in a}
                  {#each a.choices as choice}
                    <button class="mi" use:tooltip={choice.tooltip} onclick={choice.run}><i class="bi {choice.icon}"></i>{choice.label}</button>
                  {:else}
                    <div class="px-3 py-1.5 text-xs text-zinc-400">{a.empty?.text} Add them under <code>{a.empty?.key}</code> in config.yaml.</div>
                  {/each}
                {/if}
              {/each}
            </div>
          {/if}

          {#if busyId === item.id}
            <div class="absolute inset-0 z-40 flex cursor-progress items-center justify-center bg-black/40">
              <div class="h-5 w-5 animate-spin rounded-full border-2 border-white/30 border-t-white"></div>
            </div>
          {/if}
        </div>
      {:else}
        <div class="p-6 text-center text-sm text-zinc-500">
          {unread ? '' : query || filtering ? 'No matches' : paused ? 'Recording is paused.' : 'Copy something and it shows up here.'}
          {#if filtering && !unread}
            <div class="mt-2"><button class="btn text-zinc-200" onclick={() => setFilter({ kind: null, app: null })}>Clear the filter</button></div>
          {/if}
        </div>
      {/each}
      {#if drag && drag.target === items.length}
        <div class="mx-2 h-0.5 rounded bg-sky-400"></div>
      {/if}
    </div>

    <!-- preview -->
    {#if current?.kind === 'image' && current.imagePath}
      <div class="flex min-w-0 flex-1 flex-col">
      {#if !isWindows}
        <div class="flex items-center gap-1 border-b border-zinc-800 px-2 py-1 text-xs">
          <button class="tb" disabled={running > 0} use:tooltip={IMAGE_TEXT_TOOLTIP} onclick={() => current && copyImageText(current)}>
            <i class="bi bi-body-text"></i>Copy text
          </button>
        </div>
      {/if}
      <div class="scrollbar-thin min-h-0 flex-1 overflow-auto p-3">
        <img src={convertFileSrc(current.imagePath)} alt="" class="max-w-full rounded border border-zinc-700" />
      </div>
      </div>
    {:else if current}
      <div class="flex min-w-0 flex-1 flex-col">
      <!-- mousedown would blur the editor; keeping focus keeps the selection the tools act on -->
      <div class="flex items-center gap-1 border-b border-zinc-800 px-2 py-1 text-xs" role="toolbar" tabindex="-1" onmousedown={(e) => e.preventDefault()}>
        <button class="tb" disabled={!!transforming} use:tooltip={"Remove the indent shared by the lines (selection or all)"} onclick={() => transformEditor('unindent', api.unindentText, true)}>
          <i class="bi bi-text-indent-right"></i>Unindent
        </button>
        <button class="tb" disabled={!!transforming} use:tooltip={"Join wrapped lines into paragraphs (selection or all)"} onclick={() => transformEditor('join', api.reflowText)}>
          <i class="bi bi-text-paragraph"></i>Join lines
        </button>
        <button class="tb" disabled={!!transforming} use:tooltip={"Join lines, then let AI fix the result (sends the text to the AI provider)"} onclick={() => transformEditor('smart', api.smartJoinText)}>
          {#if transforming === 'smart'}
            <span class="h-3 w-3 animate-spin rounded-full border-2 border-white/30 border-t-white"></span>
          {:else}
            <i class="bi bi-stars" style="color: var(--ai)"></i>
          {/if}
          Smart join<span class="ai-inline ml-1!">AI</span>
        </button>
      </div>
      {#key current.id}
      <textarea
        bind:this={editorEl}
        value={draft?.id === current.id ? draft.text : (current.text ?? '')}
        oninput={onEditorInput}
        onfocus={() => (editingId = current.id)}
        onblur={() => {
          editingId = null;
          flushSave();
        }}
        class="scrollbar-thin min-w-0 flex-1 resize-none bg-transparent p-3 font-mono text-xs leading-relaxed break-all whitespace-pre-wrap text-zinc-200 outline-none focus:bg-zinc-950/40"
        spellcheck="false"
        aria-label="Edit the selected item"
      ></textarea>
      {/key}
      </div>
    {:else}
      <div class="min-w-0 flex-1"></div>
    {/if}
  </div>

  <!-- footer -->
  <div class="flex items-center gap-3 border-t border-zinc-800 px-3 py-1.5 text-[11px] text-zinc-500">
    {#if notice}
      <span class={notice.error ? 'text-red-400' : 'text-emerald-400'}>{notice.text}</span>
    {:else}
      <span>↵ paste</span><span>{modLabel('↵')} copy</span><span>{modLabel('1–9')} quick paste</span><span>{modLabel('E')} edit</span><span>{modLabel('K')} actions</span><span>{modLabel('P')} pin</span><span>{modLabel('F')} filter</span><span>{modLabel('⌫')} delete</span>
      <span class="ml-auto">{formatHotkey(hotkey)}</span>
    {/if}
  </div>

  {#if picker === 'filter'}
    <Picker label="Filter by type or app" entries={filterEntries} position="top-11 right-3" onpick={pickFilter} onclose={closePicker} />
  {:else if picker === 'actions'}
    <Picker label="Actions" entries={actionEntries} none={actionItem ? undefined : 'The item is no longer in the list'} position="right-3 bottom-9" onpick={pickAction} onclose={closePicker} />
  {/if}

  {#if qr}
    <div class="absolute inset-0 z-50 flex items-center justify-center bg-black/60 p-6" onclick={closeQr} role="presentation">
      <div class="flex flex-col items-center gap-3 rounded-lg border border-zinc-600 bg-zinc-900 p-4 shadow-2xl" onclick={(e) => e.stopPropagation()} role="dialog" tabindex="-1" onkeydown={() => {}}>
        <div class="rounded bg-white p-1 [&>svg]:block [&>svg]:max-h-[60vh] [&>svg]:w-auto">{@html qr}</div>
        <button bind:this={qrCloseEl} class="btn" onclick={closeQr}>Close</button>
      </div>
    </div>
  {/if}

  {#if output}
    <div class="absolute inset-0 z-50 flex items-center justify-center bg-black/60 p-6">
      <div class="flex max-h-full w-full max-w-2xl flex-col rounded-lg border border-zinc-600 bg-zinc-900 shadow-2xl">
        <div class="border-b border-zinc-700 px-3 py-2 text-sm">
          Command output <span class="text-zinc-500">(exit {output.code ?? 'signal'})</span>
        </div>
        <pre class="scrollbar-thin min-h-20 flex-1 overflow-auto p-3 font-mono text-xs whitespace-pre-wrap">{output.stdout}{#if output.stderr}<span class="text-red-400">{output.stderr}</span>{/if}</pre>
        <div class="flex justify-end gap-2 border-t border-zinc-700 px-3 py-2">
          <button class="btn" onclick={() => (output = null)}>Close</button>
          <button class="btn bg-sky-600! hover:bg-sky-500!" disabled={!output.stdout.trim()} onclick={saveOutput}>
            Add output to history
          </button>
        </div>
      </div>
    </div>
  {/if}
</div>

<style>
  @reference "tailwindcss";
  .fn {
    @apply relative flex h-5 w-5 cursor-pointer items-center justify-center rounded-full bg-zinc-200 text-sm text-zinc-900 transition-colors;
  }
  .fn.ai {
    box-shadow: 0 0 0 1.5px var(--ai);
  }
  .ai-mark {
    @apply absolute -top-1.5 -right-2 rounded px-0.5 text-[7px] leading-tight font-bold text-zinc-900;
    background: var(--ai);
  }
  .sel {
    @apply flex cursor-pointer items-center gap-1 rounded-md bg-zinc-800 px-2 py-0.5 text-zinc-200 hover:bg-zinc-700;
  }
  .mi {
    @apply flex w-full cursor-pointer items-center gap-2 px-3 py-1.5 text-left hover:bg-sky-700;
  }
  .tb {
    @apply flex cursor-pointer items-center gap-1 rounded-md px-2 py-0.5 text-zinc-300 hover:bg-zinc-800 disabled:cursor-default disabled:opacity-40;
  }
  .btn {
    @apply cursor-pointer rounded-md bg-zinc-700 px-3 py-1 text-sm hover:bg-zinc-600 disabled:opacity-40;
  }
  .row .hover-menu {
    display: none;
  }
  .row:hover .hover-menu {
    display: flex;
  }
</style>
