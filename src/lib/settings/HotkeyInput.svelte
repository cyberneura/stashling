<script lang="ts">
  import { formatHotkey } from '../api';
  import { isWindows } from '../platform';

  interface Props {
    value: string;
    onchange: (value: string) => void;
  }
  let { value, onchange }: Props = $props();

  type Modifier = 'Control' | 'Alt' | 'Shift' | 'Command';
  // `CommandOrControl` is Control on Windows, where `Command` is the Windows key.
  const MODIFIERS: { name: Modifier; symbol: string; aliases: string[] }[] = isWindows
    ? [
        { name: 'Control', symbol: 'Ctrl', aliases: ['control', 'ctrl', 'commandorcontrol', 'cmdorctrl'] },
        { name: 'Alt', symbol: 'Alt', aliases: ['alt', 'option'] },
        { name: 'Shift', symbol: 'Shift', aliases: ['shift'] },
        { name: 'Command', symbol: 'Win', aliases: ['command', 'cmd', 'super', 'meta'] },
      ]
    : [
        { name: 'Control', symbol: '⌃', aliases: ['control', 'ctrl'] },
        { name: 'Alt', symbol: '⌥', aliases: ['alt', 'option'] },
        { name: 'Shift', symbol: '⇧', aliases: ['shift'] },
        { name: 'Command', symbol: '⌘', aliases: ['command', 'cmd', 'super', 'meta', 'commandorcontrol', 'cmdorctrl'] },
      ];

  const parsed = $derived.by(() => {
    const parts = value.split('+').map((p) => p.trim()).filter(Boolean);
    const mods = new Set<Modifier>();
    let key = '';
    for (const p of parts) {
      const m = MODIFIERS.find((x) => x.aliases.includes(p.toLowerCase()));
      if (m) mods.add(m.name);
      else key = p;
    }
    return { mods, key };
  });

  let listening = $state(false);

  function emit(mods: Set<Modifier>, key: string) {
    onchange([...MODIFIERS.filter((m) => mods.has(m.name)).map((m) => m.name), key].filter(Boolean).join('+'));
  }

  function toggle(name: Modifier) {
    const mods = new Set(parsed.mods);
    if (mods.has(name)) mods.delete(name);
    else mods.add(name);
    emit(mods, parsed.key);
  }

  const NAMED: Record<string, string> = {
    Space: 'Space', Enter: 'Enter', Tab: 'Tab', Backspace: 'Backspace', Delete: 'Delete', Escape: 'Escape',
    ArrowUp: 'Up', ArrowDown: 'Down', ArrowLeft: 'Left', ArrowRight: 'Right', Home: 'Home', End: 'End',
    PageUp: 'PageUp', PageDown: 'PageDown', Comma: ',', Period: '.', Slash: '/', Semicolon: ';', Quote: "'",
    BracketLeft: '[', BracketRight: ']', Backslash: '\\', Minus: '-', Equal: '=', Backquote: '`',
  };

  /** The key name the global shortcut parser accepts, from the physical key (layout independent). */
  function keyName(code: string): string | null {
    if (/^Key[A-Z]$/.test(code)) return code.slice(3);
    if (/^Digit[0-9]$/.test(code)) return code.slice(5);
    // F21-F24 parse, but global-hotkey cannot register them on macOS.
    if (/^F([1-9]|1[0-9]|20)$/.test(code)) return code;
    return NAMED[code] ?? null;
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Tab' && !e.metaKey && !e.ctrlKey && !e.altKey) return;
    e.preventDefault();
    e.stopPropagation();
    const key = keyName(e.code);
    if (!key) return;
    const held = new Set<Modifier>();
    if (e.ctrlKey) held.add('Control');
    if (e.altKey) held.add('Alt');
    if (e.shiftKey) held.add('Shift');
    if (e.metaKey) held.add('Command');
    // A bare key keeps the modifiers chosen with the buttons, so a combination another app
    // already takes (and this window never sees) can still be entered in two steps.
    emit(held.size > 0 ? held : parsed.mods, key);
  }
</script>

<div class="flex items-center gap-1">
  {#each MODIFIERS as m (m.name)}
    <button
      type="button"
      class="h-7 min-w-7 cursor-pointer rounded-md border px-1 text-sm {parsed.mods.has(m.name)
        ? 'border-sky-500 bg-sky-600/40 text-white'
        : 'border-zinc-700 bg-zinc-800 text-zinc-500 hover:text-zinc-300'}"
      aria-pressed={parsed.mods.has(m.name)}
      aria-label={m.name}
      onclick={() => toggle(m.name)}>{m.symbol}</button
    >
  {/each}
  <button
    type="button"
    class="ml-1 h-7 min-w-24 cursor-pointer rounded-md border border-zinc-700 bg-zinc-800 px-2 text-left font-mono text-xs outline-none focus:border-sky-500"
    onfocus={() => (listening = true)}
    onblur={() => (listening = false)}
    onkeydown={onKeydown}
  >
    {#if listening}<span class="text-sky-300">Press a key…</span>{:else}{parsed.key ? parsed.key.toUpperCase() : '—'}{/if}
  </button>
  <span class="ml-2 text-xs text-zinc-500">{formatHotkey(value)}</span>
</div>
