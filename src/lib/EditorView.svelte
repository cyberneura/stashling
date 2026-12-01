<script lang="ts">
  import { onMount } from 'svelte';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { api, errorText } from './api';

  let { id }: { id: number } = $props();

  let text = $state('');
  let original = $state('');
  let error = $state<string | null>(null);
  /** True only after the item text was loaded; saving before that would store the empty placeholder. */
  let editable = $state(false);
  const dirty = $derived(text !== original);

  onMount(async () => {
    try {
      const item = await api.getItem(id);
      if (!item) error = 'This item no longer exists.';
      else if (item.kind !== 'text') error = 'Only text items can be edited.';
      else {
        text = original = item.text ?? '';
        editable = true;
      }
    } catch (e) {
      error = errorText(e);
    }
  });

  async function save(close: boolean) {
    if (!editable) return;
    try {
      // Typing may continue while the save is in flight; only what was sent is saved.
      const submitted = text;
      await api.updateItemText(id, submitted);
      original = submitted;
      if (close && text !== submitted) return;
      if (close) await getCurrentWindow().close();
    } catch (e) {
      error = errorText(e);
    }
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.metaKey && e.key.toLowerCase() === 's') {
      e.preventDefault();
      save(e.shiftKey);
    } else if (e.metaKey && e.key.toLowerCase() === 'w') {
      e.preventDefault();
      getCurrentWindow().close();
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<div class="flex h-screen flex-col bg-zinc-900">
  {#if error}
    <div class="bg-red-900/60 px-3 py-1.5 text-sm text-red-200">{error}</div>
  {/if}
  <!-- svelte-ignore a11y_autofocus -->
  <textarea
    bind:value={text}
    disabled={!editable}
    class="scrollbar-thin flex-1 resize-none bg-zinc-900 p-3 font-mono text-[13px] leading-relaxed text-zinc-100 outline-none"
    spellcheck="false"
    autofocus
  ></textarea>
  <div class="flex items-center gap-2 border-t border-zinc-800 px-3 py-2 text-xs text-zinc-500">
    <span>{text.length} chars · {text ? text.split('\n').length : 0} lines{dirty ? ' · modified' : ''}</span>
    <span class="ml-auto">⌘S save · ⌘⇧S save & close</span>
    <button class="rounded bg-zinc-700 px-3 py-1 text-sm text-zinc-100 hover:bg-zinc-600" onclick={() => getCurrentWindow().close()}>
      Close
    </button>
    <button
      class="rounded bg-sky-600 px-3 py-1 text-sm text-white hover:bg-sky-500 disabled:opacity-40"
      disabled={!dirty || !editable}
      onclick={() => save(true)}
    >
      Save
    </button>
  </div>
</div>
