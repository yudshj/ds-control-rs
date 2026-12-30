import { useRef } from 'react'
import { useT } from '../lib/i18n'
import { live } from '../lib/store'
import { cx } from './ui'

/** Segmented LED meter with low/mid/high colour transition, subtle glow, and falling peak hold. */
export function LevelMeter({ segments = 40, tall }: { segments?: number; tall?: boolean }) {
  const t = useT()
  const s = live.use((x) => x)
  const peak = useRef(0)
  const level = s.mic_open ? s.voice_level : 0
  peak.current = s.mic_open ? Math.max(level, peak.current - 0.012) : 0
  const lit = Math.round(level * segments)
  const top = Math.round(peak.current * segments) - 1
  return (
    <div
      role="meter"
      aria-label={t('人声电平', 'Voice level')}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(level * 100)}
      className={cx(
        'flex w-full items-stretch',
        tall
          ? 'h-8 gap-[3px] rounded-[8px] border border-white/[0.06] bg-well p-1.5 shadow-[inset_0_1px_3px_rgb(0_0_0/0.55)]'
          : 'h-3 gap-[2px]',
      )}
    >
      {Array.from({ length: segments }, (_, i) => {
        const at = i / segments
        const isPeak = i === top && top > 0 && i >= lit
        const on = i < lit || isPeak
        const zone = at > 0.84
          ? 'bg-bad shadow-[0_0_6px_rgb(240_112_122/0.5)]'
          : at > 0.62
            ? 'bg-warn shadow-[0_0_6px_rgb(233_169_74/0.42)]'
            : at > 0.35
              ? 'bg-[#54c7b4] shadow-[0_0_5px_rgb(84_199_180/0.35)]'
              : 'bg-ok shadow-[0_0_5px_rgb(85_197_140/0.38)]'
        return (
          <span
            key={i}
            className={cx(
              'min-w-0 flex-1 rounded-[2px] transition-[background-color,opacity] duration-75',
              on ? zone : 'bg-white/[0.065]',
              isPeak && 'brightness-125',
            )}
          />
        )
      })}
    </div>
  )
}
