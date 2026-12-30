import { useRef } from 'react'
import type { KeyboardEvent, PointerEvent } from 'react'
import { Play } from 'lucide-react'
import { api } from '../lib/api'
import type { TriggerEffectConfig, TriggerSide } from '../lib/api'
import { EFFECT_DEFAULTS } from '../lib/defaults'
import { useT } from '../lib/i18n'
import { attempt, live, updateProfile, useEditTarget } from '../lib/store'
import { Button, Card, Select, SliderRow, cx } from './ui'

type Mode = TriggerEffectConfig['mode']

/** Resistance per tenth of travel, 0–8, for drawing any mode on one chart. */
function resistance(effect: TriggerEffectConfig): number[] {
  return Array.from({ length: 10 }, (_, i) => {
    switch (effect.mode) {
      case 'off':
        return 0
      case 'linear':
        return i >= effect.start ? effect.strength : 0
      case 'weapon':
        return i >= effect.start && i <= effect.end ? effect.strength : 0
      case 'multi_zone':
        return effect.strengths[i] ?? 0
      case 'vibration':
        return i >= effect.position ? effect.amplitude : 0
    }
  })
}

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v))

export function TriggerCard({ side }: { side: TriggerSide }) {
  const t = useT()
  const { profile } = useEditTarget()
  const connected = live.use((s) => s.connected)
  const field = side === 'left' ? 'left_trigger' : 'right_trigger'
  const input = side === 'left' ? 'l2' : 'r2'
  const effect = profile[field]
  // Remembers each mode's values, so trying another mode loses nothing.
  const drafts = useRef<Partial<Record<Mode, TriggerEffectConfig>>>({})

  const set = (next: TriggerEffectConfig) => {
    drafts.current[effect.mode] = effect
    updateProfile(() => ({ [field]: next }))
  }
  const thresholds = profile.bindings.flatMap((b) => (b.input === input && b.trigger_threshold !== null ? [b.trigger_threshold] : []))
  const presets: [string, TriggerEffectConfig][] = [
    [t('轻柔阻尼', 'Soft damping'), EFFECT_DEFAULTS.linear],
    [t('二段保险墙', 'Two-stage wall'), EFFECT_DEFAULTS.weapon],
    [t('关闭', 'Off'), EFFECT_DEFAULTS.off],
  ]
  const same = (a: TriggerEffectConfig) => a.mode === effect.mode && resistance(a).join() === resistance(effect).join()

  return (
    <Card
      title={t(side === 'left' ? 'L2 扳机' : 'R2 扳机', side === 'left' ? 'L2 trigger' : 'R2 trigger')}
      trailing={
        <Button disabled={!connected} onClick={() => void attempt(() => api.previewTrigger(side, effect))}><Play />{t('试手感', 'Try it')}</Button>
      }
    >
      <div className="px-4 pb-3">
        <ForceChart
          input={input}
          effect={effect}
          thresholds={thresholds}
          onChange={effect.mode === 'multi_zone' ? (strengths) => set({ mode: 'multi_zone', strengths }) : undefined}
        />
        <div className="mt-3 flex items-center gap-2">
          <Select label={t('模式', 'Mode')} value={effect.mode} onChange={(m) => set(drafts.current[m as Mode] ?? structuredClone(EFFECT_DEFAULTS[m as Mode]))} className="min-w-0 flex-1">
            <option value="off">{t('关闭', 'Off')}</option>
            <option value="linear">{t('线性阻尼', 'Linear')}</option>
            <option value="weapon">{t('段落墙', 'Weapon wall')}</option>
            <option value="multi_zone">{t('10 区间自定义', '10 custom zones')}</option>
            <option value="vibration">{t('震动', 'Vibration')}</option>
          </Select>
        </div>
        <div className="mt-2 flex flex-wrap gap-1.5">
          {presets.map(([label, preset]) => (
            <button
              key={label}
              type="button"
              aria-pressed={same(preset)}
              onClick={() => set(structuredClone(preset))}
              className={cx(
                'h-6 rounded-full border px-2.5 text-sm whitespace-nowrap transition-[color,background-color,border-color,box-shadow] duration-150',
                same(preset)
                  ? 'border-ice/45 bg-gradient-to-b from-ice/[0.18] to-ice/[0.09] font-medium text-ice shadow-[inset_0_1px_0_rgb(160_220_255/0.22)]'
                  : 'border-white/[0.09] bg-white/[0.02] text-ink-2 hover:border-white/[0.16] hover:bg-white/[0.055] hover:text-ink',
              )}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      <div className="min-h-[108px] border-t border-white/[0.055] py-1">
        {effect.mode === 'off' && <p className="px-4 py-3 text-sm text-ink-3">{t('扳机保持原始手感，没有额外阻力。', 'The trigger moves freely, with no added resistance.')}</p>}
        {effect.mode === 'linear' && (
          <>
            <SliderRow label={t('起始位置', 'Start')} display={`${effect.start}`} value={effect.start} min={0} max={9} step={1} onChange={(start) => set({ ...effect, start })} />
            <SliderRow label={t('阻力', 'Strength')} display={`${effect.strength} / 8`} value={effect.strength} min={1} max={8} step={1} onChange={(strength) => set({ ...effect, strength })} />
          </>
        )}
        {effect.mode === 'weapon' && (
          <>
            <SliderRow label={t('墙的起点', 'Wall start')} display={`${effect.start}`} value={effect.start} min={2} max={7} step={1} onChange={(start) => set({ ...effect, start, end: Math.max(effect.end, start + 1) })} />
            <SliderRow label={t('墙的终点', 'Wall end')} display={`${effect.end}`} value={effect.end} min={3} max={8} step={1} onChange={(end) => set({ ...effect, end, start: Math.min(effect.start, end - 1) })} />
            <SliderRow label={t('阻力', 'Strength')} display={`${effect.strength} / 8`} value={effect.strength} min={1} max={8} step={1} onChange={(strength) => set({ ...effect, strength })} />
          </>
        )}
        {effect.mode === 'multi_zone' && <p className="px-4 py-3 text-sm text-ink-3">{t('在图上拖动即可调整每个区间。选中柱子后也可以用方向键微调。', 'Drag on the chart to shape each zone, or focus a bar and use the arrow keys.')}</p>}
        {effect.mode === 'vibration' && (
          <>
            <SliderRow label={t('起始位置', 'Start')} display={`${effect.position}`} value={effect.position} min={0} max={9} step={1} onChange={(position) => set({ ...effect, position })} />
            <SliderRow label={t('幅度', 'Amplitude')} display={`${effect.amplitude} / 8`} value={effect.amplitude} min={0} max={8} step={1} onChange={(amplitude) => set({ ...effect, amplitude })} />
            <SliderRow label={t('频率', 'Frequency')} display={`${effect.frequency} Hz`} value={effect.frequency} min={1} max={255} step={1} onChange={(frequency) => set({ ...effect, frequency })} />
          </>
        )}
      </div>
    </Card>
  )
}

/** Travel runs left to right, resistance upward. Editable only in the 10-zone mode. */
function ForceChart({ input, effect, thresholds, onChange }: {
  input: 'l2' | 'r2'
  effect: TriggerEffectConfig
  thresholds: number[]
  onChange?: (strengths: number[]) => void
}) {
  const t = useT()
  const ref = useRef<HTMLDivElement>(null)
  const values = resistance(effect)
  const travel = live.use((s) => s[input])

  const paint = (e: PointerEvent) => {
    const box = ref.current?.getBoundingClientRect()
    if (!box || !onChange) return
    const zone = clamp(Math.floor(((e.clientX - box.left) / box.width) * 10), 0, 9)
    const strength = clamp(Math.round((1 - (e.clientY - box.top) / box.height) * 8), 0, 8)
    if (values[zone] !== strength) onChange(values.map((v, i) => (i === zone ? strength : v)))
  }
  const nudge = (e: KeyboardEvent, zone: number) => {
    const step = { ArrowUp: 1, ArrowRight: 1, ArrowDown: -1, ArrowLeft: -1 }[e.key]
    if (!step || !onChange) return
    e.preventDefault()
    onChange(values.map((v, i) => (i === zone ? clamp(v + step, 0, 8) : v)))
  }

  return (
    <div>
      <div
        ref={ref}
        className={cx(
          'relative h-[108px] touch-none overflow-hidden rounded-[9px] border border-white/[0.075] bg-well shadow-[inset_0_1px_4px_rgb(0_0_0/0.5)]',
          onChange && 'cursor-ns-resize',
        )}
        onPointerDown={(e) => {
          if (!onChange || (e.currentTarget.closest('fieldset') as HTMLFieldSetElement | null)?.disabled) return
          e.currentTarget.setPointerCapture(e.pointerId)
          paint(e)
        }}
        onPointerMove={(e) => e.currentTarget.hasPointerCapture(e.pointerId) && paint(e)}
      >
        {/* Precision reference grid (25% / 50% / 75% resistance) */}
        <div aria-hidden className="pointer-events-none absolute inset-0">
          {[25, 50, 75].map((pct) => (
            <div key={pct} className="absolute inset-x-0 border-t border-white/[0.045]" style={{ bottom: `${pct}%` }} />
          ))}
          {travel > 0.01 && (
            <div
              className="absolute inset-y-0 left-0 bg-gradient-to-r from-ice/[0.03] to-ice/[0.12]"
              style={{ width: `${travel * 100}%` }}
            />
          )}
        </div>
        <div className="absolute inset-0 flex items-end gap-[3px] px-[3px] pt-1.5">
          {values.map((v, i) => {
            const hit = travel * 10 > i
            const zero = v === 0
            return (
              <div
                key={i}
                role={onChange ? 'slider' : undefined}
                tabIndex={onChange ? 0 : undefined}
                aria-label={onChange ? t(`区间 ${i + 1}`, `Zone ${i + 1}`) : undefined}
                aria-valuemin={onChange ? 0 : undefined}
                aria-valuemax={onChange ? 8 : undefined}
                aria-valuenow={onChange ? v : undefined}
                onKeyDown={(e) => nudge(e, i)}
                className="flex h-full min-w-0 flex-1 items-end rounded-[3px] -outline-offset-2!"
              >
                <div
                  className="w-full rounded-t-[3px] transition-[height,opacity] duration-100"
                  style={{
                    height: zero ? 2 : `${(v / 8) * 94}%`,
                    opacity: zero ? 0.3 : 1,
                    background: zero
                      ? 'rgb(255 255 255 / 0.22)'
                      : hit
                        ? 'linear-gradient(180deg, #86ccff 0%, #2f8fe8 100%)'
                        : 'linear-gradient(180deg, rgb(98 184 255 / 0.54) 0%, rgb(47 143 232 / 0.16) 100%)',
                    boxShadow: zero
                      ? undefined
                      : hit
                        ? 'inset 0 1.5px 0 rgb(255 255 255 / 0.55), 0 0 10px rgb(98 184 255 / 0.25)'
                        : 'inset 0 1.5px 0 rgb(160 220 255 / 0.55)',
                    maskImage: effect.mode === 'vibration' ? 'repeating-linear-gradient(0deg, #000 0 3px, transparent 3px 5px)' : undefined,
                  }}
                />
              </div>
            )
          })}
        </div>
        {thresholds.map((x, i) => (
          <div key={i} className="pointer-events-none absolute inset-y-0 border-l border-dashed border-warn/85" style={{ left: `${x * 100}%` }} title={t('触发阈值', 'Threshold')}>
            <span className="absolute top-0 -left-[3.5px] h-1.5 w-1.5 rounded-b-full bg-warn shadow-[0_0_6px_rgb(233_169_74/0.7)]" />
          </div>
        ))}
        {travel > 0.01 && (
          <div
            className="pointer-events-none absolute inset-y-0 w-[1.5px] bg-white/90 shadow-[0_0_8px_rgb(98_184_255/0.8)]"
            style={{ left: `${travel * 100}%` }}
          />
        )}
      </div>
      <div className="mt-1.5 flex justify-between text-xs text-ink-3">
        <span>{t('松开', 'Released')}</span>
        {thresholds.length > 0 && (
          <span className="flex items-center gap-1.5"><span className="h-2.5 border-l border-dashed border-warn" />{t('触发点', 'Fires here')}</span>
        )}
        <span>{t('按到底', 'Fully pressed')}</span>
      </div>
    </div>
  )
}
