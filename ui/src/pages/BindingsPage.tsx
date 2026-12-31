import { useEffect, useRef, useState } from 'react'
import { AppWindow, ArrowRight, AudioLines, ChevronDown, CornerDownLeft, Layers, MicVocal, MicOff, Plus, TriangleAlert, Vibrate } from 'lucide-react'
import type { Binding, Profile } from '../lib/api'
import { APP_SWITCHER_BINDING, EFFECT_DEFAULTS, L1_LAYER_BINDINGS } from '../lib/defaults'
import { useT } from '../lib/i18n'
import { ALL_INPUTS, CUES, actionText, bindingSignature, gestureName, inputName, isTrigger, newId } from '../lib/inputs'
import { app, toast, updateProfile, useEditTarget } from '../lib/store'
import { BindingEditor } from '../components/BindingEditor'
import { InputGlyph } from '../components/InputGlyph'
import { KeyCombo } from '../components/KeyRecorder'
import { InheritNotice, ProfileBar } from '../components/ProfileBar'
import { Button, Card, Keycap, Page, Tag, cx } from '../components/ui'

const blank: Omit<Binding, 'id'> = {
  input: 'cross', chord_with: null, gesture: 'tap', trigger_threshold: null,
  action: { kind: 'key_tap', key: 'Return', modifiers: [] }, open_mic: false, haptic: null,
}

/** Adds the binding, or replaces the one with the same input and gesture. */
function upsert(p: Pick<Profile, 'bindings'>, binding: Binding): Binding[] {
  const signature = bindingSignature(binding)
  const at = p.bindings.findIndex((b) => bindingSignature(b) === signature)
  return at < 0 ? [binding, ...p.bindings] : p.bindings.map((b, i) => (i === at ? binding : b))
}

/** Adds the whole L1 layer in its listed order. An L1 + R1 chord that already exists is left alone. */
function withL1Layer(p: Profile): Binding[] {
  const hasSwitcher = p.bindings.some((b) => bindingSignature(b) === bindingSignature(APP_SWITCHER_BINDING))
  const layer = hasSwitcher ? L1_LAYER_BINDINGS : [APP_SWITCHER_BINDING, ...L1_LAYER_BINDINGS]
  // Fresh ids: a default binding may since have been moved to another input under its old id.
  return layer.reduceRight((bindings, b) => upsert({ bindings }, { ...b, id: newId() }), p.bindings)
}

export function BindingsPage() {
  const t = useT()
  const { profile, inherited, app: target } = useEditTarget()
  const [open, setOpen] = useState<string | null>(() => app.get().openBinding)
  const locked = inherited || Boolean(target?.passthrough)

  useEffect(() => app.set({ openBinding: null }), [])

  const applyTemplate = (build: (p: Profile) => Partial<Profile>, zh: string, en: string) => {
    updateProfile(build)
    toast('ok', `已应用：${zh}`, `Applied: ${en}`)
  }
  const add = () => {
    const free = ALL_INPUTS.find((id) => !profile.bindings.some((b) => b.input === id)) ?? 'cross'
    const binding: Binding = { ...blank, id: newId(), input: free, trigger_threshold: free === 'l2' ? 0.35 : free === 'r2' ? 0.9 : null }
    updateProfile((p) => ({ bindings: [binding, ...p.bindings] }))
    setOpen(binding.id)
  }

  const counts = new Map<string, number>()
  for (const b of profile.bindings) counts.set(bindingSignature(b), (counts.get(bindingSignature(b)) ?? 0) + 1)

  const isChord = (b: Binding) => b.gesture === 'chord'
  const groups = [
    { id: 'base', title: t('基础键位', 'Base'), hint: undefined, bindings: profile.bindings.filter((b) => !isChord(b)) },
    {
      id: 'l1',
      title: t('按住 L1 层', 'Hold L1'),
      hint: t('按住 L1 触发编辑、导航与切应用，松开即退出。', 'Hold L1 to edit, navigate and switch apps. Release to leave.'),
      bindings: profile.bindings.filter((b) => isChord(b) && b.input === 'l1'),
    },
    { id: 'chords', title: t('其他组合键', 'Other chords'), hint: undefined, bindings: profile.bindings.filter((b) => isChord(b) && b.input !== 'l1') },
  ].filter((g) => g.bindings.length > 0)

  return (
    <Page
      title={t('键位与配置', 'Bindings')}
      actions={<Button tone="primary" disabled={locked} onClick={add}><Plus />{t('新建绑定', 'New binding')}</Button>}
    >
      <ProfileBar />
      <InheritNotice />
      <fieldset disabled={locked} className={cx('m-0 flex min-w-0 flex-col gap-4 border-0 p-0 transition-opacity', locked && 'opacity-50')}>
        <div className="flex flex-wrap items-center gap-2 rounded-[11px] border border-white/[0.065] bg-white/[0.02] px-3 py-2 shadow-[inset_0_1px_0_rgb(255_255_255/0.035)]">
          <span className="mr-0.5 text-xs font-medium tracking-[0.02em] text-ink-3">{t('快捷模板', 'Templates')}</span>
          <Button
            onClick={() =>
              applyTemplate(
                (p) => ({
                  bindings: upsert(p, { id: newId(), input: 'l2', chord_with: null, gesture: 'hold', trigger_threshold: 0.35, action: { kind: 'key_hold', key: 'Fn', modifiers: [] }, open_mic: true, haptic: 'mic_open' }),
                }),
                'L2 按住 Fn + 同步开麦', 'L2 holds Fn + opens mic',
              )
            }
          >
            <MicVocal className="text-ice" />{t('L2 按住 Fn + 同步开麦', 'L2 holds Fn + mic')}
          </Button>
          <Button
            onClick={() =>
              applyTemplate(
                (p) => ({
                  right_trigger: { ...EFFECT_DEFAULTS.weapon },
                  bindings: upsert(p, { id: newId(), input: 'r2', chord_with: null, gesture: 'tap', trigger_threshold: 0.9, action: { kind: 'key_tap', key: 'Return', modifiers: [] }, open_mic: false, haptic: 'wall_click' }),
                }),
                'R2 二段墙回车', 'R2 wall sends Return',
              )
            }
          >
            <CornerDownLeft className="text-warn" />{t('R2 二段墙回车', 'R2 wall sends Return')}
          </Button>
          <Button
            onClick={() =>
              applyTemplate(
                (p) => ({ bindings: upsert(p, { ...blank, id: newId(), input: 'mute', action: { kind: 'toggle_mic' }, haptic: 'mic_open' }) }),
                '静音键切换麦克风', 'Mute toggles mic',
              )
            }
          >
            <MicOff className="text-ink-2" />{t('静音键切换麦克风', 'Mute toggles mic')}
          </Button>
          <Button
            onClick={() =>
              applyTemplate(
                (p) => ({ bindings: upsert(p, { ...blank, id: newId(), input: 'l1', gesture: 'chord', chord_with: 'r1', action: { kind: 'app_switcher' }, haptic: 'scroll_tick' }) }),
                'L1 + R1 切换应用 (⌘+Tab)', 'L1 + R1 app switcher (⌘+Tab)',
              )
            }
          >
            <AppWindow className="text-[#c4b5fd]" />{t('L1 + R1 切换应用 (⌘+Tab)', 'L1 + R1 app switcher (⌘+Tab)')}
          </Button>
          <Button onClick={() => applyTemplate((p) => ({ bindings: withL1Layer(p) }), 'L1 编辑与导航层', 'L1 Edit & Nav')}>
            <Layers className="text-ice" />{t('L1 编辑与导航层', 'L1 Edit & Nav')}
          </Button>
        </div>

        {groups.length === 0 && (
          <Card>
            <div className="px-4 py-10 text-center text-ink-3">{t('还没有绑定。新建一个，或从上面的模板开始。', 'No bindings yet. Create one, or start from a template above.')}</div>
          </Card>
        )}
        {groups.map((g) => (
          <Card key={g.id} title={g.title} hint={g.hint} trailing={<span className="text-sm text-ink-3 tabular-nums">{g.bindings.length}</span>}>
            {g.bindings.map((b) => (
              <BindingRow
                key={b.id}
                binding={b}
                open={open === b.id && !locked}
                duplicate={(counts.get(bindingSignature(b)) ?? 0) > 1}
                onToggle={() => setOpen(open === b.id ? null : b.id)}
              />
            ))}
          </Card>
        ))}
      </fieldset>
    </Page>
  )
}

function BindingRow({ binding, open, duplicate, onToggle }: { binding: Binding; open: boolean; duplicate: boolean; onToggle: () => void }) {
  const t = useT()
  const ref = useRef<HTMLDivElement>(null)
  const { action } = binding
  const cue = CUES.find((c) => c.value === binding.haptic)

  useEffect(() => {
    if (open) ref.current?.scrollIntoView({ block: 'nearest', behavior: 'smooth' })
  }, [open])

  return (
    <div ref={ref} className={cx('relative border-t border-white/[0.055] first:border-t-0', open && 'bg-white/[0.015]')}>
      {open && <span className="pointer-events-none absolute inset-y-0 left-0 w-[2px] bg-ice/75" aria-hidden />}
      <button
        type="button"
        aria-expanded={open}
        onClick={onToggle}
        className={cx(
          'flex h-12 w-full min-w-0 items-center gap-3 px-4 text-left transition-colors enabled:hover:bg-white/[0.03] -outline-offset-2!',
          open && 'bg-white/[0.025]',
        )}
      >
        <span className="flex w-[166px] shrink-0 items-center gap-2 @min-[680px]:w-[196px] @min-[680px]:gap-2.5">
          <InputGlyph id={binding.input} active={open} />
          {binding.gesture === 'chord' && binding.chord_with ? (
            <>
              <span className="-mx-0.5 text-xs font-semibold text-ink-3">+</span>
              <InputGlyph id={binding.chord_with} active={open} />
            </>
          ) : (
            <span className="min-w-0">
              <span className="block truncate">{inputName(binding.input, t)}</span>
            </span>
          )}
        </span>
        <span className="w-[70px] shrink-0 truncate text-sm text-ink-2 @min-[680px]:w-[78px]">
          {gestureName(binding.gesture, t)}
          {isTrigger(binding.input) && binding.trigger_threshold !== null && (
            <span className="ml-1 text-ink-3 tabular-nums">{Math.round(binding.trigger_threshold * 100)}%</span>
          )}
        </span>
        <ArrowRight className="size-3.5 shrink-0 text-ink-3" />
        <span className="flex min-w-0 flex-1 items-center gap-2 overflow-hidden">
          {action.kind === 'key_tap' || action.kind === 'key_hold' ? (
            <>
              <KeyCombo keyName={action.key} modifiers={action.modifiers} />
              {action.kind === 'key_hold' && <span className="truncate text-sm text-ink-3">{t('按住', 'held')}</span>}
            </>
          ) : action.kind === 'app_switcher' ? (
            <>
              <Tag tone="violet"><AppWindow />{t('切换应用', 'App switcher')}</Tag>
              <span className="inline-flex shrink-0 items-center gap-1">
                <Keycap>⌘</Keycap>
                <Keycap>Tab</Keycap>
              </span>
            </>
          ) : (
            <span className={cx('truncate', action.kind === 'none' && 'text-ink-3')}>{actionText(action, t)}</span>
          )}
        </span>
        {duplicate && <Tag tone="warn" title={t('有另一个绑定使用相同的输入和触发方式', 'Another binding uses the same input and gesture')}><TriangleAlert />{t('重复', 'Duplicate')}</Tag>}
        {binding.open_mic && <Tag tone="ice"><AudioLines />{t('同步开麦', 'Opens mic')}</Tag>}
        {cue && <Vibrate className="size-3.5 shrink-0 text-ink-3" aria-label={t(`触觉：${cue.label[0]}`, `Haptic: ${cue.label[1]}`)} />}
        <ChevronDown className={cx('size-3.5 shrink-0 text-ink-3 transition-transform', open && 'rotate-180')} />
      </button>
      {open && (
        <BindingEditor
          binding={binding}
          onChange={(next) => updateProfile((p) => ({ bindings: p.bindings.map((b) => (b.id === next.id ? next : b)) }))}
          onDelete={() => updateProfile((p) => ({ bindings: p.bindings.filter((b) => b.id !== binding.id) }))}
          onDone={onToggle}
        />
      )}
    </div>
  )
}
