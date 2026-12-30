import { memo, useMemo, useState } from 'react'
import type { MouseEvent, ReactNode } from 'react'
import { isTauriEnv } from '../lib/api'
import type { InputId, LiveStatus } from '../lib/api'
import { mockPress } from '../lib/mock'
import { app, live } from '../lib/store'
import { GLYPH_PATHS } from './InputGlyph'

/* Geometry: about 3.6 units per millimetre of a real DualSense, centred on x = 320.
 * Outlines are described once for the left half and mirrored, so both sides match exactly. */

type Seg = [number, number, number, number, number, number]
const CX = 320
const m = (x: number) => CX * 2 - x

/** Closed outline symmetric about x = 320, from the top centre to the bottom centre. */
function symmetric(topY: number, half: Seg[]): string {
  let d = `M${CX},${topY}`
  for (const s of half) d += `C${s.join(',')}`
  for (let i = half.length - 1; i >= 0; i--) {
    const [c1x, c1y, c2x, c2y] = half[i]
    const [ex, ey] = i > 0 ? [half[i - 1][4], half[i - 1][5]] : [CX, topY]
    d += `C${m(c2x)},${c2y},${m(c1x)},${c1y},${m(ex)},${ey}`
  }
  return `${d}Z`
}

const BODY = symmetric(80, [
  [280, 80, 240, 80, 206, 80],
  [194, 80, 186, 72, 168, 71],
  [138, 69, 112, 74, 98, 94],
  [78, 124, 62, 174, 50, 224],
  [38, 276, 24, 344, 29, 392],
  [33, 430, 58, 452, 86, 445],
  [112, 438, 124, 410, 138, 382],
  [152, 354, 166, 340, 194, 337],
  [232, 333, 280, 333, 320, 333],
])
const CENTRE = symmetric(190, [
  [285, 190, 250, 190, 222, 190],
  [190, 196, 172, 226, 168, 262],
  [163, 306, 142, 336, 118, 378],
  [104, 404, 96, 430, 92, 470],
  [150, 480, 250, 480, 320, 480],
])
const TOUCHPAD =
  'M214,80 H426 Q433,80 432.3,87 L421,190 Q419,205 404,205 H236 Q221,205 219,190 L207.7,87 Q207,80 214,80Z'
const LIGHT_LEFT = 'M200.5,88 L212.500,192 Q214,205 224,209'
const LIGHT_RIGHT = 'M439.5,88 L427.500,192 Q426,205 416,209'
const L1 = 'M96,100 C104,66 132,50 168,50 C186,50 196,58 199,84 Z'
const L2 = 'M106,67 C103,38 118,9 152,8 C182,7 195,26 195,53 C168,43 131,46 106,67Z'
const PADDLE = 'M140,392 C150,366 162,354 184,350 L190,360 C172,366 162,378 152,398Z'
const DPAD_ARM = 'M-11,-43 Q-11,-46 -8,-46 H8 Q11,-46 11,-43 V-22 L0,-10 L-11,-22Z'

const FACE = { x: 507, y: 185, gap: 37, r: 18 }
const STICK = { left: 223, right: 417, y: 268, travel: 13 }

const FACE_BUTTONS: [InputId, number, number][] = [
  ['triangle', 0, -1], ['circle', 1, 0], ['cross', 0, 1], ['square', -1, 0],
]
const DPAD: [InputId, number][] = [['dpad_up', 0], ['dpad_right', 90], ['dpad_down', 180], ['dpad_left', 270]]

const LINE = 'rgb(255 255 255 / 0.17)'
const LINE_SUBTLE = 'rgb(255 255 255 / 0.1)'
const KEY = 'url(#pad-btn)'
const KEY_ON = 'url(#pad-btn-on)'
const ICE = '#62b8ff'

const Shell = memo(function Shell() {
  return (
    <>
      <path d={BODY} fill="url(#pad-shell)" />
      <g clipPath="url(#pad-body)">
        <path d={CENTRE} fill="url(#pad-centre)" stroke="rgb(255 255 255 / 0.09)" />
        {/* Subtle upper specular bevel and grip contour shading */}
        <path d={BODY} fill="none" stroke="url(#pad-rim)" strokeWidth="2.4" />
      </g>
      <path d={BODY} fill="none" stroke={LINE} strokeWidth="1.4" />
      <circle cx="133" cy="185" r="56" fill="rgb(0 0 0 / 0.2)" stroke="rgb(255 255 255 / 0.045)" strokeWidth="1" />
      <circle cx={FACE.x} cy={FACE.y} r="62" fill="rgb(0 0 0 / 0.2)" stroke="rgb(255 255 255 / 0.045)" strokeWidth="1" />
      {[0, 1].map((row) =>
        Array.from({ length: 9 - row }, (_, i) => (
          <circle key={`${row}-${i}`} cx={CX + (i - (8 - row) / 2) * 7} cy={229 + row * 6} r="1.15" fill="rgb(255 255 255 / 0.18)" />
        )),
      )}
    </>
  )
})

function Key({ id, on, children }: { id: InputId; on: boolean; children: (fill: string, line: string, mark: string) => ReactNode }) {
  return <g data-input={id}>{on ? children(KEY_ON, '#8fd0ff', '#051422') : children(KEY, LINE, '#b6bcc8')}</g>
}

function Glyph({ id, x, y, size, color }: { id: InputId; x: number; y: number; size: number; color: string }) {
  return (
    <g transform={`translate(${x - size / 2} ${y - size / 2}) scale(${size / 16})`} color={color} pointerEvents="none">
      {GLYPH_PATHS[id]}
    </g>
  )
}

function Trigger({ side, value, on }: { side: 'l' | 'r'; value: number; on: boolean }) {
  const id: InputId = side === 'l' ? 'l2' : 'r2'
  const h = 59 * Math.min(1, Math.max(0, value))
  const active = on || value > 0.04
  return (
    <g data-input={id}>
      <g transform={side === 'r' ? 'translate(640 0) scale(-1 1)' : undefined}>
        <path d={L2} fill="url(#pad-shoulder)" />
        <g clipPath="url(#pad-l2)">
          <rect x="100" y={67 - h} width="100" height={h + 1} fill="url(#pad-l2-fill)" opacity={on ? 0.98 : 0.72} />
        </g>
        <path d={L2} fill="none" stroke={active ? '#7cc6ff' : LINE} strokeWidth={active ? 1.5 : 1.3} />
      </g>
      <text x={side === 'l' ? 151 : 489} y="34" textAnchor="middle" fontSize="13" fontWeight="600" fill={value > 0.55 ? '#051422' : '#b2b8c4'} pointerEvents="none">
        {id.toUpperCase()}
      </text>
    </g>
  )
}

function Stick({ side, x, y, on }: { side: 'left' | 'right'; x: number; y: number; on: boolean }) {
  const cx = STICK[side]
  const moved = Math.hypot(x, y) > 0.06
  return (
    <g data-input={side === 'left' ? 'l3' : 'r3'}>
      <circle cx={cx} cy={STICK.y} r="44" fill="#090b0f" stroke={moved ? 'rgb(98 184 255 / 0.28)' : 'rgb(255 255 255 / 0.13)'} strokeWidth="1.2" />
      <circle cx={cx} cy={STICK.y} r="39" fill="none" stroke="rgb(255 255 255 / 0.045)" />
      <g transform={`translate(${cx + x * STICK.travel} ${STICK.y + y * STICK.travel})`}>
        <circle r="33" fill="url(#pad-stick)" stroke={on || moved ? ICE : 'rgb(255 255 255 / 0.22)'} strokeWidth={on ? 2.4 : 1.4} />
        <circle r="26.5" fill="none" stroke="rgb(255 255 255 / 0.06)" strokeWidth="1" />
        <circle r="22.5" fill={on ? KEY_ON : 'url(#pad-stick-cap)'} stroke={on ? '#8fd0ff' : LINE_SUBTLE} />
      </g>
    </g>
  )
}

export function Controller({ onHover, onSelect }: { onHover: (id: InputId | null) => void; onSelect: (id: InputId) => void }) {
  const s = live.use((x) => x)
  const preview = useMemo(() => !isTauriEnv(), [])
  const [down, setDown] = useState<InputId | null>(null)
  const has = (id: InputId) => s.pressed_buttons.includes(id)
  const light = lightOf(s)
  const cfg = app.use((x) => x.prefs.light)
  // Player lights as ds-core sets them: centre normally, far left on low battery, dark while paused.
  const lowBattery = !s.charging && s.battery <= cfg.low_battery_percent
  const lit = s.connected && cfg.enabled && cfg.player_leds && s.desktop_enabled && !s.passthrough_active ? (lowBattery ? -2 : 0) : null
  const micLit = s.connected && cfg.enabled && cfg.mic_led_sync && s.mic_open

  const hit = (e: MouseEvent) => ((e.target as Element).closest('[data-input]')?.getAttribute('data-input') ?? null) as InputId | null
  const release = () => {
    if (down) mockPress(down, false)
    setDown(null)
  }

  return (
    <svg
      viewBox="14 0 612 456"
      className="controller-svg block h-auto w-full drop-shadow-[0_16px_28px_rgb(0_0_0/0.55)]"
      role="img"
      aria-label="DualSense"
      onPointerMove={(e) => onHover(hit(e))}
      onPointerLeave={() => {
        onHover(null)
        release()
      }}
      onPointerDown={(e) => {
        const id = hit(e)
        if (!id || !preview) return
        setDown(id)
        mockPress(id, true)
      }}
      onPointerUp={release}
      onClick={(e) => {
        const id = hit(e)
        if (id && !preview) onSelect(id)
      }}
      onDoubleClick={(e) => {
        const id = hit(e)
        if (id && preview) onSelect(id)
      }}
    >
      <defs>
        <linearGradient id="pad-shell" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#2e3442" />
          <stop offset="0.28" stopColor="#232833" />
          <stop offset="0.72" stopColor="#1a1e26" />
          <stop offset="1" stopColor="#14171d" />
        </linearGradient>
        <linearGradient id="pad-centre" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#12151c" />
          <stop offset="1" stopColor="#0b0d12" />
        </linearGradient>
        <linearGradient id="pad-rim" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="rgb(255 255 255 / 0.2)" />
          <stop offset="0.35" stopColor="rgb(255 255 255 / 0.04)" />
          <stop offset="1" stopColor="rgb(255 255 255 / 0)" />
        </linearGradient>
        <linearGradient id="pad-shoulder" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#292e3a" />
          <stop offset="1" stopColor="#181b23" />
        </linearGradient>
        <linearGradient id="pad-l2-fill" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#85cbff" />
          <stop offset="1" stopColor="#2f8fe8" />
        </linearGradient>
        <linearGradient id="pad-touch-fill" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0" stopColor="#212530" />
          <stop offset="1" stopColor="#151820" />
        </linearGradient>
        <radialGradient id="pad-btn" cx="0.48" cy="0.28" r="0.78">
          <stop offset="0" stopColor="#313746" />
          <stop offset="1" stopColor="#1f232c" />
        </radialGradient>
        <radialGradient id="pad-btn-on" cx="0.5" cy="0.3" r="0.75">
          <stop offset="0" stopColor="#89ceff" />
          <stop offset="1" stopColor="#439ff0" />
        </radialGradient>
        <radialGradient id="pad-stick" cx="0.5" cy="0.32" r="0.72">
          <stop offset="0" stopColor="#323846" />
          <stop offset="1" stopColor="#181b22" />
        </radialGradient>
        <radialGradient id="pad-stick-cap" cx="0.5" cy="0.65" r="0.75">
          <stop offset="0" stopColor="#14171e" />
          <stop offset="1" stopColor="#1d212b" />
        </radialGradient>
        <radialGradient id="pad-glow">
          <stop offset="0" stopColor={light.css} stopOpacity="0.42" />
          <stop offset="0.55" stopColor={light.css} stopOpacity="0.14" />
          <stop offset="1" stopColor={light.css} stopOpacity="0" />
        </radialGradient>
        <clipPath id="pad-body"><path d={BODY} /></clipPath>
        <clipPath id="pad-l2"><path d={L2} /></clipPath>
        <clipPath id="pad-touch"><path d={TOUCHPAD} /></clipPath>
      </defs>

      <Trigger side="l" value={s.l2} on={has('l2')} />
      <Trigger side="r" value={s.r2} on={has('r2')} />
      {(['l1', 'r1'] as const).map((id) => (
        <Key key={id} id={id} on={has(id)}>
          {(fill, line) => <path d={L1} fill={fill} stroke={line} strokeWidth="1.3" transform={id === 'r1' ? 'translate(640 0) scale(-1 1)' : undefined} />}
        </Key>
      ))}

      <Shell />

      {/* Lightbar: stacked strokes give the falloff without a per-frame blur filter. */}
      <g pointerEvents="none" clipPath="url(#pad-body)" opacity={light.strength}>
        <ellipse cx="206" cy="150" rx="74" ry="104" fill="url(#pad-glow)" />
        <ellipse cx="434" cy="150" rx="74" ry="104" fill="url(#pad-glow)" />
      </g>
      <g fill="none" strokeLinecap="round" pointerEvents="none">
        {[LIGHT_LEFT, LIGHT_RIGHT].map((d) => (
          <g key={d}>
            <path d={d} stroke="#0a0b0e" strokeWidth="6" />
            <g stroke={light.css} opacity={light.strength}>
              <path d={d} strokeWidth="15" opacity="0.14" />
              <path d={d} strokeWidth="9" opacity="0.28" />
              <path d={d} strokeWidth="4" />
              <path d={d} stroke="#ffffff" strokeWidth="1.3" opacity="0.48" />
            </g>
          </g>
        ))}
      </g>

      <g data-input="touchpad">
        <path d={TOUCHPAD} fill="url(#pad-touch-fill)" />
        <g clipPath="url(#pad-touch)">
          <rect data-input="touchpad_left" x="200" y="78" width="80" height="130" fill={has('touchpad_left') || has('touchpad') ? ICE : 'transparent'} opacity="0.72" />
          <rect x="280" y="78" width="80" height="130" fill={has('touchpad') ? ICE : 'transparent'} opacity="0.72" />
          <rect data-input="touchpad_right" x="360" y="78" width="80" height="130" fill={has('touchpad_right') || has('touchpad') ? ICE : 'transparent'} opacity="0.72" />
          <line x1="212" y1="81" x2="428" y2="81" stroke="rgb(255 255 255 / 0.14)" strokeWidth="1.2" pointerEvents="none" />
        </g>
        <path d={TOUCHPAD} fill="none" stroke={LINE} strokeWidth="1.2" />
      </g>

      {(['create', 'options'] as const).map((id) => (
        <Key key={id} id={id} on={has(id)}>
          {(fill, line) => (
            <rect
              x="-6" y="-14" width="12" height="28" rx="6" fill={fill} stroke={line} strokeWidth="1.2"
              transform={id === 'create' ? 'translate(181 112) rotate(-14)' : 'translate(459 112) rotate(14)'}
            />
          )}
        </Key>
      ))}

      {DPAD.map(([id, deg]) => (
        <Key key={id} id={id} on={has(id)}>
          {(fill, line, mark) => (
            <g transform={`translate(133 185) rotate(${deg})`}>
              <path d={DPAD_ARM} fill={fill} stroke={line} strokeWidth="1.2" strokeLinejoin="round" />
              <path d="M0,-38 L4.500,-31 H-4.500Z" fill={mark} opacity="0.75" />
            </g>
          )}
        </Key>
      ))}

      {FACE_BUTTONS.map(([id, dx, dy]) => (
        <Key key={id} id={id} on={has(id)}>
          {(fill, line, mark) => (
            <>
              <circle cx={FACE.x + dx * FACE.gap} cy={FACE.y + dy * FACE.gap} r={FACE.r} fill={fill} stroke={line} strokeWidth="1.2" />
              <Glyph id={id} x={FACE.x + dx * FACE.gap} y={FACE.y + dy * FACE.gap} size={21} color={mark} />
            </>
          )}
        </Key>
      ))}

      <Stick side="left" x={s.left_x} y={s.left_y} on={has('l3')} />
      <Stick side="right" x={s.right_x} y={s.right_y} on={has('r3')} />

      {/* Player indicators */}
      <g pointerEvents="none">
        {[-2, -1, 0, 1, 2].map((i) => (
          <rect key={i} x={CX + i * 13 - 3.5} y="213" width="7" height="3" rx="1.5" fill={i === lit ? '#f2f4f7' : 'rgb(255 255 255 / 0.13)'} />
        ))}
      </g>

      <Key id="ps" on={has('ps')}>
        {(fill, line, mark) => (
          <>
            <circle cx={CX} cy="262" r="16" fill={fill} stroke={line} strokeWidth="1.2" />
            <text x={CX} y="266.500" textAnchor="middle" fontSize="12" fontWeight="700" fill={mark} pointerEvents="none">PS</text>
          </>
        )}
      </Key>
      <Key id="mute" on={has('mute')}>
        {(fill, line) => (
          <>
            <rect x={CX - 19} y="289" width="38" height="15" rx="7.500" fill={fill} stroke={line} strokeWidth="1.2" />
            {micLit && <rect x={CX - 12} y="293.5" width="24" height="6" rx="3" fill="#ff9d3c" opacity="0.28" />}
            <rect x={CX - 10} y="295" width="20" height="3" rx="1.5" fill={micLit ? '#ff9d3c' : 'rgb(255 255 255 / 0.16)'} />
          </>
        )}
      </Key>

      {/* DualSense Edge extras stay as outlines until pressed. */}
      {(['fn_left', 'fn_right'] as const).map((id) => (
        <g key={id} data-input={id}>
          <rect
            x={(id === 'fn_left' ? STICK.left : STICK.right) - 17} y="317" width="34" height="10" rx="5"
            fill={has(id) ? ICE : 'rgb(255 255 255 / 0.03)'} stroke={has(id) ? ICE : LINE} strokeDasharray={has(id) ? undefined : '3 3'}
          />
        </g>
      ))}
      {(['paddle_left', 'paddle_right'] as const).map((id) => (
        <g key={id} data-input={id} transform={id === 'paddle_right' ? 'translate(640 0) scale(-1 1)' : undefined}>
          <path d={PADDLE} fill={has(id) ? ICE : 'rgb(255 255 255 / 0.03)'} stroke={has(id) ? ICE : LINE} strokeDasharray={has(id) ? undefined : '3 3'} />
        </g>
      ))}
    </svg>
  )
}

/** Splits an RGB triple into hue and brightness: a dim blue should fade out, not turn black. */
export function lightOf(s: Pick<LiveStatus, 'lightbar_rgb'>): { css: string; strength: number } {
  const peak = Math.max(...s.lightbar_rgb)
  if (peak <= 0) return { css: '#000', strength: 0 }
  return { css: `rgb(${s.lightbar_rgb.map((v) => Math.round((v / peak) * 255)).join(' ')})`, strength: peak / 255 }
}
