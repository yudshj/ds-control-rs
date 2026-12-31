// Titles, glass cards, the real L1 HUD component and captions above the 3D stage. Everything is a pure function of the frame number.
import { createStage, mix, ramp, smooth, outCubic } from './stage.js'
const C = globalThis.CUES, params = new URLSearchParams(location.search), zh = C.L === 'zh', t2 = (en, z) => (zh ? z : en)
document.documentElement.lang = zh ? 'zh-Hans' : 'en'
const film = document.getElementById('film')
const el = (html, parent = film) => { const t = document.createElement('template'); t.innerHTML = html.trim(); const n = t.content.firstElementChild; parent.append(n); return n }
const canvas = el('<canvas id="gl"></canvas>')
const anim = []
/** Visible from `from` to `to`: in over 0.16 s (rise + scale), out over 0.12 s. Opacity stays on the glass itself, or its blur would stop. */
const card = (html, from, to, tick, { inDur = .16, rise = 12 } = {}) => {
  const n = el(html), shown = n.style.display
  anim.push((t) => {
    const on = t >= from - 1e-6 && t < to - 1e-6, a = outCubic(ramp(t, from - 1 / C.FPS, from + inDur))
    n.style.display = on ? shown : 'none'
    if (!on) return
    n.style.opacity = a * (1 - ramp(t, to - .12, to)); n.style.transform = a < 1 ? `translateY(${rise * (1 - a)}px) scale(${mix(.97, 1, a)})` : ''
    tick?.(t, n)
  })
  return n
}
let stage
const END = C.total + 1

/* captions: a clean cut per clause over a soft gradient; none under the HUD */
const shade = el('<div id="shade"></div>')

/* 1 */
const T1 = el(`<div class="title" style="top:64px">${t2('Your DualSense', '你的 PS5 手柄')}</div>`)
const T2 = el(`<div class="title" style="top:232px;font-size:${t2(66, 76)}px">${t2('Your DualSense,<br>on your Mac', 'PS5 手柄<br>Mac 外设')}</div>`)
anim.push((t) => {
  const out = smooth(t, 1.75, 1.95), a = outCubic(ramp(t, 1.9, 2.2))
  T1.style.opacity = 1 - out; T1.style.transform = `translateY(${-16 * out}px)`
  T2.style.opacity = a * (1 - smooth(t, 3.23, 3.45)); T2.style.transform = `translateY(${20 * (1 - a)}px)`
})

/* 2: Fn card and L2 travel */
card(`<div class="glass" style="left:72px;top:96px;width:340px;height:150px">
  <div id="fn" class="abs" style="left:24px;top:27px;width:96px;height:96px;border-radius:20px"><span class="abs" style="left:14px;bottom:9px;font-size:36px;font-weight:650;line-height:1">Fn</span><i class="abs" style="right:13px;top:13px;width:9px;height:9px;border-radius:50%"></i></div>
  <div class="abs" style="left:142px;top:39px;font-size:28px;font-weight:750;line-height:36px">${t2('Hold L2', '按住 L2')}</div><div id="mic" class="abs" style="left:142px;top:79px;font-size:22px;font-weight:550;line-height:30px"></div></div>`, C.S[2] + .1, C.l2Up + .1, (t, n) => {
  const on = t >= C.micOn - 1e-6, f = n.querySelector('#fn'), mic = n.querySelector('#mic')
  f.style.transform = on ? 'translateY(6px)' : ''
  f.style.background = on ? 'linear-gradient(160deg, #7ccaff, #2a86ff)' : 'linear-gradient(160deg, rgb(255 255 255 / .2), rgb(255 255 255 / .08))'
  f.style.boxShadow = on ? '0 0 34px rgb(60 160 255 / .7)' : '0 6px 0 rgb(0 0 0 / .4), inset 0 0 0 1px rgb(255 255 255 / .16)'
  f.style.color = on ? '#04101f' : '#fff'; f.querySelector('i').style.background = on ? '#fff' : 'rgb(255 255 255 / .28)'
  mic.textContent = on ? t2('Mic on', '麦克风已打开') : t2('Mic off', '麦克风已关闭'); mic.style.color = on ? '#8fdcff' : '#aebbd0'
})
card('<div class="track" style="left:72px;top:264px;width:340px"><i id="fill" style="left:0;background:var(--ice)"></i><i style="left:117px;width:3px;top:-6px;height:20px;background:#fff"></i></div>', C.S[2] + .1, C.l2Up + .1, (t, n) => {
  n.querySelector('#fill').style.width = `${stage.state.l2 * 100}%`; n.querySelector('#fill').style.boxShadow = t >= C.micOn - 1e-6 ? '0 0 14px rgb(98 184 255 / .9)' : ''
})

/* 3A: the HUD markup and stylesheet come straight from the app build */
const hudBox = el('<div id="hudbox"></div>')
await (async () => {
  const lang = zh ? 'zh-Hans' : 'en', frame = el(`<iframe src="/ui/overlay.html?lang=${lang}" style="left:0;top:0;width:700px;height:268px;visibility:hidden"></iframe>`)
  let hud
  for (const end = performance.now() + 20000; !(hud = frame.contentDocument?.querySelector('.hud[data-visible] .hud-wings')?.closest('.hud'));) {
    if (performance.now() > end) throw new Error('L1 HUD did not render')
    await new Promise((r) => setTimeout(r, 50))
  }
  const css = [...frame.contentDocument.styleSheets].filter((s) => s.href).flatMap((s) => [...s.cssRules].map((r) => r.cssText)).join('\n')
  el(`<style>${css}</style>`, document.head)
  hudBox.append(document.importNode(hud, true))
  frame.remove()
})()
{
  const hud = hudBox.firstElementChild, body = hud.querySelector('.hud-body'), cross = hud.querySelector('[data-side="right"] [data-place="down"]')
  const labels = t2(['Select All', 'Cut', 'Paste', 'Copy', 'Redo', 'Back', 'Forward', 'Undo', 'App Switcher'], ['全选', '剪切', '粘贴', '复制', '重做', '后退', '前进', '撤销', '切换应用'])
  for (const l of labels) if (!hud.textContent.includes(l)) throw new Error(`HUD is missing "${l}": ${hud.textContent}`)
  if (!cross.textContent.startsWith(labels[3])) throw new Error('Cross is not Copy')
  anim.push((t) => {
    const out = C.r1[0] + .1, on = t >= C.hud - 1e-6 && t < out - 1e-6, a = outCubic(ramp(t, C.hud - 1 / C.FPS, C.hud + .14))
    hudBox.style.display = on ? '' : 'none'
    if (!on) return
    hud.style.opacity = a * (1 - ramp(t, C.r1[0] - 1e-6, out)); hudBox.style.transform = `translateY(${12 * (1 - a)}px) scale(1.5)`; body.style.transform = `scale(${mix(.97, 1, a)})`
    cross.toggleAttribute('data-active', t >= C.copy - 1e-6 && t < C.copy + .55)
  })
}

/* 3B: app switcher with drawn icons, no names and no real logos */
const APPS = [['#2F7BFF', '<circle cx="18" cy="18" r="11"/><path d="M7 18h22M18 7c5 6 5 16 0 22M18 7c-5 6-5 16 0 22"/>'], ['#323C4E', '<path d="m13 11-7 7 7 7M23 11l7 7-7 7"/>'], ['#23B38A', '<path d="M8 9h20v15H17l-6 5v-5H8Z"/>'], ['#E9A23B', '<path d="M10 6h16v24H10zM14 13h8M14 18h8M14 23h5"/>'], ['#5B8DB8', '<path d="M14 26V9l13-3v17"/><circle cx="11" cy="26" r="3"/><circle cx="24" cy="23" r="3"/>']]
card(`<div class="glass" style="left:340px;top:440px;width:600px;height:150px;border-radius:28px"><i id="pick" class="abs" style="left:23px;top:20px;width:110px;height:110px;border-radius:26px;border:3px solid var(--ice);background:rgb(98 184 255/.18);box-shadow:0 0 30px rgb(98 184 255/.35)"></i>
  ${APPS.map(([bg, p], i) => `<div class="abs app" style="left:${36 + i * 111}px;top:33px;width:84px;height:84px;border-radius:20px;display:grid;place-items:center;background:linear-gradient(160deg,color-mix(in srgb,${bg} 80%,white),${bg})"><svg width="50" height="50" viewBox="0 0 36 36" fill="none" stroke="#fff" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round">${p}</svg></div>`).join('')}</div>`, C.r1[0] + .1, C.l1Up + .24, (t, n) => {
  const at = C.r1.reduce((a, x) => a + outCubic(ramp(t, x - 1 / C.FPS, x + .08)), 0)
  n.querySelector('#pick').style.transform = `translateX(${at * 111}px)`
  n.querySelectorAll('.app').forEach((a, i) => { a.style.transform = i === 2 ? `scale(${1 + .1 * smooth(t, C.l1Up, C.l1Up + .1)})` : '' })
}, { rise: 0, inDur: .07 })

/* 3C: R2 through the wall */
card(`<div class="glass" style="left:876px;top:190px;width:340px;height:120px;display:flex;align-items:center;gap:20px;padding:0 30px;font-size:40px;font-weight:750"><svg width="46" height="46" viewBox="0 0 36 36" fill="none" stroke="var(--ice)" stroke-width="3.4" stroke-linecap="round" stroke-linejoin="round"><path d="M29 8v8a5 5 0 0 1-5 5H8M15 13l-8 8 8 8"/></svg>${t2('Sent', '已发送')}</div>`, C.punch, C.sentOut, null, { inDur: .1 })
card(`<div class="track" style="left:876px;top:326px;width:340px;height:12px"><i id="wall" style="left:${340 * .33}px;width:${340 * .34}px;background:#fff;border-radius:3px"></i><i id="r2" style="left:0;background:var(--ice)"></i><i style="left:304px;width:3px;top:-6px;height:24px;background:#fff"></i>
  ${'<b class="abs" style="left:166px;top:0;width:11px;height:11px;border-radius:2px;background:#dff3ff;box-shadow:0 0 12px #7cc8ff"></b>'.repeat(6)}</div>`, 11.6, C.sentOut, (t, n) => {
  const w = n.querySelector('#wall'), f = n.querySelector('#r2'), hit = t >= C.punch - 1e-6, k = ramp(t, C.punch, C.punch + .4), hot = t >= C.wall
  f.style.width = `${stage.state.r2 * 100}%`; w.style.display = hit ? 'none' : ''
  w.style.background = hot ? '#bfe5ff' : 'rgb(255 255 255 / .7)'; w.style.boxShadow = hot ? `0 0 ${18 + 8 * Math.sin(t * 40)}px rgb(120 200 255 / .95)` : ''
  n.querySelectorAll('b').forEach((b, i) => { b.style.opacity = hit ? 1 - k : 0; b.style.transform = `translate(${(i - 2.5) * (14 + 26 * outCubic(k))}px, ${(i % 2 ? 1 : -1) * 34 * outCubic(k) + 40 * k * k}px) rotate(${i * 40 + 240 * k}deg) scale(${1.2 - .7 * k})` })
})

/* 4 */
;[['Rust', t2('Native core', '原生内核'), 48, 150], [t2('7.5 ms', '7.5 毫秒'), t2('Bluetooth link', '蓝牙链路'), 48, 274], [t2('~2–3%', '约 2–3%'), t2('CPU', '处理器占用'), 980, 150], [t2('~70 MB', '约 70 MB'), t2('RAM', '内存占用'), 980, 274]].forEach(([main, sub, x, y], i) =>
  card(`<div class="glass" style="left:${x}px;top:${y}px;width:252px;height:104px;padding:14px 24px"><div style="font-size:34px;font-weight:750;line-height:42px;letter-spacing:-.01em">${main}</div><div style="font-size:20px;font-weight:550;line-height:30px;color:#bccbe2">${sub}</div></div>`, C.specs[i], C.specsOut))
const late = { inDur: .3 }
card('<div style="left:72px;top:84px;font-size:56px;font-weight:800;line-height:1.2;letter-spacing:-.022em;white-space:nowrap;text-shadow:0 2px 26px rgb(0 0 0/.7)">DS Control RS</div>', C.shrink + .25, END, null, late)
card(`<div id="tag" style="left:72px;top:160px;font-size:26px;font-weight:550;line-height:36px;white-space:nowrap;color:#d4e2f5;text-shadow:0 2px 16px rgb(0 0 0/.8)">${t2('Open-source controller app for Mac', '开源的 Mac 手柄工具')}</div>`, C.shrink + .32, END, null, late)
card(`<div style="left:0;top:694px;width:1280px;text-align:center;font-size:14px;line-height:18px;color:rgb(255 255 255/.6)">${t2('3D model: AHarmlessPotato · CC BY 4.0 · Modified', '3D 模型：AHarmlessPotato · CC BY 4.0 · 有修改')}</div>`, C.shrink, END, null, { rise: 0 })

const sub = el('<div id="sub"></div>')
anim.push((t) => {
  const x = C.subs.find((x) => t >= x.from - 1e-6 && t < x.to - 1e-6)
  sub.textContent = x?.text ?? ''
  sub.style.top = t >= C.shrink ? '640px' : ''
  shade.style.opacity = smooth(t, 0, .1) * (1 - smooth(t, C.S[3], C.S[3] + .2) * (1 - smooth(t, 10.95, 11.2)))
})

/* ?thumb: a still for YouTube with one large title and no caption */
if (params.has('thumb')) {
  T2.innerHTML = 'Use a PS5<br>controller<br>on your Mac'; T2.style.top = '196px'; T2.style.fontSize = '88px'
  sub.style.display = shade.style.display = 'none'
}

/* ---------------------------------------------------------------- language guard: a wrong word stops the render */
{
  const allowed = /DS Control RS|AHarmlessPotato|CC BY 4\.0|PS5|Rust|Mac|Fn|PS|MB|3D|[LR][12]|M[45]/g
  const nodes = document.createTreeWalker(film, NodeFilter.SHOW_TEXT), texts = C.subs.map((s) => s.text).concat(t2(['Mic on', 'Mic off'], ['麦克风已打开', '麦克风已关闭']))
  while (nodes.nextNode()) texts.push(nodes.currentNode.data)
  for (const s of texts) {
    if (!zh && /[\u2e80-\u9fff\uf900-\ufaff\uff00-\uffef]/.test(s)) throw new Error(`Chinese in the English film: ${s}`)
    // Command letters such as the C in the copy shortcut follow a modifier symbol.
    if (zh && /[A-Za-z]/.test(s.replace(allowed, '').replace(/[⌘⇧⌥⌃]+[A-Z]\b/g, ''))) throw new Error(`English in the Chinese film: ${s}`)
  }
}

stage = await createStage({ canvas, W: 1280, H: 720, scale: +(params.get('scale') ?? 2), samples: +(params.get('samples') ?? 24), screenshot: `./${t2('preview-overview-en.png', 'preview-overview.png')}` })
for (const [f, s] of [['800 76px Inter', 'M'], ['500 20px Inter', 'M'], ...(zh ? [['800 76px "Noto Sans SC"', '手柄'], ['600 30px "Noto Sans SC"', '灯条']] : [])]) if (!(await document.fonts.load(f, s)).length) throw new Error(`font missing: ${f}`)
await document.fonts.ready
for (const [n, max] of [[T2, 590]]) if (n.offsetLeft + n.offsetWidth > max) throw new Error(`title reaches ${n.offsetLeft + n.offsetWidth}px and touches the pad`)
{ const tag = document.getElementById('tag'); tag.style.display = ''; if (tag.offsetWidth > 440) tag.style.fontSize = '24px' }
window.__seek = (frame) => { stage.render(frame); const t = frame / C.FPS; for (const f of anim) f(t) }
window.__seek(0)
window.__gpu = (() => { const g = stage.renderer.getContext(), e = g.getExtension('WEBGL_debug_renderer_info'); return g.getParameter(e.UNMASKED_RENDERER_WEBGL) })()
window.__ready = true
