import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import * as mock from './mock'

/* ------------------------------------------------------------------ *
 * Data model — JSON snake_case, mirroring the Rust `ds-core` types.
 * ------------------------------------------------------------------ */

export type Language = 'system' | 'zh-Hans' | 'en'
export type MicPolicyMode = 'binding_and_smart' | 'follow_hal' | 'manual'

export interface MicPolicyConfig {
  mode: MicPolicyMode
  tail_ms: number // 0..1500, default 400
  allow_external_apps: boolean
  auto_switch_default_input: boolean
  excluded_processes: string[]
}

export interface LightConfig {
  enabled: boolean
  idle_color: [number, number, number]
  voice_color: [number, number, number]
  paused_color: [number, number, number]
  voice_reactive: boolean
  breathe: boolean
  player_leds: boolean
  mic_led_sync: boolean
  low_battery_percent: number
}

export interface Preferences {
  language: Language
  launch_at_login: boolean
  minimize_to_tray: boolean
  mic_policy: MicPolicyConfig
  haptic_enabled: boolean
  haptic_gain: number // 0..1
  cursor_boost_enabled: boolean
  cursor_boost_scale: number // 1.2..4
  bt_speaker_enabled: boolean
  idle_power_off_enabled: boolean
  idle_power_off_minutes: number // whole minutes, 1..240
  light: LightConfig
}

export type TriggerEffectConfig =
  | { mode: 'off' }
  | { mode: 'linear'; start: number; strength: number }
  | { mode: 'weapon'; start: number; end: number; strength: number }
  | { mode: 'multi_zone'; strengths: number[] } // length 10, 0..8
  | { mode: 'vibration'; position: number; amplitude: number; frequency: number }

export interface StickMouseConfig {
  enabled: boolean
  sensitivity: number
  deadzone: number
  acceleration: number
  scroll_speed: number
  natural_scroll: boolean
}

export interface TouchpadConfig {
  enabled: boolean
  sensitivity: number
  split_click: boolean
}

export type InputId =
  | 'cross' | 'circle' | 'square' | 'triangle'
  | 'l1' | 'r1' | 'l2' | 'r2' | 'l3' | 'r3'
  | 'create' | 'options' | 'ps' | 'touchpad' | 'touchpad_left' | 'touchpad_right' | 'mute'
  | 'dpad_up' | 'dpad_down' | 'dpad_left' | 'dpad_right'
  | 'fn_left' | 'fn_right' | 'paddle_left' | 'paddle_right'

export type GestureKind = 'tap' | 'hold' | 'double_tap' | 'chord'
export type HapticCue = 'tap_confirm' | 'scroll_tick' | 'mic_open' | 'mic_close' | 'profile_switch' | 'wall_click' | 'test_pulse'

export type MouseButton = 'left' | 'right' | 'middle' | 'back' | 'forward'

export type Action =
  | { kind: 'key_tap'; key: string; modifiers: string[] }
  | { kind: 'key_hold'; key: string; modifiers: string[] }
  | { kind: 'mouse_click'; button: MouseButton }
  | { kind: 'mouse_hold'; button: MouseButton }
  | { kind: 'media'; key: 'play_pause' | 'next' | 'prev' | 'volume_up' | 'volume_down' | 'mute' }
  | { kind: 'toggle_desktop' }
  | { kind: 'toggle_mic' }
  | { kind: 'app_switcher' } // chord only: hold `input` for ⌘, tap `chord_with` for Tab
  | { kind: 'none' }

export interface Binding {
  id: string
  input: InputId
  chord_with: InputId | null
  gesture: GestureKind
  trigger_threshold: number | null // 0.1..0.98 for l2/r2
  action: Action
  open_mic: boolean
  haptic: HapticCue | null
}

export interface Profile {
  left_trigger: TriggerEffectConfig
  right_trigger: TriggerEffectConfig
  stick_mouse: StickMouseConfig
  touchpad: TouchpadConfig
  bindings: Binding[]
}

export interface AppProfile {
  bundle_id: string
  name: string
  passthrough: boolean
  override_profile: Profile | null
}

export interface ProfilesConfig {
  global: Profile
  apps: AppProfile[]
}

export interface LiveStatus {
  connected: boolean
  transport: 'usb' | 'bluetooth' | null
  dual_link_bt_coils: boolean
  battery: number
  charging: boolean
  fast_link_7_5ms: boolean
  desktop_enabled: boolean
  active_profile_name: string
  front_app_bundle_id: string | null
  passthrough_active: boolean
  mic_open: boolean
  mic_reason: string
  hal_lease_active: boolean
  voice_level: number // 0..1
  lightbar_rgb: [number, number, number]
  left_x: number
  left_y: number
  right_x: number
  right_y: number
  l2: number
  r2: number
  pressed_buttons: string[]
}

export interface AudioDriverStatus {
  helper_installed: boolean
  helper_connected: boolean
  hal_plugin_installed: boolean
  legacy_driver_detected: boolean
  legacy_details: string[]
  current_default_input: string | null
  dualsense_mic_available: boolean
}

export interface PermissionStatus {
  accessibility: boolean
  input_monitoring: boolean
}

export type PermissionKind = 'accessibility' | 'input_monitoring'
export type TriggerSide = 'left' | 'right'

export interface ConfigBundle {
  preferences: Preferences
  profiles: ProfilesConfig
}

/* ------------------------------------------------------------------ *
 * Runtime detection & transport helpers
 * ------------------------------------------------------------------ */

export type RuntimeMode = 'tauri' | 'preview'

export function isTauriEnv(): boolean {
  if (typeof window === 'undefined') return false
  const w = window as unknown as Record<string, unknown>
  return Boolean(
    (w.__TAURI_INTERNALS__ && typeof w.__TAURI_INTERNALS__ === 'object') ||
      (w.__TAURI__ && typeof w.__TAURI__ === 'object'),
  )
}

export function runtimeMode(): RuntimeMode {
  return isTauriEnv() ? 'tauri' : 'preview'
}

export function errorMessage(error: unknown): string {
  if (error instanceof Error) return error.message
  if (typeof error === 'string') return error
  if (error && typeof error === 'object') {
    const record = error as Record<string, unknown>
    if (typeof record.message === 'string') return record.message
    try {
      return JSON.stringify(error)
    } catch {
      /* ignore */
    }
  }
  return String(error)
}

async function call<T>(command: string, args: Record<string, unknown> | undefined, fallback: () => T | Promise<T>): Promise<T> {
  if (!isTauriEnv()) return fallback()
  return invoke<T>(command, args)
}

/* ------------------------------------------------------------------ *
 * Tauri command wrappers (`invoke(...)`) with browser mock fallback.
 * Command names and argument keys match src-tauri exactly.
 * ------------------------------------------------------------------ */

export const api = {
  getPreferences(): Promise<Preferences> {
    return call('get_preferences', undefined, () => mock.mockGetPreferences())
  },
  savePreferences(prefs: Preferences): Promise<void> {
    return call('save_preferences', { prefs }, () => mock.mockSavePreferences(prefs))
  },
  getProfiles(): Promise<ProfilesConfig> {
    return call('get_profiles', undefined, () => mock.mockGetProfiles())
  },
  saveProfiles(profiles: ProfilesConfig): Promise<void> {
    return call('save_profiles', { profiles }, () => mock.mockSaveProfiles(profiles))
  },
  getLiveStatus(): Promise<LiveStatus> {
    return call('get_live_status', undefined, () => mock.mockGetLiveStatus())
  },
  getAudioDriverStatus(): Promise<AudioDriverStatus> {
    return call('get_audio_driver_status', undefined, () => mock.mockGetAudioDriverStatus())
  },
  getPermissions(): Promise<PermissionStatus> {
    return call('get_permissions', undefined, () => mock.mockGetPermissions())
  },
  openPermissionSettings(kind: PermissionKind): Promise<void> {
    return call('open_permission_settings', { kind }, () => mock.mockOpenPermissionSettings(kind))
  },
  setDesktopEnabled(enabled: boolean): Promise<void> {
    return call('set_desktop_enabled', { enabled }, () => mock.mockSetDesktopEnabled(enabled))
  },
  /** Status is streamed only while the window can be seen. */
  setUiVisible(visible: boolean): Promise<void> {
    return call('set_ui_visible', { visible }, () => undefined)
  },
  setManualMic(open: boolean): Promise<void> {
    return call('set_manual_mic', { open }, () => mock.mockSetManualMic(open))
  },
  testHaptic(cue: HapticCue): Promise<void> {
    return call('test_haptic', { cue }, () => mock.mockTestHaptic(cue))
  },
  previewTrigger(side: TriggerSide, effect: TriggerEffectConfig): Promise<void> {
    return call('preview_trigger', { side, effect }, () => mock.mockPreviewTrigger(side, effect))
  },
  powerOffController(): Promise<void> {
    return call('power_off_controller', undefined, () => mock.mockPowerOffController())
  },
  installAudioDriver(): Promise<string> {
    return call('install_audio_driver', undefined, () => mock.mockInstallAudioDriver())
  },
  cleanLegacyDriver(): Promise<string> {
    return call('clean_legacy_driver', undefined, () => mock.mockCleanLegacyDriver())
  },
  resetDefaults(): Promise<ConfigBundle> {
    return call('reset_defaults', undefined, () => mock.mockResetDefaults())
  },
  exportConfigJson(): Promise<string> {
    return call('export_config_json', undefined, () => mock.mockExportConfigJson())
  },
  importConfigJson(json: string): Promise<ConfigBundle> {
    return call('import_config_json', { json }, () => mock.mockImportConfigJson(json))
  },
}

/** Subscribe to `ds://status` (~30 Hz live controller stream). */
export async function listenStatus(handler: (status: LiveStatus) => void): Promise<() => void> {
  if (!isTauriEnv()) return mock.mockListenStatus(handler)
  const unlisten = await listen<LiveStatus>('ds://status', (event) => handler(event.payload))
  return () => {
    try {
      void unlisten()
    } catch {
      /* ignore */
    }
  }
}
