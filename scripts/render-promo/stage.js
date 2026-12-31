// The 3D half of the film. Every frame is the mean of SAMPLES renders with jittered time, sub-pixel offset, lens and lights,
// so antialiasing, 180-degree motion blur, depth of field, soft shadows and ambient occlusion all come from one loop.
// Stage axes: +Z faces the front of the pad, +Y the shoulder buttons, -Y the grips. Only the camera travels.
import * as THREE from 'three'
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js'
import { RoomEnvironment } from 'three/addons/environments/RoomEnvironment.js'
import { RectAreaLightUniformsLib } from 'three/addons/lights/RectAreaLightUniformsLib.js'

const C = globalThis.CUES, ENV = globalThis.TIMELINE.scene2_envelopes[C.L]
export const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v))
export const mix = (a, b, k) => a + (b - a) * k
export const ramp = (t, a, b) => clamp((t - a) / (b - a))
export const smooth = (t, a, b) => { const u = ramp(t, a, b); return u * u * (3 - 2 * u) }
export const outCubic = (u) => 1 - (1 - clamp(u)) ** 3
/** Loudness of this language's own act 2 voice at film time t. */
export const envelope = (t) => { const x = (t - C.V[2]) * C.FPS, i = Math.floor(x); return clamp(mix(ENV[i] ?? 0, ENV[i + 1] ?? 0, x - i)) }
const PULL = -0.38

/* ---------------------------------------------------------------- camera (storyboard section 3, moved onto the measured act starts) */
const S = C.S
const KEYS = [ // t, az, el, d, target xyz, fov, roll, picture shift xy
  [0, -34, 40, 2.30, .36, .30, .25, 24, 6, 0, 0],
  [1.2, -30, 43, 2.45, .30, .30, .25, 24, 5, 0, 0],
  [2.6, 0, 68, 4.30, 0, -.10, 0, 30, 0, 270, -20],
  [3.23, -2, 69, 4.25, 0, -.10, 0, 30, 0, 270, -20],
  [S[2], -52, 128, 2.50, -.45, .47, .05, 26, 0, 60, -40],
  [S[2] + 1.2, -50, 127, 2.45, -.45, .47, .05, 26, 0, 60, -40],
  [S[2] + 1.9, -10, 112, 2.90, -.10, .42, .15, 26, 0, 150, -30],
  [C.l2Up, -7, 111, 2.80, -.10, .42, .15, 26, 0, 150, -30],
  [S[3], 0, 112, 4.70, 0, .24, 0, 30, 0, 0, -140],
  [11.1, 2, 111, 4.65, 0, .24, 0, 30, 0, 0, -140],
  [11.65, 112, 8, 2.50, .58, .42, -.04, 26, 0, -150, -30],
  [S[4], 120, 10, 2.50, .58, .42, -.04, 26, 0, -150, -30],
  [C.boomEnd, 60, 26, 5.85, 0, 0, .05, 32, 0, 0, -35],
  [C.close, -34, 32, 5.85, 0, 0, .05, 32, 0, 0, -35],
  [C.clasp, -38, 58, 5.90, 0, 0, 0, 30, 18, -365, 100],
  [C.total, -42, 58, 5.80, 0, 0, 0, 30, 18, -365, 100],
]
function view(t) {
  let i = 0
  while (i < KEYS.length - 2 && t >= KEYS[i + 1][0]) i++
  const a = KEYS[i], b = KEYS[i + 1], u = smooth(t, a[0], b[0])
  return a.slice(1).map((v, k) => mix(v, b[k + 1], u))
}

const FSQ = 'varying vec2 vUv; void main(){ vUv = uv; gl_Position = vec4(position.xy, 0., 1.); }'

export async function createStage({ canvas, W, H, scale = 1, samples = 32, screenshot }) {
  const renderer = new THREE.WebGLRenderer({ canvas, antialias: false, alpha: false, preserveDrawingBuffer: true, powerPreference: 'high-performance' })
  renderer.setPixelRatio(1)
  renderer.setSize(W * scale, H * scale, false)
  renderer.shadowMap.enabled = true
  renderer.shadowMap.type = THREE.PCFShadowMap
  renderer.setClearColor(0, 0)
  RectAreaLightUniformsLib.init()

  const scene = new THREE.Scene()
  scene.environment = new THREE.PMREMGenerator(renderer).fromScene(new RoomEnvironment(), 0.04).texture
  scene.environmentRotation.x = Math.PI / 2 // the room is Y-up, this stage is Z-up
  scene.environmentIntensity = 0.24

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
  const key = lamp(0xfff9f2, 1.3, -4, -2, 6, true)
  const dome = lamp(0xeef3ff, 0.42, 0, 0, 7, true) // one cosine-weighted sky direction per sample: ambient occlusion for free
  lamp(0xdfe8ff, 0.25, 4, -4, 3)
  const rims = [lamp(0xffffff, 1, -4.5, 3, 1), lamp(0xffffff, 1, 4.5, 3, 1)]
  const front = lamp(0xeaf2ff, 0, 0, 0, 1) // fills whatever faces the camera in the shots from the shoulder side
  const sweep = new THREE.RectAreaLight(0xffffff, 0, 0.3, 3)
  scene.add(sweep)

  /* ---- model */
  const gltf = await new GLTFLoader().loadAsync('./dualsense.glb')
  scene.add(gltf.scene)
  const haptic = gltf.scene.getObjectByName('DualSense_Haptic')
  const tracks = {}
  for (const tr of gltf.animations.find((a) => a.name === 'Act5_Exploded_Architecture').tracks) tracks[tr.name] = tr.createInterpolant(new Float32Array(tr.getValueSize()))
  const act5 = (path) => tracks[path] && Array.from(tracks[path].evaluate(2))
  const CAPS = /^(Dpad_|Button_(Triangle|Circle|Cross|Square|Create|Options))/
  const parts = {}, meshes = [], aniso = renderer.capabilities.getMaxAnisotropy()
  const uRim = { value: 0 }, uRimColor = { value: new THREE.Color() }
  const edge = (mat) => {
    mat.onBeforeCompile = (s) => {
      s.uniforms.uRim = uRim; s.uniforms.uRimColor = uRimColor
      s.fragmentShader = s.fragmentShader.replace('#include <common>', '#include <common>\nuniform float uRim; uniform vec3 uRimColor;')
        .replace('#include <emissivemap_fragment>', '#include <emissivemap_fragment>\ntotalEmissiveRadiance += uRim * uRimColor * pow(1. - clamp(abs(dot(normal, normalize(vViewPosition))), 0., 1.), 5.);')
    }
  }
  let bar
  for (const node of haptic.children) {
    const p0 = node.position.clone(), q0 = node.quaternion.clone(), name = node.name
    const p5 = act5(`${name}.position`), q5 = act5(`${name}.quaternion`)
    // Wider and deeper than the clip, for a landscape picture. The clip leaves the key caps behind, so they get their own path.
    const delta = p5 ? new THREE.Vector3().fromArray(p5).sub(p0).multiply(new THREE.Vector3(1.5, 1, 1.7)) : new THREE.Vector3()
    if (CAPS.test(name)) delta.set(p0.x < 0 ? -.33 : .33, -.04, .5)
    const part = parts[name] = { node, name, p0, q0, delta, q5: q5 ? new THREE.Quaternion().fromArray(q5).normalize() : q0.clone(), mats: [], phase: meshes.length * 1.7 }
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
        if (mat.name === 'Mat_Button_ClearCaps') { m.castShadow = false; mat.roughness = 0.18; mat.envMapIntensity = 2.2; hold = null; m.renderOrder = 2 } else edge(mat)
      }
      meshes.push({ m, mat, hold })
    })
  }

  /* Lights that live in the slit around the touchpad and travel with the light bar. */
  const slit = []
  for (const x of [-.41, .41]) for (const [y, z] of [[.2, .335], [.36, .335], [.52, .315]]) {
    const l = new THREE.PointLight(0xffffff, 0, .7, 2)
    l.position.set(x, y, z)
    scene.add(l); slit.push({ l, p: l.position.clone() })
  }

  /* ---------------------------------------------------------------- state at time t */
  const state = { boom: 0, l2: 0, r2: 0, k: 0, color: new THREE.Color(), level: 1 }
  const ice = new THREE.Color() // light thrown on the white shell: icier than the bar, or it reads as violet
  const viewY = (t) => { const [az, el] = view(t); return -Math.cos(az * Math.PI / 180) * Math.cos(el * Math.PI / 180) }
  const kicks = [[C.micOn, .5], [C.copy, .5], ...C.r1.map((t) => [t, .6]), [C.punch, 1.8], [C.clasp, 1.4]]
  const tap = (t, at, down = .08, up = .12) => t < at - down ? 0 : t < at ? smooth(t, at - down, at) : 1 - smooth(t, at + .05, at + .05 + up)
  const e = new THREE.Euler(), q = new THREE.Quaternion(), v = new THREE.Vector3()
  const boomOf = (t) => t < C.boom || t >= C.clasp ? 0 : t >= C.close ? 1 - ramp(t, C.close, C.clasp) ** 3 : 1 - (1 - ramp(t, C.boom, C.boomEnd)) ** 4

  function pose(t) {
    /* light bar: idle breathing, or the real voice while the microphone is open */
    const open = t >= C.micOn && t < C.micOff
    const v0 = open ? envelope(t) : 0, k = v0 * v0 * (3 - 2 * v0)
    state.k = k
    state.color.setRGB(0, mix(77, 220, k) / 255, 1, THREE.SRGBColorSpace)
    const boom = state.boom = boomOf(t)
    state.level = t < 1.3 ? mix(.5, 1, smooth(t, 0, 1.2)) : t > C.shrink ? .8 + .2 * Math.cos((t - C.poster) / (C.total - C.poster) * 2 * Math.PI) : 1
    const flash = t >= C.clasp ? Math.exp(-(t - C.clasp) / .13) : 0
    bar.emissive.copy(state.color)
    bar.emissiveIntensity = (2.2 + 1.8 * k) * state.level * (1 + .5 * boom + 1.2 * flash)
    parts.Lightbar.glowMat.color.copy(state.color).multiplyScalar(bar.emissiveIntensity)
    const behind = smooth(viewY(t), -.1, .35)
    front.intensity = .75 * behind; front.position.copy(B)
    key.intensity = 1.3 * (1 + .3 * boom); dome.intensity = .42 * (1 + .6 * boom)
    ice.setRGB(.05, mix(.45, .72, k), 1)
    for (const r of rims) { r.color.copy(ice).lerp(WHITE, .35); r.intensity = (1.2 + 1.4 * k + 1.2 * boom) * mix(1, .35, behind) * state.level }
    uRimColor.value.copy(state.color).lerp(PALE, .4)
    uRim.value = .55 * boom + 2.4 * flash

    /* controls */
    let l2, r2
    if (t < C.micOn) l2 = .35 * ramp(t, C.l2Start, C.micOn) ** 1.4
    else if (t < C.l2Up) l2 = mix(.35, .55, smooth(t, C.micOn, C.micOn + .5))
    else l2 = .55 * (1 - smooth(t, C.l2Up, C.l2Up + .22))
    if (t < C.wall) r2 = .6 * smooth(t, C.r2Start, C.wall)
    else if (t < C.punch) r2 = .6 + .015 * Math.sin((t - C.wall) * 34)
    else r2 = mix(.61, 1, ramp(t, C.punch, C.punch + 2 / 30)) * (1 - smooth(t, C.boom, C.boom + .3))
    state.l2 = l2; state.r2 = r2
    const press = {
      Bumper_L1: smooth(t, C.l1 - .08, C.l1) * (1 - smooth(t, C.l1Up, C.l1Up + .12)),
      Bumper_R1: Math.max(...C.r1.map((a) => tap(t, a, .1, .12))), Button_Cross: tap(t, C.copy, .07, .3),
    }
    for (const p of Object.values(parts)) {
      const n = p.node, d = press[p.name] ?? 0
      n.position.copy(p.p0).addScaledVector(p.delta, boom)
      if (boom > 0 && p.name !== 'Body_Core') n.position.z += .010 * boom * Math.sin(t / 3.2 * 2 * Math.PI + p.phase)
      n.quaternion.copy(p.q0).slerp(p.q5, boom)
      if (p.name === 'Trigger_L2') n.quaternion.multiply(q.setFromEuler(e.set(PULL * l2, 0, 0)))
      if (p.name === 'Trigger_R2') n.quaternion.multiply(q.setFromEuler(e.set(PULL * r2, 0, 0)))
      if (p.name.startsWith('Bumper')) { n.position.y -= .016 * d; n.position.z -= .01 * d } else n.position.z -= .014 * d
      const lit = p.name === 'Trigger_L2' ? l2 * .05 : p.name === 'Trigger_R2' ? r2 * .05 : p.name.startsWith('Bumper') ? d * .4 : d * .9
      for (const m of p.mats) { m.emissive.setRGB(.08, .36, 1); m.emissiveIntensity = lit * (m.name === 'Mat_Button_ClearCaps' ? 1.6 : 1) }
    }

    /* whole body: ring-down of each haptic hit, and a fine tremble while R2 leans on the wall */
    haptic.position.set(0, 0, 0)
    for (const [at, amp] of kicks) if (t >= at && t < at + .3) {
      const a = .009 * amp * Math.exp(-(t - at) / .04) * Math.cos((t - at) * 150)
      haptic.position.y += a; haptic.position.z -= .8 * a
    }
    if (t >= C.wall && t < C.punch) { haptic.position.x += .002 * Math.sin(t * 171); haptic.position.y += .002 * Math.sin(t * 203 + 1) }

    const off = v.copy(parts.Lightbar.node.position).sub(parts.Lightbar.p0)
    for (const s of slit) {
      s.l.position.copy(s.p).add(off).add(haptic.position)
      s.l.color.copy(ice)
      s.l.intensity = .02 * (1 + 1.6 * k) * state.level * (1 + 3.2 * boom + 2 * flash)
    }
    /* opening sweep: a strip light crossing the four face buttons from left to right */
    const u = ramp(t, 0, 1.6)
    sweep.position.set(mix(-.9, 2.2, u), .9, 1.5); sweep.lookAt(mix(-.2, 1.3, u), .28, .3)
    sweep.intensity = 4 * Math.sin(Math.PI * u)
  }
  const WHITE = new THREE.Color(1, 1, 1), PALE = new THREE.Color(.25, .6, 1)

  /* ---------------------------------------------------------------- camera */
  const camera = new THREE.PerspectiveCamera(30, W / H, .1, 60)
  camera.matrixAutoUpdate = false
  const R = new THREE.Vector3(), U = new THREE.Vector3(), B = new THREE.Vector3(0, 0, 1), P = new THREE.Vector3(), focus = new THREE.Vector3(.44, .28, .32)
  function aim(t, jx = 0, jy = 0, lx = 0, ly = 0) {
    let [az, el, d, tx, ty, tz, fov, roll, sx, sy] = view(t)
    if (t >= C.shrink) sy += 500 * (1 - outCubic(ramp(t, C.shrink, C.poster + .2))) // rises into the closing picture from below the frame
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
    m[8] += 2 * jx / (W * scale) - lx * m[0] / depth - 2 * sx / W
    m[9] += 2 * jy / (H * scale) - ly * m[5] / depth + 2 * sy / H
    camera.projectionMatrixInverse.copy(camera.projectionMatrix).invert()
    camera.matrix.makeBasis(R, U, B).setPosition(P)
    camera.matrixWorldNeedsUpdate = true
    camera.updateMatrixWorld(true)
    return [sx, sy]
  }

  /* ---------------------------------------------------------------- targets and full-screen passes */
  const target = (w, h, type = THREE.HalfFloatType, msaa = 0, depth = false) => new THREE.WebGLRenderTarget(Math.ceil(w), Math.ceil(h), { type, samples: msaa, depthBuffer: depth })
  const w = W * scale, h = H * scale, LEVELS = 6
  const rtScene = target(w, h, THREE.HalfFloatType, 4, true), rtBar = target(W / 2, H / 2, THREE.HalfFloatType, 4, true)
  const acc = target(w, h, THREE.FloatType), accBar = target(W / 2, H / 2, THREE.FloatType)
  const blurA = [], blurB = []
  for (let i = 0; i < LEVELS; i++) { blurA.push(target(W / 2 / 2 ** i, H / 2 / 2 ** i)); blurB.push(target(W / 2 / 2 ** i, H / 2 / 2 ** i)) }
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

  // Through a 2D canvas: WebGL ignores the display profile inside a macOS screenshot, a canvas converts it to sRGB.
  const pic = await createImageBitmap(await (await fetch(screenshot)).blob())
  if (pic.width !== 1600 || pic.height !== 1147) throw new Error(`${screenshot}: expected 1600x1147`)
  const flat = new OffscreenCanvas(1600, 1147)
  flat.getContext('2d').drawImage(pic, 0, 0)
  const uiTex = new THREE.CanvasTexture(flat)
  uiTex.colorSpace = THREE.SRGBColorSpace; uiTex.anisotropy = aniso
  const out = shader({
    tScene: { value: acc.texture }, tUi: { value: uiTex }, ...Object.fromEntries(blurB.map((b, i) => [`b${i}`, { value: b.texture }])),
    size: { value: new THREE.Vector2(W, H) }, model: { value: 1 }, bloom: { value: .9 }, seed: { value: 0 },
    ui: { value: new THREE.Vector3() }, uiOpen: { value: 0 }, uiFrom: { value: new THREE.Vector2() }, uiOver: { value: 0 }, halo: { value: new THREE.Vector3(640, 360, 1) },
  }, `
    varying vec2 vUv;
    uniform sampler2D tScene, tUi, b0, b1, b2, b3, b4, b5;
    uniform vec2 size, uiFrom; uniform float model, bloom, seed, uiOpen, uiOver; uniform vec3 ui, halo;
    float hash(vec2 p){ vec3 q = fract(vec3(p.xyx) * .1031); q += dot(q, q.yzx + 33.33); return fract((q.x + q.y) * q.z); }
    vec3 lin(vec3 c){ return mix(c / 12.92, pow((c + .055) / 1.055, vec3(2.4)), step(.04045, c)); }
    vec3 enc(vec3 c){ c = clamp(c, 0., 1.); return mix(c * 12.92, 1.055 * pow(c, vec3(1. / 2.4)) - .055, step(.0031308, c)); }
    // Khronos PBR Neutral, the same curve as THREE.NeutralToneMapping
    vec3 neutral(vec3 c){ float x = min(c.r, min(c.g, c.b)), o = x < .08 ? x - 6.25 * x * x : .04; c -= o;
      float p = max(c.r, max(c.g, c.b)); if (p < .76) return c; float n = 1. - .24 * .24 / (p + .24 - .76); c *= n / p;
      return mix(c, vec3(n), 1. - 1. / (.15 * (p - n) + 1.)); }
    void main(){
      vec2 px = vec2(vUv.x, 1. - vUv.y) * size, g = (px - halo.xy) / vec2(520., 380.);
      vec3 col = lin(vec3(5., 7., 12.) / 255.) + lin(vec3(11., 42., 94.) / 255.) * exp(-dot(g, g)) * .6 * halo.z;
      /* the app window, premultiplied; ui = origin xy + scale of the full 1600x1147 picture */
      vec4 win = vec4(0.);
      if (uiOpen > 0.) {
        vec2 q = (px - ui.xy) / ui.z;
        for (int i = 0; i < 4; i++) { vec2 u = (q + (vec2(mod(float(i), 2.), floor(float(i) / 2.)) - .5) * .25 / ui.z) / vec2(1600., 1147.); vec4 c = texture2D(tUi, vec2(u.x, 1. - u.y), -.5); win += vec4(c.rgb * c.a, c.a) * .25; }
        vec2 inb = step(vec2(0.), q) * step(q, vec2(1600., 1147.));
        win *= inb.x * inb.y * smoothstep(0., 1., (uiOpen * 1500. - length((px - uiFrom) / vec2(1.35, 1.))) / 260.);
      }
      col = mix(col, col * (1. - win.a) + win.rgb, 1. - uiOver);
      vec4 s = texture2D(tScene, vUv) * model;
      col = neutral(s.rgb / max(s.a, 1e-4)) * s.a + col * (1. - s.a);
      vec3 b = texture2D(b0, vUv).rgb * .55 + texture2D(b1, vUv).rgb * .8 + texture2D(b2, vUv).rgb * .9 + texture2D(b3, vUv).rgb * .9 + texture2D(b4, vUv).rgb * .8 + texture2D(b5, vUv).rgb * .6;
      col = 1. - (1. - clamp(col, 0., 1.)) * exp(-b * bloom);
      col = mix(col, col * (1. - win.a) + win.rgb, uiOver);
      float dn = hash(gl_FragCoord.xy + seed * 17.13) + hash(gl_FragCoord.xy * 1.3 + seed * 7.7 + 91.) - 1.;
      gl_FragColor = vec4(enc(col) + dn * 1.2 / 255., 1.);
    }`)

  /* ---------------------------------------------------------------- sample set: R2 low-discrepancy sequence, the same for every frame */
  const seq = (i, a) => (0.5 + i * a) % 1
  const disk = (u, r) => [Math.sqrt(r) * Math.cos(2 * Math.PI * u), Math.sqrt(r) * Math.sin(2 * Math.PI * u)]
  const SET = Array.from({ length: samples }, (_, i) => ({
    px: [seq(i + 1, .7548776662) - .5, seq(i + 1, .5698402910) - .5], lens: disk(seq(i + 1, .8191725134), seq(i + 1, .6710436067)),
    sky: disk(seq(i + 1, .6180339887), (i + .5) / samples), key: disk(seq(i + 1, .4142135624), seq(i + 1, .7320508076)),
    time: ((i * 13) % samples + .5) / samples, // decorrelated from the sky ring (samples must not be a multiple of 13)
  }))

  function render(frame) {
    const t = frame / C.FPS
    const hidden = t >= C.ui + .35 && t < C.shrink // the app window covers the model
    const appear = t < C.ui + .35 ? 1 - ramp(t, C.ui + .1, C.ui + .35) : 1
    const lensK = .012 * (1 - smooth(t, 1.1, 2.2))
    for (const rt of [acc, accBar]) { renderer.setRenderTarget(rt); renderer.clear() }
    if (!hidden) SET.forEach((s, i) => {
      const time = t + s.time * .5 / C.FPS
      aim(time, s.px[0], s.px[1], s.lens[0] * lensK, s.lens[1] * lensK)
      pose(time)
      key.position.set(-4 + s.key[0], -2 + s.key[1], 6)
      dome.position.set(s.sky[0] * 7, s.sky[1] * 7, Math.sqrt(Math.max(.02, 1 - s.sky[0] ** 2 - s.sky[1] ** 2)) * 7)
      renderer.shadowMap.autoUpdate = true
      addMat.uniforms.w.value = 1 / samples
      renderer.setRenderTarget(rtScene); renderer.render(scene, camera)
      addMat.uniforms.t.value = rtScene.texture; pass(addMat, acc, false)
      renderer.shadowMap.autoUpdate = false
      if (i % 2 === 0) {
        /* light bar alone, hidden by whatever stands in front of it: only this glows */
        addMat.uniforms.w.value = 1 / Math.ceil(samples / 2)
        for (const x of meshes) { if (x.hold) x.m.material = x.hold; else x.m.visible = false }
        const env = scene.environment; scene.environment = null
        renderer.setRenderTarget(rtBar); renderer.render(scene, camera)
        scene.environment = env
        for (const x of meshes) { x.m.material = x.mat; x.m.visible = true }
        addMat.uniforms.t.value = rtBar.texture; pass(addMat, accBar, false)
      }
    })
    for (let i = 0, src = accBar.texture; i < LEVELS; i++) { blur(src, blurA[i], blurB[i]); src = blurB[i].texture }

    const [sx, sy] = aim(t)
    pose(t)
    const o = out.uniforms, flash = t >= C.clasp && t < C.shrink ? Math.exp(-(t - C.clasp) / .2) : 0
    o.model.value = hidden ? 0 : appear
    o.bloom.value = .85 * (hidden ? 0 : appear) * (1 + 1.2 * flash)
    o.seed.value = frame
    o.halo.value.set(640 + sx, 360 + sy, 1 + .5 * state.k)
    const zoom = smooth(t, C.shrink, C.shrink + .45), sc = Math.exp(mix(Math.log(.95), Math.log(.47), zoom)), f = (.95 - sc) / (.95 - .47)
    o.ui.value.set(mix(-181, 536, f) - 80 * sc, mix(120, 96, f) - 53 * sc, sc)
    o.uiOpen.value = outCubic(ramp(t, C.ui, C.ui + .36)); o.uiOver.value = t < C.shrink ? 1 : 0
    o.uiFrom.value.fromArray(project('Lightbar'))
    pass(out, null)
  }

  /** Where a part sits in the picture, in 1280x720 pixels. */
  function project(name) {
    const p = new THREE.Vector3()
    parts[name].node.updateWorldMatrix(true, false)
    parts[name].node.localToWorld(p).project(camera)
    return [(p.x + 1) / 2 * W, (1 - p.y) / 2 * H]
  }
  return { render, state, renderer }
}
