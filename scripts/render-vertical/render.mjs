// Renders vertical.html to PNG frames with parallel headless Chromium processes (DevTools over a pipe, no npm deps).
//   node render.mjs <outDir>               every frame
//   node render.mjs <outDir> at 0 6.6 …    stills at the given seconds
import { spawn } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const [out, mode, ...rest] = process.argv.slice(2)
const HERE = dirname(fileURLToPath(import.meta.url))
const CHROME = process.env.CHROME ?? join(HERE, 'chrome-headless-shell-linux64/chrome-headless-shell')
globalThis.TIMELINE = JSON.parse(readFileSync(join(HERE, 'audio/timeline.json'), 'utf8'))
await import('./cues.js')
const { FPS, frames } = globalThis.CUES
const jobs = mode === 'at'
  ? rest.map((s) => ({ frame: Math.round(+s * FPS), file: `at-${s}.png` }))
  : Array.from({ length: frames }, (_, i) => ({ frame: i, file: `${String(i).padStart(4, '0')}.png` }))
const WORKERS = Math.min(+(process.env.WORKERS ?? 48), jobs.length)
mkdirSync(out, { recursive: true })

async function worker() {
  const profile = mkdtempSync(join(tmpdir(), 'vertical-chrome-'))
  const chrome = spawn(CHROME, ['--no-sandbox', '--disable-gpu', '--hide-scrollbars', '--font-render-hinting=none', '--allow-file-access-from-files', '--force-color-profile=srgb', '--remote-debugging-pipe', `--user-data-dir=${profile}`, 'about:blank'], { stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe'] })
  const exited = new Promise((r) => chrome.once('exit', r))
  const waiting = new Map()
  let id = 0, buf = []
  chrome.stdio[4].on('data', (chunk) => {
    let from = 0, at
    while ((at = chunk.indexOf(0, from)) >= 0) {
      buf.push(chunk.subarray(from, at))
      const m = JSON.parse(Buffer.concat(buf).toString())
      buf = []
      from = at + 1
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
    const { targetId } = await send('Target.createTarget', { url: pathToFileURL(join(HERE, 'vertical.html')).href })
    const { sessionId } = await send('Target.attachToTarget', { targetId, flatten: true })
    const page = (m, p) => send(m, p, sessionId)
    const run = async (expression) => {
      const r = await page('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true })
      if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text)
      return r.result.value
    }
    // Render at 2x and let ffmpeg downscale: finer edges and smoother gradients.
    await page('Emulation.setDeviceMetricsOverride', { width: 1080, height: 1920, deviceScaleFactor: 2, mobile: false })
    // The initial navigation can replace the execution context mid-call, so ask until the page itself answers.
    for (const end = Date.now() + 60000; !(await run('window.__ready ?? false').catch(() => false));) {
      if (Date.now() > end) throw new Error('vertical.html did not become ready')
      await new Promise((r) => setTimeout(r, 50))
    }
    for (let job; (job = jobs.shift());) {
      await run(`(__seek(${job.frame}), new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => r(1)))))`)
      const { data } = await page('Page.captureScreenshot', { format: 'png', optimizeForSpeed: true })
      writeFileSync(join(out, job.file), Buffer.from(data, 'base64'))
    }
  } finally {
    chrome.kill('SIGKILL')
    await exited
    rmSync(profile, { recursive: true, force: true })
  }
}

const total = jobs.length, start = Date.now()
await Promise.all(Array.from({ length: WORKERS }, worker))
console.log(`${total} frames -> ${out} in ${((Date.now() - start) / 1000).toFixed(1)}s`)
