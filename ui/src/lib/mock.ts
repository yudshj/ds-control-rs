/** Browser preview: an in-memory stand-in for the Rust side, with a simulated controller. */
import type {
  AudioDriverStatus, ConfigBundle, HapticCue, InputId, LiveStatus, PermissionKind, PermissionStatus,
  Preferences, Profile, ProfilesConfig, TriggerEffectConfig, TriggerSide,
} from './api'
import { DEFAULT_PREFERENCES, DEFAULT_PROFILE, DEFAULT_PROFILES, EMPTY_STATUS } from './defaults'

const clone = <V>(value: V): V => structuredClone(value)
const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))

const PREVIEW_PROFILES: ProfilesConfig = {
  global: DEFAULT_PROFILE,
  apps: [
    { bundle_id: 'com.apple.Safari', name: 'Safari', passthrough: false, override_profile: null },
    { bundle_id: 'com.valvesoftware.steam', name: 'Steam', passthrough: true, override_profile: null },
  ],
}

/* ------------------------- persistence -------------------------- */

const STORE_KEY = 'ds-control.preview'
function restore(): ConfigBundle {
  try {
    const raw = localStorage.getItem(STORE_KEY)
    if (raw) return checkBundle(JSON.parse(raw))
  } catch {
    /* start fresh */
  }
  return clone({ preferences: DEFAULT_PREFERENCES, profiles: PREVIEW_PROFILES })
}
function persist() {
  try {
    localStorage.setItem(STORE_KEY, JSON.stringify(config))
  } catch {
    /* storage unavailable */
  }
}
function checkBundle(value: unknown): ConfigBundle {
  const v = value as Partial<ConfigBundle> | null
  if (!v?.preferences || !v.profiles?.global || !Array.isArray(v.profiles.apps)) throw new Error('missing "preferences" or "profiles"')
  const p = v.preferences
  return {
    preferences: {
      ...DEFAULT_PREFERENCES,
      ...p,
      mic_policy: { ...DEFAULT_PREFERENCES.mic_policy, ...p.mic_policy },
      light: { ...DEFAULT_PREFERENCES.light, ...p.light },
    },
    profiles: v.profiles,
  }
}
let config = restore()

/* --------------------- preview scenario panel -------------------- */

export interface Scenario {
  link: 'dual' | 'bluetooth' | 'usb' | 'none'
  frontApp: string | null
  legacyDriver: boolean
  driverInstalled: boolean
  accessibility: boolean
  inputMonitoring: boolean
  demo: boolean
}
export const scenario: Scenario = {
  link: 'dual',
  frontApp: null,
  legacyDriver: false,
  driverInstalled: true,
  accessibility: true,
  inputMonitoring: true,
  demo: true,
}

/* ------------------------ simulated pad -------------------------- */

const held = new Set<InputId>()
let manualMic = false
let desktop = true
let lastTouch = -1e9
let micUntil = 0
let level = 0
const analog = { l2: 0, r2: 0 }

/** Pointer presses on the drawing. */
export function mockPress(input: InputId, down: boolean) {
  lastTouch = performance.now()
  if (!down) held.delete(input)
  else {
    held.add(input)
    if (input === 'mute') manualMic = !manualMic
  }
}

function activeProfile(): { name: string; profile: Profile; passthrough: boolean } {
  const found = config.profiles.apps.find((a) => a.bundle_id === scenario.frontApp)
  return { name: found?.name ?? 'Global', profile: found?.override_profile ?? config.profiles.global, passthrough: found?.passthrough ?? false }
}

/** Uneven syllables with pauses between phrases. */
function speech(t: number): number {
  const phrase = Math.max(0, Math.sin(t * 0.9) + 0.55)
  const syllable = Math.abs(Math.sin(t * 7.3) * Math.sin(t * 3.1 + 1))
  return Math.min(1, phrase * (0.25 + syllable * 0.75) * 0.8)
}

function tick(): LiveStatus {
  const now = performance.now()
  const t = now / 1000
  if (scenario.link === 'none') return { ...EMPTY_STATUS, desktop_enabled: desktop, active_profile_name: activeProfile().name }

  const demo = scenario.demo && now - lastTouch > 5000
  const pressed = new Set<InputId>(held)
  const stick = { lx: 0, ly: 0, rx: 0, ry: 0 }
  let l2Target = held.has('l2') ? 1 : 0
  let r2Target = held.has('r2') ? 1 : 0
  if (demo) {
    const c = t % 14
    if (c < 4) {
      const k = Math.sin((c / 4) * Math.PI)
      stick.lx = Math.cos(t * 2.2) * 0.8 * k
      stick.ly = Math.sin(t * 2.2) * 0.8 * k
    } else if (c > 5 && c < 9.5) l2Target = 0.86
    else if (c > 10 && c < 10.7) r2Target = 1
    else if (c > 11.2 && c < 13.4) stick.ry = Math.sin((c - 11.2) * 2.85) * 0.7
    if (c > 4.3 && c < 4.6) pressed.add('cross')
  }
  analog.l2 += (l2Target - analog.l2) * 0.22
  analog.r2 += (r2Target - analog.r2) * 0.22

  const { name, profile, passthrough } = activeProfile()
  const { mic_policy: policy, light } = config.preferences
  const bindingMic = desktop && !passthrough && policy.mode !== 'manual' && profile.bindings.some((b) => {
    if (!b.open_mic) return false
    if (b.input === 'l2' || b.input === 'r2') return analog[b.input] >= (b.trigger_threshold ?? 0.5)
    return pressed.has(b.input)
  })
  if (bindingMic) micUntil = now + policy.tail_ms
  const micOpen = manualMic || bindingMic || now < micUntil
  const reason = bindingMic ? 'binding_hold' : manualMic ? 'manual' : micOpen ? 'tail' : 'none'

  level += ((micOpen ? speech(t) : 0) - level) * 0.35
  if (level < 0.004) level = 0

  let rgb: [number, number, number] = [0, 0, 0]
  if (light.enabled) {
    // Same rules as compute_light() in ds-core.
    const paused = !desktop || passthrough
    if (paused) rgb = light.paused_color
    else if (micOpen && light.voice_reactive) {
      const k = level * level * (3 - 2 * level)
      rgb = light.idle_color.map((v, i) => Math.round(v + (light.voice_color[i] - v) * k)) as [number, number, number]
    } else {
      const k = light.breathe ? 0.7 + 0.3 * Math.sin((t * Math.PI) / 2) : 1
      rgb = light.idle_color.map((v) => Math.round(v * k)) as [number, number, number]
    }
  }
  if (analog.l2 > 0.5) pressed.add('l2')
  if (analog.r2 > 0.5) pressed.add('r2')

  const usb = scenario.link !== 'bluetooth'
  return {
    connected: true,
    transport: usb ? 'usb' : 'bluetooth',
    dual_link_bt_coils: scenario.link === 'dual',
    battery: 78,
    charging: usb,
    fast_link_7_5ms: scenario.link !== 'usb',
    desktop_enabled: desktop,
    active_profile_name: name,
    front_app_bundle_id: scenario.frontApp,
    passthrough_active: passthrough,
    mic_open: micOpen,
    mic_reason: reason,
    hal_lease_active: micOpen,
    voice_level: level,
    lightbar_rgb: rgb,
    left_x: stick.lx,
    left_y: stick.ly,
    right_x: stick.rx,
    right_y: stick.ry,
    l2: Math.round(analog.l2 * 100) / 100,
    r2: Math.round(analog.r2 * 100) / 100,
    pressed_buttons: [...pressed],
  }
}

let latest: LiveStatus = tick()
export function mockListenStatus(handler: (status: LiveStatus) => void): () => void {
  const timer = setInterval(() => handler((latest = tick())), 33)
  return () => clearInterval(timer)
}

/* --------------------------- commands --------------------------- */

export const mockGetPreferences = (): Preferences => clone(config.preferences)
export function mockSavePreferences(prefs: Preferences) {
  config = { ...config, preferences: clone(prefs) }
  persist()
}
export const mockGetProfiles = (): ProfilesConfig => clone(config.profiles)
export function mockSaveProfiles(profiles: ProfilesConfig) {
  config = { ...config, profiles: clone(profiles) }
  persist()
}
export const mockGetLiveStatus = (): LiveStatus => ({ ...latest, desktop_enabled: desktop })

export const mockGetAudioDriverStatus = (): AudioDriverStatus => ({
  helper_installed: scenario.driverInstalled,
  helper_connected: scenario.driverInstalled,
  hal_plugin_installed: scenario.driverInstalled,
  legacy_driver_detected: scenario.legacyDriver,
  legacy_details: scenario.legacyDriver
    ? ['/Library/Audio/Plug-Ins/HAL/DSControlBluetoothAudio.driver', '/Library/LaunchDaemons/com.lunar13737.ds-control.audio.plist']
    : [],
  current_default_input: 'MacBook Pro Microphone',
  dualsense_mic_available: scenario.driverInstalled && scenario.link !== 'none',
})
export const mockGetPermissions = (): PermissionStatus => ({
  accessibility: scenario.accessibility,
  input_monitoring: scenario.inputMonitoring,
})
export function mockOpenPermissionSettings(kind: PermissionKind) {
  // Pretend the user granted it a moment later.
  setTimeout(() => {
    if (kind === 'accessibility') scenario.accessibility = true
    else scenario.inputMonitoring = true
  }, 1200)
}
export function mockSetDesktopEnabled(enabled: boolean) {
  desktop = enabled
}
export function mockSetManualMic(open: boolean) {
  manualMic = open
  if (!open) micUntil = 0
  latest = { ...latest, mic_open: open }
}
export function mockTestHaptic(_cue: HapticCue) {}
export function mockPreviewTrigger(side: TriggerSide, _effect: TriggerEffectConfig) {
  const input = side === 'left' ? 'l2' : 'r2'
  mockPress(input, true)
  setTimeout(() => mockPress(input, false), 900)
}
export async function mockPowerOffController(): Promise<void> {
  if (scenario.link !== 'bluetooth') {
    throw new Error('仅蓝牙连接时支持关闭手柄电源，有线连接请直接拔下 USB 线')
  }
  await wait(240)
  scenario.link = 'none'
  latest = { ...latest, connected: false, transport: null, dual_link_bt_coils: false, fast_link_7_5ms: false, mic_open: false }
}
export async function mockInstallAudioDriver(): Promise<string> {
  await wait(1400)
  scenario.driverInstalled = true
  return 'DSControlNextAudio.driver installed'
}
export async function mockCleanLegacyDriver(): Promise<string> {
  await wait(1100)
  scenario.legacyDriver = false
  return 'com.lunar13737.ds-control removed'
}
export function mockResetDefaults(): ConfigBundle {
  config = clone({ preferences: DEFAULT_PREFERENCES, profiles: DEFAULT_PROFILES })
  persist()
  return clone(config)
}
export const mockExportConfigJson = (): string => JSON.stringify(config, null, 2)
export function mockImportConfigJson(json: string): ConfigBundle {
  config = checkBundle(JSON.parse(json))
  persist()
  return clone(config)
}
