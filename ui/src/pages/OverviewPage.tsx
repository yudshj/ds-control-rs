import { useEffect, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { AppWindow, ArrowRight, AudioLines, Gamepad2, Mouse, Power } from 'lucide-react'
import { api, isTauriEnv } from '../lib/api'
import type { Binding, HapticCue, InputId, LiveStatus } from '../lib/api'
import { useT } from '../lib/i18n'
import type { T } from '../lib/i18n'
import { CUES, actionSummary, actionText, gestureName, inputName, inputShortName, mouseButtonName } from '../lib/inputs'
import { app, attempt, live, setDesktop, setMic, toast } from '../lib/store'
import { Controller, lightOf } from '../components/Controller'
import { InputGlyph } from '../components/InputGlyph'
import { KeyCombo } from '../components/KeyRecorder'
import { LevelMeter } from '../components/LevelMeter'
import { Button, Dialog, Dot, Page, Switch, Tag, cx } from '../components/ui'

export function OverviewPage() {
  const t = useT()
  return (
    <Page title={t('总览', 'Overview')} actions={<PowerOffControl />} compact>
      <StatusStrip />
      <div className="grid grid-cols-2 gap-4">
        <DesktopTile />
        <MicTile />
      </div>
      <Hero />
      <HapticStrip />
    </Page>
  )
}

function PowerOffControl() {
  const t = useT()
  const connected = live.use((s) => s.connected)
  const transport = live.use((s) => s.transport)
  const canPowerOff = connected && transport === 'bluetooth'
  const [confirmOpen, setConfirmOpen] = useState(false)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (!canPowerOff && confirmOpen && !busy) setConfirmOpen(false)
  }, [canPowerOff, confirmOpen, busy])

  const hint = !connected
    ? t('未连接手柄', 'No controller connected')
    : transport === 'usb'
      ? t('仅蓝牙连接时支持关闭电源，有线连接请直接拔线', 'Powering off is only supported over Bluetooth; unplug USB for wired mode')
      : t('发送收尾触感并关闭蓝牙手柄电源', 'Play a brief tactile cue and power off the Bluetooth controller')

  async function onConfirm() {
    setBusy(true)
    try {
      const ok = await attempt(() => api.powerOffController().then(() => true))
      if (ok) {
        setConfirmOpen(false)
        toast('ok', '已发送关机指令，手柄即将断电', 'Power-off sent; controller shutting down')
      }
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      <Button
        tone="plain"
        disabled={!canPowerOff || busy}
        title={hint}
        onClick={() => setConfirmOpen(true)}
        className="h-7 gap-1.5 px-2.5 text-sm"
      >
        <Power className="size-3.5" />
        <span>{t('关闭手柄', 'Power off')}</span>
      </Button>
      {confirmOpen && (
        <Dialog
          title={t('关闭手柄电源', 'Power off controller')}
          onClose={() => { if (!busy) setConfirmOpen(false) }}
          width={400}
          footer={(
            <>
              <Button tone="plain" disabled={busy} onClick={() => setConfirmOpen(false)}>
                {t('取消', 'Cancel')}
              </Button>
              <Button tone="danger" busy={busy} onClick={() => void onConfirm()}>
                {!busy && <Power className="size-3.5" />}
                <span>{t('关闭电源', 'Power off')}</span>
              </Button>
            </>
          )}
        >
          <p className="text-sm leading-relaxed text-ink-2">
            {t(
              '将给出极短的收尾触感并关闭 DualSense 蓝牙电源。下次短按手柄 PS 键即可重新连接。',
              'A brief tactile cue will play before powering off the DualSense over Bluetooth. Press the PS button anytime to reconnect.',
            )}
          </p>
        </Dialog>
      )}
    </>
  )
}

function Cell({ label, children, quiet }: { label: string; children: ReactNode; quiet?: boolean }) {
  return (
    <div className="min-w-0 border-l border-white/[0.055] px-4 py-3 first:border-l-0">
      <div className="truncate text-xs text-ink-3">{label}</div>
      <div className={cx('mt-1 flex items-center gap-1.5 truncate font-medium', quiet && 'text-ink-3')}>{children}</div>
    </div>
  )
}

function StatusStrip() {
  const t = useT()
  const connected = live.use((s) => s.connected)
  const transport = live.use((s) => s.transport)
  const dual = live.use((s) => s.dual_link_bt_coils)
  const fast = live.use((s) => s.fast_link_7_5ms)
  const battery = live.use((s) => s.battery)
  const charging = live.use((s) => s.charging)
  const profile = live.use((s) => s.active_profile_name)
  const passthrough = live.use((s) => s.passthrough_active)
  const link = !connected
    ? t('未连接', 'Not connected')
    : transport === 'usb'
      ? dual ? t('USB + 蓝牙', 'USB + BT') : 'USB'
      : t('蓝牙', 'Bluetooth')
  return (
    <div className="card grid grid-cols-4">
      <Cell label={t('连接', 'Connection')}>
        <Dot tone={connected ? 'ok' : 'off'} />
        <span className="truncate">{link}</span>
      </Cell>
      <Cell label={t('低延迟链路', 'Low-latency link')} quiet={!fast}>
        {fast ? (
          <span className="tabular-nums text-ice">7.5 ms</span>
        ) : (
          <span>{connected && transport === 'usb' && !dual ? t('仅蓝牙可用', 'Bluetooth only') : t('未启用', 'Inactive')}</span>
        )}
      </Cell>
      <Cell label={t('电量', 'Battery')} quiet={!connected}>
        {connected ? (
          <>
            <BatteryBar value={battery} charging={charging} />
            <span className="tabular-nums">{Math.round(battery)}%</span>
            {charging && <span className="hidden truncate text-sm font-normal text-ink-3 @min-[680px]:inline">{t('充电中', 'Charging')}</span>}
          </>
        ) : '—'}
      </Cell>
      <Cell label={t('当前配置', 'Active profile')} quiet={!profile}>
        {passthrough && <Gamepad2 className="size-3.5 shrink-0 text-ice" aria-label={t('游戏直通', 'Passthrough')} />}
        <span className="truncate">{!profile ? '—' : profile === 'Global' ? t('全局', 'Global') : profile}</span>
      </Cell>
    </div>
  )
}

function BatteryBar({ value, charging }: { value: number; charging: boolean }) {
  const low = value <= 20 && !charging
  return (
    <svg viewBox="0 0 24 12" className="h-3 w-6 shrink-0" aria-hidden>
      <rect x="0.5" y="0.5" width="20" height="11" rx="3" fill="none" stroke="rgb(255 255 255 / 0.35)" />
      <path d="M22 4v4c1-.3 1.500-1 1.500-2S23 4.300 22 4z" fill="rgb(255 255 255 / 0.35)" />
      <rect x="2" y="2" width={Math.max(1.5, (17 * value) / 100)} height="8" rx="1.8" fill={charging ? '#55c58c' : low ? '#e9a94a' : '#eceef2'} />
    </svg>
  )
}

function DesktopTile() {
  const t = useT()
  const on = live.use((s) => s.desktop_enabled)
  const passthrough = live.use((s) => s.passthrough_active)
  const connected = live.use((s) => s.connected)
  const active = on && !passthrough && connected
  return (
    <div className="card relative flex items-center justify-between gap-3 overflow-hidden px-4 py-3">
      <span
        className={cx(
          'pointer-events-none absolute inset-x-4 top-0 h-px bg-gradient-to-r from-transparent via-ice/45 to-transparent transition-opacity duration-300',
          active ? 'opacity-100' : 'opacity-0',
        )}
      />
      <div className="min-w-0">
        <div className="font-medium">{t('桌面控制', 'Desktop control')}</div>
        <div className="mt-0.5 truncate text-sm text-ink-3">
          {passthrough
            ? t('当前 App 直通中', 'Passing through to this app')
            : !on
              ? t('已暂停', 'Paused')
              : connected ? t('手柄正在控制这台 Mac', 'The controller drives this Mac') : t('连接手柄后生效', 'Starts when a controller connects')}
        </div>
      </div>
      <Switch label={t('桌面控制', 'Desktop control')} checked={on} onChange={(v) => void setDesktop(v)} />
    </div>
  )
}

export function micReasonText(reason: string, open: boolean, t: T): string {
  if (!open) return t('已关闭', 'Closed')
  switch (reason) {
    case 'binding_hold':
      return t('由按住的键位开启', 'Opened by a held binding')
    case 'binding_toggle':
      return t('由手柄切换开启', 'Toggled on the controller')
    case 'manual':
      return t('手动开启', 'Opened by hand')
    case 'hal_lease':
      return t('有 App 正在使用', 'In use by an app')
    case 'external_app':
      return t('有 App 正在录音', 'An app is recording')
    case 'tail':
      return t('尾音保留中', 'Keeping the tail')
    default:
      return t('已开启', 'Open')
  }
}

function MicTile() {
  const t = useT()
  const open = live.use((s) => s.mic_open)
  const reason = live.use((s) => s.mic_reason)
  return (
    <div className="card relative flex items-center justify-between gap-3 overflow-hidden px-4 py-3">
      <span
        className={cx(
          'pointer-events-none absolute inset-x-4 top-0 h-px bg-gradient-to-r from-transparent via-ok/50 to-transparent transition-opacity duration-300',
          open ? 'opacity-100' : 'opacity-0',
        )}
      />
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-1.5 font-medium">
          {t('手动开麦', 'Open mic')}
          <AudioLines className={cx('size-3.5 transition-colors', open ? 'text-ice' : 'text-transparent')} />
        </div>
        <div className="mt-0.5 truncate text-sm text-ink-3">{micReasonText(reason, open, t)}</div>
      </div>
      <Switch label={t('手动开麦', 'Open mic')} checked={open && (reason === 'manual' || reason === 'binding_toggle')} onChange={(v) => void setMic(v)} />
    </div>
  )
}

function StageAmbientGlow() {
  const connected = live.use((s) => s.connected)
  const micOpen = live.use((s) => s.mic_open)
  const voice = live.use((s) => s.voice_level)
  const css = live.use((s) => lightOf(s).css)
  const strength = live.use((s) => lightOf(s).strength)
  const boost = micOpen ? voice * 0.1 : 0
  const opacity = connected && strength > 0 ? Math.min(0.32, 0.08 + strength * 0.13 + boost) : 0
  return (
    <>
      <div
        aria-hidden
        className="pointer-events-none absolute inset-0"
        style={{ background: 'radial-gradient(ellipse 68% 72% at 50% 42%, rgb(255 255 255 / 0.028), transparent 72%)' }}
      />
      <div
        aria-hidden
        className="pointer-events-none absolute inset-0 transition-opacity duration-500"
        style={{
          opacity,
          background: `radial-gradient(ellipse 46% 52% at 50% 41%, ${css}, transparent 74%)`,
        }}
      />
    </>
  )
}

function Hero() {
  const t = useT()
  const connected = live.use((s) => s.connected)
  const [hover, setHover] = useState<InputId | null>(null)
  return (
    <section className="card relative overflow-hidden">
      <StageAmbientGlow />
      <div className="relative grid grid-cols-[98px_minmax(0,1fr)_98px] items-start gap-2 px-4 pt-4">
        <Telemetry side="left" />
        <div
          className={cx('mx-auto w-full transition-opacity duration-300', !connected && 'opacity-30')}
          // Grows with the window so the whole page fits without scrolling at the default size.
          style={{ maxWidth: 'clamp(340px, calc((100vh - 378px) * 1.34), 600px)' }}
        >
          <Controller onHover={setHover} onSelect={editInput} />
        </div>
        <Telemetry side="right" />
      </div>
      {!connected && (
        <div className="pointer-events-none absolute inset-0 grid place-items-center">
          <div className="rounded-[12px] border border-white/[0.1] bg-[#181b23]/95 px-5 py-3.5 text-center shadow-[inset_0_1px_0_rgb(255_255_255/0.08),0_12px_32px_rgb(0_0_0/0.5)] backdrop-blur-sm">
            <div className="font-medium">{t('连接 DualSense', 'Connect a DualSense')}</div>
            <div className="mt-0.5 text-sm text-ink-2">{t('插上 USB 线，或在蓝牙设置中配对。', 'Plug in USB, or pair it in Bluetooth settings.')}</div>
          </div>
        </div>
      )}
      <HoverLine id={hover} />
    </section>
  )
}

function editInput(input: InputId) {
  const { profiles } = app.get()
  const found = profiles.global.bindings.find((b) => b.input === input)
  app.set({ route: 'bindings', editing: null, openBinding: found?.id ?? null })
}

/** More than this many bindings on one input open the panel instead of sharing a line. */
const INLINE_LIMIT = 2
/** Four rows of three; the pointer is busy hovering, so the panel can't rely on being scrolled. */
const PANEL_LIMIT = 12

function HoverLine({ id }: { id: InputId | null }) {
  const t = useT()
  const profiles = app.use((s) => s.profiles)
  const bindings = id ? profiles.global.bindings.filter((b) => b.input === id || b.chord_with === id) : []
  const expanded = bindings.length > INLINE_LIMIT
  const label = (b: Binding) =>
    b.gesture === 'chord' && b.chord_with ? `${inputShortName(b.input, t)} + ${inputShortName(b.chord_with, t)}` : gestureName(b.gesture, t)
  return (
    <div className="relative mt-2 h-11 border-t border-white/[0.055] bg-black/[0.14]">
      {id && expanded ? <HoverPanel id={id} bindings={bindings} /> : (
        <div className="flex h-full items-center gap-2.5 px-4">
          {!id ? (
            <span className="truncate text-sm text-ink-3">
              {isTauriEnv()
                ? t('指向按键可查看它的作用，点按即可修改。', 'Point at a button to see what it does. Click to change it.')
                : t('预览模式：按住按键模拟按下，双击前往修改。', 'Preview: press and hold to simulate a button, double-click to edit.')}
            </span>
          ) : (
            <>
              <InputGlyph id={id} />
              <span className="shrink-0 font-medium">{inputName(id, t)}</span>
              <ArrowRight className="size-3.5 shrink-0 text-ink-3" />
              <span className="min-w-0 truncate text-ink-2">
                {bindings.length === 0
                  ? t('未绑定', 'Not bound')
                  : bindings.map((b) => `${label(b)}: ${actionSummary(b.action, t)}`).join('  |  ')}
              </span>
              {bindings.some((b) => b.open_mic) && <Tag tone="ice"><AudioLines />{t('开麦', 'Mic')}</Tag>}
            </>
          )}
        </div>
      )}
    </div>
  )
}

/** Grows upwards over the drawing, so the page keeps its height and L1 at the top stays in view. */
function HoverPanel({ id, bindings }: { id: InputId; bindings: Binding[] }) {
  const t = useT()
  const hidden = bindings.length > PANEL_LIMIT ? bindings.length - PANEL_LIMIT + 1 : 0
  return (
    <div className="pointer-events-none absolute inset-x-0 bottom-0 z-10 border-t border-white/[0.09] bg-[#12151b]/[0.97] px-4 pt-2 pb-2.5 shadow-[0_-12px_28px_rgb(0_0_0/0.4)]">
      <div className="mb-2 flex h-7 items-center gap-2.5">
        <InputGlyph id={id} active />
        <span className="font-medium">{inputName(id, t)}</span>
        <span className="text-sm text-ink-3 tabular-nums">{t(`${bindings.length} 个绑定`, `${bindings.length} bindings`)}</span>
        {bindings.some((b) => b.open_mic) && <Tag tone="ice"><AudioLines />{t('开麦', 'Mic')}</Tag>}
      </div>
      <div className="grid grid-cols-3 gap-x-4 gap-y-1.5">
        {bindings.slice(0, bindings.length - hidden).map((b) => (
          <div key={b.id} className="flex h-7 min-w-0 items-center gap-2 overflow-hidden">
            {b.gesture === 'chord' && b.chord_with ? (
              <span className="flex shrink-0 items-center gap-1 text-xs font-semibold text-ink-3">
                {b.input === id ? <>+<InputGlyph id={b.chord_with} /></> : <><InputGlyph id={b.input} />+</>}
              </span>
            ) : (
              <span className="shrink-0 text-sm text-ink-3">{gestureName(b.gesture, t)}</span>
            )}
            <HoverAction action={b.action} />
          </div>
        ))}
        {hidden > 0 && <div className="flex h-7 items-center text-sm text-ink-3">{t(`另有 ${hidden} 个`, `${hidden} more`)}</div>}
      </div>
    </div>
  )
}

function HoverAction({ action }: { action: Binding['action'] }) {
  const t = useT()
  switch (action.kind) {
    case 'key_tap':
    case 'key_hold':
      return <KeyCombo keyName={action.key} modifiers={action.modifiers} />
    case 'mouse_click':
    case 'mouse_hold':
      return <span className="flex min-w-0 items-center gap-1.5 text-sm text-ink-2"><Mouse className="size-3.5 shrink-0 text-ink-3" /><span className="truncate">{mouseButtonName(action.button, t)}</span></span>
    case 'app_switcher':
      return <span className="flex min-w-0 items-center gap-1.5 text-sm text-ink-2"><AppWindow className="size-3.5 shrink-0 text-[#c4b5fd]" /><span className="truncate">{t('切换应用', 'App switcher')}</span></span>
    default:
      return <span className="truncate text-sm text-ink-2">{actionText(action, t)}</span>
  }
}

function Telemetry({ side }: { side: 'left' | 'right' }) {
  const t = useT()
  const s: LiveStatus = live.use((x) => x)
  const trigger = side === 'left' ? s.l2 : s.r2
  const [x, y] = side === 'left' ? [s.left_x, s.left_y] : [s.right_x, s.right_y]
  const stickActive = Math.hypot(x, y) > 0.06
  const triggerActive = trigger > 0.04
  const signed = (v: number) => `${v < -0.005 ? '−' : v > 0.005 ? '+' : ' '}${Math.abs(v).toFixed(2)}`
  const right = side === 'right'
  return (
    <div className={cx('flex flex-col gap-3.5 pt-1 text-sm', right && 'items-end text-right')}>
      <div className="w-full">
        <div className="text-xs text-ink-3">{side === 'left' ? 'L2' : 'R2'} {t('行程', 'travel')}</div>
        <div className={cx('mt-0.5 text-[20px] leading-6 font-medium tracking-tight tabular-nums transition-colors', triggerActive && 'text-ice')}>
          {Math.round(trigger * 100)}<span className="ml-0.5 text-sm font-normal text-ink-3">%</span>
        </div>
        <div className="mt-1.5 h-[4px] overflow-hidden rounded-full bg-well shadow-[inset_0_1px_1px_rgb(0_0_0/0.5)] ring-1 ring-white/[0.05]">
          <div
            className={cx(
              'h-full rounded-full bg-gradient-to-r from-[#3495ec] to-[#74c3ff]',
              right && 'ml-auto bg-gradient-to-l',
              triggerActive && 'shadow-[0_0_8px_rgb(98_184_255/0.55)]',
            )}
            style={{ width: `${trigger * 100}%` }}
          />
        </div>
      </div>
      <div
        className={cx(
          'w-full rounded-[8px] border px-2.5 py-1.5 transition-colors',
          stickActive ? 'border-ice/25 bg-ice/[0.05]' : 'border-white/[0.055] bg-well/65',
        )}
      >
        <div className="mb-1 flex items-center justify-between gap-1 text-xs text-ink-3">
          {right && <span className={cx('size-1.5 rounded-full transition-colors', stickActive ? 'bg-ice shadow-[0_0_5px_rgb(98_184_255/0.6)]' : 'bg-white/15')} />}
          <span className="truncate">{side === 'left' ? t('左摇杆', 'Left stick') : t('右摇杆', 'Right stick')}</span>
          {!right && <span className={cx('size-1.5 rounded-full transition-colors', stickActive ? 'bg-ice shadow-[0_0_5px_rgb(98_184_255/0.6)]' : 'bg-white/15')} />}
        </div>
        <div className="font-mono text-xs leading-[16px] whitespace-pre tabular-nums text-ink-2"><span className="text-ink-3">X </span>{signed(x)}</div>
        <div className="font-mono text-xs leading-[16px] whitespace-pre tabular-nums text-ink-2"><span className="text-ink-3">Y </span>{signed(y)}</div>
      </div>
      {right && (
        <div className="w-full">
          <div className="mb-1.5 text-xs text-ink-3">{t('人声', 'Voice')}</div>
          <LevelMeter segments={14} />
        </div>
      )}
    </div>
  )
}

function HapticStrip() {
  const t = useT()
  const enabled = app.use((s) => s.prefs.haptic_enabled)
  const connected = live.use((s) => s.connected)
  const [pulsing, setPulsing] = useState<HapticCue | null>(null)
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  useEffect(() => () => clearTimeout(timer.current), [])
  const cues: HapticCue[] = ['tap_confirm', 'scroll_tick', 'mic_open', 'mic_close', 'test_pulse']
  const fire = (cue: HapticCue) => {
    setPulsing(cue)
    clearTimeout(timer.current)
    timer.current = setTimeout(() => setPulsing(null), 360)
    void attempt(() => api.testHaptic(cue))
  }
  return (
    <section className="card flex flex-wrap items-center justify-between gap-x-4 gap-y-2 px-4 py-3">
      <div>
        <span className="font-medium">{t('试触觉', 'Try haptics')}</span>
        {!enabled && <span className="ml-2 text-sm text-ink-3">{t('触觉已关闭', 'Haptics are off')}</span>}
      </div>
      <div className="flex flex-wrap gap-1.5">
        {CUES.filter((c) => cues.includes(c.value)).map((c) => (
          <Button
            key={c.value}
            disabled={!enabled || !connected}
            className={cx(
              'active:scale-[0.95]',
              pulsing === c.value && 'anim-cue border-ice/50! text-ice',
            )}
            onClick={() => fire(c.value)}
          >
            {t(...c.label)}
          </Button>
        ))}
      </div>
    </section>
  )
}
