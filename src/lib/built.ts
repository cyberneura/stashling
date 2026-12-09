const pad = (n: number) => String(n).padStart(2, '0');

/** The About pane's second line, e.g. `(2026-12-03 10:20 JST)`, from local date parts. */
export function formatBuilt(date: Date, zone: string): string {
  const day = `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
  return `(${day} ${pad(date.getHours())}:${pad(date.getMinutes())} ${zone})`;
}

/** `zone` comes from the system tz data in Rust; `Intl` is only a fallback (it gives `GMT+9` in English). */
export function builtLine(builtAt: number, zone: string | null): string {
  const date = new Date(builtAt * 1000);
  const fallback =
    new Intl.DateTimeFormat(undefined, { timeZoneName: 'short' }).formatToParts(date).find((p) => p.type === 'timeZoneName')
      ?.value ?? '';
  return formatBuilt(date, zone ?? fallback);
}
