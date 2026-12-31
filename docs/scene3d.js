/* The 3D controller that travels down the page with the reader.
 *
 * site.js owns every input (pointer, keyboard, cards, Gamepad API) and writes it into `rig`;
 * this module only reads `rig`, so the drawing, the pill, the sound and the model agree.
 * WebGPU first, WebGL 2 when the browser has no WebGPU. If anything here throws, site.js
 * keeps the 2D drawing. */
import * as THREE from 'three/webgpu'
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js'
import { RoomEnvironment } from 'three/addons/environments/RoomEnvironment.js'

const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v))
const mix = (a, b, k) => a + (b - a) * k

/* Node -> the control it belongs to in site.js. Parts without an entry only block the ray. */
const CONTROL = {
  Trigger_L2: 'l2', Trigger_R2: 'r2', Bumper_L1: 'l1', Bumper_R1: 'r1', Stick_Left: 'ls', Stick_Right: 'rs',
  Dpad_Up: 'dpad', Dpad_Right: 'dpad', Dpad_Down: 'dpad', Dpad_Left: 'dpad',
  Button_Triangle: 'triangle', Button_Circle: 'circle', Button_Cross: 'cross', Button_Square: 'square',
  Button_PS: 'ps', Button_Mute: 'mute', Button_Create: 'create', Button_Options: 'options', Touchpad: 'touchpad',
}
const PULL = -0.38 // trigger rotation.x at full travel
const TILT = 0.3 // stick rotation at full deflection

/* One entry per chapter of the page, in order. `t` is a time in Scroll_Master_Timeline, which holds
 * the choreographed pose; pitch / yaw / roll trim it for where the model stands on this page.
 * `size` is a share of the free lane, `act` the clip played once on arrival. */
const SHOTS = [
  { t: 0, pitch: 0.6 },
  { t: 2.6, size: 0.9, yaw: -0.5, pitch: 0.2 },
  { t: 5.2, size: 0.98, yaw: -0.12, roll: 0.05, act: 'Act1_Hold_L2_Talk' },
  { t: 6.8, size: 0.98, act: 'Act2_Chord_L1_R1_Switch', pitch: 0.12 },
  { t: 8.8, size: 0.93, yaw: 0.12, pitch: 0.12, act: 'Act3_R2_Wall_Breakthrough' },
  { t: 10.8, size: 0.92, yaw: 0.08, pitch: 0.16, act: 'Act4_RightStick_Ratchet_Scroll' },
  { t: 11.8, size: 0.92, yaw: -0.3, pitch: 0.3 },
  { t: 12.6, size: 0.8, yaw: -0.24, pitch: 0.5 },
  { t: 13.4, size: 0.9, yaw: -0.42, pitch: 0.24, act: 'Act6_Pointer_And_Buttons' },
  { t: 14, pitch: 0.36 },
]
const BOOM = 7
const LAST = SHOTS.length - 1

export async function start({ canvas, glow, rig, onLost }) {
  const renderer = new THREE.WebGPURenderer({ canvas, antialias: true, alpha: true, powerPreference: 'high-performance' })
  const gltfReady = new GLTFLoader().loadAsync(new URL('./media/dualsense.glb', import.meta.url).href)
  gltfReady.catch(() => { /* reported by the await below */ })
  await renderer.init()
  canvas.dataset.backend = renderer.backend.isWebGPUBackend ? 'webgpu' : 'webgl2'
  let dead = false
  renderer.onDeviceLost = () => { dead = true; onLost() }
  renderer.toneMapping = THREE.NeutralToneMapping // keeps the lightbar's hue instead of bleaching it
  renderer.toneMappingExposure = 1
  renderer.setClearColor(0x000000, 0)

  /* ---------------------------------------------------------------- light: a dim studio, one coloured rim */
  const scene = new THREE.Scene()
  const pmrem = new THREE.PMREMGenerator(renderer)
  const room = new RoomEnvironment()
  scene.environment = pmrem.fromScene(room, 0.04).texture
  scene.environmentIntensity = 0.38
  room.dispose?.()
  pmrem.dispose()
  const lamp = (color, power, x, y, z) => {
    const l = new THREE.DirectionalLight(color, power)
    l.position.set(x, y, z)
    scene.add(l)
    return l
  }
  lamp(0xfff6ec, 1.15, -4, 5.5, 2.6) // key: high and to the side, so the shell shows its curves
  lamp(0xdfe8ff, 0.22, 4, 0, 4) // fill
  const rims = [lamp(0xffffff, 3, -5, 1.5, -3), lamp(0xffffff, 3, 5, 1.5, -3)]

  const camera = new THREE.PerspectiveCamera(24, 1, 0.1, 60)
  camera.position.z = 10

  /* ---------------------------------------------------------------- model */
  const gltf = await gltfReady
  const root = new THREE.Group()
  root.add(gltf.scene)
  scene.add(root)
  const pose = gltf.scene.getObjectByName('DualSense_Pose')
  const haptic = gltf.scene.getObjectByName('DualSense_Haptic')
  const parts = {}
  let bar = null
  const seen = new Map()
  for (const node of haptic.children) {
    const part = { node, name: node.name, id: CONTROL[node.name], pos: node.position.clone(), quat: node.quaternion.clone(), press: 0, glow: 0, mats: [] }
    parts[node.name] = part
    node.traverse((m) => {
      if (!m.isMesh) return
      m.userData.part = part
      /* Controls get their own material copy (textures stay shared) so one key can glow alone. */
      const key = part.id ? `${part.name}/${m.material.name}` : m.material.name
      if (!seen.has(key)) {
        const mat = m.material.clone()
        mat.name = m.material.name
        seen.set(key, mat)
      }
      m.material = seen.get(key)
      if (m.material.name === 'Mat_Lightbar') bar = m.material
      else if (part.id) { m.material.emissive.set(0); part.mats.push(m.material) }
    })
  }
  const all = Object.values(parts)
  /* Small buttons and their outline (node space), for the forgiving hit test in rig.pick. Nothing is drawn. */
  const small = ['Button_PS', 'Button_Mute', 'Button_Create', 'Button_Options'].map((n) => {
    const part = parts[n]
    const box = new THREE.Box3()
    part.node.traverse((m) => { if (m.isMesh) { m.geometry.computeBoundingBox(); box.union(m.geometry.boundingBox) } })
    return { part, mid: box.getCenter(new THREE.Vector3()), half: box.getSize(new THREE.Vector3()).multiplyScalar(0.5) }
  })

  /* Clips are sampled, not played by a mixer: scroll position and live input decide the time. */
  const clips = {}
  for (const clip of gltf.animations) {
    const c = clips[clip.name] = { duration: clip.duration, tracks: {} }
    for (const tr of clip.tracks) c.tracks[tr.name] = tr.createInterpolant(new Float32Array(tr.getValueSize()))
  }
  const sample = (clip, path, time) => clips[clip]?.tracks[path]?.evaluate(clamp(time, 0, clips[clip].duration))

  /* ---------------------------------------------------------------- state */
  const ray = new THREE.Raycaster()
  const ndc = new THREE.Vector2()
  const q = new THREE.Quaternion()
  const q2 = new THREE.Quaternion()
  const e = new THREE.Euler()
  const v = new THREE.Vector3()
  const color = new THREE.Color(rig.light)
  const want = new THREE.Color()
  const CYAN = new THREE.Color('#22dcff')
  const live = { l2: 0, r2: 0, lx: 0, ly: 0, rx: 0, ry: 0, px: 0, py: 0 }
  let vw = 0
  let vh = 0
  let s = rig.journey.target()
  let sv = 0
  let boom = 0
  let chapter = -1
  let act = null
  let kicks = []
  let last = 0
  let still = 0
  let idle = 0

  function resize() {
    const w = canvas.clientWidth
    const h = canvas.clientHeight
    if (!w || !h || (w === vw && h === vh)) return
    vw = w
    vh = h
    renderer.setPixelRatio(clamp(devicePixelRatio || 1, 1.5, 2))
    renderer.setSize(w, h, false)
    camera.aspect = w / h
    camera.updateProjectionMatrix()
    still = 0
  }

  /** Where the model stands for chapter i: centre and width in CSS pixels, plus opacity. */
  function place(i, scrollY) {
    const { hero, end, boom: slot, lane } = rig.journey.spots()
    const pin = (r, k, o = 1) => ({ x: r.x + r.w / 2, y: r.y + r.h / 2 - scrollY, w: r.w * k, o })
    if (i === 0) return pin(hero, 0.98)
    if (i === LAST) return pin(end, 1)
    if (lane) return { x: lane.x + lane.w / 2, y: vh * 0.53, w: lane.w * SHOTS[i].size, o: 1 }
    /* No free lane on a narrow page: step back behind the text, except in the slot the open section keeps for it. */
    if (i === BOOM && slot) return pin(slot, 0.86)
    return { x: vw / 2, y: vh * 0.5, w: vw * 0.92, o: 0.13 }
  }

  const near = (i) => clamp(1 - Math.abs(s - i) * 1.6)
  /** Exponential follow: quick on the way down, softer on the way back. */
  let moved = 0
  const follow = (from, to, rate, dt) => {
    const d = (to - from) * (1 - Math.exp(-rate * dt))
    moved = Math.max(moved, Math.abs(d))
    return from + d
  }

  function frame(now) {
    if (dead) return
    requestAnimationFrame(frame)
    const dt = Math.min(0.05, (now - last) / 1000 || 0)
    last = now
    resize()
    moved = 0

    /* Critically damped spring on the chapter position, so scrolling never snaps the model. */
    const goal = rig.journey.target()
    const omega = 7.5
    const x = omega * dt
    const decay = 1 / (1 + x + 0.48 * x * x + 0.235 * x * x * x)
    const gap = s - goal
    const tmp = (sv + omega * gap) * dt
    sv = (sv - omega * tmp) * decay
    const s1 = goal + (gap + tmp) * decay
    moved = Math.max(moved, Math.abs(s1 - s))
    s = clamp(s1, 0, LAST)

    const i = Math.min(LAST - 1, Math.floor(s))
    const k = s - i
    const y0 = rig.journey.y()
    const A = place(i, y0)
    const B = place(i + 1, y0)
    const px = mix(A.x, B.x, k)
    const py = mix(A.y, B.y, k)
    const pw = mix(A.w, B.w, k)
    const opacity = mix(A.o, B.o, k)
    const S0 = SHOTS[i]
    const S1 = SHOTS[i + 1]
    const trim = (key) => mix(S0[key] ?? 0, S1[key] ?? 0, k)

    /* On arrival, act out the chapter once. */
    const at = Math.round(s)
    if (at !== chapter && Math.abs(s - at) < 0.12) {
      chapter = at
      act = SHOTS[at].act ? { clip: SHOTS[at].act, t: 0 } : null
    }
    if (act && (act.t += dt) > clips[act.clip].duration) act = null
    if (act) moved = 1

    /* ---- whole-body motion */
    const wpp = (2 * camera.position.z * Math.tan(THREE.MathUtils.degToRad(camera.fov / 2))) / vh
    root.position.set((px - vw / 2) * wpp, (vh / 2 - py) * wpp, 0)
    root.scale.setScalar((pw * wpp) / 2)
    const free = Math.max(near(0), near(LAST))
    live.px = follow(live.px, rig.pointer[0] * free, 5, dt)
    live.py = follow(live.py, rig.pointer[1] * free, 5, dt)
    const master = sample('Scroll_Master_Timeline', 'DualSense_Pose.quaternion', mix(S0.t, S1.t, k))
    pose.quaternion.fromArray(master).normalize()
    /* Seen from the front the camera would look past an off-centre model; turn it back to face the reader. */
    const face = Math.atan2(root.position.x, camera.position.z)
    e.set(trim('pitch') + live.py * 0.1, trim('yaw') + live.px * 0.16 - face, trim('roll'))
    pose.quaternion.premultiply(q.setFromEuler(e))

    haptic.position.set(0, 0, 0)
    haptic.quaternion.identity()
    if (free > 0) {
      idle += dt
      const time = idle % 4
      haptic.position.fromArray(sample('Hero_Intro_Idle', 'DualSense_Haptic.position', time)).multiplyScalar(free)
      haptic.quaternion.slerp(q.fromArray(sample('Hero_Intro_Idle', 'DualSense_Haptic.quaternion', time)).normalize(), free)
      moved = 1
    }
    const buzzAct = act && sample(act.clip, 'DualSense_Haptic.position', act.t)
    if (buzzAct) haptic.position.add(v.fromArray(buzzAct))
    /* The real pulse is 170 Hz for 9 ms, shorter than one frame: show its ring-down instead. */
    kicks = kicks.filter((p) => (p.t += dt) < 0.16)
    for (const p of kicks) {
      const a = p.amp * Math.exp(-p.t / 0.035)
      haptic.position.y += a * Math.cos(p.t * 190)
      haptic.position.z -= a * 0.8 * Math.cos(p.t * 190)
      moved = 1
    }
    const buzz = rig.buzz * near(4)
    if (buzz > 0) {
      haptic.position.x += (Math.random() - 0.5) * buzz * 0.007
      haptic.position.y += (Math.random() - 0.5) * buzz * 0.007
      moved = 1
    }

    /* ---- exploded view: forward to t = 2 s to open, back again to close */
    const open = rig.journey.open() ? 1 : near(BOOM)
    boom += clamp(open - boom, -dt / 1.5, dt / 1.5)
    if (Math.abs(open - boom) > 1e-4) moved = 1

    /* ---- live input. The hero's own state fades out as the reader leaves it; a real controller never does. */
    const own = rig.live ? 1 : near(0)
    const from = (name, axis, scale) => {
      const arr = act && sample(act.clip, `${name}.quaternion`, act.t)
      return arr ? (2 * Math.asin(clamp(arr[axis], -1, 1))) / scale : 0
    }
    const pulled = (id, name, card) => {
      const to = Math.max(rig.travel[id] * own, card, clamp(from(name, 0, PULL)))
      return follow(live[id], to, to > live[id] ? 30 : 16, dt)
    }
    live.l2 = pulled('l2', 'Trigger_L2', rig.card.l2)
    live.r2 = pulled('r2', 'Trigger_R2', rig.card.r2 * near(4))
    const [lx, ly] = rig.stick.ls
    const [rx, ry] = rig.stick.rs
    live.lx = follow(live.lx, lx * own + from('Stick_Left', 1, TILT), 22, dt)
    live.ly = follow(live.ly, ly * own + from('Stick_Left', 0, TILT), 22, dt)
    live.rx = follow(live.rx, rx * own + from('Stick_Right', 1, TILT), 22, dt)
    live.ry = follow(live.ry, ry * own + rig.card.ry + from('Stick_Right', 0, TILT), 22, dt)

    want.set(rig.light)
    if (rig.voice > 0) want.lerp(CYAN, rig.voice)
    const c = 1 - Math.exp(-9 * dt)
    moved = Math.max(moved, Math.abs(want.r - color.r) + Math.abs(want.g - color.g) + Math.abs(want.b - color.b))
    color.lerp(want, c)
    if (rig.voice > 0) moved = 1
    bar.emissive.copy(color)
    bar.emissiveIntensity = 1.5 + rig.voice * 1.6
    for (const r of rims) { r.color.copy(color); r.intensity = 3 + rig.voice * 4 }

    for (const p of all) {
      const { node, name, id } = p
      const hit = id && (id === 'dpad' ? rig.down.has('dpad') && rig.dirs.has(name.slice(5)) : rig.down.has(id)) || rig.taps.has(name)
      let depth = hit ? 1 : 0
      if (act) {
        const a = sample(act.clip, `${name}.position`, act.t)
        if (a) depth = Math.max(depth, clamp((p.pos.z - a[2]) / 0.01))
      }
      p.press = follow(p.press, depth, depth > p.press ? 42 : 15, dt)

      const bp = boom > 0 && sample('Act5_Exploded_Architecture', `${name}.position`, boom * 2)
      const bq = boom > 0 && sample('Act5_Exploded_Architecture', `${name}.quaternion`, boom * 2)
      if (bp) node.position.fromArray(bp); else node.position.copy(p.pos)
      if (bq) q.fromArray(bq).normalize(); else q.copy(p.quat)
      if (id === 'l2' || id === 'r2') q.multiply(q2.setFromEuler(e.set(PULL * live[id], 0, 0)))
      else if (id === 'ls') q.multiply(q2.setFromEuler(e.set(live.ly * TILT, live.lx * TILT, 0)))
      else if (id === 'rs') q.multiply(q2.setFromEuler(e.set(live.ry * TILT, live.rx * TILT, 0)))
      if (id === 'l1' || id === 'r1') { node.position.y -= 0.016 * p.press; node.position.z -= 0.01 * p.press } else if (id === 'touchpad') node.position.z -= 0.006 * p.press
      else if (id === 'ls' || id === 'rs') node.position.z -= 0.012 * p.press
      else if (id && !(id === 'l2' || id === 'r2')) node.position.z -= 0.016 * p.press
      node.quaternion.copy(q)

      if (id) {
        const lit = id === 'dpad' ? rig.on === 'dpad' && (!rig.dirs.size || rig.dirs.has(name.slice(5))) : rig.on === id || (rig.on === 'l1' && id === 'r1')
        const pull = id === 'l2' || id === 'r2' ? live[id] : 0
        const g = Math.max(lit ? 0.24 * own : 0, p.press * 0.5, pull * 0.42)
        p.glow = follow(p.glow, id === 'touchpad' ? g * 0.3 : g, 14, dt)
        for (const m of p.mats) { m.emissive.copy(color); m.emissiveIntensity = p.glow }
      }
    }

    glow.style.transform = `translate3d(${px.toFixed(1)}px, ${py.toFixed(1)}px, 0) scale(${(pw / 1000).toFixed(3)})`
    glow.style.opacity = opacity.toFixed(3)
    canvas.style.opacity = opacity.toFixed(3)

    /* Nothing changed for a few frames (a parked model): stop drawing and save the battery. */
    if (y0 !== frame.y) { frame.y = y0; if (s < 1 || s > LAST - 1 || !rig.journey.spots().lane) moved = 1 }
    still = moved > 2e-4 ? 0 : still + 1
    if (still < 4 && opacity > 0.004) renderer.render(scene, camera)
  }

  /* ---------------------------------------------------------------- hooks for site.js */
  rig.kick = (amp = 1) => { kicks.push({ amp: 0.011 * amp, t: 0 }); if (kicks.length > 4) kicks.shift() }
  /** The control under a viewport point: { id, dir } or null. */
  rig.pick = (cx, cy) => {
    ndc.set((cx / vw) * 2 - 1, 1 - (cy / vh) * 2)
    ray.setFromCamera(ndc, camera)
    const first = ray.intersectObject(haptic, true)[0]?.object.userData.part
    if (!first) return null
    let part = first
    /* PS, mute, Create and Options are small: a near miss on the shell around them counts, up to
     * 14 px outside the outline, or more where the button itself is tiny (44 px target on a phone).
     * The closest outline wins, and other controls always keep their own surface. */
    if (!first.id || first.id === 'touchpad') {
      const unit = (root.scale.x * vh) / (2 * camera.position.z * Math.tan(THREE.MathUtils.degToRad(camera.fov / 2)))
      let best = Infinity
      for (const { part: p, mid, half } of small) {
        p.node.localToWorld(v.copy(mid)).project(camera)
        const w = half.x * unit
        const h = half.y * unit
        const dx = Math.max(0, Math.abs(((v.x + 1) / 2) * vw - cx) - w)
        const dy = Math.max(0, Math.abs(((1 - v.y) / 2) * vh - cy) - h)
        const d = Math.hypot(dx, dy)
        if (d < best && d <= Math.max(14, 22 - Math.min(w, h))) { best = d; part = p }
      }
    }
    return part.id ? { id: part.id, dir: part.id === 'dpad' ? part.name.slice(5) : null } : null
  }

  resize()
  await renderer.compileAsync(scene, camera)
  requestAnimationFrame(frame)
  /* Let the first frames land before the page cross-fades from the 2D drawing. */
  await new Promise((r) => { let n = 0; const wait = () => (++n > 3 ? r() : requestAnimationFrame(wait)); wait() })
  return { backend: canvas.dataset.backend }
}
