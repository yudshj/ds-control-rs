// Renders 16:9 (1920x1080) and 4:3 (1440x1080) Bilibili 3D covers on XRB (NVIDIA A40 Vulkan)
// reusing /tmp/ds-control-xhs-3d's Three.js + headless Chromium + font cache.
import { existsSync, mkdirSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { readFileSync } from 'node:fs'
import { extname, join } from 'node:path'
import { spawn } from 'node:child_process'

const DIR = process.cwd()
const OUT = join(DIR, 'bili-covers')
mkdirSync(OUT, { recursive: true })

const MIME = {
  '.html': 'text/html; charset=utf-8', '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8', '.css': 'text/css; charset=utf-8',
  '.glb': 'model/gltf-binary', '.png': 'image/png', '.woff2': 'font/woff2', '.ttf': 'font/ttf',
}

const srv = createServer((req, res) => {
  const urlPath = decodeURIComponent((req.url || '/').split('?')[0])
  const p = join(DIR, urlPath === '/' ? 'bili-cover.html' : urlPath)
  if (!existsSync(p)) { res.writeHead(404); res.end('not found'); return }
  res.writeHead(200, { 'Content-Type': MIME[extname(p)] || 'application/octet-stream' })
  res.end(readFileSync(p))
})
await new Promise((r) => srv.listen(0, '127.0.0.1', r))
const { port } = srv.address()

const GPU = process.env.GPU ?? '1'
const hide = ['0', '1', '2', '3', '4', '5', '6', '7']
  .filter((n) => n !== GPU && existsSync(`/dev/nvidia${n}`))
  .flatMap((n) => ['--dev-bind', '/dev/null', `/dev/nvidia${n}`])
const CHROME = join(DIR, 'chrome-headless-shell-linux64/chrome-headless-shell')

async function renderOne(aspect, width, height, outFile) {
  const cdpPort = 9400 + Math.floor(Math.random() * 300)
  const args = [
    '--no-sandbox', '--use-gl=angle', '--font-render-hinting=none',
    '--ignore-gpu-blocklist', '--use-angle=vulkan',
    `--remote-debugging-port=${cdpPort}`,
    `--window-size=${width},${height}`,
    'about:blank',
  ]
  const child = spawn('bwrap', ['--die-with-parent', '--dev-bind', '/', '/', ...hide, CHROME, ...args], { stdio: 'ignore' })
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
  let targets
  for (let i = 0; i < 60 && !targets; i++) {
    await sleep(150)
    targets = await fetch(`http://127.0.0.1:${cdpPort}/json`).then((r) => r.json()).catch(() => null)
  }
  const ws = new WebSocket(targets.find((t) => t.type === 'page').webSocketDebuggerUrl)
  await new Promise((r) => { ws.onopen = r })
  let id = 0
  const pending = {}
  ws.onmessage = (e) => {
    const m = JSON.parse(e.data)
    if (m.id && pending[m.id]) pending[m.id](m.result)
  }
  const send = (method, params = {}) => new Promise((r) => {
    pending[++id] = r
    ws.send(JSON.stringify({ id, method, params }))
  })
  try {
    await send('Runtime.enable')
    await send('Page.enable')
    await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false })
    await send('Page.navigate', { url: `http://127.0.0.1:${port}/bili-cover.html?aspect=${aspect}&samples=48` })
    for (let i = 0; i < 200; i++) {
      const r = await send('Runtime.evaluate', { expression: 'Boolean(window.__ready)' })
      if (r?.result?.value) break
      await sleep(100)
    }
    await send('Runtime.evaluate', { expression: 'new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))', awaitPromise: true })
    const shot = await send('Page.captureScreenshot', { format: 'png' })
    writeFileSync(join(OUT, outFile), Buffer.from(shot.data, 'base64'))
    console.log(`Rendered ${outFile} (${width}x${height})`)
  } finally {
    ws.close()
    child.kill()
  }
}

try {
  await renderOne('16x9', 1920, 1080, 'ds-control-rs-bili-cover-16x9.png')
  await renderOne('4x3', 1440, 1080, 'ds-control-rs-bili-cover-4x3.png')
} finally {
  srv.close()
}
