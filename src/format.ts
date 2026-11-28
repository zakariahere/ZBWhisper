// Small display helpers shared by the pages.

const KEY_LABELS: Record<string, string> = {
  Ctrl: 'Ctrl',
  Control: 'Ctrl',
  Alt: 'Alt',
  Shift: 'Shift',
  Super: 'Win',
  Space: 'Space',
  Backquote: '`',
  Minus: '-',
  Equal: '=',
  Enter: 'Enter',
}

/** `Ctrl+Alt+KeyD` → `['Ctrl', 'Alt', 'D']`. */
export function hotkeyParts(hotkey: string): string[] {
  return hotkey
    .split('+')
    .filter(Boolean)
    .map((part) => KEY_LABELS[part] ?? part.replace(/^Key/, '').replace(/^Digit/, ''))
}

export function bytes(n: number): string {
  if (n >= 1e9) return `${(n / 1e9).toFixed(1)} GB`
  return `${Math.round(n / 1e6)} MB`
}

export function clock(totalSeconds: number): string {
  const s = Math.max(0, Math.floor(totalSeconds))
  const h = Math.floor(s / 3600)
  const m = Math.floor((s % 3600) / 60)
  const pad = (v: number) => String(v).padStart(2, '0')
  return h > 0 ? `${h}:${pad(m)}:${pad(s % 60)}` : `${m}:${pad(s % 60)}`
}

export function duration(totalSeconds: number): string {
  const s = Math.round(totalSeconds)
  if (s < 60) return `${s} s`
  const m = Math.round(s / 60)
  if (m < 60) return `${m} min`
  return `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, '0')}`
}

const dayFormat = new Intl.DateTimeFormat(undefined, { day: 'numeric', month: 'short' })
const timeFormat = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit' })

/** `14:05` today, `26 Nov · 14:05` otherwise. */
export function when(iso: string): string {
  const date = new Date(iso)
  if (Number.isNaN(date.getTime())) return ''
  const today = new Date().toDateString() === date.toDateString()
  return today ? timeFormat.format(date) : `${dayFormat.format(date)} · ${timeFormat.format(date)}`
}

export function count(n: number): string {
  return new Intl.NumberFormat().format(n)
}
