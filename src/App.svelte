<script lang="ts">
  import HistoryPanel from './lib/HistoryPanel.svelte';
  import EditorView from './lib/EditorView.svelte';
  import BufferView from './lib/BufferView.svelte';

  // Auxiliary windows are opened with a hash route; the panel has none.
  const route = window.location.hash.replace(/^#/, '');
  const editMatch = route.match(/^\/edit\/(\d+)$/);
</script>

{#if editMatch}
  <EditorView id={Number(editMatch[1])} />
{:else if route === '/buffer'}
  <BufferView />
{:else}
  <HistoryPanel />
{/if}
