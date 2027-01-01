// Titles, glass cards, call-outs and captions on top of the 3D stage. Everything is a pure function of the frame number.
import { createStage, clamp, mix, ramp, smooth, outCubic, envelope } from './stage.js'
import { createSilk } from './silk.js'
const C = globalThis.CUES, c = C.c
const params = new URLSearchParams(location.search), W = 1080, H = 1920
const film = document.getElementById('film')
film.style.width = W + 'px'; film.style.height = H + 'px'
const el = (html, parent = film) => { const t = document.createElement('template'); t.innerHTML = html.trim(); const n = t.content.firstElementChild; parent.append(n); return n }
const canvas = el('<canvas id="gl"></canvas>')

/* PlayStation-style shapes drawn as plain geometry */
const SHAPE = {
  tri: '<path d="M18 7 30 28H6Z"/>', cir: '<circle cx="18" cy="18" r="11.5"/>', cro: '<path d="m8 8 20 20M28 8 8 28"/>', squ: '<rect x="7.5" y="7.5" width="21" height="21" rx="1.5"/>',
  up: '<path d="M18 29V8M9 17l9-9 9 9"/>', down: '<path d="M18 7v21M9 19l9 9 9-9"/>', left: '<path d="M29 18H8M17 9l-9 9 9 9"/>', right: '<path d="M7 18h21M19 9l9 9-9 9"/>',
  ret: '<path d="M29 8v8a5 5 0 0 1-5 5H8M15 13l-8 8 8 8"/>', search: '<circle cx="16" cy="16" r="9.5"/><path d="m23 23 7 7"/>',
}
const icon = (n, size, w = 2.6) => `<svg width="${size}" height="${size}" viewBox="0 0 36 36" fill="none" stroke="currentColor" stroke-width="${w}" stroke-linecap="round" stroke-linejoin="round">${SHAPE[n]}</svg>`

await Promise.all(['900 100px Inter', '650 27px Inter', '500 30px Inter'].map((x) => document.fonts.load(x, 'M⌘')))

/* ---------------------------------------------------------------- film overlay */
const anim = []
/** Card motion: in over 0.22 s (rise + scale), out over 0.12 s. */
const card = (html, from, to, tick) => { const n = el(html), shown = n.style.display; anim.push((t) => {
  const a = outCubic(ramp(t, from, from + .22)), z = 1 - ramp(t, to - .12, to), on = t >= from - 1e-6 && t < to
  n.style.display = on ? shown : 'none'
  if (!on) return
  n.style.opacity = Math.min(a + .12, 1) * z; n.style.transform = a < 1 ? `translateY(${16 * (1 - a)}px) scale(${mix(.97, 1, a)})` : ''
  tick?.(t, n)
}); return n }
let stage

const svg = el('<svg width="1080" height="1920" style="left:0;top:0" fill="none"></svg>')
const s = (tag, attrs) => { const n = document.createElementNS('http://www.w3.org/2000/svg', tag); for (const k in attrs) n.setAttribute(k, attrs[k]); svg.append(n); return n }
const set = (n, attrs) => { for (const k in attrs) n.setAttribute(k, attrs[k]) }

/* 1 */
const ICE = (s) => `<span style="color:var(--ice)">${s}</span>`
const t1 = el(`<div class="title"><div style="font-size:116px">PS5 Controller</div><div style="font-size:80px">Stop ${ICE('Collecting Dust')}</div></div>`)
const t2 = el(`<div class="title"><div style="font-size:116px">Mac</div><div style="font-size:108px">${ICE('Voice Controller')}</div></div>`)
anim.push((t) => {
  const x = smooth(t, C.pullBack - .1, C.pullBack + .06), y = outCubic(ramp(t, C.pullBack + .02, C.pullBack + .34))
  t1.style.opacity = 1 - x; t1.style.transform = `translateY(${-24 * x}px)`
  t2.style.opacity = t < C.pullBack ? 0 : y * (1 - smooth(t, C.S[2] - .3, C.S[2] - .1)); t2.style.transform = `translateY(${28 * (1 - y)}px)`
})

/* 2: L2 */
card(`<div class="glass" style="left:80px;top:240px;height:176px;width:600px;border-radius:36px;background:rgb(10 14 22/.74)"><div id="fn" style="position:absolute;width:176px;height:176px;border-radius:36px"><span class="abs" style="left:26px;bottom:18px;font-size:64px;font-weight:650;line-height:1">Fn</span><i class="abs" style="right:24px;top:24px;width:14px;height:14px;border-radius:50%"></i></div>
  <div class="abs" style="left:208px;top:34px;font-size:40px;font-weight:750;line-height:52px">Hold L2</div><div class="abs" style="left:208px;top:94px;font-size:30px;font-weight:500;line-height:42px;color:#c9d6ea">Fn + Controller Mic</div></div>`, C.l2Start - .05, c(2, 3) - .05, (t, n) => {
  const on = t >= C.micOn - 1e-6, f = n.querySelector('#fn')
  f.style.transform = `translateY(${on ? 8 : 0}px)`
  f.style.background = on ? 'linear-gradient(160deg, rgb(98 200 255 / .95), rgb(28 120 255 / .9))' : 'linear-gradient(160deg, rgb(255 255 255 / .16), rgb(255 255 255 / .06))'
  f.style.boxShadow = on ? '0 6px 70px rgb(40 160 255 / .65)' : ''
  f.style.color = on ? '#04101f' : '#fff'; f.querySelector('i').style.background = on ? '#fff' : 'rgb(255 255 255 / .25)'
})
const BARS = 44
card(`<div class="glass" style="left:120px;top:300px;width:840px;height:96px"><div class="abs" style="left:32px;top:0;line-height:96px;font-size:30px;font-weight:650"><i style="display:inline-block;width:14px;height:14px;border-radius:50%;background:#3fe0ff;margin-right:16px;vertical-align:4px;box-shadow:0 0 18px #22dcff"></i>Listening</div>
  ${Array.from({ length: BARS }, (_, i) => `<i class="b" style="position:absolute;left:${246 + i * 13}px;top:18px;width:6px;height:60px;border-radius:3px;background:linear-gradient(#8ff0ff,#22a8ff)"></i>`).join('')}</div>`, c(2, 3), C.S[3] + .05, (t, n) => {
  n.querySelectorAll('.b').forEach((b, i) => { const v = envelope(t - (BARS - 1 - i) / 30); b.style.transform = `scaleY(${Math.max(.08, v ** 1.6 * (.72 + .28 * Math.sin(i * 2.1 + Math.floor(t * 30) * .0)))})`; b.style.opacity = .35 + .65 * i / BARS })
})

/* travel gauge that hugs a trigger: 0..1 over 250 degrees */
function gauge(name, off, from, to, value, wall, hitAt) {
  const RAD = 176, A0 = 100, SPAN = 220, g = s('g', {}), len = 2 * Math.PI * RAD
  const arc = (a, b, attrs) => { const n = document.createElementNS('http://www.w3.org/2000/svg', 'path'), p = (u) => { const r = (A0 + SPAN * u) * Math.PI / 180; return `${RAD * Math.cos(r)} ${RAD * Math.sin(r)}` }; n.setAttribute('d', `M${p(a)}A${RAD} ${RAD} 0 ${SPAN * (b - a) > 180 ? 1 : 0} 1 ${p(b)}`); for (const k in attrs) n.setAttribute(k, attrs[k]); g.append(n); return n }
  arc(0, 1, { stroke: 'rgb(6 12 24 / .5)', 'stroke-width': 19, 'stroke-linecap': 'round' }) // keeps the thin line readable on the white shell
  arc(0, 1, { stroke: 'rgb(255 255 255 / .28)', 'stroke-width': 7, 'stroke-linecap': 'round' })
  const fill = arc(0, 1, { stroke: '#62B8FF', 'stroke-width': 9, 'stroke-linecap': 'round', style: 'filter:drop-shadow(0 0 9px rgb(60 160 255/.9))' })
  const L = len * SPAN / 360
  const text = (x, y, size, str, extra = {}) => { const n = document.createElementNS('http://www.w3.org/2000/svg', 'text'); n.textContent = str; Object.entries({ x, y, 'font-size': size, 'font-weight': 700, fill: '#fff', 'text-anchor': 'middle', stroke: 'rgb(6 12 24 / .72)', 'stroke-width': 9, 'stroke-linejoin': 'round', 'paint-order': 'stroke', ...extra }).forEach(([k, v]) => n.setAttribute(k, v)); g.append(n); return n }
  const mark = (u, r) => { const a = (A0 + SPAN * u) * Math.PI / 180; return [r * Math.cos(a), r * Math.sin(a)] }
  let notch, block, bits = []
  if (wall) {
    block = arc(.5, .56, { stroke: '#fff', 'stroke-width': 24 })
    for (let i = 0; i < 6; i++) { const n = document.createElementNS('http://www.w3.org/2000/svg', 'rect'); Object.entries({ x: -6, y: -6, width: 12, height: 12, rx: 2, fill: '#62B8FF', stroke: '#eaf6ff', 'stroke-width': 1.5 }).forEach(([k, v]) => n.setAttribute(k, v)); g.append(n); bits.push(n) }
  } else {
    const [x0, y0] = mark(.35, RAD - 15), [x1, y1] = mark(.35, RAD + 15), [tx, ty] = mark(.35, RAD + 56)
    notch = document.createElementNS('http://www.w3.org/2000/svg', 'path'); notch.setAttribute('d', `M${x0} ${y0}L${x1} ${y1}`); notch.setAttribute('stroke', '#fff'); notch.setAttribute('stroke-width', 4); notch.setAttribute('stroke-linecap', 'round'); g.append(notch)
    text(tx, ty + 10, 28, '35%', { fill: '#dcecff' })
  }
  anim.push((t) => {
    const o = smooth(t, from, from + .2) * (1 - smooth(t, to - .15, to)); g.style.display = o > 0 ? '' : 'none'
    if (!o) return
    const [x, y] = stage.project(name, ...off), v = value(t)
    g.setAttribute('transform', `translate(${x.toFixed(2)} ${y.toFixed(2)})`); g.style.opacity = o
    set(fill, { 'stroke-dasharray': `${L * v} ${len}`, opacity: v > .004 ? 1 : 0, stroke: t >= hitAt ? '#5fe3ff' : '#62B8FF' })
    if (wall) {
      const k = ramp(t, hitAt, hitAt + .4), hot = t >= C.wall && t < hitAt
      block.setAttribute('opacity', t < hitAt ? 1 : 0); block.setAttribute('stroke', hot ? '#9fdcff' : '#fff')
      bits.forEach((b, i) => { const a = (A0 + SPAN * .53) * Math.PI / 180 + (i - 2.5) * .42, d = 20 + 130 * outCubic(k) * (.7 + .1 * ((i * 5) % 4)), [mx, my] = mark(.53, RAD); b.setAttribute('transform', `translate(${mx + d * Math.cos(a)} ${my + d * Math.sin(a) + 40 * k * k}) rotate(${i * 50 + 260 * k}) scale(${1.2 - k * .9})`); b.setAttribute('opacity', t >= hitAt && k < 1 ? 1 - k : 0) })
    }
  })
}
gauge('Trigger_L2', [0, .02, -.1], C.l2Start - .1, c(2, 2) + .35, () => stage.state.l2, false, C.micOn)
gauge('Trigger_R2', [0, .02, -.1], c(3, 5) + .1, C.boom, () => stage.state.r2, true, C.punch)

/* 3: L1 layer */
const row = (id, shape, label, keys, col, i) => `<div data-k="${id}" class="abs" style="left:${[24, 484][col]}px;top:${100 + i * 82}px;width:${[444, 412][col]}px;height:74px;border-radius:22px;display:flex;align-items:center;padding:0 14px;gap:18px;font-size:34px;font-weight:650"><span class="key" style="width:54px;height:54px">${icon(shape, 31)}</span>${label}<span class="cap" style="margin-left:auto">${keys}</span></div>`
card(`<div class="glass" style="left:80px;top:210px;width:920px;height:444px"><div class="abs" style="left:38px;top:26px;font-size:36px;font-weight:750;line-height:54px">Hold<span style="display:inline-block;padding:0 18px;border-radius:14px;background:var(--ice);color:#06121f;margin-left:14px">L1</span></div>
  <div class="abs" style="right:38px;top:26px;font-size:30px;font-weight:650;line-height:54px;color:#c9d6ea">+ R1 App Switcher</div>
  <i class="abs" style="left:475px;top:108px;width:1.5px;height:304px;background:rgb(255 255 255/.12)"></i>
  ${[['u', 'up', 'Redo', '⇧⌘Z'], ['l', 'left', 'Back', 'M4'], ['r', 'right', 'Forward', 'M5'], ['d', 'down', 'Undo', '⌘Z']].map((x, i) => row(...x, 0, i)).join('')}
  ${[['t', 'tri', 'Select All', '⌘A'], ['s', 'squ', 'Cut', '⌘X'], ['o', 'cir', 'Paste', '⌘V'], ['x', 'cro', 'Copy', '⌘C']].map((x, i) => row(...x, 1, i)).join('')}</div>`, C.hud, C.r1[0], (t, n) => {
  for (const [k, at, until] of [['x', C.copy, C.paste], ['o', C.paste, 99]]) {
    const on = t >= at - 1e-6 && t < until + .12, r = n.querySelector(`[data-k=${k}]`), p = on ? Math.exp(-(t - at) / .1) : 0
    Object.assign(r.style, { background: on ? 'var(--ice)' : '', color: on ? '#06121f' : '', boxShadow: on ? '0 0 44px rgb(98 184 255/.6)' : '', transform: `scale(${1 - .05 * p})` })
    r.lastElementChild.style.color = on ? '#06121f' : ''; r.firstElementChild.style.borderColor = on ? 'rgb(6 18 31/.5)' : ''
  }
})
const APPS = [['#2F7BFF', '<circle cx="18" cy="18" r="11"/><path d="M7 18h22M18 7c5 6 5 16 0 22M18 7c-5 6-5 16 0 22"/>'], ['#28303F', '<path d="m13 11-7 7 7 7M23 11l7 7-7 7"/>'], ['#23B38A', '<path d="M8 9h20v15H17l-6 5v-5H8Z"/>'], ['#E9A23B', '<path d="M10 6h16v24H10zM14 13h8M14 18h8M14 23h5"/>'], ['#5B8DB8', '<path d="M14 26V9l13-3v17"/><circle cx="11" cy="26" r="3"/><circle cx="24" cy="23" r="3"/>']]
const STEP = 154
card(`<div class="glass" style="left:120px;top:300px;width:840px;height:220px"><i class="abs" id="pick" style="left:33px;top:33px;width:154px;height:154px;border-radius:38px;border:4px solid var(--ice);background:rgb(98 184 255/.16);box-shadow:0 0 40px rgb(98 184 255/.35)"></i>
  ${APPS.map(([bg, p], i) => `<div class="abs app" style="left:${52 + i * STEP}px;top:52px;width:116px;height:116px;border-radius:28px;display:grid;place-items:center;background:linear-gradient(160deg,color-mix(in srgb,${bg} 82%,white),${bg})"><svg width="68" height="68" viewBox="0 0 36 36" fill="none" stroke="#fff" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round">${p}</svg></div>`).join('')}</div>`, C.r1[0], C.l1Up + .36, (t, n) => {
  n.style.transform = '' // it replaces the key panel in place, on the same frame as the first tap
  n.style.opacity = 1 - ramp(t, C.l1Up + .2, C.l1Up + .34)
  const at = C.r1.reduce((a, x) => a + outCubic(ramp(t, x - 1e-6, x + .09)), 0)
  n.querySelector('#pick').style.transform = `translateX(${at * STEP}px)`
  n.querySelectorAll('.app').forEach((a, i) => { a.style.transform = i === 3 ? `scale(${1 + .12 * smooth(t, C.l1Up, C.l1Up + .12)})` : '' })
})
card(`<div class="glass" style="left:80px;top:300px;width:330px;height:120px;display:flex;align-items:center;padding:0 34px;gap:24px;font-size:42px;font-weight:750"><span style="display:grid;place-items:center;width:64px;height:64px;border-radius:18px;background:var(--ice);color:#06121f">${icon('ret', 40, 3.4)}</span>Sent</div>`, C.punch + 4 / 30, C.boom - .02)

/* 4: call-outs */
const SPEC = [
  ['Rust', 'Native Core', c(4, 2), 80, 210, 'Body_Core', [.0, -.2, .2]],
  ['7.5 ms', 'Bluetooth Link', c(4, 3), 510, 210, 'Touchpad', [.18, .02, .06]],
  ['~2–3%', 'CPU Usage', c(4, 4), 80, 338, 'Shell_Back', [-.1, .5, -.12]],
  ['~70 MB', 'RAM', C.ram, 510, 338, 'Body_Core', [.3, -.1, .2]],
]
SPEC.forEach(([main, sub, from, x, y, node, off], i) => {
  const line = s('path', { stroke: 'rgb(255 255 255 / .62)', 'stroke-width': 2 }), dot = s('circle', { r: 8, fill: '#62B8FF', style: 'filter:drop-shadow(0 0 10px #3aa0ff)' }), next = SPEC[i + 1]?.[2] ?? c(4, 5) + .1
  anim.push((t) => {
    const k = outCubic(ramp(t, from + .08, from + .26)), o = t < from ? 0 : 1 - smooth(t, next - .12, next); line.style.opacity = o; dot.style.opacity = k >= .98 ? o : 0
    if (!o) return
    const [px, py] = stage.project(node, ...off), x0 = i % 2 ? x + 205 : x + 205, y0 = i < 2 ? y + 112 : y + 112, ex = mix(x0, px, k), ey = mix(y0, py, k)
    line.setAttribute('d', `M${x0} ${y0}L${ex} ${ey}`); set(dot, { cx: px, cy: py })
  })
  card(`<div class="glass" style="left:${x}px;top:${y}px;width:410px;height:112px;padding:14px 30px"><div style="font-size:38px;font-weight:750;line-height:48px">${main}</div><div style="font-size:26px;font-weight:500;line-height:36px;color:#bccbe2">${sub}</div><i class="abs" style="left:0;top:28px;width:5px;height:56px;border-radius:3px;background:var(--ice)"></i></div>`, from, C.close + .05, (t, n) => {
    const dim = smooth(t, next - .05, next + .15), back = smooth(t, c(4, 5) + .1, c(4, 5) + .35) // all four come back for the last line
    for (const ch of n.children) ch.style.opacity = mix(1, .55, dim * (1 - back)); n.lastElementChild.style.opacity = 1 - dim
  })
})

/* 5: the app window, then the poster */
;['<i style="width:16px;height:16px;border-radius:50%;background:#46d18a;margin-right:16px"></i>Bluetooth', '7.5 ms', '<svg width="50" height="28" viewBox="0 0 50 28" style="margin-right:16px"><rect x="1.5" y="1.5" width="42" height="25" rx="7" stroke="#fff" stroke-width="3" fill="none"/><rect x="6" y="6" width="31" height="16" rx="3.5" fill="#fff"/><rect x="45.5" y="9" width="4" height="10" rx="2" fill="#fff"/></svg>95%'].forEach((h, i) =>
  card(`<div class="glass" style="left:${80 + i * 313}px;top:300px;width:294px;height:104px;border-radius:52px;display:flex;align-items:center;justify-content:center;font-size:38px;font-weight:750;${i === 1 ? 'color:var(--ice)' : ''}">${h}</div>`, C.chips[i], C.poster + .1))
const NAME = 'ds-control-rs'
card(`<div class="glass" style="left:160px;top:1160px;width:760px;height:92px;border-radius:46px;display:flex;align-items:center;padding:0 36px;gap:22px;font-size:40px;font-weight:600"><span style="color:#9fb4d2;display:grid">${icon('search', 40)}</span><span><span id="typed"></span><i id="caret" style="display:inline-block;width:3px;height:44px;background:var(--ice);vertical-align:-8px;margin-left:4px"></i></span></div>`, C.type - .1, C.poster + .1, (t, n) => {
  const k = Math.floor(clamp((t - C.type) / .96) * NAME.length + 1e-6); n.querySelector('#typed').textContent = NAME.slice(0, k); n.querySelector('#caret').style.opacity = t < C.type + 1 || (t * 1.6) % 1 < .55 ? 1 : 0
})
const P0 = C.poster + .3
card('<div id="brand" style="left:80px;top:200px;font-size:124px;font-weight:850;line-height:1.16;letter-spacing:-.03em;white-space:nowrap;text-shadow:0 4px 40px rgb(0 0 0/.6)">DS Control RS</div>', P0, 99)
card(`<div class="glass" style="left:80px;top:376px;width:620px;height:100px;border-radius:50px;display:flex;align-items:center;justify-content:space-between;padding:0 34px;font-size:42px;font-weight:700">Open-Source on GitHub<svg id="star" width="48" height="48" viewBox="0 0 24 24"><path d="m12 2.6 2.9 5.9 6.5.95-4.7 4.6 1.1 6.5L12 17.5l-5.800 3.050 1.100-6.500-4.700-4.600 6.500-.95Z" stroke="#fff" stroke-width="1.7" stroke-linejoin="round" fill="none"/></svg></div>`, P0 + .08, 99, (t, n) => {
  const st = n.querySelector('#star'), on = t >= C.star - 1e-6, u = t - C.star
  st.style.opacity = on ? 1 : .35; st.firstElementChild.setAttribute('fill', on ? '#FFD45A' : 'none'); st.firstElementChild.setAttribute('stroke', on ? '#FFD45A' : '#fff')
  st.style.transform = on ? `scale(${1 + .45 * Math.exp(-u / .16) * Math.cos(u * 14)})` : ''
})
card('<div class="glass" style="left:720px;top:376px;width:280px;height:100px;border-radius:50px;display:grid;place-items:center;font-size:38px;font-weight:650;color:#d4e2f5">MIT License</div>', P0 + .16, 99)
card('<div style="left:0;top:1504px;width:1080px;font-size:26px;line-height:32px;font-weight:500;color:rgb(255 255 255/.66);text-align:center;white-space:nowrap">3D model: AHarmlessPotato · CC BY 4.0 · Modified</div>', P0 + .2, 99)

/* captions */
const shade = el('<div id="shade"></div>'); canvas.after(shade) // under every card and the credits
const sub = el('<div id="sub"></div>')
const captions = C.subs.map((x) => { // one size for all, shrunk only for a line wider than 940 px
  const html = x.text.replace(/&/g, '&amp;').replace(/\*(.+?)\*/g, '<b>$1</b>'), probe = el(`<div class="abs" style="font-size:60px;font-weight:750;letter-spacing:-.012em">${html}</div>`), size = Math.min(60, Math.floor(60 * 940 / probe.offsetWidth))
  probe.remove()
  return { ...x, html, size }
})
let last = null
anim.push((t) => {
  const x = captions.find((x) => t >= x.from - 1e-6 && t < x.to - 1e-6)
  if (x !== last) { last = x; sub.innerHTML = x?.html ?? ''; if (x) sub.style.fontSize = x.size + 'px' }
  sub.style.opacity = x ? Math.min(1, (t - x.from) * 15 + .5) : 0
  const near = Math.max(0, ...C.subs.map((x) => Math.min(ramp(t, x.from - .15, x.from), 1 - ramp(t, x.to, x.to + .15))))
  shade.style.opacity = near
})

/* Phosphor Silk strip, under the Act 1 caption while "Mac Voice Controller" is on screen */
const strip = el('<div id="silk"></div>'), silk = createSilk(strip)
anim.push((t) => { const on = t >= C.silk - 1e-6 && t < C.silkEnd; strip.style.display = on ? '' : 'none'; if (on) silk(t - C.silk, C.silkEnd - C.silk) })

/* ---------------------------------------------------------------- language guard: any CJK text or full-width form stops the render */
function guard() {
  const nodes = document.createTreeWalker(document.documentElement, NodeFilter.SHOW_TEXT), texts = C.subs.map((s) => s.text)
  while (nodes.nextNode()) texts.push(nodes.currentNode.data)
  for (const s of texts) if (/[\u2e80-\u9fff\uac00-\ud7af\uf900-\ufaff\uff00-\uffef]/.test(s)) throw new Error(`Error: non-English text in the English film: ${s}`)
}
guard()
for (const n of film.querySelectorAll('.title > div')) if (n.scrollWidth > 930) throw new Error(`Error: title line is ${n.scrollWidth}px wide: ${n.textContent}`)

stage = await createStage({ canvas, W, H, scale: +(params.get('scale') ?? 1), samples: +(params.get('samples') ?? 32) })
await document.fonts.ready
window.__seek = (frame) => { stage.render(frame); const t = frame / C.FPS; for (const f of anim) f(t); guard() }
window.__seek(0)
window.__gpu = (() => { const g = stage.renderer.getContext(), e = g.getExtension('WEBGL_debug_renderer_info'); return g.getParameter(e.UNMASKED_RENDERER_WEBGL) })()
window.__ready = true
