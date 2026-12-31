// Renders film.html to PNG frames with parallel headless Chromium processes (DevTools over a pipe, no npm deps).
//   node render.mjs <outDir>               every frame
//   node render.mjs <outDir> at 0 6.6 …    stills at the given seconds
//   node render.mjs <outDir> cover         the 3:4 cover
import { spawn } from 'node:child_process'
import { createReadStream, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { dirname, extname, join, normalize } from 'node:path'
import { fileURLToPath } from 'node:url'

const [out, mode, ...rest] = process.argv.slice(2)
const HERE = dirname(fileURLToPath(import.meta.url))
const CHROME = process.env.CHROME ?? join(HERE, 'chrome-headless-shell-linux64/chrome-headless-shell')
globalThis.TIMELINE = JSON.parse(readFileSync(join(HERE, 'audio/timeline.json'), 'utf8'))
await import('./cues.js')
const { FPS, frames } = globalThis.CUES
const cover = mode === 'cover'
const jobs = cover ? [{ frame: 0, file: 'cover.png' }] : mode === 'at'
  ? rest.map((s) => ({ frame: Math.round(+s * FPS), file: `at-${(+s).toFixed(2).padStart(5, '0')}.png` }))
  : Array.from({ length: frames }, (_, i) => ({ frame: i, file: `${String(i).padStart(4, '0')}.png` }))
const WORKERS = Math.min(+(process.env.WORKERS ?? 14), jobs.length)
mkdirSync(out, { recursive: true })

const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.png': 'image/webp', '.woff2': 'font/woff2', '.ttf': 'font/ttf', '.glb': 'model/gltf-binary' }
const server = createServer((req, res) => {
  const file = join(HERE, normalize(decodeURIComponent(new URL(req.url, 'http://x').pathname)))
  if (!file.startsWith(HERE) || !existsSync(file)) { res.writeHead(404).end(); return }
  res.writeHead(200, { 'content-type': TYPES[extname(file)] ?? 'application/octet-stream' })
  createReadStream(file).pipe(res)
}).listen(0, '127.0.0.1')
await new Promise((r) => server.once('listening', r))
const URL_ = `http://127.0.0.1:${server.address().port}/film.html?${new URLSearchParams({ ...(cover ? { cover: 1 } : {}), scale: process.env.SCALE ?? 1, samples: process.env.SAMPLES ?? 32 })}`

/* GPU=<n> pins ANGLE/Vulkan to that NVIDIA card by hiding the others; without it SwiftShader renders on the CPU. */
const GPU = process.env.GPU
const hide = GPU ? ['0', '1', '2', '3', '4', '5', '6', '7'].filter((n) => n !== GPU && existsSync(`/dev/nvidia${n}`)).flatMap((n) => ['--dev-bind', '/dev/null', `/dev/nvidia${n}`]) : []
const gl = GPU ? ['--ignore-gpu-blocklist', '--use-gl=angle', '--use-angle=vulkan'] : ['--use-gl=angle', '--use-angle=swiftshader', '--enable-unsafe-swiftshader']

async function worker(n) {
  const profile = mkdtempSync(join(tmpdir(), 'xhs3d-chrome-'))
  const args = ['--no-sandbox', ...gl, '--hide-scrollbars', '--font-render-hinting=none', '--force-color-profile=srgb', '--remote-debugging-pipe', `--user-data-dir=${profile}`, 'about:blank']
  const [bin, argv] = GPU ? ['bwrap', ['--die-with-parent', '--dev-bind', '/', '/', ...hide, CHROME, ...args]] : [CHROME, args]
  const chrome = spawn(bin, argv, { stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe'] })
  const exited = new Promise((r) => chrome.once('exit', r))
  const waiting = new Map(), log = []
  let id = 0, buf = []
  chrome.stdio[4].on('data', (chunk) => {
    let from = 0, at
    while ((at = chunk.indexOf(0, from)) >= 0) {
      buf.push(chunk.subarray(from, at))
      const m = JSON.parse(Buffer.concat(buf).toString())
      buf = []
      from = at + 1
      if (m.method === 'Runtime.exceptionThrown') log.push(m.params.exceptionDetails.exception?.description ?? m.params.exceptionDetails.text)
      if (m.method === 'Runtime.consoleAPICalled' && /error|warn/.test(m.params.type)) log.push(m.params.args.map((a) => a.value ?? a.description).join(' ').slice(0, 1500))
      const w = waiting.get(m.id)
      if (w) { waiting.delete(m.id); m.error ? w.no(new Error(m.error.message)) : w.ok(m.result) }
    }
    buf.push(chunk.subarray(from))
  })
  exited.then(() => waiting.forEach((w) => w.no(new Error('Chromium exited early'))))
  const send = (method, params = {}, sessionId) => new Promise((ok, no) => {
    waiting.set(++id, { ok, no })
    chrome.stdio[3].write(JSON.stringify({ id, method, params, sessionId }) + '\0')
  })
  try {
    const { targetId } = await send('Target.createTarget', { url: 'about:blank' })
    const { sessionId } = await send('Target.attachToTarget', { targetId, flatten: true })
    const page = (m, p) => send(m, p, sessionId)
    const run = async (expression) => {
      const r = await page('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true })
      if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text)
      return r.result.value
    }
    await page('Runtime.enable')
    await page('Emulation.setDeviceMetricsOverride', { width: 1080, height: cover ? 1440 : 1920, deviceScaleFactor: 1, mobile: false })
    await page('Page.navigate', { url: URL_ })
    for (const end = Date.now() + 240000; !(await run('window.__ready ?? false').catch(() => false));) {
      if (Date.now() > end || log.some((l) => /Error/.test(l))) throw new Error(`film.html did not become ready\n${log.join('\n')}`)
      await new Promise((r) => setTimeout(r, 100))
    }
    if (n === 0) console.log(await run('window.__gpu'), JSON.stringify(await run('window.__fit')))
    for (let job; (job = jobs.shift());) {
      await run(`(__seek(${job.frame}), new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => r(1)))))`)
      const { data } = await page('Page.captureScreenshot', { format: 'png', optimizeForSpeed: true })
      writeFileSync(join(out, job.file), Buffer.from(data, 'base64'))
    }
    if (n === 0 && log.length) console.log([...new Set(log)].join('\n'))
  } finally {
    // Ask Chromium to quit: killing the bwrap parent would leave helpers writing to the profile for a moment.
    send('Browser.close').catch(() => {})
    const hard = setTimeout(() => chrome.kill('SIGKILL'), 8000)
    await exited
    clearTimeout(hard)
    rmSync(profile, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 })
  }
}

const total = jobs.length, start = Date.now()
try { await Promise.all(Array.from({ length: WORKERS }, (_, n) => worker(n))) } finally { server.close(); server.closeAllConnections() }
console.log(`${total} frames -> ${out} in ${((Date.now() - start) / 1000).toFixed(1)}s`)
