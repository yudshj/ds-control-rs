import { useState } from 'react'
import { useT } from '../lib/i18n'
import { cx } from './ui'

type RGB = [number, number, number]
const toHex = (c: RGB) => `#${c.map((v) => Math.round(v).toString(16).padStart(2, '0')).join('')}`
const fromHex = (hex: string): RGB => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)) as RGB

const SWATCHES: { rgb: RGB; name: readonly [string, string] }[] = [
  { rgb: [0, 77, 255], name: ['深蓝', 'Blue'] },
  { rgb: [0, 220, 255], name: ['冰蓝', 'Ice'] },
  { rgb: [0, 255, 120], name: ['绿', 'Green'] },
  { rgb: [255, 115, 0], name: ['橙', 'Orange'] },
  { rgb: [255, 30, 60], name: ['红', 'Red'] },
  { rgb: [170, 60, 255], name: ['紫', 'Purple'] },
  { rgb: [255, 255, 255], name: ['白', 'White'] },
]

export function ColorField({ label, value, onChange, disabled }: { label: string; value: RGB; onChange: (c: RGB) => void; disabled?: boolean }) {
  const t = useT()
  const hex = toHex(value)
  const [draft, setDraft] = useState<string | null>(null)
  return (
    <div className={cx('flex items-center gap-3 transition-opacity', disabled && 'opacity-45')}>
      <div className="hidden gap-1.5 @min-[600px]:flex">
        {SWATCHES.map((s) => {
          const swHex = toHex(s.rgb)
          const selected = swHex === hex
          return (
            <button
              key={s.name[1]}
              type="button"
              disabled={disabled}
              aria-label={t(...s.name)}
              title={t(...s.name)}
              aria-pressed={selected}
              onClick={() => onChange(s.rgb)}
              className={cx(
                'size-[18px] rounded-full ring-offset-2 ring-offset-[#151820] transition-[transform,box-shadow] duration-150 enabled:hover:scale-110',
                selected ? 'scale-105 ring-[1.5px] ring-white/90' : 'ring-1 ring-white/15 hover:ring-white/40',
              )}
              style={{
                background: swHex,
                boxShadow: selected
                  ? `inset 0 1px 1.5px rgb(255 255 255 / 0.4), 0 0 10px ${swHex}55`
                  : 'inset 0 1px 1.5px rgb(255 255 255 / 0.32), 0 1px 2px rgb(0 0 0 / 0.4)',
              }}
            />
          )
        })}
      </div>
      <div className="field flex h-7 items-center gap-2 pl-1.5">
        <label
          className="relative size-4 cursor-pointer overflow-hidden rounded-[4px] ring-1 ring-white/25"
          style={{ background: hex, boxShadow: 'inset 0 1px 1px rgb(255 255 255 / 0.3)' }}
          title={t('打开取色器', 'Open colour picker')}
        >
          <input type="color" aria-label={label} disabled={disabled} value={hex} onChange={(e) => onChange(fromHex(e.target.value))} className="absolute inset-0 size-full opacity-0" />
        </label>
        <input
          aria-label={`${label} HEX`}
          disabled={disabled}
          spellCheck={false}
          maxLength={7}
          value={draft ?? hex.toUpperCase()}
          onChange={(e) => {
            const v = e.target.value
            setDraft(v)
            if (/^#[0-9a-f]{6}$/i.test(v)) onChange(fromHex(v))
          }}
          onBlur={() => setDraft(null)}
          className="w-[66px] bg-transparent font-mono text-sm tabular-nums"
        />
      </div>
    </div>
  )
}
