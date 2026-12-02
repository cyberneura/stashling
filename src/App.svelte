<script lang="ts">
  import HistoryPanel from './lib/HistoryPanel.svelte';
  import EditorView from './lib/EditorView.svelte';
  import BufferView from './lib/BufferView.svelte';
  import ChatView from './lib/chat/ChatView.svelte';
  import ToolsView from './lib/ToolsView.svelte';
  import LicensesView from './lib/LicensesView.svelte';

  // Auxiliary windows are opened with a hash route; the panel has none.
  const route = window.location.hash.replace(/^#/, '');
  const editMatch = route.match(/^\/edit\/(\d+)$/);
  const chatMatch = route.match(/^\/chat\/(\d+)$/);
</script>

{#if editMatch}
  <EditorView id={Number(editMatch[1])} />
{:else if chatMatch}
  <ChatView id={Number(chatMatch[1])} />
{:else if route === '/tools'}
  <ToolsView />
{:else if route === '/buffer'}
  <BufferView />
{:else if route === '/licenses'}
  <LicensesView />
{:else}
  <HistoryPanel />
{/if}
