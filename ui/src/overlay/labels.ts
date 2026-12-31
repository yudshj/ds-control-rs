import type { Action } from '../lib/api'
import type { T } from '../lib/i18n'
import { actionText } from '../lib/inputs'
import { keyLabel, MODIFIERS, modifierSymbol } from '../lib/keys'

type Pair = readonly [zh: string, en: string]

/** Shortcuts that mean the same thing in practically every Mac app. Others show their keys. */
const COMMANDS: Record<string, Pair> = {
  'cmd+C': ['复制', 'Copy'],
  'cmd+V': ['粘贴', 'Paste'],
  'cmd+X': ['剪切', 'Cut'],
  'cmd+A': ['全选', 'Select All'],
  'cmd+Z': ['撤销', 'Undo'],
  'shift+cmd+Z': ['重做', 'Redo'],
  'cmd+S': ['保存', 'Save'],
  'cmd+F': ['查找', 'Find'],
  'cmd+W': ['关闭', 'Close'],
  'cmd+N': ['新建', 'New'],
  'cmd+Q': ['退出', 'Quit'],
  Return: ['回车', 'Return'],
  Escape: ['取消', 'Escape'],
  Space: ['空格', 'Space'],
  Backspace: ['删除', 'Delete'],
}

const KEY_SYMBOLS: Record<string, string> = {
  Return: '↩', Escape: 'esc', Space: '␣', Tab: '⇥', Backspace: '⌫', Delete: '⌦', PageUp: '⇞', PageDown: '⇟',
  Cmd: '⌘', Shift: '⇧', Alt: '⌥', Ctrl: '⌃',
}

export interface HudLabel {
  title: string
  /** Second line; absent when the title already says it all. */
  detail?: string
}

function normalizeModifier(raw: string): string {
  switch (raw.trim().toLowerCase()) {
    case 'cmd': case 'command': case 'meta': case 'super': case 'primary': case '⌘': return 'cmd'
    case 'shift': case '⇧': return 'shift'
    case 'alt': case 'option': case 'opt': case '⌥': return 'alt'
    case 'ctrl': case 'control': case '⌃': return 'ctrl'
    case 'fn': return 'fn'
    default: return raw.trim().toLowerCase()
  }
}

export function hudLabel(action: Action, t: T): HudLabel {
  switch (action.kind) {
    case 'key_tap':
    case 'key_hold': {
      const normalized = new Set(action.modifiers.map(normalizeModifier))
      const modifiers = MODIFIERS.map((m) => m.id).filter((id) => normalized.has(id))
      const keys = [...modifiers.map(modifierSymbol), KEY_SYMBOLS[action.key] ?? keyLabel(action.key)].join('')
      const command = action.kind === 'key_tap' ? COMMANDS[[...modifiers, action.key].join('+')] : undefined
      if (command) return { title: t(...command), detail: keys }
      return action.kind === 'key_hold' ? { title: keys, detail: t('按住', 'Hold') } : { title: keys }
    }
    case 'mouse_click':
    case 'mouse_hold': {
      const names: Record<typeof action.button, readonly [Pair, string]> = {
        left: [['左键', 'Left Click'], ''],
        right: [['右键', 'Right Click'], ''],
        middle: [['中键', 'Middle Click'], ''],
        back: [['后退', 'Back'], 'M4'],
        forward: [['前进', 'Forward'], 'M5'],
      }
      const [name, code] = names[action.button]
      return { title: t(...name), detail: action.kind === 'mouse_hold' ? t('按住', 'Hold') : code || undefined }
    }
    case 'toggle_desktop':
      return { title: t('暂停控制', 'Pause') }
    case 'toggle_mic':
      return { title: t('麦克风', 'Mic') }
    case 'app_switcher':
      return { title: t('切换应用', 'App Switcher') }
    default:
      return { title: actionText(action, t) }
  }
}
