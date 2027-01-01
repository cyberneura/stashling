<script lang="ts" module>
  export type PickerEntry = {
    id: string;
    label: string;
    /** Shown dimmed after the label; not searched. */
    detail?: string;
    section?: string;
    icon?: string;
    /** Shown with a check mark: the current choice of its section. */
    checked?: boolean;
    /** Picking it sends something to an AI provider: shown with the gold AI mark. */
    ai?: boolean;
  };
</script>

<script lang="ts">
  /**
   * A list to pick from with the keyboard: type to narrow, ↑↓, ↵. Mounted while open; it takes
   * every key meanwhile, so the panel's own handler must return early while one is shown.
   */
  import { onMount, tick } from 'svelte';

  type Props = {
    label: string;
    entries: PickerEntry[];
    /** Where it opens, as classes of the positioned box. */
    position: string;
    /** Shown when there is nothing to pick from. */
    none?: string;
    onpick: (entry: PickerEntry) => void;
    onclose: () => void;
  };
  let { label, entries, position, none = 'No matches', onpick, onclose }: Props = $props();

  let text = $state('');
  let at = $state(0);
  let inputEl: HTMLInputElement | undefined = $state();
  let listEl: HTMLDivElement | undefined = $state();

  const shown = $derived.by(() => {
    const terms = text.toLowerCase().split(/\s+/).filter(Boolean);
    return entries.filter((e) => {
      const name = `${e.section ?? ''} ${e.label}`.toLowerCase();
      return terms.every((t) => name.includes(t));
    });
  });
  /** The entries can change while open (they are read again), so the index is clamped here. */
  const active = $derived(Math.min(at, shown.length - 1));

  onMount(() => inputEl?.focus());

  function move(by: number) {
    if (shown.length === 0) return;
    at = (active + by + shown.length) % shown.length;
    tick().then(() => listEl?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' }));
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.isComposing) return;
    if (e.key === 'Escape') onclose();
    else if (e.key === 'ArrowDown') move(1);
    else if (e.key === 'ArrowUp') move(-1);
    else if (e.key === 'Tab') move(e.shiftKey ? -1 : 1);
    else if (e.key === 'Enter') {
      // A held ↵ must not pick the entry that the same key press opened.
      if (!e.repeat && shown[active]) onpick(shown[active]);
    } else return;
    e.preventDefault();
  }
</script>

<svelte:window onkeydown={onKeydown} />

<!-- Takes the click outside, so it does not reach the list, where it would paste. -->
<div class="absolute inset-0 z-40" onclick={onclose} role="presentation"></div>
<!-- mousedown would take the focus from the input -->
<div
  class="absolute z-50 flex w-64 flex-col overflow-hidden rounded-lg border border-zinc-600 bg-zinc-800 text-sm shadow-xl {position}"
  onmousedown={(e) => e.target !== inputEl && e.preventDefault()}
  role="dialog"
  tabindex="-1"
  aria-label={label}
>
  <input
    bind:this={inputEl}
    bind:value={text}
    oninput={() => (at = 0)}
    class="border-b border-zinc-700 bg-transparent px-3 py-2 text-sm outline-none"
    placeholder={label}
    aria-label={label}
    role="combobox"
    aria-expanded="true"
    aria-controls="picker-list"
    aria-activedescendant={shown[active] ? `picker-${active}` : undefined}
    spellcheck="false"
    autocomplete="off"
  />
  <div bind:this={listEl} id="picker-list" class="scrollbar-thin max-h-72 overflow-y-auto py-1" role="listbox" aria-label={label}>
    {#each shown as entry, i (entry.id)}
      {#if entry.section && entry.section !== shown[i - 1]?.section}
        <div class="px-3 pt-1.5 pb-0.5 text-[10px] text-zinc-500">{entry.section}</div>
      {/if}
      <button
        class="flex w-full cursor-pointer items-center gap-2 px-3 py-1.5 text-left {i === active ? 'bg-sky-700' : ''}"
        id="picker-{i}"
        role="option"
        aria-selected={i === active}
        tabindex="-1"
        onpointermove={() => (at = i)}
        onclick={() => onpick(entry)}
      >
        {#if entry.icon}<i class="bi {entry.icon} text-zinc-300"></i>{/if}
        <span class="min-w-0 flex-1 truncate">{entry.label}{#if entry.detail}{" "}<span class="ml-2 text-[10px] text-zinc-400">{entry.detail}</span>{/if}</span>
        {#if entry.ai}<span class="ai-inline">AI</span>{/if}
        {#if entry.checked}<i class="bi bi-check-lg" role="img" aria-label="Selected"></i>{/if}
      </button>
    {:else}
      <div class="px-3 py-1.5 text-xs text-zinc-400">{none}</div>
    {/each}
  </div>
</div>
