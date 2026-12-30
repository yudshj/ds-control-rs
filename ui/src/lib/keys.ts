/** Key names shared with the Rust side; see the contract in `api.ts`. */

export const MODIFIERS = [
  { id: 'ctrl', symbol: '⌃', name: 'Control' },
  { id: 'alt', symbol: '⌥', name: 'Option' },
  { id: 'shift', symbol: '⇧', name: 'Shift' },
  { id: 'cmd', symbol: '⌘', name: 'Command' },
  { id: 'fn', symbol: 'fn', name: 'Fn' },
] as const

export const modifierSymbol = (id: string) => MODIFIERS.find((m) => m.id === id)?.symbol ?? id

/** Modifiers bound as keys of their own. `Fn` is listed with the common keys. */
export const MODIFIER_KEYS = [
  { key: 'Cmd', symbol: '⌘', name: 'Command' },
  { key: 'Shift', symbol: '⇧', name: 'Shift' },
  { key: 'Alt', symbol: '⌥', name: 'Option' },
  { key: 'Ctrl', symbol: '⌃', name: 'Control' },
] as const
export const isModifierKey = (key: string) => MODIFIER_KEYS.some((m) => m.key === key)

/** A key can't also be its own modifier: ⌘ + Command is just Command. */
export const withoutSelf = (key: string, modifiers: string[]) => modifiers.filter((m) => m !== key.toLowerCase())

const LABELS: Record<string, string> = {
  ...Object.fromEntries(MODIFIER_KEYS.map((m) => [m.key, `${m.name} ${m.symbol}`])),
  Fn: 'fn',
  Return: 'Return ↩',
  Escape: 'Esc',
  Backspace: 'Delete ⌫',
  Delete: 'Fwd Del ⌦',
  Tab: 'Tab ⇥',
  ArrowUp: '↑',
  ArrowDown: '↓',
  ArrowLeft: '←',
  ArrowRight: '→',
  PageUp: 'Page Up',
  PageDown: 'Page Down',
  Grave: '`',
  Minus: '-',
  Equal: '=',
  LeftBracket: '[',
  RightBracket: ']',
  Backslash: '\\',
  Semicolon: ';',
  Quote: "'",
  Comma: ',',
  Period: '.',
  Slash: '/',
}
export const keyLabel = (key: string) => LABELS[key] ?? key

export const KEY_GROUPS: { title: readonly [string, string]; keys: string[] }[] = [
  {
    title: ['常用键', 'Common'],
    keys: ['Fn', 'Return', 'Escape', 'Space', 'Tab', 'Backspace', 'Delete', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End', 'PageUp', 'PageDown'],
  },
  { title: ['单独修饰键', 'Modifier on its own'], keys: MODIFIER_KEYS.map((m) => m.key) },
  { title: ['功能键', 'Function keys'], keys: Array.from({ length: 12 }, (_, i) => `F${i + 1}`) },
  { title: ['字母', 'Letters'], keys: Array.from('ABCDEFGHIJKLMNOPQRSTUVWXYZ') },
  { title: ['数字', 'Digits'], keys: Array.from('0123456789') },
  {
    title: ['符号', 'Punctuation'],
    keys: ['Grave', 'Minus', 'Equal', 'LeftBracket', 'RightBracket', 'Backslash', 'Semicolon', 'Quote', 'Comma', 'Period', 'Slash'],
  },
]
const KNOWN = new Set(KEY_GROUPS.flatMap((g) => g.keys))

const MODIFIER_CODES = /^(Shift|Control|Alt|Meta)(Left|Right)$|^Fn$|^CapsLock$/

export type Captured = { type: 'key'; key: string; modifiers: string[] } | { type: 'modifier' } | { type: 'unsupported' }

/** Uses the physical key, so ⌥ combinations and input methods don't change the result. */
export function captureKey(e: KeyboardEvent): Captured {
  const { code } = e
  if (MODIFIER_CODES.test(code)) return { type: 'modifier' }
  let key = code
  if (/^Key[A-Z]$/.test(code)) key = code.slice(3)
  else if (/^(Digit|Numpad)[0-9]$/.test(code)) key = code.slice(-1)
  else if (code === 'Backquote') key = 'Grave'
  else if (/^Bracket(Left|Right)$/.test(code)) key = `${code.slice(7)}Bracket`
  else if (code === 'Enter' || code === 'NumpadEnter') key = 'Return'
  if (!KNOWN.has(key)) return { type: 'unsupported' }
  const modifiers: string[] = []
  if (e.ctrlKey) modifiers.push('ctrl')
  if (e.altKey) modifiers.push('alt')
  if (e.shiftKey) modifiers.push('shift')
  if (e.metaKey) modifiers.push('cmd')
  return { type: 'key', key, modifiers }
}
