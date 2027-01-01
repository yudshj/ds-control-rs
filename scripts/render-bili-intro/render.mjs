// Renders 69 transparent RGBA frames (2.30s @ 30fps, 920x180) of the Phosphor Silk
// "voice -> DualSense -> 实现 RSI，务必完成 -> Mac mini" animation strip, and overlays it
// below the Act 1 "Mac 语音外设" 3D controller scene (t = 2.90s..5.20s) into dist/ds-control-rs-bili-vertical.mp4.
import { spawn, execFileSync } from 'node:child_process'
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const HERE = dirname(fileURLToPath(import.meta.url))
const ROOT = resolve(HERE, '../..')
const TMP = '/tmp/bili-overlay-build'
const FRAMES_DIR = join(TMP, 'frames')
const FPS = 30
const FRAMES = 69 // 2.30 s (t = 2.90s .. 5.20s)
const START_SEC = 2.90
const OVERLAY_Y = 1515 // directly beneath the Act 1 subtitle (y=1422..1467) & 3D controller (y=621..1307)
const CHROME = '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'

rmSync(TMP, { recursive: true, force: true })
mkdirSync(FRAMES_DIR, { recursive: true })

/* 1. Render 69 transparent RGBA PNG frames via headless Chrome CDP. */
const html = readFileSync(join(HERE, 'intro.html'))
const srv = createServer((req, res) => {
  res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' })
  res.end(html)
})
await new Promise((r) => srv.listen(0, '127.0.0.1', r))
const { port: httpPort } = srv.address()

const cdpPort = 9870 + Math.floor(Math.random() * 80)
const chrome = spawn(CHROME, [
  '--headless=new',
  `--remote-debugging-port=${cdpPort}`,
  `--user-data-dir=${join(TMP, 'prof')}`,
  '--hide-scrollbars',
  '--window-size=920,180',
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
  await send('Emulation.setDeviceMetricsOverride', { width: 920, height: 180, deviceScaleFactor: 1, mobile: false })
  await send('Emulation.setDefaultBackgroundColorOverride', { color: { r: 0, g: 0, b: 0, a: 0 } })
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
    const shot = await send('Page.captureScreenshot', { format: 'png', omitBackground: true })
    writeFileSync(join(FRAMES_DIR, `${String(i).padStart(4, '0')}.png`), Buffer.from(shot.data, 'base64'))
  }
  console.log(`Rendered ${FRAMES} transparent overlay frames in ${((Date.now() - tStart) / 1000).toFixed(1)}s`)
} finally {
  ws.close()
  chrome.kill()
  srv.close()
}

/* 2. Composite the transparent strip onto Act 1 of dist/ds-control-rs-xhs-3d.mp4 (audio copied lossless). */
const mainMp4 = join(ROOT, 'dist/ds-control-rs-xhs-3d.mp4')
const outMp4 = join(ROOT, 'dist/ds-control-rs-bili-vertical.mp4')
const endSec = (START_SEC + FRAMES / FPS).toFixed(2)

execFileSync('ffmpeg', [
  '-nostdin', '-v', 'error', '-y',
  '-i', mainMp4,
  '-framerate', String(FPS), '-i', join(FRAMES_DIR, '%04d.png'),
  '-filter_complex',
  `[1:v]format=rgba,setpts=PTS-STARTPTS+${START_SEC.toFixed(2)}/TB[ov];` +
  `[0:v][ov]overlay=x=(W-w)/2:y=${OVERLAY_Y}:eof_action=pass:enable='between(t,${START_SEC.toFixed(2)},${endSec})'[vout]`,
  '-map', '[vout]', '-map', '0:a:0',
  '-c:v', 'libx264', '-preset', 'medium', '-crf', '16', '-maxrate', '12M', '-bufsize', '18M',
  '-profile:v', 'high', '-g', '60', '-pix_fmt', 'yuv420p',
  '-colorspace', 'bt709', '-color_primaries', 'bt709', '-color_trc', 'bt709',
  '-c:a', 'copy',
  '-movflags', '+faststart',
  outMp4,
], { stdio: 'inherit' })

console.log(`Built Bilibili vertical video with Act 1 overlay: ${outMp4}`)
