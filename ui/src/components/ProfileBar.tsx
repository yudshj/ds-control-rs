import { useState } from 'react'
import { CopyPlus, Gamepad2, Globe, Plus, Trash2, Undo2 } from 'lucide-react'
import type { AppProfile } from '../lib/api'
import { useT } from '../lib/i18n'
import { app, live, toast, updateApp, updateProfiles, useEditTarget } from '../lib/store'
import { Button, Dialog, Notice, Switch, cx } from './ui'

/** Chooses which profile the page edits, and manages per-app overrides. */
export function ProfileBar() {
  const t = useT()
  const apps = app.use((s) => s.profiles.apps)
  const editing = app.use((s) => s.editing)
  const front = live.use((s) => s.front_app_bundle_id)
  const target = useEditTarget()
  const [adding, setAdding] = useState(false)

  const tab = (id: string | null, name: string, passthrough = false) => (
    <button
      key={id ?? 'global'}
      type="button"
      role="tab"
      aria-selected={editing === id}
      title={id ?? undefined}
      onClick={() => app.set({ editing: id })}
      className={cx(
        'flex h-8 max-w-[180px] items-center gap-2 rounded-[8px] border px-3 transition-[color,background-color,border-color,box-shadow] duration-150 [&_svg]:size-3.5 [&_svg]:shrink-0',
        editing === id
          ? 'border-ice/40 bg-gradient-to-b from-ice/[0.16] to-ice/[0.08] font-medium text-ink shadow-[inset_0_1px_0_rgb(160_220_255/0.2),0_1px_2px_rgb(0_0_0/0.25)]'
          : 'border-white/[0.075] bg-white/[0.025] text-ink-2 hover:border-white/[0.13] hover:bg-white/[0.055] hover:text-ink',
      )}
    >
      {id === null ? <Globe className={editing === id ? 'text-ice' : 'text-ink-3'} /> : passthrough ? <Gamepad2 className={editing === id ? 'text-ice' : 'text-ink-3'} /> : null}
      <span className="truncate">{name}</span>
      {id !== null && front === id && <span className="size-1.5 shrink-0 rounded-full bg-ok shadow-[0_0_6px_rgb(85_197_140/0.65)]" title={t('当前前台', 'In front')} />}
    </button>
  )

  return (
    <div className="flex flex-col gap-3">
      <div role="tablist" aria-label={t('配置', 'Profiles')} className="flex flex-wrap items-center gap-1.5">
        {tab(null, t('全局', 'Global'))}
        {apps.map((a) => tab(a.bundle_id, a.name, a.passthrough))}
        <Button tone="ghost" className="h-8" onClick={() => setAdding(true)}><Plus />{t('添加 App', 'Add app')}</Button>
      </div>
      {target.app && <AppControls target={target.app} inherited={target.inherited} />}
      {adding && <AddAppDialog onClose={() => setAdding(false)} />}
    </div>
  )
}

function AppControls({ target, inherited }: { target: AppProfile; inherited: boolean }) {
  const t = useT()
  const [removing, setRemoving] = useState(false)
  const remove = () => {
    const { profiles } = app.get()
    updateProfiles({ ...profiles, apps: profiles.apps.filter((a) => a.bundle_id !== target.bundle_id) })
    toast('ok', `已移除 ${target.name}`, `Removed ${target.name}`)
  }
  return (
    <div className="card">
      <div className="flex items-center justify-between gap-4 px-4 py-3">
        <div className="min-w-0">
          <div className="font-medium">{t('游戏直通', 'Game passthrough')}</div>
          <div className="mt-0.5 text-sm text-ink-3">
            {t('该 App 在前台时释放手柄独占并关闭自定义扳机，由游戏直接控制。', 'While this app is in front, the controller is released and trigger effects are off, so the game is in charge.')}
          </div>
        </div>
        <Switch label={t('游戏直通', 'Game passthrough')} checked={target.passthrough} onChange={(passthrough) => updateApp(target.bundle_id, { passthrough })} />
      </div>
      <div className="flex flex-wrap items-center justify-between gap-2 border-t border-white/[0.055] px-4 py-2.5">
        <span className="selectable min-w-0 truncate text-sm text-ink-3">{target.bundle_id}</span>
        <div className="flex gap-2">
          {inherited ? (
            <Button disabled={target.passthrough} onClick={() => updateApp(target.bundle_id, { override_profile: structuredClone(app.get().profiles.global) })}>
              <CopyPlus />{t('单独配置', 'Customize')}
            </Button>
          ) : (
            <Button onClick={() => updateApp(target.bundle_id, { override_profile: null })}><Undo2 />{t('改回沿用全局', 'Use global again')}</Button>
          )}
          <Button tone="danger" onClick={() => setRemoving(true)}><Trash2 />{t('移除', 'Remove')}</Button>
        </div>
      </div>
      {removing && (
        <Dialog
          title={t(`移除 ${target.name}？`, `Remove ${target.name}?`)}
          onClose={() => setRemoving(false)}
          footer={
            <>
              <Button onClick={() => setRemoving(false)}>{t('取消', 'Cancel')}</Button>
              <Button tone="danger" onClick={remove}>{t('移除', 'Remove')}</Button>
            </>
          }
        >
          <p className="text-ink-2">{t('它的单独键位和手感会一并删除，之后沿用全局配置。', 'Its own bindings and feel are deleted, and it will use the global profile.')}</p>
        </Dialog>
      )}
    </div>
  )
}

/** Explains why the controls below are not editable. */
export function InheritNotice() {
  const t = useT()
  const { app: target, inherited } = useEditTarget()
  if (!target || (!inherited && !target.passthrough)) return null
  return target.passthrough ? (
    <Notice icon={<Gamepad2 />} title={t('直通已开启，以下设置在该 App 中不生效', 'Passthrough is on, so nothing below applies in this app')} />
  ) : (
    <Notice icon={<Globe />} title={t(`${target.name} 正在沿用全局配置`, `${target.name} uses the global profile`)}>
      {t('点按“单独配置”后即可修改以下内容。', 'Choose Customize to change anything below.')}
    </Notice>
  )
}

function AddAppDialog({ onClose }: { onClose: () => void }) {
  const t = useT()
  const apps = app.use((s) => s.profiles.apps)
  const recent = app.use((s) => s.lastFrontApp)
  const [name, setName] = useState('')
  const [bundleId, setBundleId] = useState('')
  const [passthrough, setPassthrough] = useState(false)
  const id = bundleId.trim()
  const duplicate = apps.some((a) => a.bundle_id === id)
  const valid = /^[A-Za-z0-9-]+(\.[A-Za-z0-9_-]+)+$/.test(id) && !duplicate
  const guess = (value: string) => value.split('.').pop() ?? value

  const add = () => {
    if (!valid) return
    const { profiles } = app.get()
    const entry: AppProfile = { bundle_id: id, name: name.trim() || guess(id), passthrough, override_profile: null }
    updateProfiles({ ...profiles, apps: [...profiles.apps, entry] })
    app.set({ editing: id })
    onClose()
  }

  return (
    <Dialog
      title={t('添加 App', 'Add app')}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>{t('取消', 'Cancel')}</Button>
          <Button tone="primary" disabled={!valid} onClick={add}>{t('添加', 'Add')}</Button>
        </>
      }
    >
      <form
        className="flex flex-col gap-3.5"
        onSubmit={(e) => {
          e.preventDefault()
          add()
        }}
      >
        <label className="flex flex-col gap-1.5">
          <span className="text-sm text-ink-2">Bundle ID</span>
          <input autoFocus spellCheck={false} autoCapitalize="off" autoCorrect="off" className="field h-8 px-2.5" placeholder="com.example.app" value={bundleId} onChange={(e) => setBundleId(e.target.value)} />
          {duplicate && <span className="text-sm text-warn">{t('这个 App 已经在列表里', 'This app is already in the list')}</span>}
        </label>
        {recent && recent !== id && !apps.some((a) => a.bundle_id === recent) && (
          <Button className="self-start" onClick={() => { setBundleId(recent); setName(guess(recent)) }}>
            {t(`使用刚才的前台 App：${recent}`, `Use the last front app: ${recent}`)}
          </Button>
        )}
        <label className="flex flex-col gap-1.5">
          <span className="text-sm text-ink-2">{t('显示名称', 'Display name')}</span>
          <input className="field h-8 px-2.5" placeholder={id ? guess(id) : t('可选', 'Optional')} value={name} onChange={(e) => setName(e.target.value)} />
        </label>
        <div className="flex items-center justify-between gap-4">
          <div>
            <div>{t('游戏直通', 'Game passthrough')}</div>
            <div className="text-sm text-ink-3">{t('适合自带手柄支持的游戏', 'For games with their own controller support')}</div>
          </div>
          <Switch label={t('游戏直通', 'Game passthrough')} checked={passthrough} onChange={setPassthrough} />
        </div>
        <button type="submit" className="hidden" />
      </form>
    </Dialog>
  )
}
