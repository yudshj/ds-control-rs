// Places the voice-over and synthesises every effect from cues.js: node mix.mjs <audioDir> <outDir> -> voice.wav, sfx.wav, bed.wav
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

/* voice: exact start + pre; scenes levelled by speech RMS so no line sounds further away */
const voice = stereo()
for (const s of TIMELINE.scenes) {
  const x = load(join(audioDir, basename(s.file))), o = Math.round((s.start + s.pre) * SR)
  const loud = x.filter((v) => Math.abs(v) > 0.01), g = db(-19) / Math.sqrt(loud.reduce((a, v) => a + v * v, 0) / loud.length)
  x.forEach((v, i) => { if (o + i < N) { voice[0][o + i] += v * g; voice[1][o + i] += v * g } })
}
// Let the haptic clicks through: a 24 ms, -7 dB dip, too short to hear as a dropout.
for (const c of [...C.taps, ...C.ratchet]) for (let i = -576; i < 576; i++) {
  const g = 1 - (1 - db(-7)) * Math.cos(Math.PI * i / 1152) ** 0.7, o = Math.round((c + 0.003) * SR) + i
  voice[0][o] *= g; voice[1][o] *= g
}
save('voice.wav', voice)

/* effects, each normalised to the given peak */
const sfx = stereo()
function add(t, dur, peak, f, pan = 0) {
  const n = Math.round(dur * SR), a = Float64Array.from({ length: n }, (_, i) => f(i / SR)), m = a.reduce((x, v) => Math.max(x, Math.abs(v)), 0), o = Math.round(t * SR)
  for (let i = 0; i < n && o + i < N; i++) { sfx[0][o + i] += a[i] / m * db(peak) * (1 - Math.max(0, pan)); sfx[1][o + i] += a[i] / m * db(peak) * (1 + Math.min(0, pan)) }
}
// ScrollTick from haptic.rs (170 Hz, 9 ms) for headphones, plus a 2.2 kHz click that phone speakers can reproduce.
const click = (t) => 0.75 * Math.tanh(1.61 * Math.sin(TAU * 170 * t) * Math.min(t / 0.0004, 1) * Math.exp(-t / 0.004) * Math.min((0.009 - t) / 0.002, 1)) +
  0.62 * Math.sin(TAU * 2200 * t) * Math.exp(-t / 0.0018) * Math.min((0.009 - t) / 0.002, 1)
const tick = (t, peak) => add(t, 0.009, peak, click)
// MicOpen from haptic.rs: 280-360 Hz, then 440-620 Hz
const grain = (t, d, a, b, tau) => t < 0 || t > d ? 0 : Math.sin(TAU * (a * t + (b - a) * t * t / (2 * d))) * Math.min(t / 0.002, 1) * Math.exp(-t / tau) * Math.min((d - t) / 0.01, 1)
let seed = 7
const noise = () => (seed = (seed * 16807) % 2147483647) / 1073741823.5 - 1
/** Soft air: band-limited noise under a raised-cosine envelope. */
function air(t, dur, peak, lo, hi) {
  let a = 0, b = 0
  add(t, dur, peak, (x) => { const u = x / dur, f = lo + (hi - lo) * u, k = 1 - Math.exp(-TAU * f / SR), n = noise(); a += k * (n - a); b += k * 0.25 * (a - b); return (a - b) * Math.sin(Math.PI * u) ** 2 })
}
air(C.sweep - 0.05, 0.6, -25, 500, 2600); tick(C.sweep, -14)
air(C.c(2, 1), C.cross - C.c(2, 1), -34, 250, 500)
tick(C.cross, -7)
add(C.cross + 0.012, 0.15, -13, (t) => 0.65 * grain(t, 0.085, 280, 360, 0.028) + 0.72 * grain(t - 0.05, 0.1, 440, 620, 0.032))
for (const t of C.taps) tick(t, -5)
air(C.l1Up, 0.5, -26, 400, 1800)
for (const t of C.ratchet) tick(t, -7)
air(C.start[3], 0.5, -29, 200, 700)
for (const t of [...C.chips, C.repo]) tick(t, -14)
air(C.start[4], 0.7, -26, 300, 2200)
add(C.name, 0.5, -15, (t) => Math.sin(TAU * (62 * t + 1.2 * (1 - Math.exp(-t / 0.03)))) * Math.min(t / 0.003, 1) * Math.exp(-t / 0.13) * Math.min((0.5 - t) / 0.05, 1))
for (const i of [0, 4, 8]) tick(C.keys + i * 0.09, -17)
save('sfx.wav', sfx)

/* bed: a slow A-minor-ish drone, faded at both ends, thinned while someone is speaking */
const bed = stereo(), NOTES = [[55, 1], [110, .7], [164.81, .32], [220, .22], [329.63, .09]]
let duck = 1
for (let i = 0; i < N; i++) {
  const t = i / SR, talking = TIMELINE.scenes.some((s) => t > s.start + s.pre && t < s.start + s.pre + s.audio_duration - 0.3)
  duck += ((talking ? db(-3) : 1) - duck) / (0.12 * SR)
  const g = db(-44) * duck * Math.min(t / 0.6, 1) * Math.min((N - i) / SR / 0.9, 1)
  for (const ch of [0, 1]) bed[ch][i] = g * NOTES.reduce((s, [f, a], k) => s + a * Math.sin(TAU * (f + (ch ? .13 : -.13)) * t + k) * (0.8 + 0.2 * Math.sin(TAU * (0.07 + 0.03 * k) * t + k * 2)), 0)
}
save('bed.wav', bed)
