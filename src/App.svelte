<script lang="ts">
  import HistoryPanel from './lib/HistoryPanel.svelte';
  import BufferView from './lib/BufferView.svelte';
  import ChatView from './lib/chat/ChatView.svelte';
  import ToolsView from './lib/ToolsView.svelte';
  import LicensesView from './lib/LicensesView.svelte';
  import SettingsView from './lib/settings/SettingsView.svelte';

  // Auxiliary windows are opened with a hash route; the panel has none.
  const route = window.location.hash.replace(/^#/, '');
  const chatMatch = route.match(/^\/chat\/(\d+)$/);
  const settingsMatch = route.match(/^\/settings(?:\/(\w+))?$/);
</script>

{#if chatMatch}
  <ChatView id={Number(chatMatch[1])} />
{:else if route === '/tools'}
  <ToolsView />
{:else if route === '/buffer'}
  <BufferView />
{:else if settingsMatch}
  <SettingsView initialPane={settingsMatch[1] ?? 'general'} />
{:else if route === '/licenses'}
  <LicensesView />
{:else}
  <HistoryPanel />
{/if}
