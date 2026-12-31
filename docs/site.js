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
    $$('[data-src]').forEach((e) => { const src = t(e.dataset.src.split('|')); if (e.getAttribute('src') !== src) e.src = src })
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
  const header = $('#header')
  const stick = () => header.classList.toggle('stuck', scrollY > 8)
  addEventListener('scroll', stick, { passive: true })
  stick()

  /* ---------------------------------------------------------------- haptic synthesis
   * A port of synthesize_cue() in crates/ds-core/src/haptic.rs: same grains, same mulberry32
   * noise, same soft clip. The drawings and the sounds both come from render(); there are no
   * audio files. Grain: [freq, end freq, duration, attack, decay, amp, pan, noise, delay].
   * `id` is the HapticCue discriminant (it seeds the noise). `air` is NOT in the engine: it is
   * a 2.2 kHz click for speakers that cannot reproduce a 9 ms pulse at 170 Hz. */
  /* Physical tactile feedback: iPhone/iOS Safari Taptic Engine via hidden <input type="checkbox" switch>,
   * Android via navigator.vibrate(), plus optional Gamepad dual-rumble when a real controller is paired. */
  const haptic = (() => {
    const ua = navigator.userAgent || ''
    const isIOS = /iP(hone|ad|od)/.test(ua) || (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1)
    const isSafari = /^((?!chrome|crios|fxios|android).)*safari/i.test(ua)
    const useSwitch = isIOS || (isSafari && navigator.maxTouchPoints > 0)
    const canVibrate = !useSwitch && typeof navigator.vibrate === 'function'
    const PATTERNS = {
      tick: { vib: 8, taps: [0], gp: [28, 0.22, 0.06] },
      tap: { vib: 12, taps: [0], gp: [45, 0.35, 0.14] },
      wall: { vib: [22, 32, 16], taps: [0, 55], gp: [95, 0.55, 0.65] },
      mic: { vib: [10, 48, 14], taps: [0, 62], gp: [60, 0.32, 0.18] },
      micoff: { vib: [12, 38, 8], taps: [0], gp: [45, 0.24, 0.10] },
      profile: { vib: [14, 48, 18], taps: [0, 68], gp: [75, 0.42, 0.30] },
    }
    let label = null
    let lastAt = 0
    const ensureSwitch = () => {
      if (label || !document.body) return label
      const id = 'ds-taptic-sw'
      const l = document.createElement('label')
      l.htmlFor = id
      l.setAttribute('aria-hidden', 'true')
      l.style.cssText = 'position:fixed;left:-9999px;top:0;width:1px;height:1px;opacity:0;pointer-events:none;overflow:hidden'
      const inp = document.createElement('input')
      inp.type = 'checkbox'
      inp.id = id
      inp.tabIndex = -1
      inp.setAttribute('switch', '')
      l.appendChild(inp)
      document.body.appendChild(l)
      label = l
      return label
    }
    const fireSwitch = () => {
      const l = ensureSwitch()
      if (l) try { l.click() } catch { /* ignore */ }
    }
    const fireGamepad = (spec) => {
      if (!spec || !navigator.getGamepads) return
      try {
        const gp = [...navigator.getGamepads()].find((g) => g && g.connected && g.vibrationActuator?.playEffect)
        if (gp) gp.vibrationActuator.playEffect('dual-rumble', { duration: spec[0], weakMagnitude: spec[1], strongMagnitude: spec[2] }).catch(() => {})
      } catch { /* unsupported */ }
    }
    function pulse(name = 'tap') {
      const spec = PATTERNS[name] || PATTERNS.tap
      const now = performance.now()
      if (now - lastAt < 38) return
      lastAt = now
      if (useSwitch) {
        /* First tap fires synchronously inside the user gesture stack to wake the iOS Taptic Engine. */
        fireSwitch()
        for (let i = 1; i < spec.taps.length; i++) setTimeout(fireSwitch, spec.taps[i])
      } else if (canVibrate) {
        try { navigator.vibrate(spec.vib) } catch { /* blocked before gesture */ }
      }
      fireGamepad(spec.gp)
    }
    return { pulse, isIOS, useSwitch }
  })()

  const CUES = {
    tap: { id: 0, air: 0.35, g: [[190, 150, 0.07, 0.0015, 0.018, 0.82, 0, 0.3, 0], [250, 210, 0.035, 0.001, 0.009, 0.35, 0, 0.1, 0.04]] },
    tick: { id: 1, air: 0.62, g: [[170, 170, 0.009, 0.0004, 0.004, 0.85, 0, 0, 0]] },
    mic: { id: 2, air: 0, g: [[280, 360, 0.085, 0.002, 0.028, 0.65, -0.15, 0, 0], [440, 620, 0.1, 0.002, 0.032, 0.72, 0.15, 0, 0.05]] },
    micoff: { id: 3, air: 0, g: [[520, 390, 0.08, 0.002, 0.026, 0.65, 0.15, 0, 0], [330, 230, 0.1, 0.002, 0.032, 0.72, -0.15, 0, 0.05]] },
    profile: { id: 4, air: 0.35, g: [[310, 250, 0.05, 0.001, 0.012, 0.72, 0, 0.18, 0], [390, 330, 0.055, 0.001, 0.013, 0.82, 0.1, 0.18, 0.05]] },
    wall: { id: 5, air: 0.5, g: [[150, 95, 0.11, 0.001, 0.028, 0.88, 0, 0.35, 0], [360, 260, 0.045, 0.0008, 0.009, 0.48, 0, 0.3, 0.001]] },
  }
  const TAU = 2 * Math.PI
  function mulberry32(seed) {
    return () => {
      seed = (seed + 0x6D2B79F5) | 0
      let x = Math.imul(seed ^ (seed >>> 15), seed | 1)
      x ^= x + Math.imul(x ^ (x >>> 7), x | 61)
      return ((x ^ (x >>> 14)) >>> 0) / 4294967296
    }
  }
  const peakOf = (...chans) => chans.reduce((m, c) => c.reduce((a, v) => Math.max(a, Math.abs(v)), m), 1e-9)
  /** Stereo PCM exactly as the coils get it; pass `air` for the loudspeaker layer. */
  function render(name, sr, air = 0) {
    const { id, g } = CUES[name]
    const n = Math.ceil(Math.max(...g.map((x) => x[8] + x[2])) * sr)
    const L = new Float64Array(n)
    const R = new Float64Array(n)
    const rnd = mulberry32(0x12345678 ^ Math.imul(id, 0x9E3779B9))
    for (const [f0, f1, dur, atk, dec, amp, pan, noise, delay] of g) {
      const at = Math.round(delay * sr)
      const len = Math.round(dur * sr)
      const a = (pan + 1) * Math.PI / 4
      const k = 1 / (dec * sr)
      const lpK = 1 - Math.exp(-TAU * Math.max(f0 * 3, 200) / sr)
      let phase = 0
      let lp = 0
      for (let i = 0; i < len && at + i < n; i++) {
        phase += TAU * f0 * Math.pow(f1 / f0, i / len) / sr
        let v = Math.sin(phase)
        if (noise) {
          lp += (rnd() * 2 - 1 - lp) * lpK
          v = v * (1 - noise) + lp * Math.exp(-3 * i * k) * noise * 2
        }
        v *= Math.min(1, i / (atk * sr)) * Math.exp(-i * k) * Math.min(1, (len - i) / (0.002 * sr)) * amp
        L[at + i] += v * Math.cos(a)
        R[at + i] += v * Math.sin(a)
      }
    }
    const norm = 1.15 / peakOf(L, R)
    for (const c of [L, R]) for (let i = 0; i < n; i++) c[i] = Math.tanh(c[i] * norm)
    if (!air) return [L, R]
    for (const c of [L, R]) {
      for (let i = 0; i < n; i++) {
        const x = i / sr
        c[i] = 0.75 * c[i] + (x < 0.009 ? air * Math.sin(TAU * 2200 * x) * Math.exp(-x / 0.0018) * Math.min(1, (0.009 - x) / 0.002) : 0)
      }
    }
    const top = peakOf(L, R)
    for (const c of [L, R]) for (let i = 0; i < n; i++) c[i] /= top
    return [L, R]
  }
  function cuePath(cue, w, h) {
    const v = render(cue, 48000)[0]
    const top = peakOf(v)
    const N = 420
    let d = ''
    for (let i = 0; i <= N; i++) d += `${i ? 'L' : 'M'}${((i / N) * w).toFixed(1)} ${(h / 2 - (v[Math.round((i / N) * (v.length - 1))] / top) * h * 0.46).toFixed(1)}`
    return d
  }

  /* Only presses, drags and keys make sound. Hover, the idle tour and page load never do. */
  const snd = $('#snd')
  const sound = (() => {
    const AC = window.AudioContext || window.webkitAudioContext
    const buffers = {}
    const last = {}
    let on = true
    let ctx
    let out
    try { on = localStorage.getItem('ds-sound') !== 'off' } catch { /* private mode */ }
    /** Must run inside a user gesture (autoplay policy); harmless to call again. */
    function unlock() {
      if (!on || !AC) return
      if (!ctx) {
        ctx = new AC({ latencyHint: 'interactive' })
        out = ctx.createGain()
        out.gain.value = 0.3
        out.connect(ctx.destination)
        ctx.onstatechange = () => hint()
      }
      if (ctx.state !== 'running') ctx.resume().catch(() => { /* no gesture yet */ })
    }
    async function play(name, { delay = 0, pan = 0 } = {}) {
      if (!name) return
      /* Trigger physical haptics synchronously before any await so iOS Safari keeps user activation. */
      if (!delay || haptic.useSwitch) haptic.pulse(name)
      else setTimeout(() => haptic.pulse(name), Math.round(delay * 1000))
      if (!on) return
      unlock()
      if (!ctx) return
      if (ctx.state !== 'running') {
        /* Drop anything the browser held back for longer than 150 ms: late feedback is worse than none. */
        const asked = performance.now()
        await ctx.resume().catch(() => {})
        if (!on || ctx.state !== 'running' || performance.now() - asked > 150) return
      }
      const at = ctx.currentTime + delay
      if (Math.abs(at - (last[name] ?? -1)) < 0.045) return
      last[name] = at
      if (!buffers[name]) {
        const pcm = render(name, ctx.sampleRate, CUES[name].air)
        const b = buffers[name] = ctx.createBuffer(2, pcm[0].length, ctx.sampleRate)
        pcm.forEach((c, i) => b.copyToChannel(Float32Array.from(c), i))
      }
      const src = ctx.createBufferSource()
      src.buffer = buffers[name]
      src.playbackRate.value = 1 + (Math.random() - 0.5) * 0.04
      let tail = src
      if (ctx.createStereoPanner) {
        const p = ctx.createStereoPanner()
        p.pan.value = pan
        tail = src.connect(p)
      }
      tail.connect(out)
      src.start(at)
      snd.classList.remove('hit')
      snd.getBoundingClientRect()
      snd.classList.add('hit')
    }
    return {
      play,
      unlock,
      get on() { return on },
      get waiting() { return on && ctx?.state !== 'running' },
      set on(v) {
        on = v
        try { localStorage.setItem('ds-sound', v ? 'on' : 'off') } catch { /* private mode */ }
        if (!v) ctx?.suspend()
      },
    }
  })()
  const drawSound = () => snd.setAttribute('aria-checked', String(sound.on))
  snd.addEventListener('click', () => {
    sound.on = !sound.on
    drawSound()
    hint()
    sound.play('tap')
  })
  drawSound()
  /* On touch screens pointerdown is not a user activation; pointerup is. */
  for (const ev of ['pointerup', 'keydown']) document.addEventListener(ev, () => sound.unlock())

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

  /* cap label, colour, ring centre, pill text, full description (for aria-label), sound,
   * p: text on press, l: text on long press, w: waveform, force: trigger curve instead */
  const KEYS = {
    l2: { cap: 'L2', c: ICE, at: [151, 36], h: ['按住说话', 'Hold to talk'], d: ['按住 Fn，同时开麦', 'Hold Fn and open the mic'], p: ['正在听你说', 'Listening'], s: 'mic', force: 'linear' },
    r2: { cap: 'R2', c: AMBER, at: [489, 36], h: ['扣下发送', 'Pull to send'], d: ['扣穿段落墙，回车发送', 'Pull through the wall to press Return'], p: ['过墙，已发送', 'Through. Sent.'], s: 'wall', force: 'weapon' },
    l1: { cap: 'L1 + R1', c: VIOLET, also: 'r1', at: [151, 70], h: ['切换应用', 'Switch apps'], d: ['⌘ + Tab 应用切换器', '⌘ + Tab app switcher'], p: ['⌘ + Tab', '⌘ + Tab'], s: 'tick', w: 'tick' },
    r1: { cap: 'R1', c: VIOLET, at: [489, 70], h: ['Esc', 'Escape'], s: 'tap', w: 'tap' },
    cross: { cap: '✕', c: ICE, at: [507, 222], h: ['鼠标左键', 'Left click'], l: ['按住了，可以拖', 'Held. Drag away.'], s: 'tap', w: 'tap' },
    circle: { cap: '○', c: ICE, at: [544, 185], h: ['鼠标右键', 'Right click'], s: 'tap', w: 'tap' },
    square: { cap: '□', c: ICE, at: [470, 185], h: ['退格', 'Backspace'], s: 'tap', w: 'tap' },
    triangle: { cap: '△', c: ICE, at: [507, 148], h: ['空格', 'Space'], s: 'tap', w: 'tap' },
    dpad: { cap: ['十字键', 'D-pad'], c: ICE, at: [133, 185], h: ['方向键', 'Arrow keys'] },
    ls: { cap: ['左摇杆', 'Left stick'], c: ICE, at: [223, 268], h: ['移动指针', 'Move the pointer'] },
    rs: { cap: ['右摇杆', 'Right stick'], c: AMBER, at: [417, 268], h: ['滚动，带刻度', 'Scroll in clicks'], d: ['自然滚动，每 120 px 一次刻度', 'Natural scrolling, one click every 120 px'], s: 'tick', w: 'tick' },
    touchpad: { cap: ['触控板', 'Touchpad'], c: ICE, at: [320, 142], h: ['滑动移光标', 'Glide and click'], d: ['滑动移动光标，左右半边分别是左右键', 'Glide to move; the halves click left and right'], s: 'tap', w: 'tap' },
    mute: { cap: ['静音键', 'Mute'], c: AMBER, at: [320, 296], h: ['开关麦克风', 'Toggle the mic'], s: 'mic', w: 'mic' },
    create: { cap: 'Create', c: ICE, at: [181, 112], h: ['默认留空，随你改', 'Unbound. Yours to set.'] },
    options: { cap: 'Options', c: ICE, at: [459, 112], h: ['默认留空，随你改', 'Unbound. Yours to set.'] },
    ps: { cap: 'PS', c: ICE, at: [320, 262], h: ['长按，暂停控制', 'Hold to pause'], d: ['长按暂停或恢复桌面控制', 'Hold to pause or resume desktop control'], l: ['桌面控制已暂停', 'Control paused'], s: 'profile', w: 'profile' },
  }
  /* Hold L1 and these controls become an edit and navigation layer. */
  const LAYER = {
    cross: ['复制 ⌘C', 'Copy ⌘C'], circle: ['粘贴 ⌘V', 'Paste ⌘V'], square: ['剪切 ⌘X', 'Cut ⌘X'], triangle: ['全选 ⌘A', 'Select all ⌘A'],
    Left: ['后退 M4', 'Back M4'], Right: ['前进 M5', 'Forward M5'], Down: ['撤销 ⌘Z', 'Undo ⌘Z'], Up: ['重做 ⇧⌘Z', 'Redo ⇧⌘Z'],
  }
  const INVITE = ['按一下，真的会响', 'Press me. I click.']
  const TAIL = ['尾音 400 ms', '400 ms tail']

  /* Everything the 3D controller needs to know. This file writes it, scene3d.js reads it, and
   * the hooks stay no-ops until (or unless) the 3D scene is running. */
  const rig = {
    travel: { l2: 0, r2: 0 }, stick: { ls: [0, 0], rs: [0, 0] }, // hero drawing or real controller
    card: { l2: 0, r2: 0, ry: 0 }, // the cards further down
    down: new Set(), dirs: new Set(), taps: new Set(), on: 'l2',
    voice: 0, buzz: 0, live: false, light: ICE, pointer: [0, 0],
    kick() {}, pick: null,
  }
  const tapPart = (name, ms = 130) => { rig.taps.add(name); setTimeout(() => rig.taps.delete(name), ms) }

  const stage = $('#stage')
  const key = (id, shape, mark = '', hit = '') =>
    `<g class="key" data-key="${id}" style="--k:${KEYS[id].c}" tabindex="0" role="button">${hit}<g class="f" stroke-width="1.2">${shape}</g><g class="o glowable" stroke-width="1.2">${shape}</g><g class="m">${mark}</g></g>`
  const trigger = (id) => {
    const r = id === 'r2'
    return `<g class="key" data-key="${id}" style="--k:${KEYS[id].c}" tabindex="0" role="button"><g ${r ? FLIP : ''}>
      <path class="rim" d="${L2}" fill="url(#p-shoulder)" stroke="rgb(255 255 255 / .18)" stroke-width="1.3"/>
      <g clip-path="url(#p-l2)"><rect class="trig-fill" x="100" y="7" width="100" height="61" fill="var(--k)" style="transform:translateY(61px)"/></g></g>
      <text class="m" x="${r ? 489 : 151}" y="34" text-anchor="middle" font-size="13" font-weight="600">${id.toUpperCase()}</text></g>`
  }
  const thumb = (id, cx) => `<g class="key" data-key="${id}" style="--k:${KEYS[id].c}" tabindex="0" role="button">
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
    ${key('create', '<rect x="-6" y="-14" width="12" height="28" rx="6" transform="translate(181 112) rotate(-14)"/>')}${key('options', '<rect x="-6" y="-14" width="12" height="28" rx="6" transform="translate(459 112) rotate(14)"/>')}
    ${key('dpad', arms, marks, '<circle cx="133" cy="185" r="50" fill="transparent"/>')}
    ${face('triangle', 0, -1)}${face('circle', 1, 0)}${face('cross', 0, 1)}${face('square', -1, 0)}
    ${thumb('ls', 223)}${thumb('rs', 417)}
    <g pointer-events="none">${[-2, -1, 0, 1, 2].map((i) => `<rect x="${CX + i * 13 - 3.5}" y="213" width="7" height="3" rx="1.5" fill="${i ? 'rgb(255 255 255 / .13)' : '#f2f4f7'}"/>`).join('')}</g>
    ${key('ps', '<circle cx="320" cy="262" r="16"/>', '<text x="320" y="266.500" text-anchor="middle" font-size="12" font-weight="700">PS</text>')}
    ${key('mute', '<rect x="301" y="289" width="38" height="15" rx="7.5"/>', '<rect x="310" y="295" width="20" height="3" rx="1.500" opacity=".5"/>', '<rect x="290" y="281" width="60" height="32" rx="12" fill="transparent"/>')}
    <circle class="ring" id="ring" r="14"/></svg>`

  /* ---------------------------------------------------------------- the opening, then the strip under the headline
   * Phosphor Silk: three silk waves enter the DualSense and condense into classical verse flowing into a Mac mini. */
  const APPLE = 'M12.152 6.896c-.948 0-2.415-1.078-3.96-1.04-2.04.027-3.91 1.183-4.961 3.014-2.117 3.675-.546 9.103 1.519 12.09 1.013 1.454 2.208 3.09 3.792 3.039 1.52-.065 2.09-.987 3.935-.987 1.831 0 2.35.987 3.96.948 1.637-.026 2.676-1.48 3.676-2.948 1.156-1.688 1.636-3.325 1.662-3.415-.039-.013-3.182-1.221-3.22-4.857-.026-3.04 2.48-4.494 2.597-4.559-1.429-2.09-3.623-2.324-4.39-2.376-2-.156-3.675 1.09-4.61 1.09zM15.53 3.83c.843-1.012 1.4-2.427 1.245-3.83-1.207.052-2.662.805-3.532 1.818-.78.896-1.454 2.338-1.273 3.714 1.338.104 2.715-.688 3.559-1.701'
  const talk = $('#talk')
  {
    const fx = (n) => +n.toFixed(2)
    const TRIG = 'M108,82 C108,46 124,24 152,23 C178,22 191,38 192,66 Z'
    const GL = { x: 'M-6 -6L6 6M6 -6L-6 6', o: 'M-7 0a7 7 0 1 0 14 0a7 7 0 1 0-14 0', s: 'M-6 -6H6V6H-6Z', t: 'M0 -7.5L7.500 5.500H-7.500Z' }
    const lg = (id, stops, v = '0 0 1 0', units = '') => {
      const [a, b, c, d] = v.split(' ')
      return `<linearGradient id="${id}" x1="${a}" y1="${b}" x2="${c}" y2="${d}"${units ? ' gradientUnits="userSpaceOnUse"' : ''}>${stops.map(([o, col, al = 1]) => `<stop offset="${o}" stop-color="${col}" stop-opacity="${al}"/>`).join('')}</linearGradient>`
    }
    /* DualSense fine linework using the site's own shell curves. */
    const drawPad = (x, y, s) => {
      const faces = [['t', 0, -1], ['o', 1, 0], ['x', 0, 1], ['s', -1, 0]].map(([g, a, b]) => {
        const X = 507 + a * 37, Y = 185 + b * 37
        return `<circle class="k3 S-hide" cx="${X}" cy="${Y}" r="17"/><path class="k3 L-only" d="${GL[g]}" transform="translate(${X} ${Y})"/><circle class="k2 S-only" cx="${X}" cy="${Y}" r="11"/>`
      }).join('')
      const dpadArms = [0, 90, 180, 270].map((a) => `<path class="k3 L-only" d="${ARM}" transform="translate(133 185) rotate(${a})"/>`).join('')
      const plus = '<path class="k2 S-only" d="M122 148h22v26h26v22h-26v26h-22v-26h-26v-22h26z"/>'
      return `<g transform="translate(${x} ${y}) scale(${s})" style="--u:calc(var(--U)/${s})">
        <g mask="url(#ts-pm)"><path class="k1" d="${L1}"/><path class="k1" d="${L1}" ${FLIP}/></g>
        <g mask="url(#ts-pt)"><path class="k1" d="${TRIG}" ${FLIP}/><g id="t-l2"><path class="l2g" d="${TRIG}"/><path class="k1 l2s" d="${TRIG}"/></g></g>
        <path class="k1" d="${BODY}"/>
        <g clip-path="url(#ts-pc)"><path class="k2" d="${CENTRE}"/></g>
        <path class="k2" d="${TOUCH}"/>
        <g id="t-lamps">${LIGHTS.map((d) => `<path class="lampg" d="${d}"/><path class="lamp" d="${d}"/>`).join('')}</g>
        ${dpadArms}${plus}${faces}
        ${[223, 417].map((c) => `<circle class="k2" cx="${c}" cy="268" r="37"/><circle class="k3 S-hide" cx="${c}" cy="268" r="25"/>`).join('')}
        <g class="L-only"><rect class="k3" x="-5" y="-12" width="10" height="24" rx="5" transform="translate(181 112) rotate(-14)"/><rect class="k3" x="-5" y="-12" width="10" height="24" rx="5" transform="translate(459 112) rotate(14)"/>
        <circle class="k3" cx="320" cy="258" r="13"/><rect class="k3" x="303" y="287" width="34" height="11" rx="5.500"/></g></g>`
    }
    /* Mac mini (127 x 127 x 50 mm), orthographic projection at yaw -27 deg, pitch 24 deg. */
    const drawMac = (cx, cy, w, yawDeg, pitchDeg) => {
      const k = w / 127, th = yawDeg * Math.PI / 180, ph = pitchDeg * Math.PI / 180
      const c = Math.cos(th), s = Math.sin(th), sp = Math.sin(ph), cp = Math.cos(ph)
      const P = (x, y, z) => [cx + k * (x * c - y * s), cy + k * ((x * s + y * c) * sp - (z - 25) * cp)]
      const plan = (half, r) => {
        const out = [], q = half - r
        for (const [sx, sy, a0] of [[1, 1, 0], [-1, 1, 90], [-1, -1, 180], [1, -1, 270]]) for (let i = 0; i <= 24; i++) { const a = (a0 + i * 3.75) * Math.PI / 180; out.push([sx * q + r * Math.cos(a), sy * q + r * Math.sin(a)]) }
        return out
      }
      const line = (pts, close) => 'M' + pts.map((p) => p.map(fx).join(' ')).join('L') + (close ? 'Z' : '')
      const ring = (half, r, z) => line(plan(half, r).map(([x, y]) => P(x, y, z)), true)
      const base = plan(63.5, 27)
      const X = base.map(([x, y]) => x * c - y * s), D = base.map(([x, y]) => x * s + y * c)
      const best = (sg) => X.reduce((b, v, i) => (sg * v > sg * X[b] + 1e-6 || (Math.abs(v - X[b]) < 1e-6 && D[i] > D[b]) ? i : b), 0)
      const R = best(1), L = best(-1), n = base.length, front = []
      for (let i = R; ; i = (i + 1) % n) { front.push(base[i]); if (i === L) break }
      const wall = line([P(...front[0], 50), ...front.map((p) => P(...p, 0)), P(...front[front.length - 1], 50)])
      const o = P(0, 63.5, 25), tp = P(0, 0, 50)
      return `<path class="k1" d="${wall}"/><path class="k1" d="${ring(63.5, 27, 50)}"/><path class="k3 L-only" d="${ring(60, 24.5, 50)}"/>
        <g transform="matrix(${[c * k, s * sp * k, -s * k, c * sp * k, ...tp].map((v) => v.toFixed(4)).join(' ')})" style="--u:calc(var(--U)/${k})"><path class="logo" d="${APPLE}" transform="translate(-21 -22) scale(1.75)"/></g>
        <g transform="matrix(${[c * k, s * sp * k, 0, cp * k, ...o].map((v) => v.toFixed(4)).join(' ')})" style="--u:calc(var(--U)/${k})">
          <rect class="k2" x="-34" y="-5" width="4" height="10" rx="2"/><rect class="k2" x="-22" y="-5" width="4" height="10" rx="2"/><circle class="k2" cx="36" cy="0" r="2.600"/><circle id="t-ledg" class="ledg" cx="24" cy="0" r="8"/><circle id="t-led" class="led" cx="24" cy="0" r="1.300"/></g>`
    }
    const metal = [[0, '#f6f9ff'], [0.32, '#b4bdce'], [0.62, '#586275'], [1, '#3e4656']]
    talk.innerHTML = `<svg id="t-svg" class="tk ${zh ? 'zh' : 'en'} SM" viewBox="0 0 1080 200" aria-hidden="true" style="--U:2.3;--u:2.3"><defs>
      ${lg('ts-m', metal, '0 0 1 1')}${lg('ts-p', [[0, '#f6f9ff'], [0.5, '#aab4c6'], [1, '#39414f', 0.2]], '40 20 96 190', 1)}
      ${lg('ts-s', [[0, '#62b8ff', 0], [0.16, '#8fd0ff'], [0.6, '#62b8ff'], [1, '#62b8ff', 0.1]], '126 0 352 0', 1)}
      ${lg('ts-t', [[0, '#5fe0ff', 0], [0.25, '#5fe0ff', 0.6], [0.75, '#5b8cff', 0.5], [1, '#5b8cff', 0]], '126 0 352 0', 1)}
      ${lg('ts-o', [[0, '#62b8ff', 0], [0.2, '#62b8ff', 0.7], [0.7, '#62b8ff', 0.35], [1, '#62b8ff', 0]], '590 0 900 0', 1)}
      ${lg('ts-w', [[0, '#8fcdff'], [0.35, '#f3f8ff'], [1, '#dcebff']], '0 0 1 0')}
      ${lg('ts-vg', [[0, '#000'], [0.17, '#fff'], [0.83, '#fff'], [1, '#000']], '598 0 894 0', 1)}
      <radialGradient id="ts-led"><stop stop-color="#62b8ff" stop-opacity=".75"/><stop offset="1" stop-color="#62b8ff" stop-opacity="0"/></radialGradient>
      <filter id="ts-b" filterUnits="userSpaceOnUse" x="60" y="-40" width="900" height="290"><feGaussianBlur stdDeviation="7"/></filter>
      <mask id="ts-pm" maskUnits="userSpaceOnUse" x="-20" y="-20" width="680" height="520"><rect x="-20" y="-20" width="680" height="520" fill="#fff" stroke="none"/><path d="${BODY}" fill="#000" stroke="none"/></mask>
      <mask id="ts-pt" maskUnits="userSpaceOnUse" x="-20" y="-20" width="680" height="520"><rect x="-20" y="-20" width="680" height="520" fill="#fff" stroke="none"/><g fill="#000" stroke="none"><path d="${BODY}"/><path d="${L1}"/><path d="${L1}" ${FLIP}/></g></mask>
      <mask id="ts-vm" maskUnits="userSpaceOnUse" x="598" y="0" width="296" height="200"><rect x="598" y="0" width="296" height="200" fill="url(#ts-vg)" stroke="none"/></mask>
      <clipPath id="ts-pc"><path d="${BODY}"/></clipPath>
      <path id="ts-track" d="M260 96H1220"/></defs>
      <g class="p"><path class="bust k1" d="M156 190C144 172 114 169 103 155C97 146 96 135 98 123C113 112 121 92 119 67C117 39 101 21 80 21C57 21 42 41 44 67C45 87 53 98 54 114C55 132 50 145 36 155C22 165 6 170 -4 190"/>
        <path class="k2" d="M98 123C86 125 74 119 66 107"/><path class="k3" d="M84 28C100 37 107 54 104 76C102 88 99 98 94 106"/></g>
      <g id="t-silks"><path class="silk1 bloom" data-silk="0"/><path class="silk2" data-silk="1"/><path class="silk2" data-silk="2"/><path class="silk1" data-silk="0"/></g>
      <g class="p">${drawPad(352.2, 13.5, 0.384)}</g>
      <g id="t-outs"><path class="out bloom" data-out="1"/><path class="out" data-out="1"/><path class="out o2" data-out="2"/></g>
      <g mask="url(#ts-vm)"><g id="t-poems"><text class="poem halo"><textPath id="t-tp0" href="#ts-track"></textPath></text><text class="poem"><textPath id="t-tp1" href="#ts-track"></textPath></text></g></g>
      <g class="p"><g id="t-mac">${drawMac(985, 101, 142, -27, 24)}</g></g></svg>`

    const svg = $('#t-svg')
    const actors = $$('.p', svg)
    const silks = $$('[data-silk]', svg)
    const outs = $$('[data-out]', svg)
    const poems = $$('.poem', svg)
    const tpaths = [$('#t-tp0'), $('#t-tp1')]
    const track = $('#ts-track')
    const [l2, lamps, led, ledg, silkWrap, outWrap] = ['l2', 'lamps', 'led', 'ledg', 'silks', 'outs'].map((id) => $(`#t-${id}`))
    const shuffle = (arr) => {
      const a = arr.slice()
      for (let i = a.length - 1; i > 0; i--) {
        const j = Math.floor(Math.random() * (i + 1))
        ;[a[i], a[j]] = [a[j], a[i]]
      }
      return a
    }
    /* Multilingual "Achieve RSI, must be done" bank (LTR & CJK scripts for crisp SVG textPath rendering). */
    const RSI_ZH = '实现 RSI，务必完成'
    const RSI_EN = 'Achieve RSI, without fail'
    const RSI_ALL = [
      RSI_ZH,
      RSI_EN,
      '實現 RSI，務必完成',
      'RSIを実現せよ、必ず',
      'RSI 달성, 반드시 완수',
      'Atteindre la RSI, à tout prix',
      'RSI erreichen, unbedingt',
      'Lograr la RSI, sin falta',
      'Raggiungere la RSI, a ogni costo',
      'Alcançar a RSI, sem falta',
      'Достичь RSI, любой ценой',
      'RSI perfice, necesse est',
      'Πέτυχε RSI, οπωσδήποτε',
      'Bereik RSI, hoe dan ook',
      'Uppnå RSI, till varje pris',
      'Osiągnij RSI, za wszelką cenę',
      'RSI’ye ulaş, ne olursa olsun',
      'Đạt được RSI, bằng mọi giá',
    ]
    const buildDeck = (first, withFirst) => {
      const rest = shuffle(RSI_ALL.filter((x) => x !== first))
      return withFirst ? [first, ...rest] : shuffle(RSI_ALL)
    }
    let zhDeck = buildDeck(RSI_ZH, true)
    let enDeck = buildDeck(RSI_EN, true)
    const pickVerse = (step) => {
      if (zh) {
        if (step >= zhDeck.length) zhDeck = zhDeck.concat(buildDeck(RSI_ZH, false))
        return zhDeck[step]
      }
      if (step >= enDeck.length) enDeck = enDeck.concat(buildDeck(RSI_EN, false))
      return enDeck[step]
    }
    /* Continuously morphing multi-bend cubic Bezier track: smoothly interpolates toward new random
     * wave targets every frame so the silk ribbon and text path never snap or jump. */
    const rand = (a, b) => a + Math.random() * (b - a)
    const LEAD = 320 // hidden lead-in / lead-out outside the feathered mask
    const makeShape = () => {
      const sign = Math.random() < 0.5 ? 1 : -1
      return {
        xs: [598, rand(660, 682), rand(734, 758), rand(812, 834), 894],
        ys: [96 + rand(-7, 7), 96 + sign * rand(15, 23), 96 - sign * rand(14, 22), 96 + sign * rand(10, 17), 100],
      }
    }
    const shapeNow = makeShape()
    let shapeTgt = makeShape()
    let shapeTargetStep = 0
    let prevTime = 0
    const buildRibbon = (xs, ys) => {
      let mid = ''
      for (let i = 0; i < 4; i++) {
        const mx = (xs[i] + xs[i + 1]) / 2
        mid += `C${fx(mx)} ${fx(ys[i])} ${fx(mx)} ${fx(ys[i + 1])} ${fx(xs[i + 1])} ${fx(ys[i + 1])}`
      }
      return {
        d: `M${fx(xs[0] - LEAD)} ${fx(ys[0])}L${fx(xs[0])} ${fx(ys[0])}${mid}L${fx(xs[4] + LEAD)} ${fx(ys[4])}`,
        vis: `M${fx(xs[0])} ${fx(ys[0])}${mid}`,
      }
    }
    const SILK = [[30, 15.5, 0], [23, 13.5, 1.25], [17, 17, 2.5]]
    const soft = (s, a, b) => { const k = clamp((s - a) / (b - a)); return k * k * (3 - 2 * k) }
    const pathOf = (x0, x1, fn, N = 96) => {
      let d = ''
      for (let i = 0; i <= N; i++) { const k = i / N; d += `${i ? 'L' : 'M'}${fx(x0 + k * (x1 - x0))} ${fx(fn(k))}` }
      return d
    }
    const OPEN = 3.0 // seconds of the opening
    const EVERY = 3.6 // one continuous vortex-accelerated cadence
    let opening = root.classList.contains('intro')
    let grow = 1
    let shown = ''
    let baseSize = 25
    let baseLs = 2.5
    let poemLen = 180
    let lastS = 2.0
    let start = 0
    let raf = 0
    const syncScale = () => {
      const w = talk.offsetWidth || 470
      const visW = Math.max(240, w * (opening ? grow : 1))
      const u = fx(1080 / visW)
      svg.style.setProperty('--U', u)
      svg.style.setProperty('--u', u)
      svg.classList.toggle('LG', visW > 640)
      svg.classList.toggle('SM', visW <= 640)
    }
    /* Exponential vortex suction: brisk clear entry, then ~13.5x acceleration as Mac mini pulls it in. */
    const VORTEX_K = 2.6
    const VORTEX_DEN = Math.exp(VORTEX_K) - 1
    const suction = (k) => (Math.exp(VORTEX_K * clamp(k)) - 1) / VORTEX_DEN
    const setPoem = (text, step, s, progress) => {
      const dt = Math.min(0.08, Math.max(0, s - prevTime))
      prevTime = s
      if (step !== shapeTargetStep) {
        shapeTargetStep = step
        shapeTgt = makeShape()
      }
      /* Smoothly morph control points toward the next random curve + gentle living drift (zero snap). */
      const kMorph = calm ? 0 : (1 - Math.exp(-dt * 1.45))
      const xs = shapeNow.xs.slice()
      const ys = shapeNow.ys.slice()
      for (let i = 0; i < 5; i++) {
        shapeNow.xs[i] += (shapeTgt.xs[i] - shapeNow.xs[i]) * kMorph
        shapeNow.ys[i] += (shapeTgt.ys[i] - shapeNow.ys[i]) * kMorph
        xs[i] = shapeNow.xs[i]
        ys[i] = shapeNow.ys[i] + (calm || i === 4 ? 0 : Math.sin(s * 1.3 + i * 1.55) * (i === 0 ? 2 : 4))
      }
      const c = buildRibbon(xs, ys)
      track.setAttribute('d', c.d)
      const totalLen = track.getTotalLength() || (296 + LEAD * 2)
      if (text !== shown) {
        shown = text
        const isCjk = /[\u3040-\u9fff\uac00-\ud7af]/.test(text)
        baseLs = isCjk ? 2 : 0.4
        baseSize = isCjk ? 25 : 23
        tpaths.forEach((tp) => { tp.textContent = text })
        poems.forEach((p) => {
          p.setAttribute('font-size', baseSize)
          p.style.letterSpacing = `${baseLs}px`
        })
        const len = text ? tpaths[1].getComputedTextLength() : 0
        if (len > 260) {
          baseSize = fx(baseSize * (260 / len))
          poems.forEach((p) => p.setAttribute('font-size', baseSize))
          poemLen = 260
        } else {
          poemLen = len || 180
        }
      }
      const midLen = Math.max(296, totalLen - LEAD * 2)
      const startOff = LEAD - poemLen / 2 - 10
      const endOff = LEAD + midLen + poemLen / 2 + 14
      const q = calm ? 0.5 : suction(progress)
      const off = startOff + q * (endOff - startOff)
      /* As the vortex pulls harder near Mac mini, taper size gently without cramping glyphs. */
      const pull = calm ? 0 : Math.pow(clamp((q - 0.55) / 0.45), 1.5)
      const sz = fx(baseSize * (1 - 0.22 * pull))
      const ls = fx(baseLs * (1 - 0.32 * pull))
      poems.forEach((p) => {
        p.setAttribute('font-size', sz)
        p.style.letterSpacing = `${ls}px`
      })
      tpaths.forEach((tp) => tp.setAttribute('startOffset', fx(off)))
      return { c, q }
    }
    /** Draw second `s`; `built` skips the intro build-up. */
    function draw(s, built) {
      lastS = s
      const t0 = Math.max(0, s - 0.1)
      const step = calm ? 0 : Math.floor(t0 / EVERY)
      const u = t0 % EVERY
      const ph = calm ? 1.15 : s * 5
      const loud = calm
        ? 1
        : soft(u, 0.0, 0.4) * (1 - soft(u, 2.2, 2.9)) * (0.55 + 0.45 * Math.abs(Math.sin(s * 5.2) * Math.cos(s * 2.1)))
      const held = calm ? 1 : clamp(loud * 2.2)
      const sFront = built ? 1 : clamp((s - 0.2) / 0.5)
      silks.forEach((p) => {
        const [a, fr, o] = SILK[p.dataset.silk]
        p.setAttribute('d', pathOf(126, 126 + 226 * sFront, (k) => 96 + 4 * k + a * (0.06 + 0.94 * loud) * Math.sin(k * Math.PI) ** 1.6 * Math.sin(k * fr - ph + o)))
      })
      silkWrap.style.opacity = built ? 1 : soft(s, 0.15, 0.35)
      const progress = calm ? 0.5 : clamp(u / (EVERY - 0.2))
      const { c, q } = setPoem(pickVerse(step), step, s, progress)
      /* Subtle silk ribbon echoes the same multi-bend track behind the verse, tapering into the vortex. */
      outs.forEach((p) => {
        const o = +p.dataset.out
        p.setAttribute('d', c.vis)
        p.setAttribute('transform', o === 2 ? `translate(0 ${fx(10 + 3 * Math.sin(ph * 0.7))})` : 'translate(0 14)')
      })
      outWrap.style.opacity = ((built ? 1 : soft(s, 0.55, 0.85)) * (0.34 + 0.22 * Math.sin(q * Math.PI))).toFixed(3)
      l2.style.transform = `translateY(${(6 * held).toFixed(2)}px)`
      lamps.style.opacity = (0.45 + 0.55 * held).toFixed(3)
      const arriving = soft(q, 0.55, 0.86) * (1 - soft(q, 0.95, 1.0))
      const macPulse = calm ? 1 : (0.32 + 0.68 * arriving)
      led.style.opacity = (built || s > 1.0) ? macPulse.toFixed(3) : 0
      ledg.style.opacity = (built || s > 1.0) ? (macPulse * 0.95).toFixed(3) : 0
      actors.forEach((a, i) => {
        const k = built ? 1 : soft(s, i * 0.45, i * 0.45 + 0.4)
        a.style.opacity = k
        a.style.transform = `translateY(${fx(10 * (1 - k))}px)`
      })
    }
    onLang.push(() => {
      svg.classList.toggle('zh', zh)
      svg.classList.toggle('en', !zh)
      shown = ''
      draw(lastS, calm || !opening)
    })
    new ResizeObserver(syncScale).observe(talk)
    const loop = (now) => { start ||= now; const s = (now - start) / 1000; draw(s, !opening); raf = requestAnimationFrame(loop) }
    syncScale()
    if (calm) draw(2.4, true)
    else watch(talk, (on) => { cancelAnimationFrame(raf); if (on) raf = requestAnimationFrame(loop) })

    if (opening) {
      clearTimeout(window.dsIntro)
      const place = () => {
        const w = talk.offsetWidth
        const top = talk.offsetTop + $('#top').offsetTop + $('#main').offsetTop
        grow = Math.min((innerWidth * 0.84) / w, 1080 / w)
        talk.style.setProperty('--grow', grow)
        talk.style.setProperty('--dx', '0px')
        talk.style.setProperty('--dy', `${innerHeight * 0.48 - top - talk.offsetHeight / 2}px`)
        syncScale()
      }
      const SKIP = ['wheel', 'touchmove', 'pointerdown', 'keydown']
      let timer = 0
      /* Settle: the strip shrinks into its place while the page comes up from below. */
      const settle = () => {
        if (!opening) return
        opening = false
        clearTimeout(timer)
        SKIP.forEach((e) => removeEventListener(e, settle))
        removeEventListener('resize', place)
        syncScale()
        root.classList.add('rise')
        root.classList.remove('intro')
        setTimeout(() => root.classList.remove('rise'), 1100)
      }
      const begin = () => { timer = setTimeout(settle, OPEN * 1000) }
      place()
      addEventListener('resize', place)
      SKIP.forEach((e) => addEventListener(e, settle, { passive: true }))
      if (scrollY > 40) settle() // a reload further down the page
      else if (document.hidden) document.addEventListener('visibilitychange', begin, { once: true })
      else begin()
      /* The browser may restore the scroll position after this script. */
      addEventListener('scroll', () => { if (scrollY > 40) settle() }, { passive: true })
    }
  }

  const groups = Object.fromEntries($$('.key').map((g) => [g.dataset.key, g]))
  const knobs = { ls: $('.knob-g', groups.ls), rs: $('.knob-g', groups.rs) }
  const fills = { l2: $('.trig-fill', groups.l2), r2: $('.trig-fill', groups.r2) }
  const setTravel = (id, v) => {
    rig.travel[id] = clamp(v)
    fills[id].style.transform = `translateY(${61 * (1 - clamp(v))}px)`
    $('.m', groups[id]).style.cssText = v > 0.5 ? 'fill:#06121e' : 'fill:#b9c0cc'
    if (id === current) {
      dot.style.cx = `${clamp(v) * 150}px`
      dot.style.cy = `${52 - (force(KEYS[id].force, clamp(v)) / 8) * 46}px`
    }
  }
  const setKnob = (id, x, y) => { rig.stick[id] = [x, y]; knobs[id].style.transform = `translate(${x * 13}px, ${y * 13}px)` }

  /* ---- the island: a pill above the triggers that says what your finger is doing */
  const island = $('#readout')
  const title = $('#ro-title')
  const line = $('#ro-line')
  const dot = $('#ro-dot')
  let current = 'l2'
  let note = INVITE
  let listening = false
  let gamepadOn = false
  let resize = null
  function paint() {
    const k = KEYS[current]
    tint()
    const text = t(note ?? k.h)
    const cap = Array.isArray(k.cap) ? t(k.cap) : k.cap
    if (title.textContent !== text || $('#ro-key').textContent !== cap) {
      const width = () => parseFloat(getComputedStyle(island).width) // sub-pixel, unscaled
      const from = width()
      resize?.cancel()
      $('#ro-key').textContent = cap
      title.textContent = text
      const to = width()
      if (!calm && from && island.animate) {
        resize = island.animate([{ width: `${from}px` }, { width: `${to}px` }], { duration: 360, easing: 'cubic-bezier(.34, 1.4, .64, 1)' })
        title.animate([{ opacity: 0, filter: 'blur(4px)' }, { opacity: 1, filter: 'none' }], { duration: 240, easing: 'ease-out' })
      }
    }
    dot.style.opacity = k.force && !listening ? 1 : 0
    $('.island .base').setAttribute('d', k.force && !listening ? 'M0 52H150' : 'M0 28H150')
    if (!listening) line.setAttribute('d', k.force ? forcePath(k.force, 150, 46, 52) : k.w ? cuePath(k.w, 150, 56) : 'M0 28H150')
  }
  const say = (pair) => { note = pair; paint() }
  /* While L2 is down the pill draws a (simulated) voice instead of the trigger curve. */
  function voiceLine(now) {
    if (!listening) return
    const s = now / 1000
    const loud = 0.35 + 0.65 * Math.abs(Math.sin(s * 5.6) * 0.6 + Math.sin(s * 3.1 + 1) * 0.4)
    let d = ''
    for (let x = 0; x <= 150; x += 3) d += `${x ? 'L' : 'M'}${x} ${(28 + Math.sin(x * 0.27 - s * 15) * Math.cos(x * 0.09 + s * 6) * Math.sin((x / 150) * Math.PI) * loud * 27).toFixed(1)}`
    line.setAttribute('d', d)
    if (!calm) requestAnimationFrame(voiceLine)
  }
  function listen(on) {
    if (listening === on) return
    listening = on
    if (on) requestAnimationFrame(voiceLine)
  }

  /** Highlight a control. `depth` is how far it is drawn pressed: a hover rests, a press bottoms out. */
  function select(id, depth = 1) {
    current = rig.on = id
    note = null
    for (const [k, g] of Object.entries(groups)) g.classList.toggle('on', k === id || k === KEYS[id].also)
    if (!gamepadOn) {
      setTravel('l2', id === 'l2' ? depth : 0)
      setTravel('r2', id === 'r2' ? depth : 0)
      setKnob('ls', id === 'ls' ? 0.7 * depth : 0, id === 'ls' ? -0.6 * depth : 0)
      setKnob('rs', 0, id === 'rs' ? 0.9 * depth : 0)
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
  const panOf = (id) => (KEYS[id].at[0] - CX) / 640
  const down = (id, on) => {
    for (const k of [id, KEYS[id].also]) if (k) { groups[k].classList.toggle('down', on); rig.down[on ? 'add' : 'delete'](k) }
    island.classList.toggle('down', on)
  }

  /* Pointer and keyboard presses share one press / long press / release path. */
  const REST = 0.3
  let pressed = null
  let longTimer = 0
  let noteTimer = 0
  function pressKey(id) {
    if (pressed) releaseKey()
    if (id === 'dpad' && !rig.dirs.size) rig.dirs.add('Up')
    clearTimeout(noteTimer)
    pressed = id
    takeOver()
    const k = KEYS[id]
    if (id === 'l2') listen(true)
    select(id)
    if (k.p) say(k.p)
    down(id, true)
    ripple(id)
    if (id === 'rs') for (const delay of [0, 0.06, 0.12]) sound.play('tick', { delay, pan: panOf(id) })
    else if (k.s) sound.play(k.s, { delay: id === 'r2' ? 0.09 : id === 'l2' ? 0.03 : 0, pan: panOf(id) })
    else haptic.pulse('tick')
    if (k.s) setTimeout(() => rig.kick(id === 'r2' ? 1.6 : 1), id === 'r2' ? 90 : 0)
    if (k.l) longTimer = setTimeout(() => say(k.l), 450)
  }
  function releaseKey() {
    const id = pressed
    if (!id) return
    pressed = null
    clearTimeout(longTimer)
    down(id, false)
    if (!gamepadOn) {
      if (KEYS[id].force) setTravel(id, REST)
      if (id === 'ls' || id === 'rs') setKnob(id, 0, 0)
    }
    if (id === 'l2') talkEnd()
    else if (note) noteTimer = setTimeout(() => say(null), 900)
  }
  function talkEnd() {
    listen(false)
    say(TAIL)
    sound.play('micoff', { pan: panOf('l2') })
    noteTimer = setTimeout(() => say(null), 900)
  }

  /* A slow, silent tour until the visitor takes over. */
  const TOUR = ['l2', 'r2', 'rs']
  let tour = 0
  let stageSeen = false
  const stopTour = () => { clearInterval(tour); tour = 0 }
  let taken = calm
  const takeOver = () => { taken = true; stopTour() }
  watch(stage, (v) => {
    stageSeen = v
    stopTour()
    if (v && !taken) tour = setInterval(() => select(TOUR[(TOUR.indexOf(current) + 1) % TOUR.length]), 4500)
  })
  /* In 3D the drawing is invisible but still takes focus; the pointer is answered by a ray into the model. */
  const keyOf = (e) => {
    if (!rig.pick || e.clientX === undefined) return e.target.closest?.('.key')?.dataset.key
    const hit = rig.pick(e.clientX, e.clientY)
    if (!pressed) rig.dirs = new Set(hit?.dir ? [hit.dir] : [])
    return hit?.id
  }
  const pad = $('#pad')
  let probe = 0
  pad.addEventListener('pointermove', (e) => {
    if (!rig.pick || probe || e.pointerType === 'touch') return
    probe = requestAnimationFrame(() => { probe = 0; hover(e) })
  })
  pad.addEventListener('pointerover', (e) => { if (!rig.pick) hover(e) })
  addEventListener('pointermove', (e) => { if (e.pointerType !== 'touch') rig.pointer = [(e.clientX / innerWidth) * 2 - 1, (e.clientY / innerHeight) * 2 - 1] }, { passive: true })
  function hover(e) {
    if (pressed || e.pointerType === 'touch') return
    const id = keyOf(e)
    pad.classList.toggle('hot', !!id)
    if (!id) return
    takeOver()
    if (id !== current || note === INVITE) select(id, REST)
  }
  pad.addEventListener('pointerdown', (e) => { const id = keyOf(e); if (id && !e.button) pressKey(id) })
  for (const ev of ['pointerup', 'pointercancel', 'blur']) addEventListener(ev, releaseKey)
  pad.addEventListener('contextmenu', (e) => { if (keyOf(e)) e.preventDefault() })
  pad.addEventListener('focusin', (e) => { const id = keyOf(e); if (id && !pressed) { takeOver(); select(id, REST) } })
  /* Pressing another control moves focus too: only the control that lost it lets go. */
  pad.addEventListener('focusout', (e) => { if (keyOf(e) === pressed) releaseKey() })
  pad.addEventListener('keydown', (e) => {
    const id = keyOf(e)
    if (id && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); if (!e.repeat) pressKey(id) }
  })
  pad.addEventListener('keyup', (e) => { if (e.key === 'Enter' || e.key === ' ') releaseKey() })
  onLang.push(() => {
    for (const [id, g] of Object.entries(groups)) {
      const k = KEYS[id]
      g.setAttribute('aria-label', `${Array.isArray(k.cap) ? t(k.cap) : k.cap}: ${t(k.d ?? k.h)}`)
    }
    paint()
    hint()
  })

  /* A connected controller drives the drawing, the pill and the sound through the Gamepad API,
   * with the same thresholds as the app: L2 at 0.35, R2 at 0.90, a tick every 120 px. */
  const PADMAP = ['cross', 'circle', 'square', 'triangle', 'l1', 'r1', 'l2', 'r2', 'create', 'options', 'ls', 'rs', 'dpad', 'dpad', 'dpad', 'dpad', 'ps', 'touchpad']
  function hint() {
    $('#pad-hint').textContent = gamepadOn
      ? sound.waiting
        ? t(['手柄已连接。点一下页面，声音就会打开。', 'Controller connected. Click the page once to turn on sound.'])
        : t(['手柄已连接。直接按，图会跟着动。', 'Controller connected. Press away; the drawing follows.'])
      : sound.on
        ? t(['按一下试试，有声音的。连着手柄？直接按真的那个。', 'Psst… press something. It clicks. Got a controller connected? Press the real one.'])
        : t(['声音关着，按键照样会动。', 'Sound is off. The buttons still move.'])
  }
  const DIRS = { 12: 'Up', 13: 'Down', 14: 'Left', 15: 'Right' }
  let held = new Set()
  let polling = false
  const G = { l2: false, r2: false, pos: 0, last: 0, lastTick: 0 }
  function poll(now) {
    const gp = [...(navigator.getGamepads?.() ?? [])].find((g) => g && g.connected && g.mapping === 'standard')
    if (!gp) {
      gamepadOn = polling = rig.live = G.l2 = G.r2 = false
      for (const id of held) down(id, false)
      held = new Set()
      listen(false)
      stage.classList.remove('live')
      hint()
      select(current, REST)
      return
    }
    const dt = Math.min(50, now - G.last) / 1000
    G.last = now
    if (stageSeen || rig.pick) {
      const cur = new Set()
      gp.buttons.forEach((b, i) => { if (PADMAP[i] && (b.pressed || b.value > 0.15)) cur.add(PADMAP[i]) })
      rig.dirs = new Set(Object.keys(DIRS).filter((i) => gp.buttons[i]?.pressed).map((i) => DIRS[i]))
      const [lx = 0, ly = 0, rx = 0, ry = 0] = gp.axes
      if (Math.hypot(lx, ly) > 0.3) cur.add('ls')
      if (Math.hypot(rx, ry) > 0.3) cur.add('rs')
      for (const id of cur) {
        if (held.has(id)) continue
        const chord = id === 'r1' && cur.has('l1')
        const layer = cur.has('l1') && (LAYER[id] ?? (id === 'dpad' && LAYER[[...rig.dirs][0]]))
        takeOver()
        clearTimeout(noteTimer)
        if (!G.l2) { select(chord ? 'l1' : id); if (chord) say(KEYS.l1.p); else if (layer) say(layer) }
        down(id, true)
        ripple(id)
        /* Triggers fire at their thresholds, the stick per detent, and L1 alone is only a modifier. */
        if (!KEYS[id].force && id !== 'rs' && id !== 'l1') {
          sound.play(chord ? 'tick' : layer ? 'tap' : KEYS[id].s, { pan: panOf(id) })
          if (layer || KEYS[id].s) rig.kick()
        }
      }
      for (const id of held) if (!cur.has(id)) { down(id, false); island.classList.toggle('down', cur.size > 0) }
      if (held.size && !cur.size && note && !G.l2) { clearTimeout(noteTimer); noteTimer = setTimeout(() => say(null), 900) }
      held = cur
      const l2 = gp.buttons[6]?.value ?? 0
      const r2 = gp.buttons[7]?.value ?? 0
      if (l2 >= 0.35 !== G.l2) {
        G.l2 = !G.l2
        clearTimeout(noteTimer)
        if (G.l2) { listen(true); select('l2'); say(KEYS.l2.p); sound.play('mic', { pan: panOf('l2') }) } else talkEnd()
      }
      if (!G.r2 && r2 >= 0.9) { G.r2 = true; if (!G.l2) { select('r2'); say(KEYS.r2.p) } sound.play('wall', { pan: panOf('r2') }); rig.kick(1.6) }
      if (G.r2 && r2 < 0.8) { G.r2 = false; if (note === KEYS.r2.p) say(null) }
      const mark = Math.floor(G.pos / 120)
      if (Math.abs(ry) > 0.12) G.pos += Math.sign(ry) * ry * ry * 1300 * dt
      if (Math.floor(G.pos / 120) !== mark && now - G.lastTick >= 50) { G.lastTick = now; sound.play('tick', { pan: panOf('rs') }); rig.kick(0.7) }
      setTravel('l2', l2)
      setTravel('r2', r2)
      setKnob('ls', lx, ly)
      setKnob('rs', rx, ry)
    }
    requestAnimationFrame(poll)
  }
  addEventListener('gamepadconnected', () => {
    if (polling) return
    gamepadOn = polling = rig.live = true
    stage.classList.add('live')
    hint()
    requestAnimationFrame(poll)
  })

  /* ---------------------------------------------------------------- film */
  const film = $('#film')
  const acts = $$('#acts button')
  const play = () => film.play?.()?.catch(() => { /* autoplay blocked: the button stays available */ })
  const markAct = () => {
    const i = acts.findLastIndex((b) => film.currentTime >= +b.dataset.t - 0.05)
    acts.forEach((b, j) => b.classList.toggle('on', j === Math.max(0, i)))
  }
  film.addEventListener('timeupdate', markAct)
  /* 10 ms past the mark lands on the first frame of the act instead of the last one before it. */
  acts.forEach((b) => b.addEventListener('click', () => { film.currentTime = +b.dataset.t + 0.01; play(); markAct() }))
  /* One film per language with the same act times: switching keeps the position, playback and sound. */
  let filmAt = 0
  let filmGif
  function loadFilm() {
    if (filmGif) { filmGif.src = t(['media/demo-zh.gif', 'media/demo.gif']); filmGif.alt = t(film.dataset.aria.split('|')); return }
    const src = t(['media/promo-zh.mp4', 'media/promo.mp4'])
    if (film.getAttribute('src') === src) return
    const run = film.hasAttribute('src') ? !film.paused : !calm
    if (film.readyState) filmAt = film.currentTime
    film.autoplay = run // or a paused film would start again with the new source
    film.src = src
    if (run) play()
  }
  film.addEventListener('loadedmetadata', () => { if (filmAt) film.currentTime = filmAt; filmAt = 0 })
  const filmBtn = $('#film-btn')
  const drawFilm = () => {
    filmBtn.classList.toggle('paused', film.paused)
    filmBtn.setAttribute('aria-label', film.paused ? t(['播放', 'Play']) : t(['暂停', 'Pause']))
  }
  const flip = () => { if (film.paused) play(); else film.pause() }
  filmBtn.addEventListener('click', flip)
  film.addEventListener('click', flip)
  film.addEventListener('play', drawFilm)
  film.addEventListener('pause', drawFilm)
  onLang.push(drawFilm)
  $('#watch').addEventListener('click', () => { film.currentTime = 0; play() })
  /* Starts muted, as autoplay requires. The narration goes quiet again once the film leaves the screen. */
  const filmSnd = $('#film-snd')
  filmSnd.addEventListener('click', () => { film.muted = !film.muted; if (!film.muted && film.paused) play() })
  film.addEventListener('volumechange', () => filmSnd.setAttribute('aria-pressed', String(!film.muted)))
  watch(film, (seen) => { if (!seen) film.muted = true })
  film.addEventListener('error', () => {
    if (filmGif) return
    filmGif = new Image()
    loadFilm()
    film.replaceWith(filmGif)
    $('#acts').hidden = filmBtn.hidden = filmSnd.hidden = true
  })
  onLang.push(loadFilm)
  markAct()

  /* ---------------------------------------------------------------- card A: hold to talk */
  const voice = $('#voice')
  const l2btn = $('#l2btn')
  const wave = $('#wave')
  wave.innerHTML = '<i></i>'.repeat(28)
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
    if (state !== V.state) {
      if (state === 'on') { sound.play('mic', { pan: -0.15 }); rig.kick(0.8) }
      else if (V.state === 'on') sound.play('micoff', { pan: -0.15 })
      V.state = state
      micText()
    }
    /* Speech-like envelope: syllables around 4 Hz over a slower phrase swell. */
    const s = now / 1000
    const syllable = Math.abs(Math.sin(s * 11.3) * 0.6 + Math.sin(s * 6.1 + 1) * 0.4)
    const target = state === 'on' ? 0.35 + 0.65 * syllable * (0.7 + 0.3 * Math.sin(s * 1.9)) : 0
    V.level += (target - V.level) * Math.min(1, dt * (target > V.level ? 22 : 8))
    voice.classList.toggle('open-fn', fnDown)
    voice.classList.toggle('mic-on', state !== 'off')
    voice.style.setProperty('--lv', V.level.toFixed(3))
    rig.voice = V.level < 0.005 ? 0 : V.level
    rig.card.l2 = V.travel
    bars.forEach((b, i) => {
      const mid = 1 - Math.abs(i - 13.5) / 18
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
    if (on) { sound.unlock(); haptic.pulse('tap') }
    else haptic.pulse('tick')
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
    if (tick) { sound.play('tick', { pan: (S.i - 2) * 0.12 }); rig.kick() }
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
    /* L1 stays down for as long as the switcher is open. */
    if (act === 'ok') rig.taps.delete('Bumper_L1'); else { rig.taps.add('Bumper_L1'); tapPart({ next: 'Bumper_R1', prev: 'Dpad_Left', cancel: 'Button_Circle' }[act]) }
    if (act === 'cancel') setTimeout(() => rig.taps.delete('Bumper_L1'), 260)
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
  const Y0 = 142
  const H = 122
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
    $$('button', modes).forEach((b) => { b.textContent = t(MODES[b.dataset.mode].name) })
    curveText()
  })
  let wasAt = +pull.value
  let calmDown = 0
  let lastZoneStep = Math.floor(wasAt / 8)
  /** Shake the model while the finger moves through a zone that pushes back. */
  const feel = () => {
    const x = +pull.value / 100
    rig.card.r2 = x
    rig.buzz = mode === 'vib' ? ramp(x, 0.18, 0.22) : mode === 'weapon' && x > 0.3 && x < 0.66 ? 0.6 : 0
    clearTimeout(calmDown)
    calmDown = setTimeout(() => { rig.buzz = 0 }, mode === 'vib' ? 700 : 140)
  }
  modes.addEventListener('click', () => { feel(); haptic.pulse('tick') })
  rig.card.r2 = +pull.value / 100
  pull.addEventListener('input', () => {
    drawCurve()
    curveText()
    feel()
    const v = +pull.value
    const zStep = Math.floor(v / 8)
    /* WallClick belongs to the R2 binding, which fires at 0.90 of the travel. */
    if (mode === 'weapon' && wasAt < 90 && v >= 90) { sound.play('wall', { pan: 0.2 }); rig.kick(1.6) }
    else if (zStep !== lastZoneStep && ((mode === 'vib' && v >= 20) || (mode === 'weapon' && v >= 30 && v <= 66))) haptic.pulse('tick')
    lastZoneStep = zStep
    wasAt = v
  })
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
    /* Leave a gap where the px labels pass, so the line never strikes them through. */
    for (const [x, len] of [[0, 46], [116, w]]) ctx.fillRect(x, mid - 1 - R.flash, len, 2 + R.flash * 2)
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
      sound.play('tick', { pan: 0.1 })
      rig.kick(0.8)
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
    R.v = rig.card.ry = v
    knob.style.transform = `translateY(${v * 24}px)`
    if (v && !R.raf) { R.last = performance.now(); R.raf = requestAnimationFrame(scrollFrame) }
  }
  knob.addEventListener('pointerdown', (e) => {
    if (e.button) return
    try { knob.setPointerCapture(e.pointerId) } catch { /* synthetic */ }
    sound.unlock()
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
    ...[['✕', '复制', 'Copy', '⌘C'], ['○', '粘贴', 'Paste', '⌘V'], ['□', '剪切', 'Cut', '⌘X'], ['△', '全选', 'Select all', '⌘A'], ['←', '后退', 'Back', 'M4'], ['→', '前进', 'Forward', 'M5'], ['↓', '撤销', 'Undo', '⌘Z'], ['↑', '重做', 'Redo', '⇧⌘Z']]
      .map(([k, z, en, keys], i) => ['l1', ['L1', k], ['组合键', 'Chord'], [`${z}（${keys}）`, `${en} (${keys})`], i ? null : ['L1 编辑与导航层：按住进入，松开退出', 'L1 edit and navigation layer: hold to enter, release to leave']]),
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

  /* ---------------------------------------------------------------- the journey down the page
   * One number says how far the reader has come: 0 at the hero, 1 at the film, 2 at the voice card...
   * The rail draws it and the 3D controller follows it. */
  const CHAPTERS = [
    ['#top', ['开场', 'Hello'], null], ['#features', ['演示', 'Demo'], ICE], ['#voice', ['按住说话', 'Talk'], ICE], ['#switch', ['切换应用', 'Switch'], VIOLET],
    ['#trig', ['扳机', 'Triggers'], AMBER], ['#scroll', ['滚动', 'Scroll'], AMBER], ['#interface', ['界面', 'Interface'], ICE], ['#architecture', ['拆开看', 'Inside'], VIOLET],
    ['#build', ['构建', 'Build'], ICE], ['#bye', ['收尾', 'Goodbye'], ICE],
  ].map(([sel, name, c]) => ({ el: $(sel), sel, name, c, a: 0, b: 0 }))
  const inside = $('#architecture')
  const spots = {}
  const rail = $('#rail')
  rail.innerHTML = `<i></i>${CHAPTERS.map((c) => `<a href="${c.sel}"><span></span></a>`).join('')}`
  const stops = $$('a', rail)
  onLang.push(() => stops.forEach((a, i) => { $('span', a).textContent = t(CHAPTERS[i].name) }))
  let far = 0
  let here = 0
  function measure() {
    const y = scrollY
    const vh = innerHeight
    const box = (el) => { const r = el.getBoundingClientRect(); return { x: r.left, y: r.top + y, w: r.width, h: r.height } }
    let prev = -1e9
    CHAPTERS.forEach((c, i) => {
      const r = box(i === 6 ? $('.shot') : c.el)
      const inset = Math.min(r.h, vh) * 0.3
      c.a = i ? Math.max(r.y + inset, prev + 60) : -1e9
      c.b = i ? Math.max(r.y + r.h - inset, c.a) : vh * 0.6
      prev = c.b
    })
    const end = CHAPTERS[CHAPTERS.length - 1]
    end.a = Math.min(end.a, document.documentElement.scrollHeight - vh / 2 - 30)
    end.b = 1e9
    spots.hero = box($('#pad'))
    spots.end = box($('#bye-spot'))
    spots.boom = inside.open ? box($('#boom')) : null
    const card = box($('#voice'))
    const left = card.x + card.w + 36
    const right = root.clientWidth - 52
    spots.lane = root.classList.contains('lane') && right - left > 300 ? { x: left, w: right - left } : null
    walk()
  }
  function walk() {
    const c = scrollY + innerHeight / 2
    let i = CHAPTERS.findLastIndex((p) => c >= p.a)
    if (i < 0) i = 0
    const next = CHAPTERS[i + 1]
    const k = next && c > CHAPTERS[i].b ? clamp((c - CHAPTERS[i].b) / (next.a - CHAPTERS[i].b)) : 0
    far = i + k * k * (3 - 2 * k)
    if (showInside()) far = 7
    const now = Math.round(far)
    rail.style.setProperty('--far', far / (CHAPTERS.length - 1))
    if (now !== here) { here = now; tint() }
    stops.forEach((a, j) => { if (j === now) a.setAttribute('aria-current', 'true'); else a.removeAttribute('aria-current') })
  }
  function showInside() {
    if (!inside.open) return false
    const r = inside.getBoundingClientRect()
    return r.top < innerHeight * 0.75 && r.bottom > innerHeight * 0.4
  }
  function tint() {
    rig.light = here && !gamepadOn ? CHAPTERS[here].c : KEYS[current].c
    root.style.setProperty('--light', rig.light)
  }
  rig.journey = { target: () => far, spots: () => spots, open: showInside, y: () => scrollY }
  rail.addEventListener('click', (e) => {
    const i = stops.indexOf(e.target.closest('a'))
    if (i < 0) return
    e.preventDefault()
    const { el } = CHAPTERS[i]
    el.scrollIntoView({ block: el.classList.contains('card') || el === inside ? 'center' : 'start' })
  })
  addEventListener('scroll', walk, { passive: true })
  addEventListener('resize', measure)
  new ResizeObserver(measure).observe(document.body)

  /* ---------------------------------------------------------------- 3D
   * <html class="lane"> was set in the head when this browser can draw 3D. Load it after the page
   * is up; until then, and whenever it fails, the 2D drawing above is the controller. */
  function flat() {
    root.classList.remove('lane', 'is3d')
    rig.pick = null
    measure()
  }
  if (root.classList.contains('lane')) {
    const load = () => import('./scene3d.js')
      .then((m) => m.start({ canvas: $('#scene'), glow: $('#glow'), rig, onLost: flat }))
      .then(() => root.classList.add('is3d'))
      .catch(flat)
    if (document.readyState === 'complete') load()
    else addEventListener('load', load, { once: true })
  }

  /* Old links to #layout and #architecture now land on folded sections: open them. */
  const openHash = () => {
    const d = /^#(layout|architecture)$/.test(location.hash) && $(location.hash)
    if (d) { d.open = true; d.scrollIntoView() }
  }
  addEventListener('hashchange', openHash)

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
    haptic.pulse('tap')
    clearTimeout(copyTimer)
    copyTimer = setTimeout(() => copy.classList.remove('ok'), 2000)
  })

  select('l2')
  note = INVITE
  applyLang()
  measure()
  openHash()
})()
