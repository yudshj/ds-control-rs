// Builds docs/media/preview-overview-en.png on macOS (it needs the system font): the shipped ui/dist in English, fed a simulated
// controller state that matches preview-overview.png, inside the window frame of that same picture.
//   node scripts/render-promo/shot-en.mjs [out.png]
import { readdirSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { serve, withPage } from './chrome.mjs'

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '../..')
const OUT = process.argv[2] ?? join(ROOT, 'docs/media/preview-overview-en.png')
const CHROME = process.env.CHROME ?? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
const WIN = { x: 80, y: 53, w: 1440, h: 990 }, CSS_W = 1020, SCALE = WIN.w / CSS_W
const defaults = readdirSync(join(ROOT, 'ui/dist/assets')).find((f) => /^defaults-.*\.js$/.test(f))

/** Stands in for the Rust side, so the page runs exactly as it does inside the app window. */
const tauri = `(() => {
  const STATUS = { connected: true, transport: 'bluetooth', dual_link_bt_coils: false, battery: 95, charging: false, fast_link_7_5ms: true, desktop_enabled: true,
    active_profile_name: 'Global', front_app_bundle_id: null, passthrough_active: false, mic_open: false, mic_reason: 'none', hal_lease_active: false, voice_level: 0,
    lightbar_rgb: [0, 77, 255], left_x: 0, left_y: 0, right_x: 0, right_y: 0, l2: 0, r2: 0, pressed_buttons: [] }
  const bundle = () => import('/assets/${defaults}').then((m) => Object.values(m).map((v) => (v && v.global ? { profiles: v } : v && v.mic_policy ? { prefs: v } : {})).reduce((a, b) => ({ ...a, ...b })))
  const cbs = []
  const answers = {
    get_preferences: async () => ({ ...(await bundle()).prefs, language: 'en' }), get_profiles: async () => (await bundle()).profiles, get_live_status: () => STATUS,
    get_audio_driver_status: () => ({ helper_installed: true, helper_connected: true, hal_plugin_installed: true, legacy_driver_detected: false, legacy_details: [], current_default_input: '', dualsense_mic_available: true }),
    get_permissions: () => ({ accessibility: true, input_monitoring: true }),
    'plugin:event|listen': (a) => { if (a.event === 'ds://status') setInterval(() => cbs[a.handler]({ event: a.event, id: 1, payload: STATUS }), 100); return 1 },
  }
  try { localStorage.clear() } catch {}
  window.__TAURI_INTERNALS__ = { transformCallback: (f) => cbs.push(f) - 1, invoke: async (cmd, args) => answers[cmd]?.(args) ?? null }
})()`

const site = await serve({ '/': join(ROOT, 'ui/dist'), '/frame/': join(ROOT, 'docs/media') })
try {
  const content = await withPage({ chrome: CHROME, args: ['--headless=new'], width: CSS_W, height: 700, scale: SCALE }, async (p) => {
    await p.cdp('Page.addScriptToEvaluateOnNewDocument', { source: tauri })
    await p.open(`${site.base}/index.html`, `document.body.innerText.includes('95%') && document.body.innerText.includes('7.5 ms')`, 20000)
    await new Promise((r) => setTimeout(r, 1500)) // entrance transitions
    const text = await p.run('document.body.innerText')
    if (/[\u2e80-\u9fff\uff00-\uffef]/.test(text)) throw new Error('Chinese text in the English page')
    console.log(text.replace(/\n+/g, ' | '))
    return p.shot()
  })
  // Keep the captured frame: shadow, rounded rim and traffic lights. Replace everything inside with the page.
  const png = await withPage({ chrome: CHROME, args: ['--headless=new'], width: 800, height: 600 }, async (p) => {
    await p.open(`${site.base}/index.html`, 'document.readyState === "complete"')
    return Buffer.from(await p.run(`(async () => {
      const load = (src) => new Promise((ok, no) => { const i = new Image(); i.onload = () => ok(i); i.onerror = no; i.src = src })
      const frame = await load('/frame/preview-overview.png'), page = await load('data:image/png;base64,${content.toString('base64')}')
      const c = new OffscreenCanvas(1600, 1147), g = c.getContext('2d'), { x, y, w, h } = ${JSON.stringify(WIN)}
      g.drawImage(frame, 0, 0)
      const inside = new Path2D()
      inside.roundRect(x + 2, y + 2, w - 4, h - 4, 21)
      inside.roundRect(x + 8, y + 9, 94, 28, 6) // traffic lights stay (even-odd hole)
      g.clip(inside, 'evenodd')
      g.drawImage(page, x, y + 1) // the 700 px page is 988 px tall in the picture
      const b = new Uint8Array(await (await c.convertToBlob({ type: 'image/png' })).arrayBuffer())
      let s = ''; for (let i = 0; i < b.length; i += 32768) s += String.fromCharCode(...b.subarray(i, i + 32768))
      return btoa(s)
    })()`), 'base64')
  })
  writeFileSync(OUT, png)
  console.log(OUT, png.length)
} finally { site.close() }
