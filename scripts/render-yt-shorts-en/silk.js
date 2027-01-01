// Phosphor Silk strip under the Act 1 caption: voice -> DualSense -> "Achieve RSI, without fail" -> Mac mini.
// English sibling of scripts/render-bili-intro/intro.html: the pad sits further left so the longer line gets a longer ribbon.
const TEXT = 'Achieve RSI, without fail'
const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v))
const soft = (s, a, b) => { const k = clamp((s - a) / (b - a)); return k * k * (3 - 2 * k) }
const fx = (n) => +n.toFixed(2)
const PAD_X = 292, RIB0 = PAD_X + 242, RIB1 = 896, SILK1 = PAD_X + 4, LEAD = 420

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
const TRIG = 'M108,82 C108,46 124,24 152,23 C178,22 191,38 192,66 Z'
const LIGHTS = ['M200.5,88 L212.5,192 Q214,205 224,209', 'M439.5,88 L427.5,192 Q426,205 416,209']
const ARM = 'M-11,-43 Q-11,-46 -8,-46 H8 Q11,-46 11,-43 V-22 L0,-10 L-11,-22Z'
const FLIP = 'transform="translate(640 0) scale(-1 1)"'
const GL = { x: 'M-6 -6L6 6M6 -6L-6 6', o: 'M-7 0a7 7 0 1 0 14 0a7 7 0 1 0-14 0', s: 'M-6 -6H6V6H-6Z', t: 'M0 -7.5L7.500 5.500H-7.500Z' }
const APPLE = 'M12.152 6.896c-.948 0-2.415-1.078-3.96-1.04-2.04.027-3.91 1.183-4.961 3.014-2.117 3.675-.546 9.103 1.519 12.09 1.013 1.454 2.208 3.09 3.792 3.039 1.52-.065 2.09-.987 3.935-.987 1.831 0 2.35.987 3.96.948 1.637-.026 2.676-1.48 3.676-2.948 1.156-1.688 1.636-3.325 1.662-3.415-.039-.013-3.182-1.221-3.22-4.857-.026-3.04 2.48-4.494 2.597-4.559-1.429-2.09-3.623-2.324-4.39-2.376-2-.156-3.675 1.09-4.61 1.09zM15.53 3.83c.843-1.012 1.4-2.427 1.245-3.83-1.207.052-2.662.805-3.532 1.818-.78.896-1.454 2.338-1.273 3.714 1.338.104 2.715-.688 3.559-1.701'
const lg = (id, stops, v = '0 0 1 0', units = '') => {
  const [a, b, c, d] = v.split(' ')
  return `<linearGradient id="${id}" x1="${a}" y1="${b}" x2="${c}" y2="${d}"${units ? ' gradientUnits="userSpaceOnUse"' : ''}>${stops.map(([o, col, al = 1]) => `<stop offset="${o}" stop-color="${col}" stop-opacity="${al}"/>`).join('')}</linearGradient>`
}

const drawPad = (x, y, s) => {
  const faces = [['t', 0, -1], ['o', 1, 0], ['x', 0, 1], ['s', -1, 0]].map(([g, a, b]) => {
    const X = 507 + a * 37, Y = 185 + b * 37
    return `<circle class="k3" cx="${X}" cy="${Y}" r="17"/><path class="k3" d="${GL[g]}" transform="translate(${X} ${Y})"/>`
  }).join('')
  const dpadArms = [0, 90, 180, 270].map((a) => `<path class="k3" d="${ARM}" transform="translate(133 185) rotate(${a})"/>`).join('')
  return `<g transform="translate(${x} ${y}) scale(${s})" style="--u:calc(var(--U)/${s})">
    <g mask="url(#ts-pm)"><path class="k1" d="${L1}"/><path class="k1" d="${L1}" ${FLIP}/></g>
    <g mask="url(#ts-pt)"><path class="k1" d="${TRIG}" ${FLIP}/><g id="t-l2"><path class="l2g" d="${TRIG}"/><path class="k1 l2s" d="${TRIG}"/></g></g>
    <path class="k1" d="${BODY}"/>
    <g clip-path="url(#ts-pc)"><path class="k2" d="${CENTRE}"/></g>
    <path class="k2" d="${TOUCH}"/>
    <g id="t-lamps">${LIGHTS.map((d) => `<path class="lampg" d="${d}"/><path class="lamp" d="${d}"/>`).join('')}</g>
    ${dpadArms}${faces}
    ${[223, 417].map((c) => `<circle class="k2" cx="${c}" cy="268" r="37"/><circle class="k3" cx="${c}" cy="268" r="25"/>`).join('')}
    <rect class="k3" x="-5" y="-12" width="10" height="24" rx="5" transform="translate(181 112) rotate(-14)"/>
    <rect class="k3" x="-5" y="-12" width="10" height="24" rx="5" transform="translate(459 112) rotate(14)"/>
    <circle class="k3" cx="320" cy="258" r="13"/><rect class="k3" x="303" y="287" width="34" height="11" rx="5.500"/></g>`
}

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
  return `<path class="k1" d="${wall}"/><path class="k1" d="${ring(63.5, 27, 50)}"/><path class="k3" d="${ring(60, 24.5, 50)}"/>
    <g transform="matrix(${[c * k, s * sp * k, -s * k, c * sp * k, ...tp].map((v) => v.toFixed(4)).join(' ')})" style="--u:calc(var(--U)/${k})"><path class="logo" d="${APPLE}" transform="translate(-21 -22) scale(1.75)"/></g>
    <g transform="matrix(${[c * k, s * sp * k, 0, cp * k, ...o].map((v) => v.toFixed(4)).join(' ')})" style="--u:calc(var(--U)/${k})">
      <rect class="k2" x="-34" y="-5" width="4" height="10" rx="2"/><rect class="k2" x="-22" y="-5" width="4" height="10" rx="2"/><circle class="k2" cx="36" cy="0" r="2.600"/><circle id="t-ledg" class="ledg" cx="24" cy="0" r="9"/><circle id="t-led" class="led" cx="24" cy="0" r="1.400"/></g>`
}

const markup = () => {
  const metal = [[0, '#f6f9ff'], [0.32, '#b4bdce'], [0.62, '#586275'], [1, '#3e4656']]
  const uVal = fx(1080 / 1000)
  return `<svg id="t-svg" viewBox="0 0 1080 200" style="--U:${uVal};--u:${uVal}"><defs>
    ${lg('ts-m', metal, '0 0 1 1')}${lg('ts-p', [[0, '#f6f9ff'], [0.5, '#aab4c6'], [1, '#39414f', 0.2]], '40 20 96 190', 1)}
    ${lg('ts-s', [[0, '#62b8ff', 0], [0.16, '#8fd0ff'], [0.6, '#62b8ff'], [1, '#62b8ff', 0.1]], `126 0 ${SILK1} 0`, 1)}
    ${lg('ts-t', [[0, '#5fe0ff', 0], [0.25, '#5fe0ff', 0.6], [0.75, '#5b8cff', 0.5], [1, '#5b8cff', 0]], `126 0 ${SILK1} 0`, 1)}
    ${lg('ts-o', [[0, '#62b8ff', 0], [0.2, '#62b8ff', 0.72], [0.7, '#62b8ff', 0.38], [1, '#62b8ff', 0]], `${RIB0 - 8} 0 ${RIB1 + 6} 0`, 1)}
    ${lg('ts-w', [[0, '#8fcdff'], [0.35, '#f3f8ff'], [1, '#dcebff']], '0 0 1 0')}
    ${lg('ts-vg', [[0, '#000'], [0.08, '#fff'], [0.92, '#fff'], [1, '#000']], `${RIB0} 0 ${RIB1} 0`, 1)}
    <radialGradient id="ts-led"><stop stop-color="#62b8ff" stop-opacity=".85"/><stop offset="1" stop-color="#62b8ff" stop-opacity="0"/></radialGradient>
    <filter id="ts-b" filterUnits="userSpaceOnUse" x="60" y="-40" width="900" height="290"><feGaussianBlur stdDeviation="7"/></filter>
    <mask id="ts-pm" maskUnits="userSpaceOnUse" x="-20" y="-20" width="680" height="520"><rect x="-20" y="-20" width="680" height="520" fill="#fff" stroke="none"/><path d="${BODY}" fill="#000" stroke="none"/></mask>
    <mask id="ts-pt" maskUnits="userSpaceOnUse" x="-20" y="-20" width="680" height="520"><rect x="-20" y="-20" width="680" height="520" fill="#fff" stroke="none"/><g fill="#000" stroke="none"><path d="${BODY}"/><path d="${L1}"/><path d="${L1}" ${FLIP}/></g></mask>
    <mask id="ts-vm" maskUnits="userSpaceOnUse" x="${RIB0}" y="0" width="${RIB1 - RIB0}" height="200"><rect x="${RIB0}" y="0" width="${RIB1 - RIB0}" height="200" fill="url(#ts-vg)" stroke="none"/></mask>
    <clipPath id="ts-pc"><path d="${BODY}"/></clipPath>
    <path id="ts-track" d="M260 96H1220"/></defs>
    <g class="p"><path class="bust k1" d="M156 190C144 172 114 169 103 155C97 146 96 135 98 123C113 112 121 92 119 67C117 39 101 21 80 21C57 21 42 41 44 67C45 87 53 98 54 114C55 132 50 145 36 155C22 165 6 170 -4 190"/>
      <path class="k2" d="M98 123C86 125 74 119 66 107"/><path class="k3" d="M84 28C100 37 107 54 104 76C102 88 99 98 94 106"/></g>
    <g id="t-silks"><path class="silk1 bloom" data-silk="0"/><path class="silk2" data-silk="1"/><path class="silk2" data-silk="2"/><path class="silk1" data-silk="0"/></g>
    <g class="p">${drawPad(PAD_X, 13.5, 0.384)}</g>
    <g id="t-outs"><path class="out bloom" data-out="1"/><path class="out" data-out="1"/><path class="out o2" data-out="2"/></g>
    <g mask="url(#ts-vm)"><g id="t-poems"><text class="poem halo"><textPath id="t-tp0" href="#ts-track">${TEXT}</textPath></text><text class="poem"><textPath id="t-tp1" href="#ts-track">${TEXT}</textPath></text></g></g>
    <g class="p">${drawMac(985, 101, 142, -27, 24)}</g></svg>`
}

/** Returns draw(s, dur): s seconds after the strip starts, dur its whole life. */
export function createSilk(strip) {
  strip.innerHTML = markup()
  const $ = (id) => strip.querySelector('#' + id), all = (q) => [...strip.querySelectorAll(q)]
  const actors = all('.p'), silks = all('[data-silk]'), outs = all('[data-out]'), poems = all('.poem'), tpaths = [$('t-tp0'), $('t-tp1')]
  const track = $('ts-track'), l2 = $('t-l2'), lamps = $('t-lamps'), led = $('t-led'), ledg = $('t-ledg'), silkWrap = $('t-silks'), outWrap = $('t-outs')
  const SILK = [[30, 13.5, 0], [23, 11.5, 1.25], [17, 15, 2.5]], K = 6, SIZE = 27, MID = RIB1 - RIB0
  const suction = (k) => (Math.exp(K * clamp(k)) - 1) / (Math.exp(K) - 1)
  const pathOf = (x0, x1, fn, N = 96) => { let d = ''; for (let i = 0; i <= N; i++) { const k = i / N; d += `${i ? 'L' : 'M'}${fx(x0 + k * (x1 - x0))} ${fx(fn(k))}` } return d }
  const type = (size, gap) => poems.forEach((p) => { p.style.fontSize = `${fx(size)}px`; p.style.letterSpacing = `${fx(gap)}px` })
  type(SIZE, .3)
  const len = poems[1].getComputedTextLength()
  if (!(len > 200 && len < MID + 20)) throw new Error(`silk text is ${len}px long on a ${MID}px ribbon`)
  return (s, dur) => {
    const ph = s * 6, step = MID / 4
    // living multi-bend ribbon
    const xs = [RIB0, RIB0 + step + 5 * Math.sin(s * 1.1), RIB0 + 2 * step + 5 * Math.cos(s), RIB0 + 3 * step + 4 * Math.sin(s * 1.2), RIB1]
    const ys = [96 + 3 * Math.sin(s * 1.5), 77 + 5 * Math.sin(s * 1.3 + .4), 114 + 5 * Math.cos(s * 1.2 + 1), 83 + 4 * Math.sin(s * 1.4 + 2.1), 100]
    let mid = ''
    for (let i = 0; i < 4; i++) { const mx = (xs[i] + xs[i + 1]) / 2; mid += `C${fx(mx)} ${fx(ys[i])} ${fx(mx)} ${fx(ys[i + 1])} ${fx(xs[i + 1])} ${fx(ys[i + 1])}` }
    const vis = `M${fx(xs[0])} ${fx(ys[0])}${mid}`
    track.setAttribute('d', `M${fx(xs[0] - LEAD)} ${fx(ys[0])}L${fx(xs[0])} ${fx(ys[0])}${mid}L${fx(xs[4] + LEAD)} ${fx(ys[4])}`)
    const inner = track.getTotalLength() - LEAD * 2

    const loud = soft(s, .05, .28) * (1 - soft(s, dur - .55, dur - .15)) * (.62 + .38 * Math.abs(Math.sin(s * 6.2) * Math.cos(s * 2.4))), held = clamp(loud * 2.2)
    const front = clamp((s - .05) / .32)
    silks.forEach((p) => { const [a, fr, o] = SILK[p.dataset.silk]; p.setAttribute('d', pathOf(126, 126 + (SILK1 - 126) * front, (k) => 96 + 4 * k + a * (.08 + .92 * loud) * Math.sin(k * Math.PI) ** 1.6 * Math.sin(k * fr - ph + o))) })
    silkWrap.style.opacity = soft(s, .04, .22)

    // The line glides out of the pad, hangs on the ribbon long enough to read, then an exponential vortex pulls it into the Mac mini.
    const from = LEAD - len / 2 - 10, rest = LEAD + inner / 2 - 6, to = LEAD + inner + len / 2 + 16
    const q = suction(s / (dur - .16)), off = from + (rest - from) * (1 - (1 - clamp((s - .04) / .62)) ** 3) + (to - rest) * q, pull = clamp((q - .2) / .8)
    type(SIZE * (1 - .22 * pull), .3 * (1 - pull))
    tpaths.forEach((tp) => tp.setAttribute('startOffset', fx(off)))
    outs.forEach((p) => { p.setAttribute('d', vis); p.setAttribute('transform', +p.dataset.out === 2 ? `translate(0 ${fx(13 + 3 * Math.sin(ph * .7))})` : 'translate(0 17)') })
    outWrap.style.opacity = soft(s, .18, .45) * (.38 + .24 * Math.sin(clamp(s / dur) * Math.PI))

    l2.style.transform = `translateY(${fx(6 * held)}px)`; lamps.style.opacity = .45 + .55 * held
    const pulse = .32 + .68 * soft(q, .2, .6) * (1 - soft(q, .97, 1))
    led.style.opacity = s > .35 ? pulse : 0; ledg.style.opacity = s > .35 ? pulse * .95 : 0
    actors.forEach((a, i) => { const k = soft(s, i * .1, i * .1 + .25); a.style.opacity = k; a.style.transform = `translateY(${fx(10 * (1 - k))}px)` })
    const a = soft(s, 0, .2)
    strip.style.opacity = a * (1 - soft(s, dur - .2, dur)); strip.style.transform = `translateY(${fx(14 * (1 - a))}px)`
  }
}
