import { useState } from 'react'
import type { ReactNode } from 'react'
import { ChevronRight, Plus, TriangleAlert, Wrench, X } from 'lucide-react'
import { api } from '../lib/api'
import type { MicPolicyMode } from '../lib/api'
import { useT } from '../lib/i18n'
import { app, attempt, live, refreshDriver, setMic, toast, updateMicPolicy, updatePrefs } from '../lib/store'
import { LevelMeter } from '../components/LevelMeter'
import { Button, Card, Dialog, Dot, Notice, Page, Row, SliderRow, Switch, Tag, cx } from '../components/ui'
import { micReasonText } from './OverviewPage'

export function AudioPage() {
  const t = useT()
  return (
    <Page title={t('音频与麦克风', 'Audio & mic')}>
      <LegacyNotice />
      <MeterCard />
      <DriverCard />
      <PolicyCard />
      <SpeakerCard />
    </Page>
  )
}

function LegacyNotice() {
  const t = useT()
  const driver = app.use((s) => s.driver)
  const [asking, setAsking] = useState(false)
  const [busy, setBusy] = useState(false)
  if (!driver.legacy_driver_detected) return null
  const clean = async () => {
    setBusy(true)
    const message = await attempt(api.cleanLegacyDriver)
    await attempt(refreshDriver)
    setBusy(false)
    setAsking(false)
    if (message !== undefined) toast('ok', `旧版驱动已清理。${message}`, `Legacy driver removed. ${message}`)
  }
  return (
    <>
      <Notice
        tone="warn"
        icon={<TriangleAlert />}
        title={t('检测到旧版驱动冲突', 'An older driver is in the way')}
        actions={<Button onClick={() => setAsking(true)}>{t('清理旧版驱动', 'Remove old driver')}</Button>}
      >
        {t('com.lunar13737.ds-control 会与新驱动争用麦克风。', 'com.lunar13737.ds-control competes with the new driver for the microphone.')}
      </Notice>
      {asking && (
        <Dialog
          title={t('清理旧版驱动？', 'Remove the old driver?')}
          width={500}
          onClose={() => !busy && setAsking(false)}
          footer={
            <>
              <Button disabled={busy} onClick={() => setAsking(false)}>{t('取消', 'Cancel')}</Button>
              <Button tone="danger" busy={busy} onClick={() => void clean()}>{t('清理', 'Remove')}</Button>
            </>
          }
        >
          <p className="text-ink-2">{t('将移除下列项目，系统可能会要求输入管理员密码。', 'These items will be removed. macOS may ask for an administrator password.')}</p>
          {driver.legacy_details.length > 0 && (
            <ul className="selectable mt-3 max-h-40 overflow-y-auto rounded-[8px] bg-well px-3 py-2 font-mono text-xs [overflow-wrap:anywhere] text-ink-2">
              {driver.legacy_details.map((x) => <li key={x} className="py-0.5">{x}</li>)}
            </ul>
          )}
        </Dialog>
      )}
    </>
  )
}

function MeterCard() {
  const t = useT()
  const open = live.use((s) => s.mic_open)
  const reason = live.use((s) => s.mic_reason)
  // Manual or latched toggle openings can be closed directly here.
  const closable = open && (reason === 'manual' || reason === 'binding_toggle')
  const level = live.use((s) => (s.mic_open ? Math.round(s.voice_level * 100) : 0))
  return (
    <Card className="relative overflow-hidden">
      <span
        className={cx(
          'pointer-events-none absolute inset-x-4 top-0 h-px bg-gradient-to-r from-transparent via-ok/55 to-transparent transition-opacity duration-300',
          open ? 'opacity-100' : 'opacity-0',
        )}
      />
      <div className="flex items-center justify-between gap-4 px-4 pt-3.5">
        <div className="flex min-w-0 items-center gap-2">
          <Dot tone={open ? 'ok' : 'off'} />
          <span className="font-semibold">{open ? t('麦克风已开启', 'Microphone is open') : t('麦克风已关闭', 'Microphone is closed')}</span>
          {open && <span className="truncate text-sm text-ink-3">{micReasonText(reason, open, t)}</span>}
        </div>
        <Button aria-pressed={closable} onClick={() => void setMic(!closable)}>{closable ? t('关闭麦克风', 'Close mic') : t('手动开麦', 'Open mic')}</Button>
      </div>
      <div className="flex items-center gap-4 px-4 pt-3 pb-4">
        <LevelMeter segments={48} tall />
        <span className={cx('w-11 shrink-0 text-right font-mono text-sm tabular-nums', open ? 'text-ink' : 'text-ink-3')}>{open ? `${level}%` : '—'}</span>
      </div>
    </Card>
  )
}

function Stage({ step, tone, title, detail, state, last }: { step: number; tone: 'ok' | 'warn' | 'off'; title: string; detail: string; state: string; last?: boolean }) {
  const topBar = tone === 'ok' ? 'via-ok/45' : tone === 'warn' ? 'via-warn/45' : 'via-transparent'
  return (
    <div className="relative min-w-0 border-l border-white/[0.055] px-4 py-3 first:border-l-0">
      <span className={cx('pointer-events-none absolute inset-x-3 top-0 h-px bg-gradient-to-r from-transparent to-transparent', topBar)} />
      <div className="flex items-center gap-2">
        <span
          className={cx(
            'grid size-[18px] shrink-0 place-items-center rounded-full border text-[10px] font-semibold tabular-nums',
            tone === 'ok'
              ? 'border-ok/35 bg-ok/[0.12] text-ok'
              : tone === 'warn'
                ? 'border-warn/35 bg-warn/[0.12] text-warn'
                : 'border-white/[0.1] bg-white/[0.04] text-ink-3',
          )}
        >
          {step}
        </span>
        <div className="truncate font-medium">{title}</div>
      </div>
      <div className="mt-0.5 truncate text-xs text-ink-3" title={detail}>{detail}</div>
      <div className="mt-2 flex items-center gap-1.5 text-sm text-ink-2"><Dot tone={tone} /><span className="truncate">{state}</span></div>
      {!last && (
        <span
          className={cx(
            'absolute top-1/2 -right-2.5 z-10 grid size-5 -translate-y-1/2 place-items-center rounded-full border bg-[#161921] shadow-[0_1px_3px_rgb(0_0_0/0.4)]',
            tone === 'ok' ? 'border-ok/35 text-ok' : 'border-white/[0.1] text-ink-3',
          )}
        >
          <ChevronRight className="size-3" />
        </span>
      )}
    </div>
  )
}

function DriverCard() {
  const t = useT()
  const driver = app.use((s) => s.driver)
  const fast = live.use((s) => s.fast_link_7_5ms)
  const connected = live.use((s) => s.connected)
  const [busy, setBusy] = useState(false)
  const healthy = driver.helper_installed && driver.helper_connected && driver.hal_plugin_installed
  const nothing = !driver.helper_installed && !driver.hal_plugin_installed
  const install = async () => {
    setBusy(true)
    const message = await attempt(api.installAudioDriver)
    await attempt(refreshDriver)
    setBusy(false)
    if (message !== undefined) toast('ok', `驱动已就绪。${message}`, `Driver is ready. ${message}`)
  }
  return (
    <Card
      title={t('音频链路', 'Audio path')}
      trailing={
        <Button tone={healthy ? 'plain' : 'primary'} busy={busy} onClick={() => void install()}>
          {!busy && <Wrench />}
          {nothing ? t('安装驱动', 'Install driver') : t('修复驱动', 'Repair driver')}
        </Button>
      }
    >
      <div className="grid grid-cols-3 border-t border-white/[0.055]">
        <Stage
          step={1}
          title={t('蓝牙链路', 'Bluetooth link')}
          detail={t('7.5 ms 连接间隔', '7.5 ms connection interval')}
          tone={fast ? 'ok' : 'off'}
          state={fast ? t('7.5 ms 已启用', '7.5 ms active') : connected ? t('未启用', 'Inactive') : t('等待手柄', 'Waiting')}
        />
        <Stage
          step={2}
          title={t('后台服务', 'Helper')}
          detail="com.hanyd.ds-control.audio"
          tone={driver.helper_connected ? 'ok' : driver.helper_installed ? 'warn' : 'off'}
          state={driver.helper_connected ? t('运行中', 'Running') : driver.helper_installed ? t('已安装，未响应', 'Not responding') : t('未安装', 'Not installed')}
        />
        <Stage
          step={3}
          last
          title={t('虚拟音频设备', 'Virtual device')}
          detail="DSControlNextAudio.driver"
          tone={driver.hal_plugin_installed ? 'ok' : 'off'}
          state={driver.hal_plugin_installed ? t('已安装', 'Installed') : t('未安装', 'Not installed')}
        />
      </div>
      <div className="border-t border-white/[0.055]">
        <Row label={t('系统默认输入', 'System default input')}>
          <span className="selectable max-w-[280px] truncate text-ink-2">{driver.current_default_input ?? t('无', 'None')}</span>
        </Row>
        <Row label={t('手柄麦克风', 'Controller microphone')}>
          <Dot tone={driver.dualsense_mic_available ? 'ok' : 'off'} />
          <span className="text-ink-2">{driver.dualsense_mic_available ? t('可供 App 选用', 'Available to apps') : t('不可用', 'Unavailable')}</span>
        </Row>
      </div>
    </Card>
  )
}

function PolicyCard() {
  const t = useT()
  const policy = app.use((s) => s.prefs.mic_policy)
  const options: { mode: MicPolicyMode; title: string; body: string; badge?: string }[] = [
    { mode: 'binding_and_smart', title: t('绑定联动 + 智能放行', 'Bindings + smart'), badge: t('推荐', 'Recommended'), body: t('按键绑定或录音中的 App 会开麦，排除列表除外。', 'Opens for bindings and for apps that record, except the excluded ones.') },
    { mode: 'follow_hal', title: t('完全直通', 'Follow HAL'), body: t('任何 App 占用手柄麦克风就开麦，绑定同样有效。', 'Opens whenever any app uses the controller mic. Bindings work too.') },
    { mode: 'manual', title: t('纯手动', 'Manual'), body: t('只听手动开关，忽略绑定和 App。', 'Only the manual switch counts. Bindings and apps are ignored.') },
  ]
  const smart = policy.mode === 'binding_and_smart'
  return (
    <Card title={t('蓝牙麦克风何时开启', 'When the Bluetooth mic opens')}>
      <div role="radiogroup" aria-label={t('开麦策略', 'Microphone policy')} className="grid grid-cols-1 gap-2.5 px-4 pb-3.5 @min-[520px]:grid-cols-3">
        {options.map((o) => {
          const on = policy.mode === o.mode
          return (
            <button
              key={o.mode}
              type="button"
              role="radio"
              aria-checked={on}
              onClick={() => updateMicPolicy({ mode: o.mode })}
              className={cx(
                'relative flex min-w-0 flex-col overflow-hidden rounded-[10px] border p-3 text-left transition-[color,background-color,border-color,box-shadow] duration-150',
                on
                  ? 'border-ice/55 bg-gradient-to-b from-ice/[0.12] to-ice/[0.04] shadow-[inset_0_1px_0_rgb(155_218_255/0.22),0_0_0_1px_rgb(98_184_255/0.14)]'
                  : 'border-white/[0.08] bg-white/[0.018] hover:border-white/[0.15] hover:bg-white/[0.042]',
              )}
            >
              <span className="flex h-5 w-full items-center justify-between gap-2">
                <span className={cx('grid size-4 shrink-0 place-items-center rounded-full border transition-colors', on ? 'border-ice bg-ice shadow-[0_0_8px_rgb(98_184_255/0.45)]' : 'border-white/25')}>
                  {on && <span className="size-1.5 rounded-full bg-[#06131f]" />}
                </span>
                {o.badge && <Tag tone={on ? 'ice' : 'plain'}>{o.badge}</Tag>}
              </span>
              <span className={cx('mt-2 font-medium', on && 'text-ink')}>{o.title}</span>
              <span className="mt-1 text-sm leading-[17px] text-ink-2">{o.body}</span>
            </button>
          )
        })}
      </div>
      <div className="border-t border-white/[0.055] py-1">
        <SliderRow
          label={t('尾音延迟', 'Release tail')}
          hint={t('松开后继续收音的时间，避免最后一个字被截断', 'Keeps listening after release so the last word isn’t cut off')}
          display={`${policy.tail_ms} ms`} value={policy.tail_ms} min={0} max={1500} step={50}
          onChange={(tail_ms) => updateMicPolicy({ tail_ms })}
        />
        <Row label={t('开麦时临时切换系统默认输入', 'Switch the default input while open')} hint={t('关麦后自动恢复原来的麦克风', 'Your previous microphone returns when the mic closes')}>
          <Switch label={t('开麦时临时切换系统默认输入', 'Switch the default input while open')} checked={policy.auto_switch_default_input} onChange={(auto_switch_default_input) => updateMicPolicy({ auto_switch_default_input })} />
        </Row>
        <Row dim={!smart} label={t('其他 App 录音时自动开麦', 'Open when another app records')} hint={smart ? undefined : t('仅用于“绑定联动 + 智能放行”', 'Only used by Bindings + smart')}>
          <Switch label={t('其他 App 录音时自动开麦', 'Open when another app records')} disabled={!smart} checked={policy.allow_external_apps} onChange={(allow_external_apps) => updateMicPolicy({ allow_external_apps })} />
        </Row>
        <Excluded disabled={!smart || !policy.allow_external_apps} />
      </div>
    </Card>
  )
}

function Excluded({ disabled }: { disabled: boolean }): ReactNode {
  const t = useT()
  const list = app.use((s) => s.prefs.mic_policy.excluded_processes)
  const [draft, setDraft] = useState('')
  const name = draft.trim()
  const add = () => {
    if (!name) return
    if (!list.some((x) => x.toLowerCase() === name.toLowerCase())) updateMicPolicy({ excluded_processes: [...list, name] })
    setDraft('')
  }
  return (
    <div className={cx('mx-4 border-t border-white/[0.055] py-3 transition-opacity', disabled && 'opacity-45')}>
      <div>{t('排除的进程', 'Excluded processes')}</div>
      <div className="mt-0.5 text-sm text-ink-3">{t('它们查看麦克风时不会触发开麦。', 'These never open the mic, even when they watch it.')}</div>
      <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
        {list.map((x) => (
          <span key={x} className="flex h-7 max-w-full items-center rounded-[7px] border border-white/[0.075] bg-white/[0.05] pl-2.5 text-sm">
            <span className="truncate">{x}</span>
            <button
              type="button"
              disabled={disabled}
              aria-label={t(`移除 ${x}`, `Remove ${x}`)}
              onClick={() => updateMicPolicy({ excluded_processes: list.filter((y) => y !== x) })}
              className="grid h-7 w-6 shrink-0 place-items-center rounded-[7px] text-ink-3 transition-colors hover:text-ink"
            >
              <X className="size-3" />
            </button>
          </span>
        ))}
        <form className="flex items-center gap-1" onSubmit={(e) => { e.preventDefault(); add() }}>
          <input disabled={disabled} spellCheck={false} className="field h-7 w-[176px] px-2.5 text-sm" placeholder={t('进程名或 Bundle ID', 'Process or bundle ID')} aria-label={t('排除的进程', 'Excluded processes')} value={draft} onChange={(e) => setDraft(e.target.value)} />
          <Button type="submit" disabled={disabled || !name}><Plus />{t('添加', 'Add')}</Button>
        </form>
      </div>
    </div>
  )
}

function SpeakerCard() {
  const t = useT()
  const on = app.use((s) => s.prefs.bt_speaker_enabled)
  return (
    <Card>
      <Row label={t('蓝牙虚拟扬声器', 'Bluetooth speaker')} hint={t('让 Mac 的声音可以从手柄扬声器播放', 'Lets this Mac play sound through the controller speaker')}>
        <Switch label={t('蓝牙虚拟扬声器', 'Bluetooth speaker')} checked={on} onChange={(bt_speaker_enabled) => updatePrefs({ bt_speaker_enabled })} />
      </Row>
    </Card>
  )
}
