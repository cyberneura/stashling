<script lang="ts" module>
  import { configureMarkdown } from '$ai-chat/markdown.ts';

  const ADD_CLASS = 'add-history';
  // The label is drawn in CSS so it never ends up in selected/copied text.
  configureMarkdown({
    codeBlockExtraHtml: `<button type="button" class="${ADD_CLASS}" title="Add to clipboard history" aria-label="Add to clipboard history"></button>`
  });
</script>

<script lang="ts">
  import { handleCopyClick } from '$ai-chat/copy.ts';
  import { isExternalLink, LINK_ATTRIBUTE, renderMarkdown } from '$ai-chat/markdown.ts';
  import { shouldFollowBottom, type ScrollMetrics } from '$ai-chat/scroll.ts';
  import type { Chat } from './chat.svelte';
  import ChatQuestion from './ChatQuestion.svelte';

  let {
    chat,
    assistant,
    onAddToHistory,
    onCopy,
    onOpenLink
  }: {
    chat: Chat;
    assistant: string;
    onAddToHistory: (text: string) => void;
    onCopy: (text: string) => void;
    onOpenLink: (url: string) => void;
  } = $props();

  let log = $state<HTMLElement>();
  // Follow new output unless the user scrolled up (scroll.ts).
  let following = true;
  let last: ScrollMetrics = { scrollTop: 0, scrollHeight: 0, clientHeight: 0 };

  function metrics(): ScrollMetrics {
    return { scrollTop: log?.scrollTop ?? 0, scrollHeight: log?.scrollHeight ?? 0, clientHeight: log?.clientHeight ?? 0 };
  }

  function scrolled() {
    const now = metrics();
    following = shouldFollowBottom(following, last, now);
    last = now;
  }

  export function follow() {
    following = true;
  }

  $effect(() => {
    void chat.revision;
    if (!log || !following) return;
    log.scrollTop = log.scrollHeight;
    last = metrics();
  });

  /** Code block text without the trailing newline the Markdown renderer adds. */
  function blockText(button: Element): string | null {
    const pre = button.closest('.code-block')?.querySelector(':scope > pre');
    return pre ? (pre.textContent ?? '').replace(/\r\n?/g, '\n').replace(/\n$/, '') : null;
  }

  function clicked(event: MouseEvent) {
    if (handleCopyClick(event)) return;
    const add = (event.target as Element | null)?.closest?.(`button.${ADD_CLASS}`);
    if (add) {
      event.preventDefault();
      const text = blockText(add);
      if (text !== null) onAddToHistory(text);
      return;
    }
    const href = (event.target as Element).closest(`[${LINK_ATTRIBUTE}]`)?.getAttribute(LINK_ATTRIBUTE);
    if (href && isExternalLink(href)) {
      event.preventDefault();
      onOpenLink(href);
    }
  }

  const actionClass =
    'cursor-pointer rounded border border-zinc-600 bg-zinc-800 px-1.5 text-xs text-zinc-300 hover:bg-zinc-700';
</script>

<!-- One click handler serves the buttons and links inside rendered Markdown; they stay keyboard-operable themselves. -->
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div
  bind:this={log}
  class="scrollbar-thin selectable flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-4 py-3 text-sm"
  aria-label="Conversation with the AI"
  onscroll={scrolled}
  onclick={clicked}
>
  {#each chat.items as item, index (index)}
    {#if item.kind === 'user'}
      <article class="flex flex-col gap-0.5">
        <span class="text-xs text-zinc-500">You</span>
        <p class="rounded bg-sky-950 px-2 py-1 whitespace-pre-wrap">{item.text}</p>
      </article>
    {:else if item.kind === 'text'}
      <article class="flex flex-col gap-0.5">
        <span class="text-xs text-zinc-500">{assistant}</span>
        <div class="chat-markdown">{@html renderMarkdown(item.text)}</div>
        {#if !item.streaming && item.text}
          <div class="flex gap-1">
            <button type="button" class={actionClass} onclick={() => onCopy(item.text)}>Copy</button>
            <button type="button" class={actionClass} onclick={() => onAddToHistory(item.text)}>Add to history</button>
          </div>
        {/if}
      </article>
    {:else if item.kind === 'thinking'}
      {#if chat.thinking(item)}
        <p class="chat-thinking text-zinc-400" role="status">Thinking…</p>
      {/if}
    {:else if item.kind === 'tool_use'}
      <details class="rounded border border-zinc-700 px-2 py-1 text-xs">
        <summary class={item.isError ? 'text-red-400' : 'text-zinc-300'}>
          {item.name}{item.isError ? ' · failed' : item.result === null ? ' · running' : ''}
        </summary>
        <pre class="overflow-x-auto whitespace-pre-wrap">{JSON.stringify(item.input, null, 2)}
{item.result ?? ''}</pre>
      </details>
    {:else if item.kind === 'permission'}
      <article class="flex flex-col gap-1 rounded border border-amber-600 p-2">
        <strong>Permission: {item.toolName}</strong>
        {#if item.description}<p class="whitespace-pre-wrap">{item.description}</p>{/if}
        <pre class="overflow-x-auto text-xs whitespace-pre-wrap">{JSON.stringify(item.input, null, 2)}</pre>
        {#if item.decision}
          <p class="text-zinc-400">{item.decision === 'allow' ? 'Allowed' : 'Denied'}</p>
        {:else}
          <div class="flex gap-2">
            <button
              type="button"
              class="cursor-pointer rounded bg-sky-600 px-3 py-0.5 text-white hover:bg-sky-500"
              onclick={() => chat.respondPermission(item, 'allow')}>Allow</button
            >
            <button
              type="button"
              class="cursor-pointer rounded border border-zinc-600 bg-zinc-800 px-3 py-0.5 hover:bg-zinc-700"
              onclick={() => chat.respondPermission(item, 'deny')}>Deny</button
            >
          </div>
        {/if}
      </article>
    {:else if item.kind === 'question'}
      <ChatQuestion {item} onAnswer={(answers) => chat.answerQuestion(item, answers)} />
    {:else if item.kind === 'result'}
      <small class="text-zinc-500">{item.summary}</small>
    {:else}
      <p class="text-xs whitespace-pre-wrap {item.level === 'error' ? 'text-red-400' : 'text-zinc-500'}">
        {item.text}
      </p>
    {/if}
  {:else}
    <p class="text-zinc-500">
      Ask the AI about this clipboard item. Code blocks in answers can be copied or added to the clipboard history.
    </p>
  {/each}
</div>

<style>
  .chat-thinking {
    animation: chat-pulse 1.4s ease-in-out infinite;
  }

  @keyframes chat-pulse {
    50% {
      opacity: 0.4;
    }
  }

  /* Rendered Markdown is inserted as an HTML string, so scoped selectors do not reach it. */
  .chat-markdown {
    overflow-wrap: anywhere;
  }

  .chat-markdown :global(:is(p, ul, ol, blockquote, table, .details, .code-block)) {
    margin: 0.4em 0;
  }

  .chat-markdown :global(:is(ul, ol)) {
    padding-left: 1.4em;
  }

  .chat-markdown :global(ul) {
    list-style: disc;
  }

  .chat-markdown :global(ol) {
    list-style: decimal;
  }

  .chat-markdown :global(:is(h1, h2, h3, h4, h5, h6)) {
    margin: 0.6em 0 0.3em;
    font-weight: 700;
  }

  .chat-markdown :global(a) {
    color: #7dd3fc;
    text-decoration: underline;
    cursor: pointer;
  }

  .chat-markdown :global(blockquote) {
    border-left: 3px solid #52525b;
    padding-left: 0.6em;
    color: #a1a1aa;
  }

  .chat-markdown :global(code) {
    border-radius: 3px;
    background: rgb(255 255 255 / 0.08);
    padding: 0 0.25em;
    font-family: ui-monospace, monospace;
    font-size: 0.92em;
  }

  .chat-markdown :global(pre) {
    overflow-x: auto;
    border-radius: 4px;
    background: rgb(255 255 255 / 0.08);
    padding: 0.5em 0.6em;
  }

  .chat-markdown :global(pre code) {
    background: none;
    padding: 0;
    white-space: pre-wrap;
  }

  .chat-markdown :global(:is(th, td)) {
    border: 1px solid #52525b;
    padding: 0.15em 0.5em;
  }

  .chat-markdown :global(.details) {
    border: 1px solid #52525b;
    border-radius: 4px;
    padding: 0.3em 0.6em;
  }

  .chat-markdown :global(.details > .summary) {
    font-weight: 700;
  }

  .chat-markdown :global(.code-block) {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 0.25em;
  }

  .chat-markdown :global(.code-block > pre) {
    flex: 0 0 100%;
    box-sizing: border-box;
    margin: 0;
  }

  .chat-markdown :global(.code-block > button) {
    cursor: pointer;
    border: 1px solid #52525b;
    border-radius: 4px;
    padding: 0 0.4em;
    color: #a1a1aa;
    font-size: 0.75rem;
    line-height: 1.5;
  }

  .chat-markdown :global(.code-block > button:hover) {
    background: rgb(255 255 255 / 0.08);
  }

  .chat-markdown :global(.copy-code::before) {
    content: 'Copy';
  }

  .chat-markdown :global(.copy-code.copied::before) {
    content: 'Copied';
  }

  .chat-markdown :global(.add-history::before) {
    content: 'Add to history';
  }
</style>
