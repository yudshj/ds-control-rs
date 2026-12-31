import type { Action, Binding, GestureKind, HapticCue, InputId, MouseButton } from './api'
import { keyLabel, modifierSymbol } from './keys'
import type { T } from './i18n'

type Pair = readonly [zh: string, en: string]

export const INPUT_NAMES: Record<InputId, Pair> = {
  cross: ['叉键', 'Cross'],
  circle: ['圈键', 'Circle'],
  square: ['方键', 'Square'],
  triangle: ['三角键', 'Triangle'],
  dpad_up: ['方向键上', 'D-pad up'],
  dpad_down: ['方向键下', 'D-pad down'],
  dpad_left: ['方向键左', 'D-pad left'],
  dpad_right: ['方向键右', 'D-pad right'],
  l1: ['L1', 'L1'],
  r1: ['R1', 'R1'],
  l2: ['L2 扳机', 'L2 trigger'],
  r2: ['R2 扳机', 'R2 trigger'],
  l3: ['按下左摇杆', 'Left stick press'],
  r3: ['按下右摇杆', 'Right stick press'],
  create: ['创建键', 'Create'],
  options: ['选项键', 'Options'],
  ps: ['PS 键', 'PS button'],
  mute: ['静音键', 'Mute'],
  touchpad: ['触控板', 'Touchpad'],
  touchpad_left: ['触控板左区', 'Touchpad left'],
  touchpad_right: ['触控板右区', 'Touchpad right'],
  fn_left: ['左 Fn', 'Left Fn'],
  fn_right: ['右 Fn', 'Right Fn'],
  paddle_left: ['左背键', 'Left paddle'],
  paddle_right: ['右背键', 'Right paddle'],
}

export const INPUT_GROUPS: { title: Pair; ids: InputId[] }[] = [
  { title: ['肩键与扳机', 'Shoulders'], ids: ['l2', 'l1', 'r1', 'r2'] },
  { title: ['动作键', 'Face buttons'], ids: ['cross', 'circle', 'square', 'triangle'] },
  { title: ['方向键', 'D-pad'], ids: ['dpad_up', 'dpad_down', 'dpad_left', 'dpad_right'] },
  { title: ['摇杆', 'Sticks'], ids: ['l3', 'r3'] },
  { title: ['系统键', 'System'], ids: ['create', 'options', 'ps', 'mute'] },
  { title: ['触控板', 'Touchpad'], ids: ['touchpad', 'touchpad_left', 'touchpad_right'] },
  { title: ['DualSense Edge', 'DualSense Edge'], ids: ['fn_left', 'fn_right', 'paddle_left', 'paddle_right'] },
]

export const ALL_INPUTS = INPUT_GROUPS.flatMap((g) => g.ids)

export const GESTURES: { value: GestureKind; label: Pair }[] = [
  { value: 'tap', label: ['点按', 'Tap'] },
  { value: 'hold', label: ['按住', 'Hold'] },
  { value: 'double_tap', label: ['双击', 'Double tap'] },
  { value: 'chord', label: ['组合', 'Chord'] },
]

export const CUES: { value: HapticCue; label: Pair }[] = [
  { value: 'tap_confirm', label: ['轻点确认', 'Tap confirm'] },
  { value: 'scroll_tick', label: ['滚轮刻度', 'Scroll tick'] },
  { value: 'mic_open', label: ['开麦提示', 'Mic open'] },
  { value: 'mic_close', label: ['关麦提示', 'Mic close'] },
  { value: 'profile_switch', label: ['切换配置', 'Profile switch'] },
  { value: 'wall_click', label: ['过墙咔嗒', 'Wall click'] },
  { value: 'test_pulse', label: ['测试脉冲', 'Test pulse'] },
]

/** `short` is for the segmented control, where all five must fit on one line. */
export const MOUSE_BUTTONS: { value: MouseButton; label: Pair; short: Pair }[] = [
  { value: 'left', label: ['左键', 'Left'], short: ['左键', 'Left'] },
  { value: 'right', label: ['右键', 'Right'], short: ['右键', 'Right'] },
  { value: 'middle', label: ['中键', 'Middle'], short: ['中键', 'Middle'] },
  { value: 'back', label: ['后退 (M4)', 'Back (M4)'], short: ['后退', 'Back'] },
  { value: 'forward', label: ['前进 (M5)', 'Forward (M5)'], short: ['前进', 'Fwd'] },
]

export const MEDIA_KEYS: { value: Extract<Action, { kind: 'media' }>['key']; label: Pair }[] = [
  { value: 'play_pause', label: ['播放 / 暂停', 'Play / pause'] },
  { value: 'next', label: ['下一首', 'Next track'] },
  { value: 'prev', label: ['上一首', 'Previous track'] },
  { value: 'volume_up', label: ['音量加', 'Volume up'] },
  { value: 'volume_down', label: ['音量减', 'Volume down'] },
  { value: 'mute', label: ['静音', 'Mute sound'] },
]

const pick = <V extends string>(list: { value: V; label: Pair }[], value: V, t: T) => {
  const found = list.find((x) => x.value === value)
  return found ? t(...found.label) : value
}

export const inputName = (id: InputId, t: T) => t(...INPUT_NAMES[id])
/** For use after a verb: “hold L3” rather than “hold left stick press”. */
export const inputShortName = (id: InputId, t: T) =>
  id === 'l2' || id === 'r2' || id === 'l3' || id === 'r3' ? id.toUpperCase() : inputName(id, t)
export const mouseButtonName = (button: MouseButton, t: T) => pick(MOUSE_BUTTONS, button, t)
export const gestureName = (g: GestureKind, t: T) => pick(GESTURES, g, t)

/** Everything in an action that is not a key combination. */
export function actionText(action: Action, t: T): string {
  switch (action.kind) {
    case 'key_tap':
      return t('按下', 'Press')
    case 'key_hold':
      return t('按住', 'Hold')
    case 'mouse_click':
      return `${t('点击鼠标', 'Click mouse')} · ${mouseButtonName(action.button, t)}`
    case 'mouse_hold':
      return `${t('按住鼠标', 'Hold mouse')} · ${mouseButtonName(action.button, t)}`
    case 'media':
      return pick(MEDIA_KEYS, action.key, t)
    case 'toggle_desktop':
      return t('切换桌面控制', 'Toggle desktop control')
    case 'toggle_mic':
      return t('切换麦克风', 'Toggle microphone')
    case 'app_switcher':
      return t('切换应用 (⌘+Tab)', 'App switcher (⌘+Tab)')
    case 'none':
      return t('不执行操作', 'Do nothing')
  }
}

export function actionSummary(action: Action, t: T): string {
  if (action.kind !== 'key_tap' && action.kind !== 'key_hold') return actionText(action, t)
  const keys = [...action.modifiers.map(modifierSymbol), keyLabel(action.key)].join(' ')
  return `${actionText(action, t)} ${keys}`
}

/** Two bindings with the same signature would both fire. Chords are ordered: L1 + □ is not □ + L1. */
export const bindingSignature = (b: Binding) =>
  b.gesture === 'chord' ? `chord:${b.input}+${b.chord_with}` : `${b.gesture}:${b.input}`

/** Second input offered when a chord doesn't have one yet. */
export const defaultPartner = (input: InputId): InputId => (input === 'r1' ? 'l1' : 'r1')

export const isTrigger = (id: InputId): id is 'l2' | 'r2' => id === 'l2' || id === 'r2'

export function newId(): string {
  return `b-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`
}
