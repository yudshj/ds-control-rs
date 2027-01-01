// Renders the 3.5s 1080x1920 Phosphor Silk opening (105 frames @ 30fps) + clean tactile SFX WAV,
// then seamlessly crossfades it onto dist/ds-control-rs-xhs-3d.mp4 -> dist/ds-control-rs-bili-vertical.mp4.
import { spawn, execFileSync } from 'node:child_process'
import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { readFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const HERE = dirname(fileURLToPath(import.meta.url))
const ROOT = resolve(HERE, '../..')
const TMP = '/tmp/bili-intro-build'
const FRAMES_DIR = join(TMP, 'frames')
const FPS = 30
const FRAMES = 105 // 3.50 s
const CHROME = '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'

rmSync(TMP, { recursive: true, force: true })
mkdirSync(FRAMES_DIR, { recursive: true })

/* 1. Synthesize clean 3.50s stereo 48kHz tactile opening SFX (zero low-frequency drone hum). */
function writeIntroAudio(wavPath) {
  const SR = 48000
  const N = Math.round((FRAMES / FPS) * SR)
  const L = new Float64Array(N)
  const R = new Float64Array(N)
  const TAU = 2 * Math.PI
  const db = (x) => 10 ** (x / 20)
  const add = (t0, dur, gainDb, fn, pan = 0) => {
    const g = db(gainDb)
    const gl = g * Math.cos(((pan + 1) * Math.PI) / 4)
    const gr = g * Math.sin(((pan + 1) * Math.PI) / 4)
    const i0 = Math.max(0, Math.round(t0 * SR))
    const len = Math.min(N - i0, Math.round(dur * SR))
    for (let i = 0; i < len; i++) {
      const v = fn(i / SR)
      L[i0 + i] += v * gl
      R[i0 + i] += v * gr
    }
  }
  const sweep = (t0, f0, f1, dur, atk, dec, gainDb, pan = 0) => {
    let ph = 0
    add(t0, dur, gainDb, (x) => {
      const f = f0 + (f1 - f0) * Math.min(1, x / dur)
      ph += (TAU * f) / SR
      const env = Math.min(1, x / atk) * Math.exp(-x / dec) * Math.min(1, (dur - x) / 0.008)
      return Math.tanh(Math.sin(ph) * env * 1.2)
    }, pan)
  }
  // 0.30s: L2 press + airy MicOpen ascending dual-tone (from haptic.rs)
  sweep(0.28, 280, 360, 0.095, 0.002, 0.032, -16, -0.18)
  sweep(0.33, 440, 620, 0.115, 0.002, 0.038, -15, 0.14)
  // 2.62s: crystalline shimmer + crisp confirmation tap as "实现 RSI，务必完成" enters Mac mini
  sweep(2.60, 190, 150, 0.070, 0.0015, 0.018, -15, 0.18)
  sweep(2.64, 250, 210, 0.040, 0.0010, 0.010, -19, 0.22)
  ;[880, 1318.5, 1760].forEach((freq, i) => {
    add(2.58 + i * 0.035, 0.55, -26 - i * 2, (x) => {
      const env = Math.min(1, x / 0.012) * Math.exp(-x / 0.18) * Math.min(1, (0.55 - x) / 0.08)
      return Math.sin(TAU * freq * x) * env
    }, 0.25)
  })
  // Write 16-bit stereo PCM WAV
  const buf = Buffer.alloc(44 + N * 4)
  buf.write('RIFF', 0); buf.writeUInt32LE(36 + N * 4, 4); buf.write('WAVEfmt ', 8)
  buf.writeUInt32LE(16, 16); buf.writeUInt16LE(1, 20); buf.writeUInt16LE(2, 22)
  buf.writeUInt32LE(SR, 24); buf.writeUInt32LE(SR * 4, 28); buf.writeUInt16LE(4, 32); buf.writeUInt16LE(16, 34)
  buf.write('data', 36); buf.writeUInt32LE(N * 4, 40)
  for (let i = 0; i < N; i++) {
    buf.writeInt16LE(Math.max(-32767, Math.min(32767, Math.round(L[i] * 32767))), 44 + i * 4)
    buf.writeInt16LE(Math.max(-32767, Math.min(32767, Math.round(R[i] * 32767))), 46 + i * 4)
  }
  writeFileSync(wavPath, buf)
}

/* 2. Render 105 frames of 1080x1920 Phosphor Silk opening via headless Chrome CDP. */
const html = readFileSync(join(HERE, 'intro.html'))
const srv = createServer((req, res) => {
  res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' })
  res.end(html)
})
await new Promise((r) => srv.listen(0, '127.0.0.1', r))
const { port: httpPort } = srv.address()

const cdpPort = 9860 + Math.floor(Math.random() * 80)
const chrome = spawn(CHROME, [
  '--headless=new',
  `--remote-debugging-port=${cdpPort}`,
  `--user-data-dir=${join(TMP, 'prof')}`,
  '--hide-scrollbars',
  '--window-size=1080,1920',
  'about:blank',
], { stdio: 'ignore' })

const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
let targets
for (let i = 0; i < 60 && !targets; i++) {
  await sleep(150)
  targets = await fetch(`http://127.0.0.1:${cdpPort}/json`).then((r) => r.json()).catch(() => null)
}
const ws = new WebSocket(targets.find((t) => t.type === 'page').webSocketDebuggerUrl)
await new Promise((r) => { ws.onopen = r })
let seq = 0
const pending = {}
ws.onmessage = (e) => {
  const m = JSON.parse(e.data)
  if (m.id && pending[m.id]) pending[m.id](m.result)
}
const send = (method, params = {}) => new Promise((r) => {
  pending[++seq] = r
  ws.send(JSON.stringify({ id: seq, method, params }))
})

const tStart = Date.now()
try {
  await send('Runtime.enable')
  await send('Page.enable')
  await send('Emulation.setDeviceMetricsOverride', { width: 1080, height: 1920, deviceScaleFactor: 1, mobile: false })
  await send('Page.navigate', { url: `http://127.0.0.1:${httpPort}/` })
  for (let i = 0; i < 100; i++) {
    const r = await send('Runtime.evaluate', { expression: 'Boolean(window.__ready)' })
    if (r?.result?.value) break
    await sleep(50)
  }
  await send('Runtime.evaluate', { expression: 'document.fonts.ready', awaitPromise: true })
  for (let i = 0; i < FRAMES; i++) {
    await send('Runtime.evaluate', { expression: `window.__seek(${i})` })
    await send('Runtime.evaluate', { expression: 'new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))', awaitPromise: true })
    const shot = await send('Page.captureScreenshot', { format: 'png' })
    writeFileSync(join(FRAMES_DIR, `${String(i).padStart(4, '0')}.png`), Buffer.from(shot.data, 'base64'))
  }
  console.log(`Rendered ${FRAMES} opening frames in ${((Date.now() - tStart) / 1000).toFixed(1)}s`)
} finally {
  ws.close()
  chrome.kill()
  srv.close()
}

/* 3. Encode intro MP4 and crossfade seamlessly onto dist/ds-control-rs-xhs-3d.mp4. */
const introWav = join(TMP, 'intro.wav')
writeIntroAudio(introWav)

const mainMp4 = join(ROOT, 'dist/ds-control-rs-xhs-3d.mp4')
const outMp4 = join(ROOT, 'dist/ds-control-rs-bili-vertical.mp4')
const fadeDur = 0.35
const fadeOffset = (FRAMES / FPS) - fadeDur // 3.15s

execFileSync('ffmpeg', [
  '-nostdin', '-v', 'error', '-y',
  '-framerate', String(FPS), '-i', join(FRAMES_DIR, '%04d.png'),
  '-i', introWav,
  '-i', mainMp4,
  '-filter_complex',
  `[0:v]scale=1080:1920:out_color_matrix=bt709:out_range=tv,format=yuv420p,fps=30,settb=AVTB,setpts=PTS-STARTPTS[v0];` +
  `[2:v]format=yuv420p,fps=30,settb=AVTB,setpts=PTS-STARTPTS[v1];` +
  `[v0][v1]xfade=transition=fade:duration=${fadeDur}:offset=${fadeOffset.toFixed(2)},format=yuv420p[vout];` +
  `[1:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo[a0];` +
  `[2:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo[a1];` +
  `[a0][a1]acrossfade=d=${fadeDur}:c1=tri:c2=tri[aout]`,
  '-map', '[vout]', '-map', '[aout]',
  '-c:v', 'libx264', '-preset', 'medium', '-crf', '16', '-maxrate', '12M', '-bufsize', '18M',
  '-profile:v', 'high', '-g', '60',
  '-colorspace', 'bt709', '-color_primaries', 'bt709', '-color_trc', 'bt709',
  '-c:a', 'aac', '-b:a', '192k', '-ar', '48000', '-ac', '2',
  '-movflags', '+faststart',
  outMp4,
], { stdio: 'inherit' })

console.log(`Built Bilibili vertical video: ${outMp4}`)
