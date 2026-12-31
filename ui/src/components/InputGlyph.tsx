import type { ReactNode } from 'react'
import type { InputId } from '../lib/api'
import { cx } from '../lib/cx'

const stroke = { fill: 'none', stroke: 'currentColor', strokeWidth: 1.6, strokeLinecap: 'round', strokeLinejoin: 'round' } as const

/** 16×16 drawings; also reused at scale inside the controller. */
export const GLYPH_PATHS: Partial<Record<InputId, ReactNode>> = {
  cross: <path {...stroke} d="M4 4l8 8M12 4l-8 8" />,
  circle: <circle {...stroke} cx="8" cy="8" r="4.7" />,
  square: <rect {...stroke} x="3.7" y="3.7" width="8.6" height="8.6" rx="0.6" />,
  triangle: <path {...stroke} d="M8 3.2l5.2 9H2.8z" />,
  dpad_up: <path {...stroke} d="M8 12.5v-9M4.5 7L8 3.5 11.5 7" />,
  dpad_down: <path {...stroke} d="M8 3.5v9M4.5 9L8 12.5 11.5 9" />,
  dpad_left: <path {...stroke} d="M12.5 8h-9M7 4.5L3.5 8 7 11.5" />,
  dpad_right: <path {...stroke} d="M3.5 8h9M9 4.5L12.5 8 9 11.5" />,
  create: <path {...stroke} d="M8 3v3.2M4 4.6l1.9 2.3M12 4.6l-1.9 2.3M5 12h6" />,
  options: <path {...stroke} d="M3.5 5h9M3.5 8h9M3.5 11h9" />,
  mute: <path {...stroke} d="M8 2.8a1.8 1.8 0 011.8 1.8v3a1.8 1.8 0 01-3.6 0v-3A1.8 1.8 0 018 2.8zM4 7.6a4 4 0 008 0M8 11.6v1.8M3.4 2.8l9.2 10" />,
  touchpad: <rect {...stroke} x="2" y="4" width="12" height="8" rx="1.6" />,
  touchpad_left: (
    <>
      <path fill="currentColor" d="M3.6 4H8v8H3.6A1.6 1.6 0 012 10.400V5.600A1.600 1.600 0 013.600 4z" />
      <rect {...stroke} x="2" y="4" width="12" height="8" rx="1.6" />
    </>
  ),
  touchpad_right: (
    <>
      <path fill="currentColor" d="M12.400 4H8v8h4.400a1.600 1.600 0 001.600-1.600V5.600A1.600 1.600 0 0012.400 4z" />
      <rect {...stroke} x="2" y="4" width="12" height="8" rx="1.6" />
    </>
  ),
}

export const GLYPH_TEXT: Partial<Record<InputId, string>> = {
  l1: 'L1', r1: 'R1', l2: 'L2', r2: 'R2', l3: 'L3', r3: 'R3', ps: 'PS',
  fn_left: 'Fn L', fn_right: 'Fn R', paddle_left: 'LB', paddle_right: 'RB',
}

export function InputGlyph({ id, active }: { id: InputId; active?: boolean }) {
  const drawing = GLYPH_PATHS[id]
  return (
    <span
      className={cx(
        'grid h-7 w-10 shrink-0 place-items-center rounded-[7px] border text-sm font-semibold tracking-[-0.01em] tabular-nums transition-[color,background-color,border-color,box-shadow]',
        active
          ? 'border-ice/45 bg-gradient-to-b from-ice/[0.2] to-ice/[0.1] text-ice shadow-[inset_0_1px_0_rgb(160_220_255/0.25),0_1px_2px_rgb(0_0_0/0.4)]'
          : 'border-white/[0.11] bg-gradient-to-b from-[#2a2f3b] to-[#1e222b] text-ink shadow-[inset_0_1px_0_rgb(255_255_255/0.12),0_1.5px_0_rgb(0_0_0/0.65),0_2px_3px_rgb(0_0_0/0.3)]',
      )}
    >
      {drawing ? <svg viewBox="0 0 16 16" className="size-4" aria-hidden>{drawing}</svg> : GLYPH_TEXT[id]}
    </span>
  )
}
