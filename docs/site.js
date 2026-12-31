/* DS Control RS site. No dependencies, no build step. */
(() => {
  'use strict'
  const $ = (s, el = document) => el.querySelector(s)
  const $$ = (s, el = document) => [...el.querySelectorAll(s)]
  const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v))
  const calm = matchMedia('(prefers-reduced-motion: reduce)').matches
  const root = document.documentElement

  /* ---------------------------------------------------------------- language */
  let zh = root.lang !== 'en'
  const t = (pair) => pair[zh ? 0 : 1]
  const onLang = []
  function applyLang() {
    root.lang = zh ? 'zh-Hans' : 'en'
    document.title = zh ? 'DS Control RS — 把 PS5 手柄变成 Mac 办公外设' : 'DS Control RS — DualSense for macOS'
    $$('[data-aria]').forEach((e) => e.setAttribute('aria-label', t(e.dataset.aria.split('|'))))
    $$('[data-alt]').forEach((e) => { e.alt = t(e.dataset.alt.split('|')) })
    $$('[data-lang]').forEach((b) => b.setAttribute('aria-pressed', String((b.dataset.lang === 'zh') === zh)))
    onLang.forEach((f) => f())
  }
  $$('[data-lang]').forEach((b) => b.addEventListener('click', () => {
    zh = b.dataset.lang === 'zh'
    try { localStorage.setItem('ds-lang', b.dataset.lang) } catch { /* private mode */ }
    applyLang()
  }))

  /* Runs `frame` only while `el` is on screen. */
  function watch(el, cb) {
    new IntersectionObserver((es) => cb(es[es.length - 1].isIntersecting)).observe(el)
  }
  function press(group, btn) {
    $$('button', group).forEach((b) => b.setAttribute('aria-pressed', String(b === btn)))
  }

  /* ---------------------------------------------------------------- menu */
  const menu = $('.menu')
  const nav = $('#nav')
  const setMenu = (open) => {
    nav.classList.toggle('open', open)
    menu.setAttribute('aria-expanded', String(open))
  }
  menu.addEventListener('click', () => setMenu(!nav.classList.contains('open')))
  nav.addEventListener('click', () => setMenu(false))
  addEventListener('keydown', (e) => { if (e.key === 'Escape') setMenu(false) })

  /* ---------------------------------------------------------------- haptic waveforms
   * Same grains as crates/ds-core/src/haptic.rs (noise transient left out):
   * [freq, end freq, duration, attack, decay, amplitude, delay] in Hz and seconds. */
  const CUES = {
    tap: { g: [[190, 150, 0.07, 0.0015, 0.018, 0.82, 0], [250, 210, 0.035, 0.001, 0.009, 0.35, 0.04]], label: '190 → 150 Hz' },
    tick: { g: [[170, 170, 0.009, 0.0004, 0.004, 0.85, 0]], label: '170 Hz · 9 ms' },
    mic: { g: [[280, 360, 0.085, 0.002, 0.028, 0.65, 0], [440, 620, 0.1, 0.002, 0.032, 0.72, 0.05]], label: '280 → 620 Hz' },
    profile: { g: [[310, 250, 0.05, 0.001, 0.012, 0.72, 0], [390, 330, 0.055, 0.001, 0.013, 0.82, 0.05]], label: '310 / 390 Hz' },
  }
  function cuePath(cue, w, h) {
    const grains = CUES[cue].g
    const dur = Math.max(...grains.map((g) => g[2] + g[6]))
    const N = 420
    const v = []
    for (let i = 0; i <= N; i++) {
      const time = (i / N) * dur
      let s = 0
      for (const [f, f2, d, a, dec, amp, delay] of grains) {
        const x = time - delay
        if (x < 0 || x > d) continue
        const phase = 2 * Math.PI * (f * x + ((f2 - f) * x * x) / (2 * d))
        s += Math.sin(phase) * Math.min(1, x / a) * Math.exp(-x / dec) * Math.min(1, (d - x) / 0.002) * amp
      }
      v.push(s)
    }
    const peak = Math.max(...v.map(Math.abs))
    return v.map((s, i) => `${i ? 'L' : 'M'}${((i / N) * w).toFixed(1)} ${(h / 2 - (s / peak) * h * 0.46).toFixed(1)}`).join('')
  }

  /* ---------------------------------------------------------------- trigger effects
   * Defaults and byte packing follow crates/ds-core/src/triggers.rs. */
  const fill = (from, v) => Array.from({ length: 10 }, (_, i) => (i >= from ? v : 0))
  const MODES = {
    linear: { name: ['线性阻尼', 'Linear'], id: '0x21', zones: fill(1, 2), note: ['L2 出厂默认：轻柔阻尼', 'L2 default: light damping'] },
    weapon: { name: ['段落墙', 'Wall'], id: '0x25', zones: Array.from({ length: 10 }, (_, i) => (i >= 3 && i <= 6 ? 8 : 0)), note: ['R2 出厂默认：先顶住，再脱开', 'R2 default: push, then break through'] },
    multi: { name: ['10 区间曲线', '10-zone'], id: '0x21', zones: [0, 1, 1, 2, 3, 4, 5, 6, 7, 8], note: ['示例：越往下越重', 'Example: heavier as you pull'] },
    vib: { name: ['脉冲震动', 'Vibration'], id: '0x26', zones: fill(2, 6), note: ['30 Hz，从第 2 区开始', '30 Hz from zone 2'] },
    off: { name: ['关闭', 'Off'], id: '0x05', zones: fill(10, 0), note: ['扳机恢复自然行程', 'Natural trigger travel'] },
  }
  function encode(mode) {
    const b = new Array(11).fill(0)
    b[0] = parseInt(MODES[mode].id, 16)
    if (mode === 'off') return b
    if (mode === 'weapon') {
      const z = (1 << 3) | (1 << 6)
      b[1] = z & 255; b[2] = z >> 8; b[3] = 7
      return b
    }
    let active = 0
    let packed = 0
    MODES[mode].zones.forEach((s, i) => { if (s) { active |= 1 << i; packed |= (s - 1) << (3 * i) } })
    b[1] = active & 255; b[2] = active >> 8
    for (let i = 0; i < 4; i++) b[3 + i] = (packed >>> (8 * i)) & 255
    if (mode === 'vib') b[9] = 30
    return b
  }
  const ramp = (x, a, b) => { const k = clamp((x - a) / (b - a)); return k * k * (3 - 2 * k) }
  /** Illustrative force (0..8) at travel x (0..1). */
  function force(mode, x) {
    if (mode === 'linear') return 2 * ramp(x, 0.08, 0.14)
    if (mode === 'weapon') return 8 * ramp(x, 0.28, 0.42) * (1 - ramp(x, 0.62, 0.67))
    if (mode === 'multi') {
      const z = MODES.multi.zones
      const p = clamp(x * 10 - 0.5, 0, 9)
      const i = Math.floor(p)
      return z[i] + ((z[i + 1] ?? z[i]) - z[i]) * (p - i)
    }
    if (mode === 'vib') return ramp(x, 0.18, 0.22) * (3 + 3 * Math.sin((x - 0.2) * Math.PI * 2 * 15))
    return 0
  }
  function forcePath(mode, w, h, base) {
    let d = ''
    for (let i = 0; i <= 120; i++) d += `${i ? 'L' : 'M'}${((i / 120) * w).toFixed(1)} ${(base - (force(mode, i / 120) / 8) * h).toFixed(1)}`
    return d
  }

  /* ---------------------------------------------------------------- hero controller
   * Geometry shared with ui/src/components/Controller.tsx: left half mirrored about x = 320. */
  const CX = 320
  const mir = (x) => CX * 2 - x
  function symmetric(top, half) {
    let d = `M${CX},${top}` + half.map((s) => `C${s}`).join('')
    for (let i = half.length - 1; i >= 0; i--) {
      const [a, b, c, e] = half[i]
      const [ex, ey] = i ? [half[i - 1][4], half[i - 1][5]] : [CX, top]
      d += `C${mir(c)},${e},${mir(a)},${b},${mir(ex)},${ey}`
    }
    return d + 'Z'
  }
  const BODY = symmetric(80, [[280, 80, 240, 80, 206, 80], [194, 80, 186, 72, 168, 71], [138, 69, 112, 74, 98, 94], [78, 124, 62, 174, 50, 224], [38, 276, 24, 344, 29, 392], [33, 430, 58, 452, 86, 445], [112, 438, 124, 410, 138, 382], [152, 354, 166, 340, 194, 337], [232, 333, 280, 333, 320, 333]])
  const CENTRE = symmetric(190, [[285, 190, 250, 190, 222, 190], [190, 196, 172, 226, 168, 262], [163, 306, 142, 336, 118, 378], [104, 404, 96, 430, 92, 470], [150, 480, 250, 480, 320, 480]])
  const TOUCH = 'M214,80 H426 Q433,80 432.3,87 L421,190 Q419,205 404,205 H236 Q221,205 219,190 L207.7,87 Q207,80 214,80Z'
  const L1 = 'M96,100 C104,66 132,50 168,50 C186,50 196,58 199,84 Z'
  const L2 = 'M106,67 C103,38 118,9 152,8 C182,7 195,26 195,53 C168,43 131,46 106,67Z'
  const LIGHTS = ['M200.5,88 L212.5,192 Q214,205 224,209', 'M439.5,88 L427.5,192 Q426,205 416,209']
  const ARM = 'M-11,-43 Q-11,-46 -8,-46 H8 Q11,-46 11,-43 V-22 L0,-10 L-11,-22Z'
  const FLIP = 'transform="translate(640 0) scale(-1 1)"'
  const GLYPH = {
    cross: '<path d="M4 4l8 8M12 4l-8 8"/>',
    circle: '<circle cx="8" cy="8" r="4.7"/>',
    square: '<rect x="3.7" y="3.7" width="8.6" height="8.6" rx=".6"/>',
    triangle: '<path d="M8 3.2l5.2 9H2.8z"/>',
  }
  const ICE = '#62b8ff'
  const AMBER = '#ffb454'
  const VIOLET = '#a995ff'

  /* key: cap label, colour, ring centre, gesture, title, description, waveform, caption */
  const NO_CUE = ['默认无震动', 'No haptic by default']
  const KEYS = {
    l2: { cap: 'L2', c: ICE, at: [151, 36], g: ['按住 · 行程 ≥ 0.35', 'Hold · travel ≥ 0.35'], h: ['按住 Fn，同时开麦', 'Hold Fn and open the mic'], d: ['灯条随 300–3400 Hz 人声律动，松手即停。', 'The lightbar follows your voice from 300 to 3400 Hz.'], force: 'linear', cue: ['轻柔线性阻尼', 'Light linear damping'] },
    r2: { cap: 'R2', c: AMBER, at: [489, 36], g: ['扣穿 · 行程 ≥ 0.90', 'Full pull · travel ≥ 0.90'], h: ['回车发送', 'Return, to send'], d: ['先顶到一堵墙，扣穿才发送，不怕误触。', 'You hit a wall first, so nothing sends by accident.'], force: 'weapon', cue: ['二段段落墙', 'Two-stage wall'] },
    l1: { cap: 'L1 + R1', c: VIOLET, also: 'r1', at: [151, 70], g: ['组合键', 'Chord'], h: ['⌘ + Tab 应用切换器', '⌘ + Tab app switcher'], d: ['按住 L1 点 R1 选择，松开 L1 确认，○ 取消。', 'Hold L1, tap R1 to step, release to confirm, ○ to cancel.'], w: 'tick' },
    r1: { cap: 'R1', c: VIOLET, at: [489, 70], g: ['短按', 'Tap'], h: ['Esc', 'Escape'], d: ['单独按是 Esc，配合 L1 就切换应用。', 'Escape on its own, app switching with L1.'], w: 'tap' },
    cross: { cap: '✕', c: ICE, at: [507, 222], g: ['按住', 'Hold'], h: ['鼠标左键', 'Left mouse button'], d: ['按下即触发，单击、双击、拖拽都零延迟。', 'Click, double-click and drag with zero delay.'], w: 'tap' },
    circle: { cap: '○', c: ICE, at: [544, 185], g: ['短按', 'Tap'], h: ['鼠标右键', 'Right click'], d: ['在应用切换器里则是取消。', 'Cancels when the app switcher is open.'], w: 'tap' },
    square: { cap: '□', c: ICE, at: [470, 185], g: ['短按', 'Tap'], h: ['退格 Backspace', 'Backspace'], d: ['说错了，拇指一点就删。', 'Fix a slip without leaving the pad.'], w: 'tap' },
    triangle: { cap: '△', c: ICE, at: [507, 148], g: ['短按', 'Tap'], h: ['空格 Space', 'Space'], d: ['播放暂停、快速查看，都是它。', 'Play, pause or Quick Look.'], w: 'tap' },
    dpad: { cap: ['十字键', 'D-pad'], c: ICE, at: [133, 185], g: ['短按', 'Tap'], h: ['方向键', 'Arrow keys'], d: ['上下左右，与键盘一致。', 'Up, down, left and right, as on a keyboard.'], cue: NO_CUE },
    ls: { cap: ['左摇杆', 'Left stick'], c: ICE, at: [223, 268], g: ['推动', 'Move'], h: ['移动指针', 'Move the pointer'], d: ['径向死区加幂次曲线，轻推精准，推满飞快。', 'Radial deadzone plus a power curve: precise, then fast.'], cue: NO_CUE },
    rs: { cap: ['右摇杆', 'Right stick'], c: AMBER, at: [417, 268], g: ['推动', 'Move'], h: ['自然滚动，带刻度', 'Natural scroll with detents'], d: ['每滚 120 px，手心里敲一下。', 'One click in your palms every 120 px.'], w: 'tick' },
    touchpad: { cap: ['触控板', 'Touchpad'], c: ICE, at: [320, 142], g: ['滑动 / 按下', 'Glide / press'], h: ['移动光标，左右键点击', 'Glide to move, press to click'], d: ['按左半边是左键，按右半边是右键。', 'Left half clicks left, right half clicks right.'], w: 'tap' },
    mute: { cap: ['静音键', 'Mute'], c: AMBER, at: [320, 296], g: ['短按', 'Tap'], h: ['开关麦克风', 'Toggle the microphone'], d: ['手柄上的静音灯同步亮灭。', 'The mute light on the controller stays in sync.'], w: 'mic' },
    ps: { cap: 'PS', c: ICE, at: [320, 262], g: ['长按', 'Hold'], h: ['暂停或恢复桌面控制', 'Pause or resume desktop control'], d: ['暂停后这个键依然有效，随时能恢复。', 'It keeps working while paused, so you can always resume.'], w: 'profile' },
  }

  const stage = $('#stage')
  const key = (id, shape, mark = '', hit = '') =>
    `<g class="key" data-key="${id}" style="--k:${KEYS[id].c}" tabindex="0" role="button">${hit}<g class="f" stroke-width="1.2">${shape}</g><g class="o glowable" stroke-width="1.2">${shape}</g><g class="m">${mark}</g></g>`
  const trigger = (id) => {
    const r = id === 'r2'
    return `<g class="key" data-key="${id}" style="--k:${KEYS[id].c}" tabindex="0" role="button"><g ${r ? FLIP : ''}>
      <path d="${L2}" fill="url(#p-shoulder)" stroke="rgb(255 255 255 / .18)" stroke-width="1.3"/>
      <g clip-path="url(#p-l2)"><rect class="trig-fill" x="100" y="7" width="100" height="61" fill="var(--k)" style="transform:translateY(61px)"/></g></g>
      <text class="m" x="${r ? 489 : 151}" y="34" text-anchor="middle" font-size="13" font-weight="600">${id.toUpperCase()}</text></g>`
  }
  const stick = (id, cx) => `<g class="key" data-key="${id}" style="--k:${KEYS[id].c}" tabindex="0" role="button">
      <circle cx="${cx}" cy="268" r="44" fill="#090b0f" stroke="rgb(255 255 255 / .13)" stroke-width="1.2"/>
      <g class="knob-g"><circle cx="${cx}" cy="268" r="33" fill="url(#p-stick)" stroke="rgb(255 255 255 / .22)" stroke-width="1.4"/>
      <circle class="o glowable" cx="${cx}" cy="268" r="33" style="fill:none;stroke:var(--k)" stroke-width="2.6"/>
      <circle cx="${cx}" cy="268" r="22.5" fill="url(#p-cap)" stroke="rgb(255 255 255 / .1)"/></g></g>`
  const face = (id, dx, dy) => {
    const x = 507 + dx * 37
    const y = 185 + dy * 37
    return key(id, `<circle cx="${x}" cy="${y}" r="18"/>`,
      `<g transform="translate(${x - 10.5} ${y - 10.5}) scale(1.3125)" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">${GLYPH[id]}</g>`,
      `<circle cx="${x}" cy="${y}" r="26" fill="transparent" stroke="none"/>`)
  }
  const stop = (o, c, a = 1) => `<stop offset="${o}" stop-color="${c}" stop-opacity="${a}"/>`
  const lin = (id, s) => `<linearGradient id="${id}" x1="0" y1="0" x2="0" y2="1">${s}</linearGradient>`
  const arms = [0, 90, 180, 270].map((a) => `<path d="${ARM}" transform="translate(133 185) rotate(${a})"/>`).join('')
  const marks = [0, 90, 180, 270].map((a) => `<path d="M0,-38 L4.5,-31 H-4.5Z" transform="translate(133 185) rotate(${a})"/>`).join('')
  const dots = [0, 1].map((r) => Array.from({ length: 9 - r }, (_, i) => `<circle cx="${CX + (i - (8 - r) / 2) * 7}" cy="${229 + r * 6}" r="1.15"/>`).join('')).join('')

  $('#pad').innerHTML = `<svg viewBox="14 0 612 456" role="group" data-aria="可交互的 DualSense 手柄图|Interactive DualSense controller"><defs>
    ${lin('p-shell', stop(0, '#343b4a') + stop(0.28, '#252b37') + stop(0.72, '#1a1e27') + stop(1, '#13161d'))}
    ${lin('p-centre', stop(0, '#12151c') + stop(1, '#0a0c11'))}
    ${lin('p-rim', stop(0, '#fff', 0.32) + stop(0.35, '#fff', 0.05) + stop(1, '#fff', 0))}
    ${lin('p-shoulder', stop(0, '#2d3340') + stop(1, '#181b23'))}
    ${lin('p-touch', stop(0, '#232834') + stop(1, '#151820'))}
    <radialGradient id="p-btn" cx=".48" cy=".28" r=".78">${stop(0, '#343b4b') + stop(1, '#1f232c')}</radialGradient>
    <radialGradient id="p-stick" cx=".5" cy=".32" r=".72">${stop(0, '#343b4a') + stop(1, '#181b22')}</radialGradient>
    <radialGradient id="p-cap" cx=".5" cy=".65" r=".75">${stop(0, '#14171e') + stop(1, '#1f242e')}</radialGradient>
    <radialGradient id="p-glow"><stop offset="0" style="stop-color:var(--light)" stop-opacity=".5"/><stop offset=".55" style="stop-color:var(--light)" stop-opacity=".16"/><stop offset="1" style="stop-color:var(--light)" stop-opacity="0"/></radialGradient>
    <clipPath id="p-body"><path d="${BODY}"/></clipPath><clipPath id="p-l2"><path d="${L2}"/></clipPath></defs>
    ${trigger('l2')}${trigger('r2')}
    ${key('l1', `<path d="${L1}"/>`)}${key('r1', `<path d="${L1}" ${FLIP}/>`)}
    <path d="${BODY}" fill="url(#p-shell)"/>
    <g clip-path="url(#p-body)" pointer-events="none"><path d="${CENTRE}" fill="url(#p-centre)" stroke="rgb(255 255 255 / .09)"/><path d="${BODY}" fill="none" stroke="url(#p-rim)" stroke-width="3"/>
      <ellipse cx="206" cy="150" rx="80" ry="110" fill="url(#p-glow)"/><ellipse cx="434" cy="150" rx="80" ry="110" fill="url(#p-glow)"/></g>
    <path d="${BODY}" fill="none" stroke="rgb(255 255 255 / .17)" stroke-width="1.4" pointer-events="none"/>
    <g fill="rgb(0 0 0 / .2)" stroke="rgb(255 255 255 / .045)"><circle cx="133" cy="185" r="56"/><circle cx="507" cy="185" r="62"/></g>
    <g fill="rgb(255 255 255 / .18)">${dots}</g>
    <g fill="none" stroke-linecap="round" pointer-events="none">${LIGHTS.map((d) => `<path d="${d}" stroke="#0a0b0e" stroke-width="6"/><g style="stroke:var(--light)"><path d="${d}" stroke-width="16" opacity=".15"/><path d="${d}" stroke-width="9" opacity=".3"/><path d="${d}" stroke-width="4"/></g><path d="${d}" stroke="#fff" stroke-width="1.3" opacity=".55"/>`).join('')}</g>
    <g class="key" data-key="touchpad" style="--k:${ICE}" tabindex="0" role="button"><path d="${TOUCH}" fill="url(#p-touch)" stroke="rgb(255 255 255 / .17)" stroke-width="1.2"/><path class="o" d="${TOUCH}" style="fill:color-mix(in srgb, var(--k) 24%, transparent)" stroke-width="1.6"/><path d="M320 176V198" stroke="rgb(255 255 255 / .16)"/></g>
    <g fill="url(#p-btn)" stroke="rgb(255 255 255 / .17)" stroke-width="1.2"><rect x="-6" y="-14" width="12" height="28" rx="6" transform="translate(181 112) rotate(-14)"/><rect x="-6" y="-14" width="12" height="28" rx="6" transform="translate(459 112) rotate(14)"/></g>
    ${key('dpad', arms, marks, '<circle cx="133" cy="185" r="50" fill="transparent"/>')}
    ${face('triangle', 0, -1)}${face('circle', 1, 0)}${face('cross', 0, 1)}${face('square', -1, 0)}
    ${stick('ls', 223)}${stick('rs', 417)}
    <g pointer-events="none">${[-2, -1, 0, 1, 2].map((i) => `<rect x="${CX + i * 13 - 3.5}" y="213" width="7" height="3" rx="1.5" fill="${i ? 'rgb(255 255 255 / .13)' : '#f2f4f7'}"/>`).join('')}</g>
    ${key('ps', '<circle cx="320" cy="262" r="16"/>', '<text x="320" y="266.500" text-anchor="middle" font-size="12" font-weight="700">PS</text>')}
    ${key('mute', '<rect x="301" y="289" width="38" height="15" rx="7.5"/>', '<rect x="310" y="295" width="20" height="3" rx="1.500" opacity=".5"/>', '<rect x="290" y="281" width="60" height="32" rx="12" fill="transparent"/>')}
    <circle class="ring" id="ring" r="14"/></svg>`

  const groups = Object.fromEntries($$('.key').map((g) => [g.dataset.key, g]))
  const knobs = { ls: $('.knob-g', groups.ls), rs: $('.knob-g', groups.rs) }
  const fills = { l2: $('.trig-fill', groups.l2), r2: $('.trig-fill', groups.r2) }
  const setTravel = (id, v) => {
    fills[id].style.transform = `translateY(${61 * (1 - clamp(v))}px)`
    $('.m', groups[id]).style.cssText = v > 0.5 ? 'fill:#06121e' : 'fill:#b9c0cc'
  }
  const setKnob = (id, x, y) => { knobs[id].style.transform = `translate(${x * 13}px, ${y * 13}px)` }

  let current = 'l2'
  let gamepadOn = false
  function paint() {
    const k = KEYS[current]
    const cap = Array.isArray(k.cap) ? t(k.cap) : k.cap
    stage.style.setProperty('--light', k.c)
    $('#ro-key').textContent = cap
    $('#ro-gesture').textContent = t(k.g)
    $('#ro-title').textContent = t(k.h)
    $('#ro-desc').textContent = t(k.d)
    const line = $('#ro-line')
    line.setAttribute('d', k.force ? forcePath(k.force, 150, 46, 52) : k.w ? cuePath(k.w, 150, 52) : 'M0 26H150')
    $('.ro-wave .base').setAttribute('d', k.force ? 'M0 52H150' : 'M0 26H150')
    $('#ro-cue').textContent = k.cue ? t(k.cue) : CUES[k.w].label
  }
  function select(id) {
    current = id
    for (const [k, g] of Object.entries(groups)) g.classList.toggle('on', k === id || k === KEYS[id].also)
    if (!gamepadOn) {
      setTravel('l2', id === 'l2' ? 1 : 0)
      setTravel('r2', id === 'r2' ? 1 : 0)
      setKnob('ls', id === 'ls' ? 0.7 : 0, id === 'ls' ? -0.6 : 0)
      setKnob('rs', 0, id === 'rs' ? 0.9 : 0)
    }
    paint()
  }
  const ring = $('#ring')
  function ripple(id) {
    const [x, y] = KEYS[id].at
    ring.setAttribute('cx', x)
    ring.setAttribute('cy', y)
    ring.classList.remove('go')
    ring.getBoundingClientRect()
    ring.classList.add('go')
  }

  /* A slow tour until the visitor takes over. */
  const TOUR = ['l2', 'r2', 'l1', 'rs', 'cross', 'touchpad', 'mute', 'ps']
  let tour = 0
  let stageSeen = false
  const stopTour = () => { clearInterval(tour); tour = 0 }
  let taken = calm
  const takeOver = () => { taken = true; stopTour() }
  watch(stage, (v) => {
    stageSeen = v
    stopTour()
    if (v && !taken) tour = setInterval(() => select(TOUR[(TOUR.indexOf(current) + 1) % TOUR.length]), 3000)
  })
  const keyOf = (e) => e.target.closest?.('.key')?.dataset.key
  const pad = $('#pad')
  pad.addEventListener('pointerover', (e) => { const id = keyOf(e); if (id) { takeOver(); if (id !== current) select(id) } })
  pad.addEventListener('pointerdown', (e) => { const id = keyOf(e); if (id) { takeOver(); select(id); ripple(id) } })
  pad.addEventListener('focusin', (e) => { const id = keyOf(e); if (id) { takeOver(); select(id) } })
  pad.addEventListener('keydown', (e) => {
    const id = keyOf(e)
    if (id && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); ripple(id) }
  })
  onLang.push(() => {
    for (const [id, g] of Object.entries(groups)) {
      const k = KEYS[id]
      g.setAttribute('aria-label', `${Array.isArray(k.cap) ? t(k.cap) : k.cap}: ${t(k.h)}`)
    }
    paint()
    hint()
  })

  /* A connected controller drives the drawing through the Gamepad API. */
  const PADMAP = ['cross', 'circle', 'square', 'triangle', 'l1', 'r1', 'l2', 'r2', null, null, 'ls', 'rs', 'dpad', 'dpad', 'dpad', 'dpad', 'ps', 'touchpad']
  const hint = () => {
    $('#pad-hint').textContent = gamepadOn
      ? t(['已连接手柄，按键、扳机和摇杆正在驱动这张图。', 'Controller connected. Your buttons, triggers and sticks drive this drawing.'])
      : t(['指向或点按任意按键。连着手柄？直接按，图会跟着动。', 'Hover or tap any control. Got a controller connected? Press it and watch.'])
  }
  let held = new Set()
  function poll() {
    const gp = [...(navigator.getGamepads?.() ?? [])].find((g) => g && g.connected && g.mapping === 'standard')
    if (!gp) { gamepadOn = false; stage.classList.remove('live'); hint(); select(current); return }
    if (stageSeen) {
      const now = new Set()
      gp.buttons.forEach((b, i) => { if (PADMAP[i] && (b.pressed || b.value > 0.15)) now.add(PADMAP[i]) })
      const [lx = 0, ly = 0, rx = 0, ry = 0] = gp.axes
      if (Math.hypot(lx, ly) > 0.3) now.add('ls')
      if (Math.hypot(rx, ry) > 0.3) now.add('rs')
      for (const id of now) if (!held.has(id)) { takeOver(); select(id === 'r1' && now.has('l1') ? 'l1' : id); ripple(id) }
      held = now
      setTravel('l2', gp.buttons[6]?.value ?? 0)
      setTravel('r2', gp.buttons[7]?.value ?? 0)
      setKnob('ls', lx, ly)
      setKnob('rs', rx, ry)
    }
    requestAnimationFrame(poll)
  }
  addEventListener('gamepadconnected', () => {
    if (gamepadOn) return
    gamepadOn = true
    stage.classList.add('live')
    hint()
    poll()
  })

  /* ---------------------------------------------------------------- film */
  const film = $('#film')
  const acts = $$('#acts button')
  const play = () => film.play?.()?.catch(() => { /* autoplay blocked: controls stay available */ })
  const markAct = () => {
    const i = acts.findLastIndex((b) => film.currentTime >= +b.dataset.t - 0.05)
    acts.forEach((b, j) => b.classList.toggle('on', j === Math.max(0, i)))
  }
  film.addEventListener('timeupdate', markAct)
  acts.forEach((b) => b.addEventListener('click', () => { film.currentTime = +b.dataset.t; play(); markAct() }))
  $('#watch').addEventListener('click', () => { film.currentTime = 0; play() })
  $('source', film).addEventListener('error', () => {
    const img = new Image()
    img.src = 'media/demo.gif'
    img.alt = film.getAttribute('aria-label')
    film.replaceWith(img)
    $('#acts').hidden = true
  })
  if (calm) { film.autoplay = false; film.pause() }
  markAct()

  /* ---------------------------------------------------------------- card A: hold to talk */
  const voice = $('#voice')
  const l2btn = $('#l2btn')
  const wave = $('#wave')
  wave.innerHTML = '<i></i>'.repeat(20)
  const bars = [...wave.children]
  const V = { down: false, travel: 0, open: false, until: 0, level: 0, raf: 0, last: 0, state: 'off' }
  const MIC = { off: ['麦克风关闭', 'Mic off'], on: ['正在开麦', 'Mic open'], tail: ['尾音 400 ms', '400 ms tail'] }
  const micText = () => { $('#mic-state').textContent = t(MIC[V.state]) }
  onLang.push(micText)
  function voiceFrame(now) {
    const dt = Math.min(50, now - V.last) / 1000
    V.last = now
    V.travel = clamp(V.travel + (V.down ? dt / 0.22 : -dt / 0.14))
    const fnDown = V.travel >= 0.35
    if (fnDown) { V.open = true; V.until = now + 400 } else if (V.open && now >= V.until) V.open = false
    const state = fnDown ? 'on' : V.open ? 'tail' : 'off'
    if (state !== V.state) { V.state = state; micText() }
    /* Speech-like envelope: syllables around 4 Hz over a slower phrase swell. */
    const s = now / 1000
    const syllable = Math.abs(Math.sin(s * 11.3) * 0.6 + Math.sin(s * 6.1 + 1) * 0.4)
    const target = state === 'on' ? 0.35 + 0.65 * syllable * (0.7 + 0.3 * Math.sin(s * 1.9)) : 0
    V.level += (target - V.level) * Math.min(1, dt * (target > V.level ? 22 : 8))
    voice.classList.toggle('open-fn', fnDown)
    voice.classList.toggle('mic-on', state !== 'off')
    voice.style.setProperty('--lv', V.level.toFixed(3))
    bars.forEach((b, i) => {
      const mid = 1 - Math.abs(i - 9.5) / 13
      const n = 0.5 + 0.5 * Math.sin(s * (9 + (i % 5) * 1.7) + i * 2.4)
      b.style.setProperty('--h', (0.07 + V.level * mid * (0.25 + 0.75 * n)).toFixed(3))
    })
    $('#travel').style.transform = `scaleX(${V.travel})`
    $('#travel-v').textContent = `${Math.round(V.travel * 100)}%`
    const idle = !V.down && !V.open && V.travel === 0 && V.level < 0.005
    V.raf = idle ? 0 : requestAnimationFrame(voiceFrame)
  }
  function hold(on) {
    if (V.down === on) return
    V.down = on
    voice.classList.toggle('holding', on)
    if (!V.raf) { V.last = performance.now(); V.raf = requestAnimationFrame(voiceFrame) }
  }
  l2btn.addEventListener('pointerdown', (e) => { if (e.button) return; try { l2btn.setPointerCapture(e.pointerId) } catch { /* synthetic */ } hold(true) })
  for (const ev of ['pointerup', 'pointercancel', 'lostpointercapture', 'blur']) l2btn.addEventListener(ev, () => hold(false))
  l2btn.addEventListener('contextmenu', (e) => e.preventDefault())
  l2btn.addEventListener('keydown', (e) => { if (e.key === ' ' || e.key === 'Enter') { e.preventDefault(); hold(true) } })
  l2btn.addEventListener('keyup', () => hold(false))

  const policy = $('#policy')
  $$('button', policy).forEach((b, i) => b.addEventListener('click', () => {
    press(policy, b)
    $$('#policy-text p').forEach((p, j) => p.classList.toggle('on', i === j))
  }))

  /* ---------------------------------------------------------------- card B: app switcher */
  const ico = (a, b, body) => `<svg viewBox="0 0 48 48" aria-hidden="true"><defs><linearGradient id="g${a}" x1="0" y1="0" x2="0" y2="1">${stop(0, '#' + a) + stop(1, '#' + b)}</linearGradient></defs><rect width="48" height="48" fill="url(#g${a})"/><g fill="none" stroke="#fff" stroke-width="2.8" stroke-linecap="round" stroke-linejoin="round">${body}</g></svg>`
  const APPS = {
    code: { n: ['编辑器', 'Editor'], i: ico('3f86e8', '2256b8', '<path d="M18 16l-8 8 8 8M30 16l8 8-8 8"/>') },
    term: { n: ['终端', 'Terminal'], i: ico('3b414e', '1b1e26', '<path d="M12 17l7 7-7 7M24 32h12"/>') },
    web: { n: ['浏览器', 'Browser'], i: ico('4fb6ea', '2272bd', '<circle cx="24" cy="24" r="13"/><path d="M29 19l-3 7-7 3 3-7z"/>') },
    note: { n: ['备忘录', 'Notes'], i: ico('f0b84a', 'c98618', '<path d="M14 15h20M14 24h20M14 33h12"/>') },
    music: { n: ['音乐', 'Music'], i: ico('8b7bf0', '5742bd', '<path d="M19 32V15l14-3v17"/><circle cx="15.500" cy="32" r="3.500"/><circle cx="29.500" cy="29" r="3.500"/>') },
  }
  let order = Object.keys(APPS)
  const S = { open: true, i: 1, msg: 'pick' }
  const swMsg = {
    pick: () => t(['L1 按住中。松开就切过去。', 'L1 is held. Release it to switch.']),
    cancel: () => t([`已取消，留在${t(APPS[order[0]].n)}。点 R1 再唤出。`, `Cancelled. Still in ${t(APPS[order[0]].n)}. Tap R1 to reopen.`]),
    ok: () => t([`已切到${t(APPS[order[0]].n)}。再点 R1，就能切回来。`, `Now in ${t(APPS[order[0]].n)}. Tap R1 again to swap back.`]),
  }
  function drawApps(tick) {
    $('#apps').innerHTML = order.map((id, i) => `<div class="app${S.open && i === S.i ? ' sel' : ''}${tick && i === S.i ? ' tick' : ''}">${APPS[id].i}</div>`).join('')
    $('#app-name').textContent = t(APPS[order[S.open ? S.i : 0]].n)
    $('#sw-state').textContent = swMsg[S.msg]()
    $('#switcher').classList.toggle('closed', !S.open)
    $$('[data-sw]').forEach((b) => { b.disabled = !S.open && b.dataset.sw !== 'next' })
  }
  onLang.push(() => drawApps(false))
  $$('[data-sw]').forEach((b) => b.addEventListener('click', () => {
    const n = order.length
    const act = b.dataset.sw
    if (act === 'next') {
      if (S.open) S.i = (S.i + 1) % n
      else { S.open = true; S.i = 1 }
      S.msg = 'pick'
    } else if (act === 'prev') S.i = (S.i + n - 1) % n
    else {
      if (act === 'ok') order = [order[S.i], ...order.filter((_, i) => i !== S.i)]
      S.open = false
      S.msg = act
    }
    drawApps(act === 'next' || act === 'prev')
  }))

  /* ---------------------------------------------------------------- card C: trigger curves */
  const X0 = 24
  const W = 428
  const Y0 = 164
  const H = 144
  const curve = $('#curve')
  curve.innerHTML = `<defs><linearGradient id="cv-fill" x1="0" y1="0" x2="0" y2="1">${stop(0, AMBER, 0.3) + stop(1, AMBER, 0)}</linearGradient></defs>
    ${[0, 4, 8].map((f) => `<path d="M${X0} ${Y0 - (f / 8) * H}H${X0 + W}" stroke="rgb(255 255 255 / .09)"/><text x="${X0 - 9}" y="${Y0 - (f / 8) * H + 4}" text-anchor="end">${f}</text>`).join('')}
    ${Array.from({ length: 10 }, (_, i) => `<rect class="zone" x="${X0 + (i * W) / 10 + 1.5}" y="${Y0 - H}" width="${W / 10 - 3}" height="${H}" rx="4"/><text x="${X0 + ((i + 0.5) * W) / 10}" y="${Y0 + 20}" text-anchor="middle">${i}</text>`).join('')}
    <path class="area"/><path class="ln"/><path class="cur"/><circle class="dot" r="6"/>`
  const zones = $$('.zone', curve)
  const pull = $('#pull')
  const N = 240
  let mode = 'linear'
  let shape = Array.from({ length: N + 1 }, (_, i) => force(mode, i / N))
  let morph = 0
  const px = (i) => X0 + (i / N) * W
  const py = (f) => Y0 - (f / 8) * H
  function drawCurve() {
    const d = shape.map((f, i) => `${i ? 'L' : 'M'}${px(i).toFixed(1)} ${py(f).toFixed(1)}`).join('')
    $('.ln', curve).setAttribute('d', d)
    $('.area', curve).setAttribute('d', `${d}L${X0 + W} ${Y0}L${X0} ${Y0}Z`)
    const i = Math.round((+pull.value / 100) * N)
    $('.dot', curve).setAttribute('cx', px(i))
    $('.dot', curve).setAttribute('cy', py(shape[i]))
    $('.cur', curve).setAttribute('d', `M${px(i)} ${Y0}V${Y0 - H}`)
  }
  function curveText() {
    const x = +pull.value / 100
    const f = mode === 'vib' ? 6 * ramp(x, 0.18, 0.22) : force(mode, x)
    $('#curve-v').textContent = mode === 'vib'
      ? t([`行程 ${pull.value}% · 振幅 ${Math.round(f)} / 8`, `Travel ${pull.value}% · amplitude ${Math.round(f)} / 8`])
      : t([`行程 ${pull.value}% · 阻力 ${Math.round(f)} / 8`, `Travel ${pull.value}% · force ${Math.round(f)} / 8`])
    $('#curve-note').textContent = t(MODES[mode].note)
  }
  function setMode(m, btn) {
    mode = m
    press($('#modes'), btn)
    zones.forEach((z, i) => { z.style.opacity = MODES[m].zones[i] ? 1 : 0.2 })
    $('#bytes').textContent = encode(m).map((b) => b.toString(16).padStart(2, '0').toUpperCase()).join(' ')
    curveText()
    const from = shape
    const to = Array.from({ length: N + 1 }, (_, i) => force(m, i / N))
    const t0 = performance.now()
    cancelAnimationFrame(morph)
    const step = (now) => {
      const k = calm ? 1 : 1 - Math.pow(1 - clamp((now - t0) / 380), 3)
      shape = to.map((v, i) => from[i] + (v - from[i]) * k)
      drawCurve()
      if (k < 1) morph = requestAnimationFrame(step)
    }
    step(t0)
  }
  const modes = $('#modes')
  modes.innerHTML = Object.keys(MODES).map((m) => `<button type="button" data-mode="${m}"></button>`).join('')
  $$('button', modes).forEach((b) => b.addEventListener('click', () => setMode(b.dataset.mode, b)))
  onLang.push(() => {
    $$('button', modes).forEach((b) => { b.textContent = t(MODES[b.dataset.mode].name) + (b.dataset.mode === 'off' || b.dataset.mode === 'multi' ? '' : ` ${MODES[b.dataset.mode].id}`) })
    curveText()
  })
  pull.addEventListener('input', () => { drawCurve(); curveText() })
  setMode('weapon', $('[data-mode="weapon"]', modes))

  /* ---------------------------------------------------------------- card D: ratchet scroll */
  $('#pulse-line').setAttribute('d', cuePath('tick', 180, 96))
  const knob = $('#knob')
  const ruler = $('#ruler')
  const ctx = ruler.getContext('2d')
  const R = { v: 0, pos: 2400, last: 0, raf: 0, ticks: 0, lastTick: 0, flash: 0, y0: 0, drag: false }
  function drawRuler() {
    const w = ruler.clientWidth
    const h = ruler.clientHeight
    const dpr = Math.min(3, devicePixelRatio || 1)
    if (ruler.width !== Math.round(w * dpr) || ruler.height !== Math.round(h * dpr)) { ruler.width = Math.round(w * dpr); ruler.height = Math.round(h * dpr) }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.clearRect(0, 0, w, h)
    const scale = 0.5
    const mid = h / 2
    ctx.font = '12px ui-monospace, Menlo, monospace'
    ctx.textBaseline = 'middle'
    for (let k = Math.floor((R.pos - mid / scale) / 24); k <= (R.pos + mid / scale) / 24; k++) {
      const y = mid + (k * 24 - R.pos) * scale
      const major = k % 5 === 0
      const fade = 1 - Math.abs(y - mid) / mid
      ctx.fillStyle = `rgb(255 255 255 / ${(major ? 0.75 : 0.28) * fade})`
      ctx.fillRect(14, y - 0.75, major ? 30 : 15, 1.5)
      if (major) ctx.fillText(`${k * 24} px`, 54, y)
    }
    ctx.fillStyle = AMBER
    ctx.globalAlpha = 0.55 + 0.45 * R.flash
    ctx.fillRect(0, mid - 1 - R.flash, w, 2 + R.flash * 2)
    ctx.globalAlpha = 1
  }
  function scrollFrame(now) {
    const dt = Math.min(50, now - R.last) / 1000
    R.last = now
    const before = Math.floor(R.pos / 120)
    /* Natural scrolling: content follows the stick, so pushing down moves content down. */
    R.pos -= Math.sign(R.v) * R.v * R.v * 1300 * dt
    if (Math.floor(R.pos / 120) !== before && now - R.lastTick >= 50) {
      R.lastTick = now
      R.ticks++
      R.flash = 1
      $('#ticks').textContent = R.ticks
      const p = $('#pulse')
      p.classList.remove('go')
      p.getBoundingClientRect()
      p.classList.add('go')
    }
    R.flash = Math.max(0, R.flash - dt * 6)
    drawRuler()
    R.raf = R.v || R.flash ? requestAnimationFrame(scrollFrame) : 0
  }
  function tilt(v) {
    R.v = v
    knob.style.transform = `translateY(${v * 24}px)`
    if (v && !R.raf) { R.last = performance.now(); R.raf = requestAnimationFrame(scrollFrame) }
  }
  knob.addEventListener('pointerdown', (e) => {
    if (e.button) return
    try { knob.setPointerCapture(e.pointerId) } catch { /* synthetic */ }
    R.drag = true
    R.y0 = e.clientY
    knob.classList.add('drag')
  })
  knob.addEventListener('pointermove', (e) => { if (R.drag) tilt(clamp((e.clientY - R.y0) / 44, -1, 1)) })
  const letGo = () => { R.drag = false; knob.classList.remove('drag'); tilt(0) }
  for (const ev of ['pointerup', 'pointercancel', 'lostpointercapture', 'blur', 'keyup']) knob.addEventListener(ev, letGo)
  knob.addEventListener('keydown', (e) => {
    const v = { ArrowUp: -0.8, ArrowDown: 0.8 }[e.key]
    if (v) { e.preventDefault(); tilt(v) }
  })
  new ResizeObserver(drawRuler).observe(ruler)

  /* ---------------------------------------------------------------- default layout table */
  const ROWS = [
    ['ptr', [['左摇杆', 'Left stick']], ['推杆', 'Move'], ['鼠标指针', 'Mouse cursor'], ['径向死区 + 幂次加速曲线', 'Radial deadzone + power curve']],
    ['ptr', [['右摇杆', 'Right stick']], ['推杆', 'Move'], ['平滑滚动', 'Smooth scroll'], ['自然滚动 + 棘轮刻度震动', 'Natural scrolling + ratchet haptics']],
    ['sys', ['L2'], ['按住（≥ 0.35）', 'Hold (≥ 0.35)'], ['按住 Fn + 同步开麦', 'Hold Fn + open BT mic'], ['轻柔线性阻尼，按住说话听写', 'Light linear damping for hold-to-talk dictation']],
    ['key', ['R2'], ['扣穿（≥ 0.90）', 'Tap (≥ 0.90)'], ['Return', 'Return'], ['二段段落墙防误触', 'Two-stage wall prevents accidental sends']],
    ['ptr', ['✕'], ['按住', 'Hold'], ['鼠标左键', 'Left mouse button'], ['单击 / 双击 / 拖拽，零延迟', 'Click, double-click or drag with zero delay']],
    ['ptr', ['○'], ['短按', 'Tap'], ['鼠标右键', 'Right click'], null],
    ['key', ['□'], ['短按', 'Tap'], ['Backspace', 'Backspace'], null],
    ['key', ['△'], ['短按', 'Tap'], ['Space', 'Space'], null],
    ['key', ['R1'], ['短按', 'Tap'], ['Escape', 'Escape'], null],
    ['sys', ['L1', 'R1'], ['组合键', 'Chord'], ['切换应用（⌘ + Tab）', 'App switcher (⌘ + Tab)'], ['R1/→ 下一个，←/□ 上一个，○ 取消', 'R1/→ next, ←/□ previous, ○ cancel']],
    ['key', [['十字键', 'D-pad']], ['短按', 'Tap'], ['方向键', 'Arrow keys'], null],
    ['ptr', [['触控板 左 / 右', 'Touchpad L / R']], ['短按', 'Tap'], ['鼠标左键 / 右键', 'Left / right click'], ['单指滑动移动光标', 'Single-finger glide moves the cursor']],
    ['sys', [['静音键', 'Mute']], ['短按', 'Tap'], ['开关麦克风', 'Toggle mic'], ['同步手柄静音灯', 'Syncs with the controller mic LED']],
    ['sys', ['PS'], ['长按', 'Hold'], ['暂停 / 恢复桌面控制', 'Pause / resume desktop control'], ['暂停状态下仍可随时恢复', 'Always reachable, even while paused']],
  ]
  let cat = 'all'
  const drawKeys = () => {
    $('#keys tbody').innerHTML = ROWS.filter((r) => cat === 'all' || r[0] === cat)
      .map(([, caps, g, a, n]) => `<tr><td>${caps.map((c) => `<kbd>${Array.isArray(c) ? t(c) : c}</kbd>`).join(' + ')}</td><td>${t(g)}</td><td>${t(a)}</td><td>${n ? t(n) : ''}</td></tr>`).join('')
  }
  onLang.push(drawKeys)
  $$('#keys-seg button').forEach((b) => b.addEventListener('click', () => { cat = b.dataset.cat; press($('#keys-seg'), b); drawKeys() }))

  /* ---------------------------------------------------------------- lightbox */
  const box = $('#lightbox')
  $$('.zoom').forEach((b) => b.addEventListener('click', () => {
    const img = $('img', box)
    img.src = b.dataset.zoom
    img.alt = $('img', b).alt
    box.showModal()
    document.body.style.overflow = 'hidden'
  }))
  box.addEventListener('click', (e) => { if (e.target.tagName !== 'IMG') box.close() })
  box.addEventListener('close', () => { document.body.style.overflow = '' })

  /* ---------------------------------------------------------------- copy build commands
   * Comments are dropped (interactive zsh rejects `#` lines) and steps are joined with &&,
   * so a failed build never reaches the install step. */
  const copy = $('#copy')
  let copyTimer = 0
  copy.addEventListener('click', async () => {
    const text = $$('#cmds .l').map((l) => l.textContent).join(' && \\\n')
    try {
      await navigator.clipboard.writeText(text)
    } catch {
      const ta = document.createElement('textarea')
      ta.value = text
      ta.style.cssText = 'position:fixed;opacity:0'
      document.body.append(ta)
      ta.select()
      const ok = document.execCommand('copy')
      ta.remove()
      if (!ok) return
    }
    copy.classList.add('ok')
    clearTimeout(copyTimer)
    copyTimer = setTimeout(() => copy.classList.remove('ok'), 2000)
  })

  select('l2')
  applyLang()
})()
