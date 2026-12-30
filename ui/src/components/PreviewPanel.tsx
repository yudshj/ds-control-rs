import { useEffect, useState } from 'react'
import { ChevronDown, FlaskConical } from 'lucide-react'
import { useT } from '../lib/i18n'
import { scenario } from '../lib/mock'
import type { Scenario } from '../lib/mock'
import { app, refreshDriver, refreshPermissions } from '../lib/store'
import { Select, Switch, cx } from './ui'

/** Browser preview only: switches between situations that otherwise need real hardware. */
export function PreviewPanel() {
  const t = useT()
  const apps = app.use((s) => s.profiles.apps)
  const [open, setOpen] = useState(false)
  const driver = app.use((s) => s.driver)
  const permissions = app.use((s) => s.permissions)
  const [state, setState] = useState<Scenario>({ ...scenario })
  // Installing, cleaning up or granting access elsewhere also changes the scenario.
  useEffect(() => setState({ ...scenario }), [driver, permissions])
  const patch = (p: Partial<Scenario>) => {
    Object.assign(scenario, p)
    setState({ ...scenario })
    void refreshDriver()
    void refreshPermissions()
  }
  const toggles: [keyof Scenario, string][] = [
    ['demo', t('自动演示', 'Auto demo')],
    ['driverInstalled', t('驱动已安装', 'Driver installed')],
    ['legacyDriver', t('旧版驱动冲突', 'Legacy driver')],
  ]
  return (
    <div className="mx-2.5 mb-2.5 rounded-[9px] border border-white/[0.07] bg-white/[0.02]">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="flex h-8 w-full items-center gap-2 px-2.5 text-sm text-ink-2 hover:text-ink"
      >
        <FlaskConical className="size-3.5 text-ink-3" />
        <span className="flex-1 text-left">{t('浏览器预览', 'Browser preview')}</span>
        <ChevronDown className={cx('size-3 transition-transform', !open && 'rotate-180')} />
      </button>
      {open && (
        <div className="flex flex-col gap-2 px-2.5 pt-1 pb-2.5 text-sm">
          <Select label={t('连接', 'Link')} value={state.link} onChange={(v) => patch({ link: v as Scenario['link'] })}>
            <option value="dual">{t('USB + 蓝牙', 'USB + Bluetooth')}</option>
            <option value="bluetooth">{t('蓝牙', 'Bluetooth')}</option>
            <option value="usb">USB</option>
            <option value="none">{t('未连接', 'Disconnected')}</option>
          </Select>
          <Select label={t('前台 App', 'Front app')} value={state.frontApp ?? ''} onChange={(v) => patch({ frontApp: v || null })}>
            <option value="">{t('前台：其他 App', 'Front: other app')}</option>
            {apps.map((a) => <option key={a.bundle_id} value={a.bundle_id}>{a.name}</option>)}
          </Select>
          {toggles.map(([key, label]) => (
            <div key={key} className="flex items-center justify-between gap-2 text-ink-2">
              <span className="truncate">{label}</span>
              <Switch label={label} checked={Boolean(state[key])} onChange={(v) => patch({ [key]: v })} />
            </div>
          ))}
          <div className="flex items-center justify-between gap-2 text-ink-2">
            <span className="truncate">{t('系统权限', 'Permissions')}</span>
            <Switch
              label={t('系统权限', 'Permissions')}
              checked={state.accessibility && state.inputMonitoring}
              onChange={(v) => patch({ accessibility: v, inputMonitoring: v })}
            />
          </div>
        </div>
      )}
    </div>
  )
}
