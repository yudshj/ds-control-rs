// Places the voice-over and synthesises every other sound from cues.js: node mix.mjs <audioDir> <outDir> -> voice.wav, sfx.wav, bed.wav
import { readFileSync, writeFileSync } from 'node:fs'
import { basename, join } from 'node:path'
const [audioDir, out] = process.argv.slice(2)
globalThis.TIMELINE = JSON.parse(readFileSync(join(audioDir, 'timeline.json'), 'utf8'))
await import('./cues.js')
const C = globalThis.CUES, SR = 48000, N = Math.round(TIMELINE.total_duration * SR), TAU = 2 * Math.PI
const db = (x) => 10 ** (x / 20)
const stereo = () => [new Float64Array(N), new Float64Array(N)]
function save(name, [l, r]) {
  const b = Buffer.alloc(44 + N * 8)
  b.write('RIFF', 0); b.writeUInt32LE(36 + N * 8, 4); b.write('WAVEfmt ', 8); b.writeUInt32LE(16, 16); b.writeUInt16LE(3, 20); b.writeUInt16LE(2, 22)
  b.writeUInt32LE(SR, 24); b.writeUInt32LE(SR * 8, 28); b.writeUInt16LE(8, 32); b.writeUInt16LE(32, 34); b.write('data', 36); b.writeUInt32LE(N * 8, 40)
  for (let i = 0; i < N; i++) { b.writeFloatLE(l[i], 44 + i * 8); b.writeFloatLE(r[i], 48 + i * 8) }
  writeFileSync(join(out, name), b)
}
/** Mono 16-bit PCM samples of a WAV file. */
function load(file) {
  const b = readFileSync(file)
  let fmt, p = 12
  while (b.toString('latin1', p, p + 4) !== 'data') { if (b.toString('latin1', p, p + 4) === 'fmt ') fmt = p + 8; p += 8 + b.readUInt32LE(p + 4) + (b.readUInt32LE(p + 4) & 1) }
  if (b.readUInt16LE(fmt + 2) !== 1 || b.readUInt32LE(fmt + 4) !== SR || b.readUInt16LE(fmt + 14) !== 16) throw new Error(`${file}: expected 48 kHz mono s16`)
  return Float64Array.from({ length: Math.min(b.readUInt32LE(p + 4), b.length - p - 8) >> 1 }, (_, i) => b.readInt16LE(p + 8 + i * 2) / 32768)
}

/* ---------------------------------------------------------------- voice: exact start + pre, scenes levelled by speech RMS */
const voice = stereo()
for (const s of TIMELINE.scenes) {
  const x = load(join(audioDir, basename(s.file))), o = Math.round((s.start + s.pre) * SR)
  const loud = x.filter((v) => Math.abs(v) > 0.01), g = db(-19) / Math.sqrt(loud.reduce((a, v) => a + v * v, 0) / loud.length)
  x.forEach((v, i) => { if (o + i < N) { voice[0][o + i] += v * g; voice[1][o + i] += v * g } })
}
// Let the haptic hits through: a 24 ms, -7 dB dip, too short to hear as a dropout.
for (const c of [C.micOn, C.copy, C.paste, ...C.r1, C.punch, C.tick, C.clasp]) for (let i = -576; i < 576; i++) {
  const g = 1 - (1 - db(-7)) * Math.cos(Math.PI * i / 1152) ** 0.7, o = Math.round((c + 0.006) * SR) + i
  voice[0][o] *= g; voice[1][o] *= g
}
save('voice.wav', voice)

/* ---------------------------------------------------------------- haptic cues: a port of synthesize_cue() in crates/ds-core/src/haptic.rs */
function rng(state) {
  return () => {
    state = (state + 0x6D2B79F5) >>> 0
    let t = state
    t = Math.imul(t ^ (t >>> 15), t | 1) >>> 0
    t = (t ^ (t + Math.imul(t ^ (t >>> 7), t | 61))) >>> 0
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}
// [freq, glide to, duration, attack, decay, amp, pan, noise, delay]
const GRAINS = {
  TapConfirm: [[190, 150, .07, .0015, .018, .82, 0, .3, 0], [250, 210, .035, .001, .009, .35, 0, .1, .04]],
  ScrollTick: [[170, 170, .009, .0004, .004, .85, 0, 0, 0]],
  MicOpen: [[280, 360, .085, .002, .028, .65, -.15, 0, 0], [440, 620, .1, .002, .032, .72, .15, 0, .05]],
  MicClose: [[520, 390, .08, .002, .026, .65, .15, 0, 0], [330, 230, .1, .002, .032, .72, -.15, 0, .05]],
  WallClick: [[150, 95, .11, .001, .028, .88, 0, .35, 0], [360, 260, .045, .0008, .009, .48, 0, .3, .001]],
}
const ORDER = { TapConfirm: 0, ScrollTick: 1, MicOpen: 2, MicClose: 3, WallClick: 5 }
function cue(name) {
  const grains = GRAINS[name], n = Math.ceil(Math.max(...grains.map((g) => g[2] + g[8])) * SR)
  const L = new Float64Array(n), R = new Float64Array(n), rand = rng((0x12345678 ^ Math.imul(ORDER[name], 0x9E3779B9)) >>> 0)
  for (const [freq, end, dur, attack, decay, amp, pan, noise, delay] of grains) {
    const total = Math.round(dur * SR), k = 1 / (decay * SR), a = (pan + 1) * Math.PI / 4, coef = 1 - Math.exp(-TAU * Math.max(200, freq * 3) / SR)
    let phase = 0, lp = 0
    for (let t = 0, o = Math.round(delay * SR); t < total && o < n; t++, o++) {
      phase += TAU * freq * Math.exp(Math.log(end / freq) / total * t) / SR
      let s = Math.sin(phase)
      if (noise) { lp += (rand() * 2 - 1 - lp) * coef; s = s * (1 - noise) + lp * Math.exp(-t * k * 3) * noise * 2 }
      s *= Math.min(1, t / (attack * SR)) * Math.exp(-t * k) * Math.min(1, (total - t) / (.002 * SR)) * amp
      L[o] += s * Math.cos(a); R[o] += s * Math.sin(a)
    }
  }
  const peak = Math.max(...L.map(Math.abs), ...R.map(Math.abs))
  return [L, R].map((x) => x.map((v) => Math.tanh(v / peak * 1.15)))
}

const sfx = stereo()
const put = (t, L, R, peak) => {
  const m = Math.max(L.reduce((a, v) => Math.max(a, Math.abs(v)), 0), R.reduce((a, v) => Math.max(a, Math.abs(v)), 0)), o = Math.round(t * SR), g = db(peak) / m
  for (let i = 0; i < L.length && o + i < N; i++) { sfx[0][o + i] += L[i] * g; sfx[1][o + i] += R[i] * g }
}
const add = (t, dur, peak, f, pan = 0) => {
  const a = Float64Array.from({ length: Math.round(dur * SR) }, (_, i) => f(i / SR))
  put(t, a.map((v) => v * (1 - Math.max(0, pan))), a.map((v) => v * (1 + Math.min(0, pan))), peak)
}
/** A haptic cue plus a short bright click: phone speakers cannot reproduce 170 Hz, so 2.2 kHz carries the same moment. */
function haptic(t, name, peak, bright = 0.32, freq = 2200, tau = 0.0018) {
  const [L, R] = cue(name)
  for (let i = 0; i < Math.min(L.length, 0.012 * SR); i++) {
    const x = i / SR, v = bright * Math.sin(TAU * freq * x) * Math.exp(-x / tau) * Math.min(1, (0.012 - x) / 0.002)
    L[i] += v; R[i] += v
  }
  put(t, L, R, peak)
}
let seed = 7
const noise = () => (seed = (seed * 16807) % 2147483647) / 1073741823.5 - 1
/** Soft air: band-limited noise under a swell. `rise` < 0.5 hits early, 0.5 is symmetric. */
function air(t, dur, peak, lo, hi, rise = 0.5) {
  let a = 0, b = 0
  add(t, dur, peak, (x) => {
    const u = x / dur, f = lo * (hi / lo) ** u, k = 1 - Math.exp(-TAU * f / SR)
    a += k * (noise() - a); b += k * 0.25 * (a - b)
    return (a - b) * Math.sin(Math.PI * (u < rise ? u / rise / 2 : 0.5 + (u - rise) / (1 - rise) / 2)) ** 2
  })
}
const glass = (t, peak, f, pan = 0) => add(t, 0.5, peak, (x) => (Math.sin(TAU * f * x) * Math.exp(-x / .09) + .5 * Math.sin(TAU * f * 2.76 * x) * Math.exp(-x / .035) + .22 * Math.sin(TAU * f * 5.4 * x) * Math.exp(-x / .012)) * Math.min(1, x / .001) * Math.min(1, (.5 - x) / .05), pan)

// 1: light on glass, then the pull back
glass(0, -22, 1318.5)
C.glints.forEach((t, i) => glass(t, -27, [2637, 3136, 3951][i], [-.25, 0, .25][i]))
air(C.pullBack - .1, .8, -22, 350, 2400)
air(C.S[2] - .5, .9, -24, 400, 1900)
// 2: trigger friction, mic open / close
air(C.l2Start, C.micOn - C.l2Start, -32, 260, 620)
haptic(C.micOn, 'MicOpen', -8, .34, 2100)
air(C.c(2, 3) - .75, .9, -28, 350, 1500)
haptic(C.micOff, 'MicClose', -16, .15, 1900)
// 3: L1 layer, app switching, the R2 wall
air(C.S[3] - .1, .85, -24, 400, 2000)
haptic(C.l1, 'TapConfirm', -19, .2)
haptic(C.copy, 'TapConfirm', -8); haptic(C.paste, 'TapConfirm', -8)
for (const t of C.r1) haptic(t, 'ScrollTick', -7, .62)
air(C.r1[2] + .1, .75, -23, 350, 2200)
{ let lp = 0; add(C.wall, .3, -17, (x) => { lp += (noise() - lp) * .06; return (Math.sin(TAU * 185 * x) * .35 + lp * 1.6) * (.55 + .45 * Math.sign(Math.sin(TAU * 31 * x))) * Math.min(1, x / .02) * Math.min(1, (.3 - x) / .06) }) }
haptic(C.punch, 'WallClick', -5, .42, 2000, .003)
air(C.punch, .35, -27, 1800, 500, .1)
// 4: suck out, then open: a short 320 -> 150 Hz knock (no sub-bass) and 0.9 s of air, tiny metal as each layer parks
{ let ph = 0; add(C.boom, .4, -9, (x) => { ph += TAU * (150 + 170 * Math.exp(-x / .05)) / SR; return (Math.sin(ph) + .3 * Math.sin(2 * ph)) * Math.min(1, x / .002) * Math.exp(-x / .07) * Math.min(1, (.4 - x) / .1) }) }
haptic(C.boom, 'WallClick', -13, .3)
air(C.boom, .9, -17, 5200, 420, .12)
;[.42, .56, .68, .8, .93].forEach((d, i) => glass(C.boom + d, -32, [2093, 2489, 2794, 1661, 1245][i], [-.4, .4, 0, -.2, .2][i]))
air(C.c(4, 5) - .3, .8, -27, 300, 1600)
haptic(C.tick, 'ScrollTick', -6, .62)
// 5: clasp, typing, poster
air(C.close - .05, C.clasp - C.close + .05, -19, 400, 4200, .92)
haptic(C.clasp, 'WallClick', -5, .4, 2000, .003); haptic(C.clasp + .035, 'TapConfirm', -9)
glass(C.clasp + .02, -23, 1760)
C.chips.forEach((t) => haptic(t, 'ScrollTick', -21, .6))
for (let i = 0; i < 6; i++) haptic(C.type + i * .16, 'ScrollTick', -23, .8, 2600)
air(C.poster, .9, -24, 300, 2000)
;[440, 659.26, 987.77].forEach((f, i) => add(C.poster + .5 + i * .07, 3.4, -31, (x) => (Math.sin(TAU * f * x) + .3 * Math.sin(TAU * 2 * f * x) * Math.exp(-x / .5)) * Math.min(1, x / .25) * Math.exp(-x / 1.1) * Math.min(1, (3.4 - x) / .4), [-.3, 0, .3][i]))
glass(C.star, -25, 2637, .2)
save('sfx.wav', sfx)

/* ---------------------------------------------------------------- bed: silent (no low-frequency drone hum) */
save('bed.wav', stereo())
