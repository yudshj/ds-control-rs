import { useEffect, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { ArrowRight, AudioLines, Gamepad2 } from 'lucide-react'
import { api, isTauriEnv } from '../lib/api'
import type { HapticCue, InputId, LiveStatus } from '../lib/api'
import { useT } from '../lib/i18n'
import type { T } from '../lib/i18n'
import { CUES, actionSummary, gestureName, inputName } from '../lib/inputs'
import { app, attempt, live, setDesktop, setMic } from '../lib/store'
import { Controller, lightOf } from '../components/Controller'
import { InputGlyph } from '../components/InputGlyph'
import { LevelMeter } from '../components/LevelMeter'
import { Button, Dot, Page, Switch, Tag, cx } from '../components/ui'

export function OverviewPage() {
  const t = useT()
  return (
    <Page title={t('总览', 'Overview')} compact>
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

function HoverLine({ id }: { id: InputId | null }) {
  const t = useT()
  const profiles = app.use((s) => s.profiles)
  const bindings = id ? profiles.global.bindings.filter((b) => b.input === id || b.chord_with === id) : []
  return (
    <div className="relative mt-2 flex h-11 items-center gap-2.5 border-t border-white/[0.055] bg-black/[0.14] px-4">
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
              : bindings.map((b) => `${gestureName(b.gesture, t)}: ${actionSummary(b.action, t)}`).join(' · ')}
          </span>
          {bindings.some((b) => b.open_mic) && <Tag tone="ice"><AudioLines />{t('开麦', 'Mic')}</Tag>}
        </>
      )}
    </div>
  )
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
