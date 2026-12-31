// Renders film.html to PNG frames with parallel headless Chromium processes.
//   node render.mjs <outDir> <en|zh>            every frame
//   node render.mjs <outDir> <en|zh> 0 6.5 …    stills at the given seconds
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { serve, withPage } from './chrome.mjs'

const [out, lang, ...at] = process.argv.slice(2)
const HERE = dirname(fileURLToPath(import.meta.url))
globalThis.TIMELINE = JSON.parse(readFileSync(join(HERE, 'audio/timeline.json'), 'utf8'))
globalThis.PROMO_LANG = lang
await import('./cues.js')
const { FPS, frames } = globalThis.CUES
const jobs = at.length ? at.map((s) => ({ frame: Math.round(+s * FPS), file: `${(+s).toFixed(2).padStart(5, '0')}-${lang}.png` }))
  : Array.from({ length: frames }, (_, i) => ({ frame: i, file: `${String(i).padStart(4, '0')}.png` }))
mkdirSync(out, { recursive: true })

/* GPU=<n> pins ANGLE/Vulkan to that NVIDIA card by hiding the others; without it SwiftShader renders on the CPU. */
const GPU = process.env.GPU
const hide = GPU ? ['0', '1', '2', '3', '4', '5', '6', '7'].filter((n) => n !== GPU && existsSync(`/dev/nvidia${n}`)).flatMap((n) => ['--dev-bind', '/dev/null', `/dev/nvidia${n}`]) : []
const browser = {
  chrome: process.env.CHROME ?? join(HERE, 'chrome-headless-shell-linux64/chrome-headless-shell'),
  args: ['--no-sandbox', '--use-gl=angle', '--font-render-hinting=none', ...(GPU ? ['--ignore-gpu-blocklist', '--use-angle=vulkan'] : ['--use-angle=swiftshader', '--enable-unsafe-swiftshader'])],
  wrap: (c, a) => (GPU ? ['bwrap', ['--die-with-parent', '--dev-bind', '/', '/', ...hide, c, ...a]] : [c, a]),
  width: 1280, height: 720, scale: 2, // ffmpeg scales down: finer edges on type and glass
}
const site = await serve({ '/': HERE })
const url = `${site.base}/film.html?${new URLSearchParams({ lang, samples: process.env.SAMPLES ?? 24, ...(process.env.THUMB && { thumb: 1 }) })}`
const total = jobs.length, start = Date.now()
try {
  await Promise.all(Array.from({ length: Math.min(+(process.env.WORKERS ?? 12), total) }, (_, n) => withPage(browser, async (p) => {
    await p.cdp('Page.addScriptToEvaluateOnNewDocument', { source: `globalThis.PROMO_LANG = ${JSON.stringify(lang)}` })
    await p.open(url, 'window.__ready ?? false')
    if (n === 0) console.log(await p.run('window.__gpu'))
    for (let job; (job = jobs.shift());) {
      await p.run(`__seek(${job.frame})`); await p.paint()
      writeFileSync(join(out, job.file), await p.shot())
    }
    if (n === 0 && p.log.length) console.log([...new Set(p.log)].join('\n'))
  })))
} finally { site.close() }
console.log(`${total} ${lang} frames -> ${out} in ${((Date.now() - start) / 1000).toFixed(1)}s`)
