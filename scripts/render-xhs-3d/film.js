// Titles, glass cards, call-outs and captions on top of the 3D stage. Everything is a pure function of the frame number.
import { createStage, clamp, mix, ramp, smooth, outCubic, envelope } from './stage.js'
const C = globalThis.CUES, c = C.c
const params = new URLSearchParams(location.search), cover = params.has('cover')
const W = 1080, H = cover ? 1440 : 1920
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

if (cover) {
  film.insertAdjacentHTML('beforeend', `
    <div class="abs" id="c1" style="left:72px;top:72px;font-size:126px;line-height:1.16;font-weight:900;text-shadow:0 6px 44px rgb(0 0 0/.5)">PS5 手柄别吃灰</div>
    <div class="abs" id="c2" style="left:72px;top:222px;font-size:108px;line-height:1.16;font-weight:900;text-shadow:0 6px 44px rgb(0 0 0/.5)">变身 <span style="color:#62D6FF">Mac 语音外设</span></div>
    <div class="abs" style="left:72px;top:1218px;width:936px;height:80px;display:flex;gap:18px">${['按住 L2 说话', 'L1 复制粘贴', 'MIT 开源'].map((s, i) => `<div class="glass" style="position:relative;flex:${[1.12, 1.12, .84][i]};display:grid;place-items:center;border-radius:40px;font-size:38px;font-weight:700;background:rgb(16 26 46/.62)">${s}</div>`).join('')}</div>`)
}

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

if (!cover) {
  const svg = el('<svg width="1080" height="1920" style="left:0;top:0" fill="none"></svg>')
  const s = (tag, attrs) => { const n = document.createElementNS('http://www.w3.org/2000/svg', tag); for (const k in attrs) n.setAttribute(k, attrs[k]); svg.append(n); return n }
  const set = (n, attrs) => { for (const k in attrs) n.setAttribute(k, attrs[k]) }

  /* 1 */
  const t1 = el('<div class="title">PS5 手柄<br>别再<span style="color:var(--ice)">吃灰</span>了</div>'), t2 = el('<div class="title" style="font-size:112px">Mac <span style="color:var(--ice)">语音外设</span></div>')
  anim.push((t) => {
    const x = smooth(t, C.pullBack - .1, C.pullBack + .06), y = outCubic(ramp(t, C.pullBack + .02, C.pullBack + .34))
    t1.style.opacity = 1 - x; t1.style.transform = `translateY(${-24 * x}px)`
    t2.style.opacity = t < C.pullBack ? 0 : y * (1 - smooth(t, C.S[2] - .3, C.S[2] - .1)); t2.style.transform = `translateY(${28 * (1 - y)}px)`
  })

  /* 2: L2 */
  card(`<div class="glass" style="left:80px;top:240px;height:176px;width:600px;border-radius:36px;background:rgb(10 14 22/.74)"><div id="fn" style="position:absolute;width:176px;height:176px;border-radius:36px"><span class="abs" style="left:26px;bottom:18px;font-size:64px;font-weight:650;line-height:1">Fn</span><i class="abs" style="right:24px;top:24px;width:14px;height:14px;border-radius:50%"></i></div>
    <div class="abs" style="left:208px;top:34px;font-size:40px;font-weight:750;line-height:52px">按住 L2</div><div class="abs" style="left:208px;top:94px;font-size:30px;font-weight:500;line-height:42px;color:#c9d6ea">Fn + 手柄麦克风</div></div>`, C.l2Start - .05, c(2, 3) - .05, (t, n) => {
    const on = t >= C.micOn - 1e-6, f = n.querySelector('#fn')
    f.style.transform = `translateY(${on ? 8 : 0}px)`
    f.style.background = on ? 'linear-gradient(160deg, rgb(98 200 255 / .95), rgb(28 120 255 / .9))' : 'linear-gradient(160deg, rgb(255 255 255 / .16), rgb(255 255 255 / .06))'
    f.style.boxShadow = on ? '0 6px 70px rgb(40 160 255 / .65)' : ''
    f.style.color = on ? '#04101f' : '#fff'; f.querySelector('i').style.background = on ? '#fff' : 'rgb(255 255 255 / .25)'
  })
  const BARS = 44
  card(`<div class="glass" style="left:80px;top:300px;width:840px;height:96px"><div class="abs" style="left:32px;top:0;line-height:96px;font-size:30px;font-weight:650"><i style="display:inline-block;width:14px;height:14px;border-radius:50%;background:#3fe0ff;margin-right:16px;vertical-align:4px;box-shadow:0 0 18px #22dcff"></i>正在聆听</div>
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
    const [lx, ly] = mark(wall ? .53 : 0, wall ? RAD + 62 : RAD), label = wall ? text(lx - 14, ly + 10, 30, '段落墙', { 'text-anchor': 'end' }) : null
    anim.push((t) => {
      const o = smooth(t, from, from + .2) * (1 - smooth(t, to - .15, to)); g.style.display = o > 0 ? '' : 'none'
      if (!o) return
      const [x, y] = stage.project(name, ...off), v = value(t)
      g.setAttribute('transform', `translate(${x.toFixed(2)} ${y.toFixed(2)})`); g.style.opacity = o
      set(fill, { 'stroke-dasharray': `${L * v} ${len}`, opacity: v > .004 ? 1 : 0, stroke: t >= hitAt ? '#5fe3ff' : '#62B8FF' })
      if (wall) {
        const k = ramp(t, hitAt, hitAt + .4), hot = t >= C.wall && t < hitAt
        block.setAttribute('opacity', t < hitAt ? 1 : 0); block.setAttribute('stroke', hot ? '#9fdcff' : '#fff')
        label.setAttribute('opacity', t < hitAt ? .9 : 0)
        bits.forEach((b, i) => { const a = (A0 + SPAN * .53) * Math.PI / 180 + (i - 2.5) * .42, d = 20 + 130 * outCubic(k) * (.7 + .1 * ((i * 5) % 4)), [mx, my] = mark(.53, RAD); b.setAttribute('transform', `translate(${mx + d * Math.cos(a)} ${my + d * Math.sin(a) + 40 * k * k}) rotate(${i * 50 + 260 * k}) scale(${1.2 - k * .9})`); b.setAttribute('opacity', t >= hitAt && k < 1 ? 1 - k : 0) })
      }
    })
  }
  gauge('Trigger_L2', [0, .02, -.1], C.l2Start - .1, c(2, 2) + .35, () => stage.state.l2, false, C.micOn)
  gauge('Trigger_R2', [0, .02, -.1], c(3, 5) + .1, C.boom, () => stage.state.r2, true, C.punch)

  /* 3: L1 layer */
  const act = (id, shape, x, y, label, lx, size = 72) => `<div class="key abs" data-k="${id}" style="left:${x}px;top:${y}px;width:${size}px;height:${size}px">${icon(shape, size * .56)}</div><div class="abs" data-l="${id}" style="left:${lx}px;top:${y}px;line-height:${size}px;font-size:${size > 60 ? 36 : 34}px;font-weight:650">${label}</div>`
  card(`<div class="glass" style="left:80px;top:220px;width:840px;height:400px"><div class="abs" style="left:36px;top:24px;font-size:34px;font-weight:750;line-height:48px">按住<span style="display:inline-block;padding:0 18px;border-radius:14px;background:var(--ice);color:#06121f;margin-left:14px">L1</span></div>
    ${act('t', 'tri', 206, 96, '全选', 294)}${act('s', 'squ', 118, 190, '剪切', 36)}${act('o', 'cir', 294, 190, '粘贴', 382)}${act('x', 'cro', 206, 284, '复制', 294)}
    <i class="abs" style="left:488px;top:104px;width:1.5px;height:250px;background:rgb(255 255 255/.12)"></i>
    ${act('lr', 'left', 510, 102, '后退 / 前进', 646, 56).replace('</div><div', `</div><div class="key abs" style="left:574px;top:102px;width:56px;height:56px">${icon('right', 31)}</div><div`)}${act('d', 'down', 574, 202, '撤销', 646, 56)}${act('u', 'up', 574, 302, '重做', 646, 56)}</div>`, C.hud, C.r1[0], (t, n) => {
    for (const [k, at, until] of [['x', C.copy, C.paste], ['o', C.paste, 99]]) {
      const on = t >= at - 1e-6 && t < until + .12, key = n.querySelector(`[data-k=${k}]`), label = n.querySelector(`[data-l=${k}]`), p = on ? Math.exp(-(t - at) / .1) : 0
      Object.assign(key.style, { background: on ? 'var(--ice)' : '', borderColor: on ? 'var(--ice)' : '', color: on ? '#06121f' : '', boxShadow: on ? '0 0 44px rgb(98 184 255/.75)' : '', transform: `scale(${1 - .1 * p})` }); label.style.color = on ? 'var(--ice)' : ''
    }
  })
  const APPS = [['#2F7BFF', '<circle cx="18" cy="18" r="11"/><path d="M7 18h22M18 7c5 6 5 16 0 22M18 7c-5 6-5 16 0 22"/>'], ['#28303F', '<path d="m13 11-7 7 7 7M23 11l7 7-7 7"/>'], ['#23B38A', '<path d="M8 9h20v15H17l-6 5v-5H8Z"/>'], ['#E9A23B', '<path d="M10 6h16v24H10zM14 13h8M14 18h8M14 23h5"/>'], ['#5B8DB8', '<path d="M14 26V9l13-3v17"/><circle cx="11" cy="26" r="3"/><circle cx="24" cy="23" r="3"/>']]
  const STEP = 154
  card(`<div class="glass" style="left:80px;top:300px;width:840px;height:220px"><i class="abs" id="pick" style="left:33px;top:33px;width:154px;height:154px;border-radius:38px;border:4px solid var(--ice);background:rgb(98 184 255/.16);box-shadow:0 0 40px rgb(98 184 255/.35)"></i>
    ${APPS.map(([bg, p], i) => `<div class="abs app" style="left:${52 + i * STEP}px;top:52px;width:116px;height:116px;border-radius:28px;display:grid;place-items:center;background:linear-gradient(160deg,color-mix(in srgb,${bg} 82%,white),${bg})"><svg width="68" height="68" viewBox="0 0 36 36" fill="none" stroke="#fff" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round">${p}</svg></div>`).join('')}</div>`, C.r1[0], C.l1Up + .36, (t, n) => {
    n.style.transform = '' // it replaces the key panel in place, on the same frame as the first tap
    n.style.opacity = 1 - ramp(t, C.l1Up + .2, C.l1Up + .34)
    const at = C.r1.reduce((a, x) => a + outCubic(ramp(t, x - 1e-6, x + .09)), 0)
    n.querySelector('#pick').style.transform = `translateX(${at * STEP}px)`
    n.querySelectorAll('.app').forEach((a, i) => { a.style.transform = i === 3 ? `scale(${1 + .12 * smooth(t, C.l1Up, C.l1Up + .12)})` : '' })
  })
  card(`<div class="glass" style="left:80px;top:300px;width:500px;height:120px;display:flex;align-items:center;padding:0 34px;gap:24px;font-size:42px;font-weight:750"><span style="display:grid;place-items:center;width:64px;height:64px;border-radius:18px;background:var(--ice);color:#06121f">${icon('ret', 40, 3.4)}</span>已发送</div>`, C.punch + 4 / 30, C.boom - .02)

  /* 4: call-outs */
  const SPEC = [
    ['Rust 原生内核', 'Tauri 2 · macOS', c(4, 2), 80, 210, 'Body_Core', [.0, -.2, .2], 0],
    ['7.5 ms', '蓝牙链路', c(4, 3), 510, 210, 'Touchpad', [.18, .02, .06], 1],
    ['~2–3% CPU', '内存 ~70 MB', c(4, 4), 80, 338, 'Shell_Back', [-.1, .5, -.12], 2],
    ['170 Hz 棘轮', '双音圈触觉', c(4, 5), 510, 338, 'Stick_Right', [0, 0, .17], 3],
  ]
  SPEC.forEach(([main, sub, from, x, y, node, off], i) => {
    const line = s('path', { stroke: 'rgb(255 255 255 / .62)', 'stroke-width': 2 }), dot = s('circle', { r: 8, fill: '#62B8FF', style: 'filter:drop-shadow(0 0 10px #3aa0ff)' }), next = SPEC[i + 1]?.[2] ?? C.close
    anim.push((t) => {
      const k = outCubic(ramp(t, from + .08, from + .26)), o = t < from ? 0 : 1 - smooth(t, next - .12, next); line.style.opacity = o; dot.style.opacity = k >= .98 ? o : 0
      if (!o) return
      const [px, py] = stage.project(node, ...off), x0 = i % 2 ? x + 205 : x + 205, y0 = i < 2 ? y + 112 : y + 112, ex = mix(x0, px, k), ey = mix(y0, py, k)
      line.setAttribute('d', `M${x0} ${y0}L${ex} ${ey}`); set(dot, { cx: px, cy: py })
    })
    card(`<div class="glass" style="left:${x}px;top:${y}px;width:410px;height:112px;padding:14px 30px"><div style="font-size:38px;font-weight:750;line-height:48px">${main}</div><div style="font-size:26px;font-weight:500;line-height:36px;color:#bccbe2">${sub}</div><i class="abs" style="left:0;top:28px;width:5px;height:56px;border-radius:3px;background:var(--ice)"></i></div>`, from, C.close + .05, (t, n) => {
      const dim = smooth(t, next - .05, next + .15) * (t < C.close - .2 ? 1 : 1)
      for (const ch of n.children) ch.style.opacity = mix(1, .55, dim); n.lastElementChild.style.opacity = 1 - dim
    })
  })

  /* 5: the app window, then the poster */
  ;['<i style="width:16px;height:16px;border-radius:50%;background:#46d18a;margin-right:16px"></i>蓝牙', '7.5 ms', '<svg width="50" height="28" viewBox="0 0 50 28" style="margin-right:16px"><rect x="1.5" y="1.5" width="42" height="25" rx="7" stroke="#fff" stroke-width="3" fill="none"/><rect x="6" y="6" width="31" height="16" rx="3.5" fill="#fff"/><rect x="45.5" y="9" width="4" height="10" rx="2" fill="#fff"/></svg>95%'].forEach((h, i) =>
    card(`<div class="glass" style="left:${80 + i * 286}px;top:300px;width:268px;height:104px;border-radius:52px;display:flex;align-items:center;justify-content:center;font-size:42px;font-weight:750;${i === 1 ? 'color:var(--ice)' : ''}">${h}</div>`, C.chips[i], C.poster + .1))
  const NAME = 'ds-control-rs'
  card(`<div class="glass" style="left:120px;top:1160px;width:760px;height:92px;border-radius:46px;display:flex;align-items:center;padding:0 36px;gap:22px;font-size:40px;font-weight:600"><span style="color:#9fb4d2;display:grid">${icon('search', 40)}</span><span><span id="typed"></span><i id="caret" style="display:inline-block;width:3px;height:44px;background:var(--ice);vertical-align:-8px;margin-left:4px"></i></span></div>`, C.type - .1, C.poster + .1, (t, n) => {
    const k = Math.floor(clamp((t - C.type) / .96) * NAME.length + 1e-6); n.querySelector('#typed').textContent = NAME.slice(0, k); n.querySelector('#caret').style.opacity = t < C.type + 1 || (t * 1.6) % 1 < .55 ? 1 : 0
  })
  const P0 = C.poster + .3
  card('<div style="left:80px;top:206px;font-size:96px;font-weight:800;line-height:1.2;letter-spacing:-.02em;white-space:nowrap;text-shadow:0 4px 40px rgb(0 0 0/.6)">DS Control RS</div>', P0, 99)
  card('<div style="left:80px;top:334px;font-size:38px;font-weight:600;line-height:1.3;white-space:nowrap;color:#d4e2f5;text-shadow:0 2px 20px rgb(0 0 0/.7)">MIT 全开源 · macOS</div>', P0 + .06, 99)
  card(`<div class="glass" style="left:80px;top:420px;width:760px;height:92px;border-radius:46px;display:flex;align-items:center;padding:0 34px;gap:20px;font-size:38px;font-weight:650"><span style="color:#9fb4d2;display:grid">${icon('search', 38)}</span>GitHub 搜 ds-control-rs<svg id="star" width="46" height="46" viewBox="0 0 24 24" style="margin-left:auto"><path d="m12 2.6 2.9 5.9 6.5.95-4.7 4.6 1.1 6.5L12 17.5l-5.800 3.050 1.100-6.500-4.700-4.600 6.500-.95Z" stroke="#fff" stroke-width="1.7" stroke-linejoin="round" fill="none"/></svg></div>`, P0 + .12, 99, (t, n) => {
    const st = n.querySelector('#star'), on = t >= C.star - 1e-6, u = t - C.star
    st.style.opacity = on ? 1 : .35; st.firstElementChild.setAttribute('fill', on ? '#FFD45A' : 'none'); st.firstElementChild.setAttribute('stroke', on ? '#FFD45A' : '#fff')
    st.style.transform = on ? `scale(${1 + .45 * Math.exp(-u / .16) * Math.cos(u * 14)})` : ''
  })
  card('<div style="left:80px;top:560px;width:620px;height:96px;border-radius:32px 32px 32px 8px;background:linear-gradient(120deg,#8fd0ff,#62B8FF);color:#06121f;font-size:40px;font-weight:750;line-height:96px;text-align:center;white-space:nowrap;box-shadow:0 18px 50px rgb(40 130 255/.35)">你想把哪个键绑成语音？</div>', c(5, 3) + .35, 99)
  card('<div style="left:0;top:1500px;width:1080px;font-size:24px;line-height:28px;color:rgb(255 255 255/.6);text-align:center;white-space:nowrap">3D 模型：AHarmlessPotato · CC BY 4.0 · 有修改<br>非索尼官方产品 · 配音由 AI 合成</div>', P0 + .2, 99)

  /* captions */
  const shade = el('<div id="shade"></div>'); canvas.after(shade) // under every card and the credits
  const sub = el('<div id="sub"></div>')
  let last = null
  anim.push((t) => {
    const x = C.subs.find((x) => t >= x.from - 1e-6 && t < x.to - 1e-6)
    if (x !== last) { last = x; sub.innerHTML = x ? x.text.replace(/\*(.+?)\*/g, '<b>$1</b>') : '' }
    sub.style.opacity = x ? Math.min(1, (t - x.from) * 15 + .5) : 0
    const near = Math.max(0, ...C.subs.map((x) => Math.min(ramp(t, x.from - .15, x.from), 1 - ramp(t, x.to, x.to + .15))))
    shade.style.opacity = near
  })
}

stage = await createStage({ canvas, W, H, cover, scale: +(params.get('scale') ?? 1), samples: +(params.get('samples') ?? 32) })
await document.fonts.load('900 100px Inter', 'M'); await document.fonts.load('900 100px "Noto Sans SC"', '手柄'); await document.fonts.ready
if (cover) for (const id of ['c1', 'c2']) { const n = document.getElementById(id); while (n.offsetWidth > 936) n.style.fontSize = parseFloat(getComputedStyle(n).fontSize) - 1 + 'px' }
window.__fit = cover ? ['c1', 'c2'].map((id) => { const n = document.getElementById(id); return [n.offsetWidth, getComputedStyle(n).fontSize] }) : null
window.__seek = (frame) => { stage.render(frame); const t = frame / C.FPS; for (const f of anim) f(t) }
window.__seek(0)
window.__gpu = (() => { const g = stage.renderer.getContext(), e = g.getExtension('WEBGL_debug_renderer_info'); return g.getParameter(e.UNMASKED_RENDERER_WEBGL) })()
window.__ready = true
