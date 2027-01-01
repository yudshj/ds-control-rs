// The 3D half of the film. Every frame is the mean of SAMPLES renders with jittered time, sub-pixel offset, lens and lights,
// so antialiasing, motion blur, depth of field, soft shadows and ambient occlusion all come from one loop.
import * as THREE from 'three'
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js'
import { RoomEnvironment } from 'three/addons/environments/RoomEnvironment.js'
import { RectAreaLightUniformsLib } from 'three/addons/lights/RectAreaLightUniformsLib.js'

const C = globalThis.CUES, ENV = globalThis.ENVELOPE
export const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v))
export const mix = (a, b, k) => a + (b - a) * k
export const ramp = (t, a, b) => clamp((t - a) / (b - a))
export const smooth = (t, a, b) => { const u = ramp(t, a, b); return u * u * (3 - 2 * u) }
export const outCubic = (u) => 1 - (1 - clamp(u)) ** 3
export const envelope = (t) => { const x = (t - C.V[2]) * ENV.fps, i = Math.floor(x), v = ENV.values; return clamp(mix(v[i] ?? 0, v[i + 1] ?? 0, x - i)) }
const PULL = -0.38, FLOOR = -0.5

/* ---------------------------------------------------------------- camera path (storyboard 2.2), re-timed to the English voice */
const c = C.c
const KEYS = [ // t, az, el, d, target xyz, fov, roll
  [0, -38, 38, 2.0, .46, .30, .25, 24, 8],
  [c(1, 1) + 1.8, -32, 42, 2.3, .40, .32, .25, 24, 10],
  [c(1, 2) + .9, -20, 58, 7.4, 0, 0, 0, 30, 24],
  [C.S[2] - .5, -26, 56, 7.2, 0, 0, 0, 30, 22],
  [c(2, 1) + .7, -142, 30, 3.9, -.40, .52, -.12, 26, 0],
  [c(2, 2) + .15, -134, 32, 3.8, -.40, .50, -.10, 26, 0],
  [c(2, 3), -40, 44, 3.6, 0, .36, .22, 26, 0],
  [C.S[3] - .2, -30, 46, 3.4, 0, .34, .22, 26, 0],
  [c(3, 1) + .6, 0, 118, 7.8, 0, .24, 0, 30, 0],
  [C.r1[2] + .1, 4, 116, 7.7, 0, .24, 0, 30, 0],
  [c(3, 5) + .2, 112, 8, 3.4, .55, .40, -.02, 26, 0],
  [C.hush, 104, 9, 3.2, .55, .40, -.02, 26, 0],
  [C.boom, 104, 9, 3.2, .55, .40, -.02, 26, 0], // the picture holds its breath
  [C.boomEnd, 34, 18, 9.8, 0, 0, -.12, 32, 0],
  [c(4, 4) + .6, -20, 24, 9.6, 0, 0, -.12, 32, 0],
  [c(4, 5) + .3, -14, 34, 5.0, .25, .05, .38, 30, 0],
  [C.close - .1, -10, 36, 4.8, .25, .05, .38, 30, 0],
  [C.clasp + .05, 0, 88, 9.3, 0, .03, 0, 30, 0],
  [C.poster, 0, 88, 9.3, 0, .03, 0, 30, 0],
  [C.poster + .8, -20, 58, 8.0, 0, .42, 0, 30, 14],
  [C.total, -17, 58, 7.9, 0, .42, 0, 30, 14],
]
/** Monotone cubic (Fritsch-Carlson) through one column of KEYS. */
function pchip(col) {
  const x = KEYS.map((k) => k[0]), y = KEYS.map((k) => k[col]), n = x.length
  const h = [], s = [], m = new Array(n).fill(0)
  for (let i = 0; i < n - 1; i++) { h[i] = x[i + 1] - x[i]; s[i] = (y[i + 1] - y[i]) / h[i] }
  for (let i = 1; i < n - 1; i++) if (s[i - 1] * s[i] > 0) { const a = 2 * h[i] + h[i - 1], b = h[i] + 2 * h[i - 1]; m[i] = (a + b) / (a / s[i - 1] + b / s[i]) }
  return (t) => {
    t = clamp(t, x[0], x[n - 1])
    let i = 0
    while (i < n - 2 && t > x[i + 1]) i++
    const u = (t - x[i]) / h[i], u2 = u * u, u3 = u2 * u
    return (2 * u3 - 3 * u2 + 1) * y[i] + (u3 - 2 * u2 + u) * h[i] * m[i] + (3 * u2 - 2 * u3) * y[i + 1] + (u3 - u2) * h[i] * m[i + 1]
  }
}
const track = [1, 2, 3, 4, 5, 6, 7, 8].map(pchip)
const COVER = [-30, 24, 8.6, 0, 0, .12, 32, -10]

const FSQ = 'varying vec2 vUv; void main(){ vUv = uv; gl_Position = vec4(position.xy, 0., 1.); }'

export async function createStage({ canvas, W, H, scale = 1, samples = 32, cover = false, coverCam = COVER, coverHalo = [560, 790, 430, 380] }) {
  const renderer = new THREE.WebGLRenderer({ canvas, antialias: false, alpha: false, preserveDrawingBuffer: true, powerPreference: 'high-performance' })
  renderer.setPixelRatio(1)
  renderer.setSize(W * scale, H * scale, false)
  renderer.shadowMap.enabled = true
  renderer.shadowMap.type = THREE.PCFShadowMap
  renderer.setClearColor(0, 0)
  RectAreaLightUniformsLib.init()

  const scene = new THREE.Scene()
  const pm = new THREE.PMREMGenerator(renderer)
  scene.environment = pm.fromScene(new RoomEnvironment(), 0.04).texture
  scene.environmentRotation.x = Math.PI / 2 // the room is Y-up, this stage is Z-up
  scene.environmentIntensity = 0.2

  /* ---- lights */
  const lamp = (color, power, x, y, z, shadow) => {
    const l = new THREE.DirectionalLight(color, power)
    l.position.set(x, y, z)
    if (shadow) {
      l.castShadow = true
      l.shadow.mapSize.set(2048, 2048)
      Object.assign(l.shadow.camera, { left: -1.75, right: 1.75, top: 1.75, bottom: -1.75, near: 1, far: 14 })
      l.shadow.bias = -0.0006; l.shadow.normalBias = 0.012; l.shadow.radius = 1.5
    }
    scene.add(l)
    return l
  }
  const key = lamp(0xfff9f2, 1.3, -4.6, -1.6, 4.4, true)
  const dome = lamp(0xeef3ff, 0.42, 0, 0, 7, true) // one cosine-weighted sky direction per sample: ambient occlusion for free
  lamp(0xdfe8ff, 0.25, 4, -4, 3)
  const rims = [lamp(0xffffff, 3, -4.5, 3, .1), lamp(0xffffff, 3, 4.5, 3, .1)]
  const front = lamp(0xeaf2ff, 0, 0, 0, 1) // fills whatever faces the camera in the shots from behind
  const sweep = new THREE.RectAreaLight(0xffffff, 0, 0.3, 3)
  scene.add(sweep)

  /* ---- model */
  const gltf = await new GLTFLoader().loadAsync('./dualsense.glb')
  scene.add(gltf.scene)
  const haptic = gltf.scene.getObjectByName('DualSense_Haptic')
  const clip = (name) => {
    const tracks = {}
    for (const tr of gltf.animations.find((a) => a.name === name).tracks) tracks[tr.name] = tr.createInterpolant(new Float32Array(tr.getValueSize()))
    return (path, t) => tracks[path] && Array.from(tracks[path].evaluate(t))
  }
  const act5 = clip('Act5_Exploded_Architecture'), idleClip = clip('Hero_Intro_Idle')
  const CAPS = /^(Dpad_|Button_(Triangle|Circle|Cross|Square|Create|Options))/
  const parts = {}, meshes = [], aniso = renderer.capabilities.getMaxAnisotropy()
  const uRim = { value: 0 }, uRimColor = { value: new THREE.Color() }
  const edge = (mat, glass) => {
    mat.onBeforeCompile = (s) => {
      s.uniforms.uRim = uRim; s.uniforms.uRimColor = uRimColor
      s.fragmentShader = s.fragmentShader.replace('#include <common>', '#include <common>\nuniform float uRim; uniform vec3 uRimColor;')
        .replace('#include <emissivemap_fragment>', '#include <emissivemap_fragment>\ntotalEmissiveRadiance += uRim * uRimColor * pow(1. - clamp(abs(dot(normal, normalize(vViewPosition))), 0., 1.), ' + (glass ? '2.2' : '5.') + ');' + (glass ? '\ndiffuseColor.a = mix(diffuseColor.a, 1., clamp(uRim * 1.3 * pow(1. - abs(dot(normal, normalize(vViewPosition))), 2.2), 0., .85));' : ''))
    }
  }
  let bar
  for (const node of haptic.children) {
    const p0 = node.position.clone(), q0 = node.quaternion.clone(), name = node.name
    const p5 = act5(`${name}.position`, 2), q5 = act5(`${name}.quaternion`, 2)
    const delta = p5 ? new THREE.Vector3().fromArray(p5).sub(p0).multiply(new THREE.Vector3(1, 1, 2.6)) : new THREE.Vector3()
    if (CAPS.test(name)) delta.set(p0.x < 0 ? -.22 : .22, -.04, .76)
    const part = parts[name] = {
      node, name, p0, q0, delta, q5: q5 ? new THREE.Quaternion().fromArray(q5).normalize() : q0.clone(), mats: [],
      delay: (CAPS.test(name) ? 0 : name === 'Shell_Back' ? 5 : 2) / 30, phase: meshes.length * 1.7,
    }
    node.traverse((m) => {
      if (!m.isMesh) return
      m.material = m.material.clone()
      const mat = m.material
      for (const k of ['map', 'normalMap', 'roughnessMap', 'emissiveMap']) if (mat[k]) mat[k].anisotropy = aniso
      m.castShadow = m.receiveShadow = true
      let hold = new THREE.MeshBasicMaterial({ color: 0 })
      if (mat.name === 'Mat_Lightbar') { bar = mat; hold = new THREE.MeshBasicMaterial({ map: mat.emissiveMap }); part.glowMat = hold; m.castShadow = false }
      else {
        mat.emissive.set(0); part.mats.push(mat)
        if (mat.name === 'Mat_Button_ClearCaps') { m.castShadow = false; mat.roughness = 0.18; mat.envMapIntensity = 2.2; hold = null; m.renderOrder = 2; edge(mat, true); part.glass = m } else edge(mat)
      }
      meshes.push({ m, mat, hold })
    })
  }
  const Z = new THREE.Vector3(0, 0, 1)

  /* Lights that live in the slit around the touchpad and travel with the light bar. */
  const slit = []
  for (const x of [-.41, .41]) for (const [y, z] of [[.2, .335], [.36, .335], [.52, .315]]) {
    const l = new THREE.PointLight(0xffffff, 0, .7, 2)
    l.position.set(x, y, z)
    scene.add(l); slit.push({ l, p: l.position.clone() })
  }

  /* Ratchet ring under the right stick. */
  const ring = new THREE.Group(), TICKS = 24, tickMats = []
  for (let i = 0; i < TICKS; i++) {
    const long = i % 6 === 0, mat = new THREE.MeshBasicMaterial({ color: 0xffffff, transparent: true, depthWrite: false })
    const m = new THREE.Mesh(new THREE.PlaneGeometry(long ? .009 : .006, long ? .055 : .036), mat)
    const a = i / TICKS * 2 * Math.PI
    m.position.set(Math.sin(a) * .235, Math.cos(a) * .235, 0); m.rotation.z = -a
    ring.add(m); tickMats.push(mat)
  }
  scene.add(ring)

  /* ---------------------------------------------------------------- state at time t */
  const state = { boom: 0, l2: 0, r2: 0, k: 0, color: new THREE.Color(), level: 1 }
  const ice = new THREE.Color() // light thrown on the white shell: a touch icier than the bar, or it reads as violet
  const viewY = (t) => -Math.cos(track[0](t) * Math.PI / 180) * Math.cos(track[1](t) * Math.PI / 180)
  const breathe = (t) => .85 + .15 * Math.cos((t - C.total) * Math.PI / 2)
  const kicks = [[C.micOn, .5], [C.copy, .5], [C.paste, .5], ...C.r1.map((t) => [t, .7]), [C.punch, 2], [C.tick, .9], [C.clasp, 1.6]]
  const tap = (t, at, down = .08, up = .12) => t < at - down ? 0 : t < at ? smooth(t, at - down, at) : 1 - smooth(t, at + .05, at + .05 + up)
  const e = new THREE.Euler(), q = new THREE.Quaternion(), v = new THREE.Vector3()

  function boomOf(part, t) {
    if (cover) return .8
    if (t < C.boom) return 0
    if (t >= C.close) return 1 - Math.min(1, (t - C.close) / (C.clasp - C.close)) ** 3
    return 1 - (1 - ramp(t, C.boom + part.delay, C.boom + part.delay + 1)) ** 4
  }

  function pose(t) {
    /* light bar: idle breathing, or the real voice while the microphone is open */
    const open = !cover && t >= C.micOn && t < C.micOff
    let v0 = open ? envelope(t) * (t > C.l2Up ? 1 - ramp(t, C.l2Up, C.micOff) : 1) : 0
    if (open) v0 = Math.max(v0, Math.exp(-(t - C.micOn) / .22))
    const after = t >= C.micOff ? 0 : 1
    const k = cover ? 1 : v0 * v0 * (3 - 2 * v0) * after
    state.k = k
    /* The bar follows the voice frame by frame; light spilling over the whole scene follows a 0.2 s average, or the picture flickers. */
    let soft = 0
    if (open) for (let i = 0; i < 7; i++) { const x = t - .15 + i * .035, v = Math.max(envelope(x) * (x > C.l2Up ? 1 - ramp(x, C.l2Up, C.micOff) : 1), .75 * Math.exp(-(t - C.micOn) / .3)); soft += v * v * (3 - 2 * v) / 7 }
    state.soft = cover ? 1 : soft
    state.color.setRGB(0, mix(77, 220, k) / 255, 1, THREE.SRGBColorSpace)
    const boom = cover ? .8 : t < C.boom ? 0 : boomOf({ delay: 2 / 30 }, t)
    state.boom = boom
    state.level = t < 2 && !cover ? mix(.6, 1, smooth(t, 0, 1.9)) : open ? 1 : breathe(t)
    const flash = t >= C.clasp ? Math.exp(-(t - C.clasp) / .13) : 0
    bar.emissive.copy(state.color)
    bar.emissiveIntensity = (2.4 + 2.2 * k) * state.level * (1 + .5 * boom + 1.2 * flash)
    parts.Lightbar.glowMat.color.copy(state.color).multiplyScalar(bar.emissiveIntensity)
    const behind = cover ? 0 : smooth(viewY(t), -.1, .35)
    front.intensity = .75 * behind; front.position.copy(B)
    key.intensity = 1.3 * (1 + .3 * boom); dome.intensity = .42 * (1 + .6 * boom)
    ice.setRGB(.03, mix(.30, .62, state.soft), 1)
    for (const r of rims) { r.color.copy(ice); r.intensity = (3 + 4 * state.soft) * mix(1, .16, behind) * mix(.75, 1, state.level) * (cover ? .7 : 1) }
    uRimColor.value.copy(state.color).lerp(new THREE.Color(.25, .6, 1), .4)
    uRim.value = .55 * boom + 2.2 * flash

    /* controls */
    const pull = (from, to, a, b) => mix(from, to, smooth(t, a, b))
    let l2 = 0, r2 = 0
    if (!cover) {
      if (t < C.micOn) l2 = .35 * ramp(t, C.l2Start, C.micOn) ** 1.4
      else if (t < C.l2Up) l2 = pull(.35, .55, C.micOn, C.micOn + .35)
      else l2 = .55 * (1 - smooth(t, C.l2Up, C.l2Up + .22))
      const r0 = c(3, 5)
      if (t < C.wall) r2 = .5 * smooth(t, r0, C.wall)
      else if (t < C.punch) r2 = .5 + .06 * ramp(t, C.wall, C.punch)
      else if (t < C.boom + .5) r2 = mix(.56, 1, ramp(t, C.punch, C.punch + 2 / 30))
      else r2 = 1 - smooth(t, C.boom + .5, C.boom + 1)
    }
    state.l2 = l2; state.r2 = r2
    const press = {
      Bumper_L1: cover ? 0 : smooth(t, C.l1 - .08, C.l1) * (1 - smooth(t, C.l1Up, C.l1Up + .12)),
      Bumper_R1: cover ? 0 : Math.max(...C.r1.map((a) => tap(t, a, .1, .12))),
      Button_Cross: cover ? 0 : tap(t, C.copy, .07, .16), Button_Circle: cover ? 0 : tap(t, C.paste, .07, .16),
    }
    const ask = {}
    if (!cover && t > C.poster + .5) ['Triangle', 'Circle', 'Square', 'Cross'].forEach((n, i) => {
      const u = ((t - C.poster - .6 - i * .5) % 2.4 + 2.4) % 2.4
      if (t > C.poster + .6 + i * .5) ask[`Button_${n}`] = Math.sin(Math.PI * clamp(u / .9)) ** 2 * (1 - smooth(t, C.total - .8, C.total - .3))
    })
    for (const p of Object.values(parts)) {
      const b = boomOf(p, t), n = p.node
      n.position.copy(p.p0).addScaledVector(p.delta, b)
      if (b > 0 && p.name !== 'Body_Core') n.position.z += .012 * b * Math.sin(t / 3.2 * 2 * Math.PI + p.phase)
      n.quaternion.copy(p.q0).slerp(p.q5, b)
      if (p.glass) p.glass.position.z = .075 * b // the clear cap floats off its printed base
      const d = press[p.name] ?? 0
      if (p.name === 'Trigger_L2') n.quaternion.multiply(q.setFromEuler(e.set(PULL * l2, 0, 0)))
      if (p.name === 'Trigger_R2') n.quaternion.multiply(q.setFromEuler(e.set(PULL * r2, 0, 0)))
      if (p.name === 'Stick_Right' && !cover) n.quaternion.multiply(q.setFromEuler(e.set(.3 * smooth(t, c(4, 5) - .1, C.tick) * (1 - smooth(t, C.close - .35, C.close)), 0, 0)))
      if (p.name.startsWith('Bumper')) { n.position.y -= .016 * d; n.position.z -= .01 * d } else n.position.z -= .016 * d
      const lit = p.name.startsWith('Trigger') ? (p.name === 'Trigger_L2' ? l2 : r2 * (1 - boom)) * .05 : Math.max(d * .5, (ask[p.name] ?? 0) * .5) * (p.name.startsWith('Bumper') ? .9 : 1)
      for (const m of p.mats) { m.emissive.setRGB(.08, .36, 1); m.emissiveIntensity = lit * (m.name === 'Mat_Button_ClearCaps' ? 1.6 : 1) }
    }

    /* whole body: hover, ring-down of each haptic hit (the real pulse is shorter than a frame), wall tremble */
    haptic.position.set(0, 0, 0); haptic.quaternion.identity()
    const hover = cover ? 0 : .6 * Math.max(smooth(t, C.pullBack, C.pullBack + 1) * (1 - smooth(t, C.S[2] - .5, C.S[2] + .4)), smooth(t, C.poster + .6, C.poster + 1.8))
    if (hover > 0) {
      haptic.position.fromArray(idleClip('DualSense_Haptic.position', t % 4)).multiplyScalar(hover)
      haptic.quaternion.slerp(q.fromArray(idleClip('DualSense_Haptic.quaternion', t % 4)).normalize(), hover)
    }
    if (!cover) for (const [at, amp] of kicks) if (t >= at && t < at + .3) {
      const a = .011 * amp * Math.exp(-(t - at) / .04) * Math.cos((t - at) * 150)
      haptic.position.y += a; haptic.position.z -= .8 * a
    }
    if (!cover && t >= C.wall && t < C.punch) { haptic.position.x += .003 * Math.sin(t * 171); haptic.position.y += .003 * Math.sin(t * 203 + 1) }

    const barNode = parts.Lightbar.node, off = v.copy(barNode.position).sub(parts.Lightbar.p0)
    for (const s of slit) {
      s.l.position.copy(s.p).add(off).add(haptic.position)
      s.l.color.copy(ice)
      s.l.intensity = .02 * (1 + 1.6 * k) * state.level * (1 + 3.2 * boom + 2 * flash)
    }
    /* opening sweep: a strip light crossing square, triangle, circle */
    const u = cover ? 0 : ramp(t, .1, 2.0)
    sweep.position.set(mix(-1.1, 2.2, u), .9, 1.5); sweep.lookAt(mix(-.3, 1.3, u), .28, .3)
    sweep.intensity = 4 * Math.sin(Math.PI * u)

    /* ratchet ring */
    const rv = cover ? 0 : smooth(t, c(4, 5) - .15, c(4, 5) + .2) * (1 - smooth(t, C.close - .1, C.close + .08))
    ring.visible = rv > 0
    if (ring.visible) {
      const s = parts.Stick_Right.node.position
      ring.position.set(s.x, s.y, s.z + .045)
      const step = 2 * Math.PI / TICKS
      ring.rotation.z = -step * outCubic(ramp(t, C.tick - .03, C.tick + .05))
      const f = t >= C.tick ? Math.exp(-(t - C.tick) / .3) : 0
      tickMats.forEach((m, i) => { const near = i === 0 ? 1 : i === 1 || i === TICKS - 1 ? .3 : 0; m.color.setRGB(.25, .7, 1).multiplyScalar(1 + 5 * f * near); m.opacity = rv * (.5 + .5 * near * f) })
    }
  }

  /* ---------------------------------------------------------------- camera */
  const camera = new THREE.PerspectiveCamera(30, W / H, .1, 60)
  camera.matrixAutoUpdate = false
  const R = new THREE.Vector3(), U = new THREE.Vector3(), B = new THREE.Vector3(), P = new THREE.Vector3(), focus = new THREE.Vector3(.476, .276, .32)
  function aim(t, jx = 0, jy = 0, lx = 0, ly = 0) {
    const [az, el, d, tx, ty, tz, fov, roll] = cover ? coverCam : track.map((f) => f(t))
    const a = az * Math.PI / 180, l = el * Math.PI / 180, r = roll * Math.PI / 180
    B.set(Math.sin(a) * Math.cos(l), -Math.cos(a) * Math.cos(l), Math.sin(l))
    R.set(Math.cos(a), Math.sin(a), 0)
    U.set(-Math.sin(a) * Math.sin(l), Math.cos(a) * Math.sin(l), Math.cos(l))
    const r2 = R.clone().multiplyScalar(Math.cos(r)).addScaledVector(U, Math.sin(r))
    U.multiplyScalar(Math.cos(r)).addScaledVector(R, -Math.sin(r)); R.copy(r2)
    P.set(tx, ty, tz).addScaledVector(B, d)
    const depth = v.copy(P).sub(focus).dot(B)
    P.addScaledVector(R, lx).addScaledVector(U, ly)
    camera.fov = fov; camera.updateProjectionMatrix()
    const m = camera.projectionMatrix.elements
    m[8] += 2 * jx / (W * scale) - lx * m[0] / depth
    m[9] += 2 * jy / (H * scale) - ly * m[5] / depth
    if (!cover && t >= C.poster) m[9] += 1.1 * (1 - outCubic(ramp(t, C.poster, C.poster + .75))) // rises into the poster from below
    camera.projectionMatrixInverse.copy(camera.projectionMatrix).invert()
    camera.matrix.makeBasis(R, U, B).setPosition(P)
    camera.matrixWorldNeedsUpdate = true
    camera.updateMatrixWorld(true)
  }
  /** The same view reflected in the table. Flipping x keeps triangle winding, so the image must be read with 1 - u. */
  const mirrorCam = new THREE.PerspectiveCamera(), MIRROR = new THREE.Matrix4().set(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, -1, 2 * FLOOR, 0, 0, 0, 1)
  mirrorCam.matrixAutoUpdate = false
  function aimMirror() {
    mirrorCam.matrix.multiplyMatrices(MIRROR, camera.matrixWorld)
    mirrorCam.matrixWorldNeedsUpdate = true
    mirrorCam.updateMatrixWorld(true)
    mirrorCam.projectionMatrix.makeScale(-1, 1, 1).multiply(camera.projectionMatrix)
    mirrorCam.projectionMatrixInverse.copy(mirrorCam.projectionMatrix).invert()
  }

  /* ---------------------------------------------------------------- targets and full-screen passes */
  const target = (w, h, type = THREE.HalfFloatType, samplesN = 0, depth = false) => new THREE.WebGLRenderTarget(Math.ceil(w), Math.ceil(h), { type, samples: samplesN, depthBuffer: depth })
  const w = W * scale, h = H * scale
  const rtScene = target(w, h, THREE.HalfFloatType, 4, true), rtHalf = target(w / 2, h / 2, THREE.HalfFloatType, 4, true)
  const acc = target(w, h, THREE.FloatType), accBar = target(w / 2, h / 2, THREE.FloatType), accMirror = target(w / 2, h / 2, THREE.FloatType)
  const LEVELS = 6
  const blurA = [], blurB = []
  for (let i = 0; i < LEVELS; i++) { blurA.push(target(W / 2 / 2 ** i, H / 2 / 2 ** i)); blurB.push(target(W / 2 / 2 ** i, H / 2 / 2 ** i)) }
  const mirA = target(W / 6, H / 6), mirB = target(W / 6, H / 6)
  const quadScene = new THREE.Scene(), quadCam = new THREE.Camera(), quad = new THREE.Mesh(new THREE.PlaneGeometry(2, 2))
  quad.frustumCulled = false; quadScene.add(quad)
  const pass = (mat, to, clear = true) => { quad.material = mat; renderer.setRenderTarget(to); renderer.autoClear = clear; renderer.render(quadScene, quadCam); renderer.autoClear = true }
  const shader = (uniforms, fragmentShader, extra = {}) => new THREE.ShaderMaterial({ uniforms, vertexShader: FSQ, fragmentShader, depthTest: false, depthWrite: false, toneMapped: false, ...extra })
  const addMat = shader({ t: { value: null }, w: { value: 1 } }, 'varying vec2 vUv; uniform sampler2D t; uniform float w; void main(){ vec4 c = texture2D(t, vUv); gl_FragColor = vec4(min(c.rgb, 10.), min(c.a, 1.)) * w; }',
    { blending: THREE.CustomBlending, blendSrc: THREE.OneFactor, blendDst: THREE.OneFactor, blendSrcAlpha: THREE.OneFactor, blendDstAlpha: THREE.OneFactor, transparent: true })
  const blurMat = shader({ t: { value: null }, d: { value: new THREE.Vector2() } }, `varying vec2 vUv; uniform sampler2D t; uniform vec2 d;
    void main(){ vec4 s = vec4(0.); float n = 0.; for (int i = -8; i <= 8; i++) { float x = float(i), g = exp(-x * x / 18.); s += texture2D(t, vUv + d * x) * g; n += g; } gl_FragColor = s / n; }`)
  const blur = (src, a, b) => {
    blurMat.uniforms.t.value = src; blurMat.uniforms.d.value.set(1 / a.width, 0); pass(blurMat, a)
    blurMat.uniforms.t.value = a.texture; blurMat.uniforms.d.value.set(0, 1 / a.height); pass(blurMat, b)
  }

  // The screenshot carries a Display P3 profile, which texture upload ignores: let a 2D canvas convert it to sRGB first.
  const shot = new Image()
  shot.src = './preview-overview-en.png'
  await shot.decode()
  const flat = Object.assign(document.createElement('canvas'), { width: 1600, height: 1147 })
  flat.getContext('2d').drawImage(shot, 0, 0)
  const uiTex = new THREE.CanvasTexture(flat)
  uiTex.generateMipmaps = true; uiTex.minFilter = THREE.LinearMipmapLinearFilter
  uiTex.colorSpace = THREE.SRGBColorSpace; uiTex.anisotropy = aniso
  const out = shader({
    tScene: { value: acc.texture }, tMirror: { value: mirB.texture }, tUi: { value: uiTex },
    ...Object.fromEntries(blurB.map((b, i) => [`b${i}`, { value: b.texture }])),
    size: { value: new THREE.Vector2(W, H) }, model: { value: 1 }, floorK: { value: 1 }, bloom: { value: .55 }, seed: { value: 0 }, cover: { value: cover ? 1 : 0 },
    camP: { value: P }, camR: { value: R }, camU: { value: U }, camB: { value: B }, tanY: { value: 1 }, lamp: { value: state.color }, lampK: { value: 1 },
    ui: { value: new THREE.Vector4() }, uiDissolve: { value: 0 }, uiDim: { value: 1 }, uiBlur: { value: 0 }, halo: { value: new THREE.Vector3(540, 900, 1) },
    cHalo: { value: new THREE.Vector4(...coverHalo) },
  }, `
    varying vec2 vUv;
    uniform sampler2D tScene, tMirror, tUi, b0, b1, b2, b3, b4, b5;
    uniform vec2 size; uniform float model, floorK, bloom, seed, cover, tanY, lampK, uiDissolve, uiDim, uiBlur;
    uniform vec3 camP, camR, camU, camB, lamp, halo; uniform vec4 ui, cHalo;
    float hash(vec2 p){ vec3 q = fract(vec3(p.xyx) * .1031); q += dot(q, q.yzx + 33.33); return fract((q.x + q.y) * q.z); }
    vec3 lin(vec3 c){ return mix(c / 12.92, pow((c + .055) / 1.055, vec3(2.4)), step(.04045, c)); }
    vec3 enc(vec3 c){ c = clamp(c, 0., 1.); return mix(c * 12.92, 1.055 * pow(c, vec3(1. / 2.4)) - .055, step(.0031308, c)); }
    // Khronos PBR Neutral, the same curve as THREE.NeutralToneMapping
    vec3 neutral(vec3 c){ float x = min(c.r, min(c.g, c.b)), o = x < .08 ? x - 6.25 * x * x : .04; c -= o;
      float p = max(c.r, max(c.g, c.b)); if (p < .76) return c; float n = 1. - .24 * .24 / (p + .24 - .76); c *= n / p;
      return mix(c, vec3(n), 1. - 1. / (.15 * (p - n) + 1.)); }
    void main(){
      vec2 px = vec2(vUv.x, 1. - vUv.y) * size;
      /* backdrop */
      float g = exp(-dot((px - halo.xy) / vec2(560., 520.), (px - halo.xy) / vec2(560., 520.)));
      vec3 bg = lin(vec3(5., 7., 12.) / 255.) + lin(vec3(11., 42., 94.) / 255.) * g * .5 * halo.z;
      if (cover > .5) {
        float k = smoothstep(-.1, 1.15, (px.x * .55 + px.y) / (size.x * .55 + size.y));
        bg = lin(mix(vec3(5., 7., 12.), vec3(10., 30., 70.), k) / 255.) + lin(vec3(24., 92., 170.) / 255.) * exp(-pow(length((px - cHalo.xy) / cHalo.zw), 2.)) * .64;
      }
      /* black glass table: only where the view ray really meets it */
      vec2 n = vUv * 2. - 1.;
      vec3 ray = normalize(-camB + camR * n.x * tanY * size.x / size.y + camU * n.y * tanY);
      if (floorK > 0. && ray.z < -.002) {
        vec3 hit = camP + ray * ((${FLOOR.toFixed(2)} - camP.z) / ray.z);
        float far = exp(-dot(hit.xy, hit.xy) / 9.), fres = .035 + .26 * pow(1. + ray.z, 3.);
        vec3 m = texture2D(tMirror, vec2(1. - vUv.x, vUv.y)).rgb; float hi = max(m.r, max(m.g, m.b)); m *= mix(.14, 1.5, (hi - min(m.r, min(m.g, m.b))) / max(hi, 1e-4)); // coloured rim light carries, white shell barely
        bg += floorK * (m * fres * far + lamp * lampK * (.012 * exp(-dot(hit.xy, hit.xy) / 2.4)));
      }
      /* the real app window */
      if (uiDissolve > 0.) {
        vec2 q = (px - ui.xy) / ui.z; vec4 s = vec4(0.); float rim = 0.;
        if (uiBlur > .01) { for (int i = 0; i < 40; i++) { float a = float(i) * 2.39996, r = sqrt((float(i) + .5) / 40.) * uiBlur * 2. / ui.z; vec2 u = (q + r * vec2(cos(a), sin(a))) / vec2(1600., 1147.); vec4 c = textureLod(tUi, vec2(u.x, 1. - u.y), 1.6); s += vec4(c.rgb * c.a, c.a) / 40.; } }
        else { for (int i = 0; i < 4; i++) { vec2 u = (q + (vec2(mod(float(i), 2.), floor(float(i) / 2.)) - .5) * .5 / ui.z) / vec2(1600., 1147.); vec4 c = texture2D(tUi, vec2(u.x, 1. - u.y), -.5); s += vec4(c.rgb * c.a, c.a) * .25; } }
        vec2 inb = step(vec2(0.), q) * step(q, vec2(1600., 1147.)); s *= inb.x * inb.y;
        float d = length((px - vec2(540., 790.)) / vec2(1., 1.25)), m = smoothstep(0., 1., (uiDissolve * 1750. - d) / 420.);
        bg = mix(bg, bg * (1. - s.a) + s.rgb * uiDim, m);
      }
      vec4 s = texture2D(tScene, vUv) * model;
      vec3 col = neutral(s.rgb / max(s.a, 1e-4)) * s.a + bg * (1. - s.a);
      vec3 b = texture2D(b0, vUv).rgb * .55 + texture2D(b1, vUv).rgb * .8 + texture2D(b2, vUv).rgb * .9 + texture2D(b3, vUv).rgb * .9 + texture2D(b4, vUv).rgb * .8 + texture2D(b5, vUv).rgb * .6;
      b = 1. - exp(-b * bloom);
      col = 1. - (1. - clamp(col, 0., 1.)) * (1. - b);
      float dn = hash(gl_FragCoord.xy + seed * 17.13) + hash(gl_FragCoord.xy * 1.3 + seed * 7.7 + 91.) - 1.;
      gl_FragColor = vec4(enc(col) + dn * 1.4 / 255., 1.);
    }`)

  /* ---------------------------------------------------------------- sample set: R2 low-discrepancy sequence, the same for every frame */
  const seq = (i, a) => (0.5 + i * a) % 1
  const SET = Array.from({ length: samples }, (_, i) => {
    const disk = (u, r) => [Math.sqrt(r) * Math.cos(2 * Math.PI * u), Math.sqrt(r) * Math.sin(2 * Math.PI * u)]
    return { time: (i + .5) / samples, px: [seq(i + 1, .7548776662) - .5, seq(i + 1, .5698402910) - .5], lens: disk(seq(i + 1, .8191725134), seq(i + 1, .6710436067)), sky: disk(seq(i + 1, .6180339887), (i + .5) / samples), key: disk(seq(i + 1, .4142135624), seq(i + 1, .7320508076)) }
  })
  const SPREAD = Array.from({ length: samples }, (_, i) => (i * 13) % samples) // decorrelate time from the sky ring

  function render(frame) {
    const t = cover ? 0 : frame / C.FPS
    const uiPhase = !cover && t >= C.ui && t < C.poster // the model is hidden behind the app window
    const appear = cover || t < C.dissolve ? 1 : (t < C.ui ? 1 - ramp(t, C.dissolve + .1, C.ui) : ramp(t, C.poster, C.poster + .25)) ** 2.2 // even steps to the eye
    const table = cover ? 0 : 1 - Math.max(smooth(t, C.hush, C.boom + .3) * (1 - smooth(t, C.clasp, C.dissolve)), smooth(t, C.close, C.clasp + .05))
    const lensK = cover ? 0 : .006 * (1 - smooth(t, c(1, 1) + 1.4, c(1, 2)))
    renderer.setRenderTarget(acc); renderer.clear(); renderer.setRenderTarget(accBar); renderer.clear(); renderer.setRenderTarget(accMirror); renderer.clear()
    if (!uiPhase) SET.forEach((s, i) => {
      const time = cover ? 0 : t + SET[SPREAD[i]].time * .5 / C.FPS
      pose(time)
      aim(time, s.px[0], s.px[1], s.lens[0] * lensK, s.lens[1] * lensK)
      key.position.set(-4.6 + s.key[0], -1.6 + s.key[1], 4.4)
      const z = Math.sqrt(Math.max(.02, 1 - s.sky[0] ** 2 - s.sky[1] ** 2))
      dome.position.set(s.sky[0] * 7, s.sky[1] * 7, z * 7)
      renderer.shadowMap.autoUpdate = true
      addMat.uniforms.w.value = 1 / samples
      renderer.setRenderTarget(rtScene); renderer.render(scene, camera)
      addMat.uniforms.t.value = rtScene.texture; pass(addMat, acc, false)
      renderer.shadowMap.autoUpdate = false
      if (i % 2 === 0) {
        addMat.uniforms.w.value = 2 / samples
        if (table > 0) {
          aimMirror()
          renderer.setRenderTarget(rtHalf); renderer.render(scene, mirrorCam)
          addMat.uniforms.t.value = rtHalf.texture; pass(addMat, accMirror, false)
        }
        /* light bar alone, hidden by whatever stands in front of it: only this glows */
        for (const x of meshes) { if (x.hold) x.m.material = x.hold; else x.m.visible = false }
        const env = scene.environment; scene.environment = null
        renderer.setRenderTarget(rtHalf); renderer.render(scene, camera)
        scene.environment = env
        for (const x of meshes) { x.m.material = x.mat; x.m.visible = true }
        addMat.uniforms.t.value = rtHalf.texture; pass(addMat, accBar, false)
      }
    })
    for (let i = 0, src = accBar.texture; i < LEVELS; i++) { blur(src, blurA[i], blurB[i]); src = blurB[i].texture }
    blur(accMirror.texture, mirA, mirB)

    pose(t); aim(t)
    const o = out.uniforms
    o.model.value = uiPhase ? 0 : appear
    o.bloom.value = (cover ? 1.15 : .9) * (uiPhase ? 0 : appear) * (1 + (cover ? 0 : .6 * (1 - smooth(t, 2.2, 3.4)))) * (1 + (!cover && t >= C.clasp && t < C.ui ? 1.2 * Math.exp(-(t - C.clasp) / .2) : 0))
    o.floorK.value = table * (t > C.poster ? 0 : 1); o.seed.value = frame; o.lampK.value = state.level * (1 + 2 * state.soft)
    o.tanY.value = Math.tan(camera.fov * Math.PI / 360)
    if (!cover) {
      const zoom = smooth(t, C.ui, C.ui + .8)
      const s = Math.exp(mix(Math.log(1.3), Math.log(.639), zoom)), f = (1.3 - s) / (1.3 - .639)
      o.ui.value.set(mix(-687, 29, f), mix(111, 436, f), s, 0)
      o.uiDissolve.value = ramp(t, C.dissolve, C.dissolve + .3)
      const back = smooth(t, C.poster - .1, C.poster + .5)
      o.uiDim.value = mix(1, .5, back); o.uiBlur.value = 10 * back
      o.halo.value.set(540, mix(mix(930, 780, zoom), 1120, back), 1 + 1.3 * zoom * (1 - back))
    }
    pass(out, null)
  }

  /** Project a point given in a part's own space to picture pixels, for call-outs drawn in HTML. */
  const project = (name, x = 0, y = 0, z = 0) => {
    const p = new THREE.Vector3(x, y, z)
    parts[name].node.updateWorldMatrix(true, false)
    parts[name].node.localToWorld(p).project(camera)
    return [(p.x + 1) / 2 * W, (1 - p.y) / 2 * H]
  }
  return { render, project, state, renderer }
}
