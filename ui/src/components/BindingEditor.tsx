import { useCallback, useEffect, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { AudioLines, Check, Gamepad2, Play, Trash2 } from 'lucide-react'
import { api } from '../lib/api'
import type { Action, Binding, HapticCue, InputId } from '../lib/api'
import { DEFAULT_THRESHOLD } from '../lib/defaults'
import { useT } from '../lib/i18n'
import { ALL_INPUTS, CUES, GESTURES, INPUT_GROUPS, MEDIA_KEYS, MOUSE_BUTTONS, defaultPartner, inputName, inputShortName, isTrigger } from '../lib/inputs'
import { isModifierKey } from '../lib/keys'
import { attempt, live } from '../lib/store'
import { InputGlyph } from './InputGlyph'
import { KeyRecorder } from './KeyRecorder'
import { Button, IconButton, Keycap, Segmented, Select, Slider, Switch, cx } from './ui'

function Line({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[84px_minmax(0,1fr)] items-start gap-3">
      <div className="pt-[5px] text-sm text-ink-3">{label}</div>
      <div className="min-w-0">{children}</div>
    </div>
  )
}

type Category = 'key' | 'mouse' | 'media' | 'toggle_desktop' | 'toggle_mic' | 'app_switcher' | 'none'
const categoryOf = (a: Action): Category =>
  a.kind === 'key_tap' || a.kind === 'key_hold' ? 'key' : a.kind === 'mouse_click' || a.kind === 'mouse_hold' ? 'mouse' : a.kind

/** Keeps the action in step with the gesture: hold-to-talk needs a key that stays down. */
function matchGesture(action: Action, holds: boolean): Action {
  switch (action.kind) {
    case 'key_tap':
    case 'key_hold':
      return { ...action, kind: holds ? 'key_hold' : 'key_tap' }
    case 'mouse_click':
    case 'mouse_hold':
      return { ...action, kind: holds ? 'mouse_hold' : 'mouse_click' }
    default:
      return action
  }
}

/** A held gesture should hold its key too, or the action would fire once and stop. */
function defaultAction(category: Category, holds: boolean): Action {
  switch (category) {
    case 'key':
      return { kind: holds ? 'key_hold' : 'key_tap', key: 'Return', modifiers: [] }
    case 'mouse':
      return { kind: holds ? 'mouse_hold' : 'mouse_click', button: 'left' }
    case 'media':
      return { kind: 'media', key: 'play_pause' }
    default:
      return { kind: category }
  }
}

export function BindingEditor({ binding, onChange, onDelete, onDone }: {
  binding: Binding
  onChange: (b: Binding) => void
  onDelete: () => void
  onDone: () => void
}) {
  const t = useT()
  const { action } = binding
  const category = categoryOf(action)
  const patch = (p: Partial<Binding>) => onChange({ ...binding, ...p })

  const setInput = (input: InputId) =>
    patch({
      input,
      trigger_threshold: isTrigger(input) ? (input === binding.input ? binding.trigger_threshold : null) ?? DEFAULT_THRESHOLD[input] : null,
      chord_with: binding.chord_with === input ? defaultPartner(input) : binding.chord_with,
    })

  const setCategory = (next: Category) => {
    const chosen = defaultAction(next, binding.gesture === 'hold')
    // The switcher needs one input to hold ⌘ and another to step, so it is always a chord.
    if (next === 'app_switcher') patch({ action: chosen, gesture: 'chord', chord_with: binding.chord_with ?? defaultPartner(binding.input) })
    else patch({ action: chosen })
  }

  const latest = useRef({ binding, onChange })
  latest.current = { binding, onChange }
  const setKey = useCallback((key: string, modifiers: string[]) => {
    const { binding: b, onChange: send } = latest.current
    if (b.action.kind !== 'key_tap' && b.action.kind !== 'key_hold') return
    // A lone modifier does nothing unless it stays down, so hold it when the gesture can.
    const hold = isModifierKey(key) && (b.gesture === 'hold' || b.gesture === 'chord')
    send({ ...b, action: { kind: hold ? 'key_hold' : b.action.kind, key, modifiers } })
  }, [])

  return (
    <div className="flex flex-col gap-4 border-t border-white/[0.065] bg-[#0e1015]/85 px-4 py-4 shadow-[inset_0_2px_10px_rgb(0_0_0/0.32)]">
      <Line label={t('手柄输入', 'Input')}>
        <InputPicker value={binding.input} onChange={setInput} />
      </Line>

      <Line label={t('触发方式', 'Gesture')}>
        <div className="flex flex-wrap items-center gap-2">
          <Segmented
            label={t('触发方式', 'Gesture')}
            value={binding.gesture}
            options={GESTURES.filter((g) => action.kind !== 'app_switcher' || g.value === 'chord').map((g) => ({ value: g.value, label: t(...g.label) }))}
            onChange={(gesture) =>
              patch({
                gesture,
                action: (gesture === 'hold') === (binding.gesture === 'hold') ? action : matchGesture(action, gesture === 'hold'),
                chord_with: gesture === 'chord' ? (binding.chord_with ?? defaultPartner(binding.input)) : null,
              })
            }
          />
          {binding.gesture === 'chord' && (
            // Kept on one line, so the order always reads “held input, then pressed input”.
            <div className="flex items-center gap-2 whitespace-nowrap">
              <Keycap>{inputShortName(binding.input, t)}</Keycap>
              <span className="text-sm text-ink-3">{t('按住后点按', 'then press')}</span>
              <Select label={t('按住后点按的键', 'Input pressed second')} value={binding.chord_with ?? ''} onChange={(v) => patch({ chord_with: v as InputId })} className="w-[160px]">
                {INPUT_GROUPS.map((g) => (
                  <optgroup key={g.title[1]} label={t(...g.title)}>
                    {g.ids.filter((id) => id !== binding.input).map((id) => <option key={id} value={id}>{inputName(id, t)}</option>)}
                  </optgroup>
                ))}
              </Select>
            </div>
          )}
        </div>
      </Line>

      {isTrigger(binding.input) && (
        <Line label={t('触发阈值', 'Threshold')}>
          <Threshold side={binding.input} value={binding.trigger_threshold ?? DEFAULT_THRESHOLD[binding.input]} onChange={(trigger_threshold) => patch({ trigger_threshold })} />
        </Line>
      )}

      <Line label={t('执行操作', 'Action')}>
        <div className="flex flex-col gap-3">
          <Select
            label={t('执行操作', 'Action')}
            value={category}
            onChange={(v) => setCategory(v as Category)}
            className="w-[196px]"
          >
            <option value="key">{t('键盘按键', 'Keyboard')}</option>
            <option value="mouse">{t('鼠标按键', 'Mouse button')}</option>
            <option value="media">{t('媒体控制', 'Media control')}</option>
            <option value="app_switcher">{t('切换应用 (⌘+Tab)', 'App switcher (⌘+Tab)')}</option>
            <option value="toggle_desktop">{t('切换桌面控制', 'Toggle desktop control')}</option>
            <option value="toggle_mic">{t('切换麦克风', 'Toggle microphone')}</option>
            <option value="none">{t('不执行操作', 'Do nothing')}</option>
          </Select>
          {(action.kind === 'key_tap' || action.kind === 'key_hold') && (
            <>
              <KeyRecorder keyName={action.key} modifiers={action.modifiers} onChange={setKey} />
              <Segmented
                label={t('按键方式', 'Key behaviour')}
                className="self-start"
                value={action.kind}
                options={[
                  { value: 'key_tap', label: t('按一下', 'Press once') },
                  { value: 'key_hold', label: t('随手柄一起按住', 'Hold with the controller') },
                ]}
                onChange={(kind) => patch({ action: { ...action, kind } })}
              />
            </>
          )}
          {(action.kind === 'mouse_click' || action.kind === 'mouse_hold') && (
            <div className="flex flex-wrap gap-2">
              <Segmented label={t('鼠标按键', 'Mouse button')} value={action.button} options={MOUSE_BUTTONS.map((b) => ({ value: b.value, label: t(...b.short) }))} onChange={(button) => patch({ action: { ...action, button } })} />
              <Segmented
                label={t('按键方式', 'Button behaviour')}
                value={action.kind}
                options={[
                  { value: 'mouse_click', label: t('点一下', 'Click once') },
                  { value: 'mouse_hold', label: t('按住，可拖拽', 'Hold to drag') },
                ]}
                onChange={(kind) => patch({ action: { ...action, kind } })}
              />
            </div>
          )}
          {action.kind === 'app_switcher' && binding.chord_with && (
            <div className="rounded-[9px] border border-violet/25 bg-violet/[0.06] px-3 py-2.5 text-sm shadow-[inset_0_1px_0_rgb(196_181_253/0.08)]">
              <div className="flex flex-wrap items-center gap-x-1.5 gap-y-1.5 text-ink-2">
                <span className="inline-flex items-center gap-1 whitespace-nowrap">
                  <span>{t('按住', 'Hold')}</span>
                  <Keycap size="sm">{inputShortName(binding.input, t)}</Keycap>
                  <span>{t('保持', 'for')}</span>
                  <Keycap size="sm">⌘</Keycap>
                  <span>{t('，', ',')}</span>
                </span>
                <span className="inline-flex items-center gap-1 whitespace-nowrap">
                  <span>{t('点按', 'tap')}</span>
                  <Keycap size="sm">{inputShortName(binding.chord_with, t)}</Keycap>
                  <span>{t('或', 'or')}</span>
                  <Keycap size="sm">→</Keycap>
                  <span>{t('循环切换，', 'to cycle,')}</span>
                </span>
                <span className="inline-flex items-center gap-1 whitespace-nowrap">
                  <span>{t('松开', 'release')}</span>
                  <Keycap size="sm">{inputShortName(binding.input, t)}</Keycap>
                  <span>{t('确认', 'to confirm')}</span>
                </span>
              </div>
              <div className="mt-2 flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-white/[0.06] pt-2 text-xs text-ink-3">
                <span className="inline-flex items-center gap-1 whitespace-nowrap">
                  <Keycap size="sm">←</Keycap>
                  <span>/</span>
                  <Keycap size="sm">□</Keycap>
                  <span className="ml-0.5 text-ink-2">{t('回退上一个', 'Step back')}</span>
                </span>
                <span className="inline-flex items-center gap-1 whitespace-nowrap">
                  <Keycap size="sm">○</Keycap>
                  <span className="ml-0.5 text-ink-2">{t('取消切换', 'Cancel')}</span>
                </span>
              </div>
            </div>
          )}
          {action.kind === 'media' && (
            <Select label={t('媒体控制', 'Media control')} value={action.key} onChange={(v) => patch({ action: { kind: 'media', key: v as typeof action.key } })} className="w-[196px]">
              {MEDIA_KEYS.map((k) => <option key={k.value} value={k.value}>{t(...k.label)}</option>)}
            </Select>
          )}
        </div>
      </Line>

      <Line label={t('同时执行', 'Also')}>
        <div className="flex flex-col gap-2.5">
          <div className="flex min-h-7 items-center gap-3">
            <Switch label={t('同步开启蓝牙麦克风', 'Open the Bluetooth microphone')} checked={binding.open_mic} onChange={(open_mic) => patch({ open_mic })} />
            <span className={cx('flex items-center gap-1.5', binding.open_mic ? 'text-ice' : 'text-ink-2')}>
              <AudioLines className="size-3.5" />
              {t('同步开启蓝牙麦克风', 'Open the Bluetooth microphone')}
            </span>
          </div>
          <div className="flex min-h-7 flex-wrap items-center gap-3">
            <Switch label={t('触觉反馈', 'Haptic feedback')} checked={binding.haptic !== null} onChange={(on) => patch({ haptic: on ? 'tap_confirm' : null })} />
            <span className={binding.haptic ? undefined : 'text-ink-2'}>{t('触觉反馈', 'Haptic feedback')}</span>
            {binding.haptic && (
              <span className="flex items-center gap-1">
                <Select label={t('触觉样式', 'Haptic cue')} value={binding.haptic} onChange={(v) => patch({ haptic: v as HapticCue })} className="w-[132px]">
                  {CUES.map((c) => <option key={c.value} value={c.value}>{t(...c.label)}</option>)}
                </Select>
                <IconButton label={t('试一下', 'Try it')} onClick={() => binding.haptic && void attempt(() => api.testHaptic(binding.haptic!))}><Play /></IconButton>
              </span>
            )}
          </div>
        </div>
      </Line>

      <div className="flex justify-between border-t border-white/[0.055] pt-3">
        <Button tone="danger" onClick={onDelete}><Trash2 />{t('删除绑定', 'Delete')}</Button>
        <Button onClick={onDone}><Check />{t('完成', 'Done')}</Button>
      </div>
    </div>
  )
}

function InputPicker({ value, onChange }: { value: InputId; onChange: (id: InputId) => void }) {
  const t = useT()
  const [open, setOpen] = useState(false)
  const [listening, setListening] = useState(false)
  const send = useRef(onChange)
  send.current = onChange

  // Picks the first button that goes down after listening starts.
  useEffect(() => {
    if (!listening) return
    let before = new Set(live.get().pressed_buttons)
    return live.subscribe(() => {
      const now = live.get().pressed_buttons
      const fresh = now.find((id) => !before.has(id) && (ALL_INPUTS as string[]).includes(id))
      before = new Set(now)
      if (!fresh) return
      setListening(false)
      setOpen(false)
      send.current(fresh as InputId)
    })
  }, [listening])

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2">
        <button type="button" aria-expanded={open} onClick={() => setOpen(!open)} className="field flex h-9 items-center gap-2.5 pr-3 pl-1">
          <InputGlyph id={value} active />
          <span>{inputName(value, t)}</span>
          <span className="text-sm text-ink-3">{open ? t('收起', 'Close') : t('更改', 'Change')}</span>
        </button>
        <Button className={cx('h-9 px-3', listening && 'bg-ice/[0.14]! text-ice')} aria-pressed={listening} onClick={() => setListening(!listening)}>
          <Gamepad2 />
          {listening ? t('请按下手柄按键…', 'Press a controller button…') : t('按手柄选择', 'Pick on controller')}
        </Button>
      </div>
      {open && (
        <div className="grid grid-cols-2 gap-x-6 gap-y-3 rounded-[10px] border border-white/[0.07] bg-well/85 p-3 shadow-[inset_0_1px_2px_rgb(0_0_0/0.4)] @min-[720px]:grid-cols-3">
          {INPUT_GROUPS.map((g) => (
            <div key={g.title[1]}>
              <div className="mb-1.5 text-xs text-ink-3">{t(...g.title)}</div>
              <div className="flex flex-wrap gap-1.5">
                {g.ids.map((id) => (
                  <button
                    key={id}
                    type="button"
                    title={inputName(id, t)}
                    aria-label={inputName(id, t)}
                    aria-pressed={id === value}
                    onClick={() => {
                      onChange(id)
                      setOpen(false)
                    }}
                    className="rounded-[7px] transition-[filter,transform] hover:brightness-125 active:scale-95"
                  >
                    <InputGlyph id={id} active={id === value} />
                  </button>
                ))}
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  )
}

/** Slider over a live travel bar, so the firing point can be set by feel. */
function Threshold({ side, value, onChange }: { side: 'l2' | 'r2'; value: number; onChange: (v: number) => void }) {
  const t = useT()
  const travel = live.use((s) => s[side])
  const fired = travel >= value
  // Same scale and end insets as the slider, so the line sits right under its thumb.
  const at = (v: number) => `${Math.min(1, Math.max(0, (v - 0.1) / 0.88)) * 100}%`
  return (
    <div className="max-w-[420px] pt-0.5">
      <div className="flex items-center gap-3">
        <Slider label={t('触发阈值', 'Threshold')} display={`${Math.round(value * 100)}%`} value={value} min={0.1} max={0.98} step={0.01} onChange={(v) => onChange(Math.round(v * 100) / 100)} />
        <span className="w-9 shrink-0 text-right tabular-nums">{value.toFixed(2)}</span>
      </div>
      <div className="mt-1 flex items-center gap-3">
        <div className="relative mx-2 h-1.5 min-w-0 flex-1 rounded-full bg-well shadow-[inset_0_1px_1.5px_rgb(0_0_0/0.55)] ring-1 ring-white/[0.06]">
          <div className={cx('h-full rounded-full transition-colors', fired ? 'bg-ok shadow-[0_0_6px_rgb(85_197_140/0.5)]' : 'bg-white/35')} style={{ width: at(travel) }} />
          <div className="absolute -inset-y-1 w-0.5 -translate-x-1/2 rounded-full bg-ice shadow-[0_0_6px_rgb(98_184_255/0.75)]" style={{ left: at(value) }} />
        </div>
        <span className={cx('w-9 shrink-0 text-right text-sm tabular-nums', fired ? 'text-ok' : 'text-ink-3')}>{travel.toFixed(2)}</span>
      </div>
      <p className="mt-1 text-sm text-ink-3">{t('下方是扳机的实时行程，越过蓝线即触发。', 'The lower bar is live trigger travel. It fires past the blue line.')}</p>
    </div>
  )
}
