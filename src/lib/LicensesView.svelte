<script lang="ts">
  import { onMount } from 'svelte';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import { api, errorText } from './api';

  let text = $state('');

  onMount(() => {
    api
      .thirdPartyNotices()
      .then((t) => (text = t))
      .catch((e) => (text = `Could not load the license text: ${errorText(e)}`));
  });

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      getCurrentWindow().close();
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<div class="flex h-screen flex-col gap-3 bg-zinc-900 p-4">
  <p class="flex-none text-xs text-zinc-400">
    Stashling is released under the MIT License and bundles the open source libraries listed below, under the
    licenses shown.
  </p>
  <pre
    class="min-h-0 flex-1 overflow-auto rounded border border-zinc-800 bg-zinc-950 p-3 font-mono text-[11px] leading-snug whitespace-pre-wrap text-zinc-300 select-text">{text}</pre>
</div>
