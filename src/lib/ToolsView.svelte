<script lang="ts">
  import { isWindows, modKey } from './platform';
  import { onMount } from 'svelte';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { listen } from '@tauri-apps/api/event';
  import { api, errorText, formatHotkey, type ToolsMode, type ToolsState } from './api';
  import { tooltip } from './tooltip';

  let tools = $state<ToolsState>({ mode: '', entries: [], labels: [], generation: 0, index: null });
  let hotkeys = $state(isWindows ? { next: 'Ctrl+B', prev: 'Ctrl+Shift+B' } : { next: '⌘B', prev: '⌘⇧B' });
  let revolverOn = $state(false);
  let message = $state<{ text: string; error: boolean } | null>(null);
  let copied = $state<number | null>(null);
  let messageTimer: ReturnType<typeof setTimeout> | undefined;

  function flash(text: string, error = false) {
    message = { text, error };
    clearTimeout(messageTimer);
    messageTimer = setTimeout(() => (message = null), 2500);
  }

  async function refresh() {
    try {
      // Hotkeys can change with Reload Config while this window stays open.
      const info = await api.appInfo();
      hotkeys = { next: formatHotkey(info.revolverNextHotkey), prev: formatHotkey(info.revolverPrevHotkey) };
      tools = await api.toolsState();
      revolverOn = (await api.revolverStatus()) !== null;
    } catch (e) {
      flash(errorText(e), true);
    }
  }

  onMount(() => {
    refresh();
    const un = [listen('tools-changed', refresh), listen('revolver-changed', refresh)];
    return () => un.forEach((p) => p.then((f) => f()));
  });

  async function pick(index: number) {
    try {
      await api.toolsPick(index, tools.generation);
      copied = index;
      if (tools.mode === 'palette' || !revolverOn) flash('Copied');
      await refresh();
    } catch (e) {
      flash(errorText(e), true);
    }
  }

  async function setMode(mode: ToolsMode) {
    try {
      await api.toolsSetMode(mode);
      copied = null;
      await refresh();
    } catch (e) {
      flash(errorText(e), true);
    }
  }

  function onKeydown(e: KeyboardEvent) {
    if (modKey(e) && e.key.toLowerCase() === 'w') {
      e.preventDefault();
      getCurrentWindow().close();
    }
  }

  function oneLine(text: string): string {
    return text.replace(/\s+/g, ' ').trim();
  }
</script>

<svelte:window onkeydown={onKeydown} />

<div class="flex h-screen flex-col bg-zinc-900 text-sm text-zinc-100">
  <header class="flex items-center gap-2 border-b border-zinc-800 px-3 py-2 text-xs">
    <div class="flex overflow-hidden rounded-md border border-zinc-700">
      {#each [['revolver', 'Revolver', 'bi-arrow-repeat'], ['palette', 'Palette', 'bi-grid-3x2-gap']] as [mode, label, icon] (mode)}
        <button
          class="flex cursor-pointer items-center gap-1 px-2.5 py-1 {tools.mode === mode ? 'bg-sky-700 text-white' : 'bg-zinc-800 text-zinc-300 hover:bg-zinc-700'}"
          onclick={() => setMode(mode as ToolsMode)}
        >
          <i class="bi {icon}"></i>{label}
        </button>
      {/each}
    </div>
    <span class="text-zinc-500">{tools.entries.length} entries</span>
    {#if tools.mode === 'revolver'}
      <span class="flex-1"></span>
      {#if revolverOn}
        <button class="btn" use:tooltip={`Previous (${hotkeys.prev})`} aria-label="Previous" onclick={() => api.revolverStep(false)}>
          <i class="bi bi-chevron-up"></i>
        </button>
        <button class="btn" use:tooltip={`Next (${hotkeys.next})`} aria-label="Next" onclick={() => api.revolverStep(true)}>
          <i class="bi bi-chevron-down"></i>
        </button>
        <button class="btn" onclick={() => api.stopRevolver()}>Stop</button>
      {:else}
        <button class="btn" onclick={() => setMode('revolver')}>Start</button>
      {/if}
    {/if}
  </header>

  <p class="border-b border-zinc-800 px-3 py-1.5 text-xs text-zinc-400">
    {#if tools.mode === 'revolver'}
      {#if revolverOn}
        Press {hotkeys.next} anywhere to copy the next entry, {hotkeys.prev} for the previous one. Click an entry to jump to it.
      {:else}
        The revolver is stopped. Click an entry to copy it, or Start to run it again.
      {/if}
    {:else}
      Click an entry to copy it.
    {/if}
  </p>

  <div class="scrollbar-thin flex min-h-0 flex-1 flex-col gap-1 overflow-y-auto p-2">
    {#each tools.entries as entry, index (index)}
      {@const current = tools.mode === 'revolver' && revolverOn ? tools.index === index : copied === index}
      <button
        class="flex cursor-pointer items-start gap-2 rounded-md border px-2 py-1.5 text-left {current
          ? 'border-sky-500 bg-sky-900/50'
          : 'border-zinc-700 bg-zinc-800 hover:bg-zinc-700'}"
        onclick={() => pick(index)}
      >
        <span class="w-6 shrink-0 pt-0.5 text-right text-[10px] text-zinc-500">{index + 1}</span>
        <span class="flex min-w-0 flex-1 flex-col">
          {#if tools.labels[index]}<span class="truncate text-xs font-semibold text-zinc-200">{tools.labels[index]}</span>{/if}
          <span class="line-clamp-2 font-mono text-xs break-all {tools.labels[index] ? 'text-zinc-400' : ''}">{oneLine(entry)}</span>
        </span>
        {#if current}<i class="bi {tools.mode === 'revolver' ? 'bi-caret-left-fill' : 'bi-check2'} text-sky-300"></i>{/if}
      </button>
    {:else}
      <p class="p-4 text-center text-zinc-500">Select items in the history and choose Revolver or Palette.</p>
    {/each}
  </div>

  {#if message}
    <div class="border-t border-zinc-800 px-3 py-1.5 text-xs {message.error ? 'text-red-400' : 'text-emerald-400'}">
      {message.text}
    </div>
  {/if}
</div>

<style>
  @reference "tailwindcss";
  .btn {
    @apply cursor-pointer rounded-md bg-zinc-800 px-2 py-0.5 text-zinc-200 hover:bg-zinc-700;
  }
</style>
