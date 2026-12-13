<script lang="ts">
  import { modKey, modLabel } from './platform';
  import { onMount } from 'svelte';
  import { listen } from '@tauri-apps/api/event';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { api, errorText } from './api';

  let text = $state('');
  let saved = $state('');
  let enabled = $state(false);
  let message = $state<{ text: string; error: boolean } | null>(null);
  const dirty = $derived(text !== saved);

  function flash(t: string, error = false) {
    message = { text: t, error };
    setTimeout(() => (message = null), 2500);
  }

  async function reload() {
    const b = await api.bufferGet();
    enabled = b.enabled;
    // Do not clobber unsaved edits when a new copy arrives.
    if (!dirty) text = saved = b.text;
  }

  onMount(() => {
    reload();
    const un = listen('buffer-changed', reload);
    return () => {
      un.then((f) => f());
    };
  });

  // Set after a conflict: the next save overwrites, as the message says.
  let overwriteNext = false;

  // Saves run one at a time: each sends `saved` as its base, so two overlapping
  // saves would both use the old base and the second would duplicate the first's edits.
  let queue: Promise<unknown> = Promise.resolve();

  /** Returns true when the text on screen is now saved. */
  function persist(force = false): Promise<boolean> {
    const run = queue.then(() => persistNow(force));
    queue = run;
    return run;
  }

  async function persistNow(force: boolean): Promise<boolean> {
    if (!force && text === saved) return true;
    try {
      const submitted = text;
      const r = await api.bufferSave(saved, submitted, force || overwriteNext);
      overwriteNext = false;
      if (r.status === 'conflict') {
        overwriteNext = true;
        flash('The buffer changed outside this window. Save again to overwrite it.', true);
        return false;
      }
      // r.text is the submitted edit plus copies that arrived meanwhile. Keep
      // anything typed while the save was in flight, with those copies after it.
      const arrived = r.text.slice(submitted.length);
      saved = r.text;
      text = text === submitted ? r.text : text + arrived;
      flash('Saved');
      return true;
    } catch (e) {
      flash(errorText(e), true);
      return false;
    }
  }

  async function toggle() {
    enabled = !enabled;
    await api.bufferSetEnabled(enabled);
  }

  async function exportFile() {
    try {
      if (dirty && !(await persist())) return;
      const path = await api.bufferExport(`stashling-buffer-${new Date().toISOString().slice(0, 10)}.txt`);
      if (path) flash(`Exported to ${path}`);
    } catch (e) {
      flash(errorText(e), true);
    }
  }

  async function copyAll() {
    if (dirty && !(await persist())) return;
    try {
      await api.bufferCopy();
      flash('Copied the buffer to the clipboard');
    } catch (e) {
      flash(errorText(e), true);
    }
  }

  async function clear() {
    text = '';
    await persist(true);
  }

  function onKeydown(e: KeyboardEvent) {
    if (modKey(e) && e.key.toLowerCase() === 's') {
      e.preventDefault();
      persist();
    } else if (modKey(e) && e.key.toLowerCase() === 'w') {
      e.preventDefault();
      getCurrentWindow().close();
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<div class="flex h-screen flex-col bg-zinc-900">
  <div class="flex items-center gap-2 border-b border-zinc-800 px-3 py-2 text-sm">
    <label class="flex cursor-pointer items-center gap-2">
      <input type="checkbox" checked={enabled} onchange={toggle} class="h-4 w-4 accent-emerald-500" />
      Save copies to the copy buffer
    </label>
    <span class="ml-auto"></span>
    <button class="btn" onclick={copyAll}><i class="bi bi-clipboard"></i> Copy all</button>
    <button class="btn" onclick={exportFile}><i class="bi bi-download"></i> Export…</button>
    <button class="btn hover:bg-red-600!" onclick={clear}><i class="bi bi-trash"></i> Clear</button>
  </div>
  <textarea
    bind:value={text}
    class="scrollbar-thin flex-1 resize-none bg-zinc-900 p-3 font-mono text-[13px] leading-relaxed text-zinc-100 outline-none"
    placeholder="Turn the switch on and copy things; each copy is appended on its own line."
    spellcheck="false"
  ></textarea>
  <div class="flex items-center gap-2 border-t border-zinc-800 px-3 py-2 text-xs text-zinc-500">
    {#if message}
      <span class={message.error ? 'text-red-400' : 'text-emerald-400'}>{message.text}</span>
    {:else}
      <span>{text ? text.split('\n').length : 0} lines{dirty ? ' · modified' : ''}</span>
    {/if}
    <span class="ml-auto">{modLabel('S')} save</span>
    <button class="btn bg-sky-600! hover:bg-sky-500!" disabled={!dirty} onclick={() => persist()}>Save</button>
  </div>
</div>

<style>
  @reference "tailwindcss";
  .btn {
    @apply cursor-pointer rounded-md bg-zinc-700 px-2.5 py-1 text-xs text-zinc-100 hover:bg-zinc-600 disabled:opacity-40;
  }
</style>
