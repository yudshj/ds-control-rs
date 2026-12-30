import { AudioLines, BatteryCharging, Gamepad2, Keyboard, LayoutDashboard, Settings, SlidersVertical } from 'lucide-react'
import type { LucideIcon } from 'lucide-react'
import { isTauriEnv } from '../lib/api'
import { useT } from '../lib/i18n'
import { app, live } from '../lib/store'
import type { Route } from '../lib/store'
import { lightOf } from './Controller'
import { PreviewPanel } from './PreviewPanel'
import { cx } from './ui'

export const ROUTES: { id: Route; icon: LucideIcon; zh: string; en: string }[] = [
  { id: 'overview', icon: LayoutDashboard, zh: '总览', en: 'Overview' },
  { id: 'bindings', icon: Keyboard, zh: '键位与配置', en: 'Bindings' },
  { id: 'feel', icon: SlidersVertical, zh: '手感与灯光', en: 'Feel & light' },
  { id: 'audio', icon: AudioLines, zh: '音频与麦克风', en: 'Audio & mic' },
  { id: 'settings', icon: Settings, zh: '通用设置', en: 'Settings' },
]

export function Sidebar() {
  const t = useT()
  const route = app.use((s) => s.route)
  const warnAudio = app.use((s) => s.driver.legacy_driver_detected)
  const warnSettings = app.use((s) => s.phase === 'ready' && !(s.permissions.accessibility && s.permissions.input_monitoring))
  return (
    <aside className="flex w-[204px] shrink-0 flex-col border-r border-white/[0.065] bg-gradient-to-b from-[#13161d] to-[#101218]">
      {/* Room for the traffic lights under the overlay title bar. */}
      <div data-tauri-drag-region className="h-[38px] shrink-0" />
      <nav className="flex flex-1 flex-col gap-1 px-2.5 pt-2.5">
        {ROUTES.map(({ id, icon: Icon, zh, en }) => {
          const active = route === id
          return (
            <button
              key={id}
              type="button"
              aria-current={active ? 'page' : undefined}
              onClick={() => app.set({ route: id })}
              className={cx(
                'group relative flex h-8 items-center gap-2.5 rounded-[8px] px-2.5 text-left transition-[color,background-color,box-shadow] duration-150',
                active
                  ? 'bg-gradient-to-b from-white/[0.11] to-white/[0.065] font-medium text-ink shadow-[inset_0_1px_0_rgb(255_255_255/0.1),0_1px_2px_rgb(0_0_0/0.28)] ring-1 ring-white/[0.06]'
                  : 'text-ink-2 hover:bg-white/[0.045] hover:text-ink',
              )}
            >
              {active && (
                <span className="absolute top-1/2 left-0.5 h-3.5 w-[2.5px] -translate-y-1/2 rounded-full bg-ice shadow-[0_0_8px_rgb(98_184_255/0.65)]" aria-hidden />
              )}
              <Icon className={cx('size-4 shrink-0 transition-colors', active ? 'text-ice' : 'text-ink-3 group-hover:text-ink-2')} strokeWidth={1.8} />
              <span className="min-w-0 flex-1 truncate">{t(zh, en)}</span>
              {((id === 'audio' && warnAudio) || (id === 'settings' && warnSettings)) && (
                <span className="size-[7px] rounded-full bg-warn shadow-[0_0_6px_rgb(233_169_74/0.55)]" role="img" aria-label={t('需要处理', 'Needs attention')} />
              )}
            </button>
          )
        })}
        <div data-tauri-drag-region className="flex-1" />
      </nav>
      {!isTauriEnv() && <PreviewPanel />}
      <DeviceFoot />
    </aside>
  )
}

function DeviceFoot() {
  const t = useT()
  const connected = live.use((s) => s.connected)
  const battery = live.use((s) => s.battery)
  const charging = live.use((s) => s.charging)
  const profile = live.use((s) => s.active_profile_name)
  const css = live.use((s) => lightOf(s).css)
  const strength = live.use((s) => lightOf(s).strength)
  const low = connected && battery <= 20 && !charging
  return (
    <div className="px-2.5 pb-2.5">
      <div className="relative flex items-center gap-2.5 overflow-hidden rounded-[10px] border border-white/[0.075] bg-gradient-to-b from-white/[0.045] to-white/[0.02] px-2.5 py-2 shadow-[inset_0_1px_0_rgb(255_255_255/0.055),0_2px_6px_rgb(0_0_0/0.28)]">
        <span
          className="pointer-events-none absolute inset-x-2 top-0 h-px transition-opacity duration-300"
          style={{ background: `linear-gradient(90deg, transparent, ${css}, transparent)`, opacity: connected ? strength * 0.85 : 0 }}
        />
        <span
          className="pointer-events-none absolute inset-0 transition-opacity duration-500"
          style={{
            background: `radial-gradient(ellipse 80% 90% at 15% 0%, ${css}, transparent 75%)`,
            opacity: connected ? strength * 0.09 : 0,
          }}
        />
        <span className={cx('relative grid size-7 shrink-0 place-items-center rounded-[7px] border', connected ? 'border-white/[0.09] bg-white/[0.05] text-ink' : 'border-white/[0.05] bg-white/[0.02] text-ink-3')}>
          <Gamepad2 className="size-4" strokeWidth={1.7} />
          <span
            className={cx(
              'absolute -right-0.5 -bottom-0.5 size-2 rounded-full ring-2 ring-[#13161d]',
              connected ? 'bg-ok shadow-[0_0_5px_rgb(85_197_140/0.6)]' : 'bg-white/20',
            )}
          />
        </span>
        <div className="relative min-w-0 flex-1">
          <div className={cx('truncate text-sm font-medium leading-[16px]', !connected && 'text-ink-2')}>
            {connected ? 'DualSense' : t('未连接手柄', 'No controller')}
          </div>
          <div className="truncate text-xs leading-[14px] text-ink-3">
            {connected && profile
              ? (profile === 'Global' ? t('全局配置', 'Global profile') : profile)
              : t('等待连接', 'Waiting')}
          </div>
        </div>
        {connected && (
          <span className={cx('relative flex shrink-0 items-center gap-0.5 text-xs font-medium tabular-nums', low ? 'text-warn' : 'text-ink-2')}>
            {charging && <BatteryCharging className="size-3.5 text-ok" />}
            {Math.round(battery)}%
          </span>
        )}
      </div>
    </div>
  )
}
