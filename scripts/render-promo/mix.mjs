// Places the voice-over and synthesises every other sound from cues.js: node mix.mjs <en|zh> <outDir> -> voice.wav, sfx.wav, bed.wav
import { readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
const [lang, out] = process.argv.slice(2), AUDIO = join(dirname(fileURLToPath(import.meta.url)), 'audio')
globalThis.PROMO_LANG = lang
globalThis.TIMELINE = JSON.parse(readFileSync(join(AUDIO, 'timeline.json'), 'utf8'))
await import('./cues.js')
const C = globalThis.CUES, SR = 48000, N = Math.round(C.total * SR), TAU = 2 * Math.PI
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

/* ---------------------------------------------------------------- voice: at the timeline's start + pre, acts levelled by speech RMS */
const voice = stereo()
for (const a of [1, 2, 3, 4]) {
  const x = load(join(AUDIO, lang, `scene${a}.wav`)), o = Math.round(C.V[a] * SR)
  const loud = x.filter((v) => Math.abs(v) > 0.01), g = db(-19) / Math.sqrt(loud.reduce((s, v) => s + v * v, 0) / loud.length)
  x.forEach((v, i) => { if (o + i < N) { voice[0][o + i] += v * g; voice[1][o + i] += v * g } })
}
// Let the haptic hits through: a 24 ms, -6 dB dip, too short to hear as a dropout.
for (const c of [C.micOn, C.copy, ...C.r1, C.punch, C.clasp]) for (let i = -576; i < 576; i++) {
  const g = 1 - (1 - db(-6)) * Math.cos(Math.PI * i / 1152) ** 0.7, o = Math.round((c + 0.006) * SR) + i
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
  const peak = [...L, ...R].reduce((m, v) => Math.max(m, Math.abs(v)), 0)
  return [L, R].map((x) => x.map((v) => Math.tanh(v / peak * 1.15)))
}

const sfx = stereo()
const put = (t, L, R, peak) => {
  const m = [L, R].reduce((a, x) => x.reduce((s, v) => Math.max(s, Math.abs(v)), a), 0), o = Math.round(t * SR), g = db(peak) / m
  for (let i = 0; i < L.length && o + i < N; i++) { sfx[0][o + i] += L[i] * g; sfx[1][o + i] += R[i] * g }
}
const add = (t, dur, peak, f, pan = 0) => {
  const a = Float64Array.from({ length: Math.round(dur * SR) }, (_, i) => f(i / SR))
  put(t, a.map((v) => v * (1 - Math.max(0, pan))), a.map((v) => v * (1 + Math.min(0, pan))), peak)
}
/** A haptic cue plus a short bright click: speakers cannot reproduce 170 Hz, so 2.2 kHz carries the same moment. */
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

const S = C.S
// 1: a touch of glass, then the pull back and the first whip
add(0, .3, -24, (x) => Math.sin(TAU * 2400 * x) * Math.exp(-x / .04) * Math.min(1, x / .001) * Math.min(1, (.3 - x) / .05))
air(1.3, 1.1, -27, 350, 1800)
air(S[2] - .55, .75, -25, 400, 1900)
// 2: trigger friction, mic open / close
air(C.l2Start, C.micOn - C.l2Start, -33, 260, 620)
haptic(C.micOn, 'MicOpen', -8, .34, 2100)
air(S[2] + 1.2, .75, -30, 350, 1300)
haptic(C.micOff, 'MicClose', -14, .15, 1900)
// 3: L1 layer, app switching, the R2 wall
air(C.l2Up, .7, -27, 400, 1800)
haptic(C.l1, 'TapConfirm', -20, .2)
haptic(C.copy, 'TapConfirm', -8)
for (const t of C.r1) haptic(t, 'ScrollTick', -7, .62)
air(11.08, .65, -25, 350, 2200)
{
  const dur = C.punch - C.wall
  let lp = 0
  add(C.wall, dur, -19, (x) => { lp += (noise() - lp) * .06; return (Math.sin(TAU * 62 * x) * .5 + lp * 1.6) * (.55 + .45 * Math.sign(Math.sin(TAU * 31 * x))) * Math.min(1, x / .02) * mix(1, .45, x / dur) * Math.min(1, (dur - x) / .06) })
}
function mix(a, b, k) { return a + (b - a) * k }
haptic(C.punch, 'WallClick', -5, .42, 2000, .003)
air(C.punch, .35, -28, 1800, 500, .1)
// 4: open (70 -> 38 Hz drop and 0.6 s of air), clasp
{ let ph = 0; add(C.boom, 1.1, -9, (x) => { ph += TAU * (38 + 32 * Math.exp(-x / .22)) / SR; return (Math.sin(ph) + .28 * Math.sin(2 * ph) + .1 * Math.sin(3 * ph)) * Math.min(1, x / .004) * Math.exp(-x / .3) * Math.min(1, (1.1 - x) / .1) }) }
haptic(C.boom, 'WallClick', -14, .3)
air(C.boom, .6, -19, 5200, 420, .12)
C.specs.forEach((t) => haptic(t, 'ScrollTick', -24, .6))
air(C.close, C.clasp - C.close, -22, 400, 4200, .92)
haptic(C.clasp, 'WallClick', -6, .4, 2000, .003); haptic(C.clasp + .035, 'TapConfirm', -10)
air(C.shrink, .55, -28, 300, 1800)
save('sfx.wav', sfx)

/* No music bed: a low drone sounds like mains hum on phones and earphones. The silent file keeps the mix graph unchanged. */
save('bed.wav', stereo())
