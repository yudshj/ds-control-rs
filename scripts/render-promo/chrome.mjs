// Minimal headless Chromium driver (DevTools over a pipe, no npm deps) plus a static file server.
import { spawn } from 'node:child_process'
import { createReadStream, existsSync, mkdtempSync, rmSync } from 'node:fs'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { extname, join, normalize } from 'node:path'

const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.png': 'image/png', '.woff2': 'font/woff2', '.ttf': 'font/ttf', '.glb': 'model/gltf-binary' }
/** Serves `mounts` ({ '/prefix/': dir }, longest prefix first) on a random local port. */
export async function serve(mounts) {
  const server = createServer((req, res) => {
    const path = normalize(decodeURIComponent(new URL(req.url, 'http://x').pathname))
    const prefix = Object.keys(mounts).sort((a, b) => b.length - a.length).find((p) => path.startsWith(p))
    const file = prefix && join(mounts[prefix], path.slice(prefix.length))
    if (!file || !existsSync(file)) { res.writeHead(404).end(); return }
    res.writeHead(200, { 'content-type': TYPES[extname(file)] ?? 'application/octet-stream' })
    createReadStream(file).pipe(res)
  }).listen(0, '127.0.0.1')
  await new Promise((r) => server.once('listening', r))
  return { base: `http://127.0.0.1:${server.address().port}`, close() { server.close(); server.closeAllConnections() } }
}

/** Runs `use(page)` in a fresh browser. `wrap` lets the caller launch it through another program. */
export async function withPage({ chrome, args = [], wrap = (c, a) => [c, a], width, height, scale = 1 }, use) {
  const profile = mkdtempSync(join(tmpdir(), 'promo-chrome-'))
  const [bin, argv] = wrap(chrome, [...args, '--hide-scrollbars', '--force-color-profile=srgb', '--no-first-run', '--remote-debugging-pipe', `--user-data-dir=${profile}`, 'about:blank'])
  const child = spawn(bin, argv, { stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe'] })
  const exited = new Promise((r) => child.once('exit', r))
  const waiting = new Map(), log = []
  let id = 0, buf = []
  child.stdio[4].on('data', (chunk) => {
    let from = 0, at
    while ((at = chunk.indexOf(0, from)) >= 0) {
      buf.push(chunk.subarray(from, at))
      const m = JSON.parse(Buffer.concat(buf).toString())
      buf = []; from = at + 1
      if (m.method === 'Runtime.exceptionThrown') log.push(`Error: ${m.params.exceptionDetails.exception?.description ?? m.params.exceptionDetails.text}`)
      if (m.method === 'Runtime.consoleAPICalled' && /error|warn/.test(m.params.type)) log.push(m.params.args.map((a) => a.value ?? a.description).join(' ').slice(0, 1500))
      const w = waiting.get(m.id)
      if (w) { waiting.delete(m.id); m.error ? w.no(new Error(m.error.message)) : w.ok(m.result) }
    }
    buf.push(chunk.subarray(from))
  })
  child.stdio[3].on('error', () => {})
  exited.then(() => waiting.forEach((w) => w.no(new Error('Chromium exited early'))))
  const send = (method, params = {}, sessionId) => new Promise((ok, no) => {
    waiting.set(++id, { ok, no })
    child.stdio[3].write(JSON.stringify({ id, method, params, sessionId }) + '\0')
  })
  try {
    const { targetId } = await send('Target.createTarget', { url: 'about:blank' })
    const { sessionId } = await send('Target.attachToTarget', { targetId, flatten: true })
    const cdp = (m, p) => send(m, p, sessionId)
    const run = async (expression) => {
      const r = await cdp('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true })
      if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text)
      return r.result.value
    }
    await cdp('Runtime.enable'); await cdp('Page.enable')
    await cdp('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: scale, mobile: false })
    return await use({
      cdp, run, log,
      /** Navigate, then poll `ready` until it is truthy. */
      async open(url, ready, ms = 240000) {
        await cdp('Page.navigate', { url })
        for (const end = Date.now() + ms; !(await run(ready).catch(() => false));) {
          if (Date.now() > end || log.some((l) => l.startsWith('Error'))) throw new Error(`${url} did not become ready\n${log.join('\n')}`)
          await new Promise((r) => setTimeout(r, 60))
        }
      },
      paint: () => run('new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => r(1))))'),
      shot: async () => Buffer.from((await cdp('Page.captureScreenshot', { format: 'png', optimizeForSpeed: true })).data, 'base64'),
    })
  } finally {
    send('Browser.close').catch(() => {})
    const hard = setTimeout(() => child.kill('SIGKILL'), 8000)
    await exited
    clearTimeout(hard)
    // Helpers may write to the profile for a moment after the browser exits.
    for (let i = 0; i < 30; i++) try { rmSync(profile, { recursive: true, force: true }); break } catch { await new Promise((r) => setTimeout(r, 200)) }
  }
}
