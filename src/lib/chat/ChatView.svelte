<script lang="ts">
  import { modKey } from '../platform';
  import { onMount } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { api, errorText } from '../api';
  import { Chat, MODEL_SUGGESTIONS, PROVIDERS, isProvider, type AgentIo, type Provider } from './chat.svelte';
  import ChatLog from './ChatLog.svelte';
  import type { ChatContext } from './context';

  let { id }: { id: number } = $props();

  const PROVIDER_KEY = 'stashling.chat.provider';

  const io: AgentIo = {
    reset: () => invoke('agent_reset'),
    start: (id, generation, agent, instructions, model, inherit) =>
      invoke('agent_start', { id, generation, agent, instructions, model, inherit }),
    respond: (id, generation, conversation, prompt, instructions) =>
      invoke('agent_respond', { id, generation, conversation, prompt, instructions }),
    write: (id, line) => invoke('agent_write', { id, line }),
    stop: (id, generation) => invoke('agent_stop', { id, generation })
  };

  const chat = new Chat(io);
  try {
    const saved = localStorage.getItem(PROVIDER_KEY);
    if (isProvider(saved)) chat.provider = saved;
  } catch {
    // Storage can be unavailable; the default provider is fine.
  }

  // svelte-ignore state_referenced_locally
  let itemId = $state(id);
  let clipboard = $state<string | null>(null);
  let loadError = $state<string | null>(null);
  let draft = $state('');
  let showContext = $state(false);
  let notice = $state<string | null>(null);
  let input = $state<HTMLTextAreaElement>();
  let log = $state<ReturnType<typeof ChatLog>>();
  let composing = false;

  const assistant = $derived(PROVIDERS.find((p) => p.value === chat.provider)?.label ?? '');
  const status = $derived(
    (chat.starting ? 'Starting…' : chat.busy ? 'Answering…' : chat.ready ? 'Ready' : 'Not connected') +
      (chat.usage ? ` · ${chat.usage}` : '')
  );

  /** The item's text, or null after showing why it cannot be discussed. */
  async function fetchText(target: number): Promise<string | null> {
    try {
      const item = await api.getItem(target);
      if (item?.kind === 'text') return item.text ?? '';
      loadError = item ? 'Only text items can be discussed.' : 'This item no longer exists.';
    } catch (e) {
      loadError = errorText(e);
    }
    return null;
  }

  async function loadItem(target: number) {
    loadError = null;
    const text = await fetchText(target);
    itemId = target;
    clipboard = text;
  }

  // Switches are numbered so only the latest one applies, and sending is blocked
  // until the conversation has restarted with the new text (otherwise the new
  // text could go to the old conversation).
  let switchSeq = 0;
  let switching = $state(false);

  async function switchTo(target: number) {
    const seq = ++switchSeq;
    switching = true;
    loadError = null;
    const text = await fetchText(target);
    while (chat.starting && seq === switchSeq) await new Promise((r) => setTimeout(r, 100));
    if (seq !== switchSeq) return;
    itemId = target;
    clipboard = text;
    await chat.restart();
    if (seq === switchSeq) {
      switching = false;
      input?.focus();
    }
  }

  function flash(text: string) {
    notice = text;
    setTimeout(() => (notice = null), 2500);
  }

  function submit() {
    const request = draft.trim();
    if (!request || clipboard === null || switching) return;
    const context: ChatContext = { clipboard };
    if (!chat.send(request, context)) return;
    draft = '';
    log?.follow();
  }

  function keydown(event: KeyboardEvent) {
    // WebKit reports keyCode 229 for the key that commits an IME conversion.
    if (composing || event.isComposing || event.keyCode === 229) return;
    if (event.key === 'Enter' && modKey(event) && !event.shiftKey && !event.altKey && !event.repeat) {
      event.preventDefault();
      submit();
    }
  }

  async function setProvider(provider: Provider) {
    try {
      localStorage.setItem(PROVIDER_KEY, provider);
    } catch {
      // Not remembered; harmless.
    }
    await chat.setProvider(provider);
  }

  async function addToHistory(text: string) {
    try {
      await api.addText(text);
      flash('Added to the clipboard history');
    } catch (e) {
      flash(errorText(e));
    }
  }

  async function copy(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      flash('Copied');
    } catch (e) {
      flash(errorText(e));
    }
  }

  onMount(() => {
    loadItem(id).then(() => chat.open());
    const unlisten = [
      listen<{ id: number; line: string }>('agent_event', ({ payload }) => chat.line(payload.id, payload.line)),
      listen<{ id: number; text: string }>('agent_chunk', ({ payload }) => chat.chunk(payload.id, payload.text)),
      listen<{ id: number; line: string }>('agent_stderr', ({ payload }) => chat.stderr(payload.id, payload.line)),
      listen<{ id: number; code: number | null }>('agent_exit', ({ payload }) => chat.exit(payload.id, payload.code)),
      // Opening a chat on another item reuses this window with a fresh conversation.
      listen<number>('chat-item', ({ payload }) => {
        if (payload === itemId && clipboard !== null && !switching) return;
        void switchTo(payload);
      })
    ];
    input?.focus();
    return () => unlisten.forEach((p) => p.then((f) => f()));
  });

  const buttonClass =
    'cursor-pointer whitespace-nowrap rounded border border-zinc-600 bg-zinc-800 px-2 py-0.5 hover:bg-zinc-700 disabled:opacity-50';
</script>

<div class="flex h-screen flex-col bg-zinc-900 text-sm text-zinc-100">
  <header class="flex items-center gap-2 border-b border-zinc-800 px-3 py-2 text-xs">
    <select
      aria-label="AI"
      class="rounded border border-zinc-600 bg-zinc-800 px-1 py-0.5"
      value={chat.provider}
      disabled={chat.starting}
      onchange={(e) => isProvider(e.currentTarget.value) && setProvider(e.currentTarget.value)}
    >
      {#each PROVIDERS as provider (provider.value)}
        <option value={provider.value}>{provider.label}</option>
      {/each}
    </select>
    {#if chat.provider !== 'fm'}
      <input
        class="w-44 min-w-0 rounded border border-zinc-600 bg-zinc-800 px-1 py-0.5 disabled:opacity-50"
        list="chat-models"
        spellcheck="false"
        autocomplete="off"
        placeholder="CLI default model"
        aria-label="Model (changing it starts a new chat)"
        value={chat.models[chat.provider]}
        disabled={chat.starting}
        onchange={(e) => chat.setModel(e.currentTarget.value)}
      />
      <datalist id="chat-models">
        {#each MODEL_SUGGESTIONS[chat.provider] as model (model)}
          <option value={model}></option>
        {/each}
      </datalist>
      <label class="flex items-center gap-1 whitespace-nowrap text-zinc-400">
        <input
          type="checkbox"
          checked={chat.inherit}
          disabled={chat.starting}
          onchange={(e) => chat.setInherit(e.currentTarget.checked)}
        />
        Use my CLI settings
      </label>
    {/if}
    <span class="flex-1"></span>
    <span class="rounded px-1 text-[10px] font-bold text-zinc-900" style="background: var(--ai)">AI</span>
    <button type="button" class={buttonClass} aria-expanded={showContext} onclick={() => (showContext = !showContext)}>
      Clipboard{clipboard !== null ? ` (${[...clipboard].length})` : ''}
    </button>
    <button type="button" class={buttonClass} disabled={chat.starting} onclick={() => chat.restart()}>New chat</button>
  </header>

  {#if chat.provider !== 'fm' && chat.inherit}
    <p class="border-b border-zinc-800 bg-amber-950/60 px-3 py-1 text-xs text-amber-300">
      Your MCP servers, hooks and permission rules are active and run outside the sandbox.
    </p>
  {/if}

  {#if loadError}
    <p class="border-b border-zinc-800 bg-red-950/60 px-3 py-1 text-xs text-red-300">{loadError}</p>
  {/if}

  {#if showContext && clipboard !== null}
    <pre
      class="scrollbar-thin selectable max-h-48 overflow-auto border-b border-zinc-800 bg-zinc-950 px-3 py-2 font-mono text-xs whitespace-pre-wrap text-zinc-300">{clipboard}</pre>
  {/if}

  <ChatLog bind:this={log} {chat} {assistant} onAddToHistory={addToHistory} onCopy={copy} onOpenLink={(url) => api.openUrl(url).catch((e) => flash(errorText(e)))} />

  <form
    class="flex flex-col gap-1 border-t border-zinc-800 px-3 py-2"
    onsubmit={(e) => {
      e.preventDefault();
      submit();
    }}
  >
    <textarea
      bind:this={input}
      aria-label="Message to the AI"
      class="resize-none rounded border border-zinc-600 bg-zinc-800 px-2 py-1 outline-none focus:border-sky-500"
      rows="3"
      placeholder="Ask about this clipboard item (⌘↵ to send)"
      bind:value={draft}
      onkeydown={keydown}
      oncompositionstart={() => (composing = true)}
      oncompositionend={() => (composing = false)}
    ></textarea>
    <div class="flex items-center gap-2 text-xs">
      <span class="min-w-0 flex-1 truncate {notice ? 'text-emerald-400' : 'text-zinc-500'}" role="status">
        {notice ?? status}
      </span>
      <button type="button" class={buttonClass} disabled={!chat.busy} onclick={() => chat.interrupt()}>Stop</button>
      <button
        type="submit"
        class="cursor-pointer rounded bg-sky-600 px-3 py-0.5 text-white hover:bg-sky-500 disabled:opacity-50"
        disabled={!chat.ready || chat.busy || clipboard === null || switching}
      >
        Send
      </button>
    </div>
  </form>
</div>
