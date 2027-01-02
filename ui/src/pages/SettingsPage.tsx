import { useEffect, useRef, useState } from 'react'
import { Check, Copy, Download, FileUp, RotateCcw, Upload } from 'lucide-react'
import { api, errorMessage, isTauriEnv } from '../lib/api'
import type { PermissionKind } from '../lib/api'
import { useT } from '../lib/i18n'
import { app, applyBundle, attempt, flushSaves, refreshPermissions, toast, updatePrefs } from '../lib/store'
import { Button, Card, Dialog, Dot, Page, Row, Segmented, SliderRow, Switch, Tag } from '../components/ui'

export function SettingsPage() {
  const t = useT()
  const language = app.use((s) => s.prefs.language)
  const login = app.use((s) => s.prefs.launch_at_login)
  const tray = app.use((s) => s.prefs.minimize_to_tray)
  return (
    <Page title={t('通用设置', 'Settings')}>
      <Card>
        <Row label={t('语言', 'Language')}>
          <Segmented
            label={t('语言', 'Language')}
            value={language}
            options={[
              { value: 'system', label: t('跟随系统', 'System') },
              { value: 'zh-Hans', label: '简体中文' },
              { value: 'en', label: 'English' },
            ]}
            onChange={(next) => updatePrefs({ language: next })}
          />
        </Row>
        <Row label={t('登录时启动', 'Open at login')}>
          <Switch label={t('登录时启动', 'Open at login')} checked={login} onChange={(launch_at_login) => updatePrefs({ launch_at_login })} />
        </Row>
        <Row label={t('关闭窗口后留在菜单栏', 'Stay in the menu bar when closed')} hint={t('手柄控制会继续工作', 'The controller keeps working')}>
          <Switch label={t('关闭窗口后留在菜单栏', 'Stay in the menu bar when closed')} checked={tray} onChange={(minimize_to_tray) => updatePrefs({ minimize_to_tray })} />
        </Row>
      </Card>
      <IdlePowerOffCard />
      <PermissionsCard />
      <ConfigCard />
    </Page>
  )
}

function IdlePowerOffCard() {
  const t = useT()
  const on = app.use((s) => s.prefs.idle_power_off_enabled)
  const minutes = app.use((s) => s.prefs.idle_power_off_minutes)
  const title = t('空闲自动关闭手柄', 'Power off when idle')
  return (
    <Card
      title={title}
      hint={t('蓝牙手柄一段时间没有操作后自动关机，短按 PS 键重新连接。', 'Turns a Bluetooth controller off after it has been left unused. Press the PS button to reconnect.')}
      trailing={<Switch label={title} checked={on} onChange={(idle_power_off_enabled) => updatePrefs({ idle_power_off_enabled })} />}
    >
      <div className="border-t border-white/[0.055] py-1">
        <SliderRow
          disabled={!on}
          label={t('空闲时间', 'Idle time')}
          hint={t('麦克风或扬声器在用时不会关机；USB 连接时不生效。', 'Never while the microphone or speaker is in use, and not over USB.')}
          display={t(`${minutes} 分钟`, `${minutes} min`)}
          value={minutes}
          min={1}
          max={60}
          step={1}
          onChange={(value) => updatePrefs({ idle_power_off_minutes: Math.round(value) })}
        />
      </div>
    </Card>
  )
}

function PermissionsCard() {
  const t = useT()
  const granted = app.use((s) => s.permissions)
  // The user grants these in System Settings, so keep checking while the page is visible.
  useEffect(() => {
    const check = () => document.visibilityState === 'visible' && void refreshPermissions().catch(() => undefined)
    check()
    const timer = setInterval(check, 1500)
    return () => clearInterval(timer)
  }, [])
  const items: { kind: PermissionKind; title: string; why: string }[] = [
    { kind: 'accessibility', title: t('辅助功能', 'Accessibility'), why: t('用于发送按键、移动指针和滚动', 'To send keys, move the pointer and scroll') },
    { kind: 'input_monitoring', title: t('输入监控', 'Input Monitoring'), why: t('用于读取手柄输入', 'To read the controller') },
  ]
  return (
    <Card title={t('系统权限', 'macOS permissions')}>
      <div className="border-t border-white/[0.055]">
        {items.map(({ kind, title, why }) => (
          <Row key={kind} label={title} hint={why}>
            <Tag tone={granted[kind] ? 'ok' : 'warn'} className="mr-1 h-6 px-2">
              <Dot tone={granted[kind] ? 'ok' : 'warn'} />
              {granted[kind] ? t('已允许', 'Allowed') : t('未允许', 'Not allowed')}
            </Tag>
            <Button tone={granted[kind] ? 'plain' : 'primary'} onClick={() => void attempt(() => api.openPermissionSettings(kind))}>
              {t('打开系统设置', 'Open System Settings')}
            </Button>
          </Row>
        ))}
      </div>
    </Card>
  )
}

function ConfigCard() {
  const t = useT()
  const [exported, setExported] = useState<string | null>(null)
  const [importing, setImporting] = useState(false)
  const [resetting, setResetting] = useState(false)
  const [busy, setBusy] = useState(false)

  const exportConfig = () =>
    attempt(async () => {
      await flushSaves()
      setExported(await api.exportConfigJson())
    })
  const reset = async () => {
    setBusy(true)
    await flushSaves()
    const bundle = await attempt(api.resetDefaults)
    setBusy(false)
    setResetting(false)
    if (!bundle) return
    applyBundle(bundle)
    toast('ok', '已恢复默认设置', 'Defaults restored')
  }

  return (
    <Card title={t('配置', 'Configuration')}>
      <div className="border-t border-white/[0.055]">
        <Row label={t('导入与导出', 'Import and export')} hint={t('以 JSON 保存全部设置、键位和手感', 'All settings, bindings and feel, as JSON')}>
          <Button onClick={() => setImporting(true)}><Upload />{t('导入', 'Import')}</Button>
          <Button onClick={() => void exportConfig()}><Download />{t('导出', 'Export')}</Button>
        </Row>
        <Row label={t('恢复默认设置', 'Restore defaults')}>
          <Button tone="danger" onClick={() => setResetting(true)}><RotateCcw />{t('恢复默认', 'Restore')}</Button>
        </Row>
      </div>
      {exported !== null && <ExportDialog json={exported} onClose={() => setExported(null)} />}
      {importing && <ImportDialog onClose={() => setImporting(false)} />}
      {resetting && (
        <Dialog
          title={t('恢复默认设置？', 'Restore defaults?')}
          onClose={() => !busy && setResetting(false)}
          footer={
            <>
              <Button disabled={busy} onClick={() => setResetting(false)}>{t('取消', 'Cancel')}</Button>
              <Button tone="danger" busy={busy} onClick={() => void reset()}>{t('恢复默认', 'Restore')}</Button>
            </>
          }
        >
          <p className="text-ink-2">{t('全部设置、键位和 App 配置都会被替换，无法撤销。可以先导出一份备份。', 'All settings, bindings and app profiles are replaced. This can’t be undone, so export a copy first if you need it.')}</p>
        </Dialog>
      )}
    </Card>
  )
}

function ExportDialog({ json, onClose }: { json: string; onClose: () => void }) {
  const t = useT()
  const area = useRef<HTMLTextAreaElement>(null)
  const [copied, setCopied] = useState(false)
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(json)
      setCopied(true)
    } catch {
      // Clipboard API refused: fall back to the selection.
      area.current?.select()
      if (document.execCommand('copy')) setCopied(true)
      else toast('bad', '未能复制，请手动选中文本复制', 'Couldn’t copy. Select the text and copy it yourself.')
    }
  }
  const download = () => {
    const url = URL.createObjectURL(new Blob([json], { type: 'application/json' }))
    const a = document.createElement('a')
    a.href = url
    a.download = 'ds-control.json'
    a.click()
    URL.revokeObjectURL(url)
  }
  return (
    <Dialog
      title={t('导出配置', 'Export configuration')}
      width={560}
      onClose={onClose}
      footer={
        <>
          {/* WKWebView has no download handling, so saving a file is offered in browsers only. */}
          {!isTauriEnv() && <Button onClick={download}><Download />{t('存为文件', 'Save file')}</Button>}
          <Button tone="primary" onClick={() => void copy()}>{copied ? <Check /> : <Copy />}{copied ? t('已复制', 'Copied') : t('复制 JSON', 'Copy JSON')}</Button>
        </>
      }
    >
      <textarea ref={area} readOnly value={json} aria-label="JSON" className="field block h-[300px] w-full resize-none p-3 font-mono text-xs leading-[17px]" />
    </Dialog>
  )
}

function ImportDialog({ onClose }: { onClose: () => void }) {
  const t = useT()
  const [text, setText] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const file = useRef<HTMLInputElement>(null)
  const run = async () => {
    setBusy(true)
    setError('')
    try {
      JSON.parse(text)
      await flushSaves()
      applyBundle(await api.importConfigJson(text))
      toast('ok', '配置已导入', 'Configuration imported')
      onClose()
    } catch (e) {
      setError(errorMessage(e))
      setBusy(false)
    }
  }
  return (
    <Dialog
      title={t('导入配置', 'Import configuration')}
      width={560}
      onClose={() => !busy && onClose()}
      footer={
        <>
          <Button className="mr-auto" onClick={() => file.current?.click()}><FileUp />{t('选择文件', 'Choose file')}</Button>
          <Button disabled={busy} onClick={onClose}>{t('取消', 'Cancel')}</Button>
          <Button tone="primary" busy={busy} disabled={!text.trim()} onClick={() => void run()}>{t('导入并替换', 'Import and replace')}</Button>
        </>
      }
    >
      <p className="mb-2.5 text-ink-2">{t('粘贴 JSON 或选择文件。现有配置会被替换。', 'Paste JSON or choose a file. It replaces your current configuration.')}</p>
      <textarea autoFocus spellCheck={false} value={text} onChange={(e) => { setText(e.target.value); setError('') }} aria-label="JSON" className="field block h-[240px] w-full resize-none p-3 font-mono text-xs leading-[17px]" />
      {error && <p role="alert" className="selectable mt-2 text-sm [overflow-wrap:anywhere] text-bad">{t('未能导入：', 'Couldn’t import: ')}{error}</p>}
      <input
        ref={file}
        type="file"
        accept=".json,application/json"
        className="hidden"
        onChange={(e) => {
          const picked = e.target.files?.[0]
          if (picked) void picked.text().then((x) => { setText(x); setError('') })
          e.target.value = ''
        }}
      />
    </Dialog>
  )
}
