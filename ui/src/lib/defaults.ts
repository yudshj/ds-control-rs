import type {
  Action, AudioDriverStatus, Binding, GestureKind, HapticCue, InputId, LiveStatus, Preferences, Profile, ProfilesConfig, TriggerEffectConfig,
} from './api'

export const LIGHT_DEFAULTS: Preferences['light'] = {
  enabled: true,
  idle_color: [0, 77, 255],
  voice_color: [0, 220, 255],
  paused_color: [255, 115, 0],
  voice_reactive: true,
  breathe: true,
  player_leds: true,
  mic_led_sync: true,
  low_battery_percent: 20,
}

export const DEFAULT_PREFERENCES: Preferences = {
  language: 'system',
  launch_at_login: false,
  minimize_to_tray: true,
  mic_policy: {
    mode: 'binding_and_smart',
    tail_ms: 400,
    allow_external_apps: true,
    auto_switch_default_input: false,
    excluded_processes: ['System Settings', 'SystemPreferences', 'com.apple.systempreferences', 'ControlCenter'],
  },
  haptic_enabled: true,
  haptic_gain: 1,
  cursor_boost_enabled: true,
  cursor_boost_scale: 2,
  bt_speaker_enabled: false,
  idle_power_off_enabled: true,
  idle_power_off_minutes: 10,
  light: LIGHT_DEFAULTS,
}

export const DEFAULT_THRESHOLD = { l2: 0.35, r2: 0.9 } as const

export const EFFECT_DEFAULTS: { [M in TriggerEffectConfig['mode']]: Extract<TriggerEffectConfig, { mode: M }> } = {
  off: { mode: 'off' },
  linear: { mode: 'linear', start: 1, strength: 2 },
  weapon: { mode: 'weapon', start: 3, end: 6, strength: 8 },
  multi_zone: { mode: 'multi_zone', strengths: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0] },
  vibration: { mode: 'vibration', position: 2, amplitude: 6, frequency: 30 },
}

function bind(id: string, input: InputId, gesture: GestureKind, action: Action, haptic: HapticCue | null = null, extra: Partial<Binding> = {}): Binding {
  return { id, input, chord_with: null, gesture, trigger_threshold: null, action, open_mic: false, haptic, ...extra }
}
const key = (name: string, ...modifiers: string[]): Action => ({ kind: 'key_tap', key: name, modifiers })
const l1 = (id: string, chord_with: InputId, action: Action) => bind(id, 'l1', 'chord', action, 'tap_confirm', { chord_with })

export const APP_SWITCHER_BINDING = bind('default-l1-r1-app-switcher', 'l1', 'chord', { kind: 'app_switcher' }, 'scroll_tick', { chord_with: 'r1' })

/** Editing and navigation while L1 is held; also offered as a one-click template. */
export const L1_LAYER_BINDINGS: Binding[] = [
  l1('default-l1-cross-copy', 'cross', key('C', 'cmd')),
  l1('default-l1-circle-paste', 'circle', key('V', 'cmd')),
  l1('default-l1-square-cut', 'square', key('X', 'cmd')),
  l1('default-l1-triangle-select-all', 'triangle', key('A', 'cmd')),
  l1('default-l1-dpad-left-back', 'dpad_left', { kind: 'mouse_click', button: 'back' }),
  l1('default-l1-dpad-right-forward', 'dpad_right', { kind: 'mouse_click', button: 'forward' }),
  l1('default-l1-dpad-down-undo', 'dpad_down', key('Z', 'cmd')),
  l1('default-l1-dpad-up-redo', 'dpad_up', key('Z', 'shift', 'cmd')),
]

/** Mirrors `default_bindings()` in ds-core; the browser preview starts from it. */
export const DEFAULT_PROFILE: Profile = {
  left_trigger: { ...EFFECT_DEFAULTS.linear },
  right_trigger: { ...EFFECT_DEFAULTS.weapon },
  stick_mouse: { enabled: true, sensitivity: 1200, deadzone: 0.12, acceleration: 1.8, scroll_speed: 12, natural_scroll: true },
  touchpad: { enabled: true, sensitivity: 1, split_click: true },
  bindings: [
    bind('default-l2-fn', 'l2', 'hold', { kind: 'key_hold', key: 'Fn', modifiers: [] }, 'mic_open', { trigger_threshold: 0.35, open_mic: true }),
    bind('default-r2-return', 'r2', 'tap', key('Return'), 'wall_click', { trigger_threshold: 0.9 }),
    bind('default-cross-left-click', 'cross', 'hold', { kind: 'mouse_hold', button: 'left' }, 'tap_confirm'),
    bind('default-circle-right-click', 'circle', 'tap', { kind: 'mouse_click', button: 'right' }, 'tap_confirm'),
    bind('default-square-backspace', 'square', 'tap', key('Backspace'), 'tap_confirm'),
    bind('default-triangle-space', 'triangle', 'tap', key('Space'), 'tap_confirm'),
    bind('default-r1-escape', 'r1', 'tap', key('Escape'), 'tap_confirm'),
    APP_SWITCHER_BINDING,
    ...L1_LAYER_BINDINGS,
    bind('default-dpad-up', 'dpad_up', 'tap', key('ArrowUp')),
    bind('default-dpad-down', 'dpad_down', 'tap', key('ArrowDown')),
    bind('default-dpad-left', 'dpad_left', 'tap', key('ArrowLeft')),
    bind('default-dpad-right', 'dpad_right', 'tap', key('ArrowRight')),
    bind('default-touchpad-left-click', 'touchpad_left', 'tap', { kind: 'mouse_click', button: 'left' }, 'tap_confirm'),
    bind('default-touchpad-right-click', 'touchpad_right', 'tap', { kind: 'mouse_click', button: 'right' }, 'tap_confirm'),
    bind('default-mute-toggle-mic', 'mute', 'tap', { kind: 'toggle_mic' }, 'mic_open'),
    bind('default-ps-toggle-desktop', 'ps', 'hold', { kind: 'toggle_desktop' }, 'profile_switch'),
  ],
}

export const DEFAULT_PROFILES: ProfilesConfig = { global: DEFAULT_PROFILE, apps: [] }

export const EMPTY_STATUS: LiveStatus = {
  connected: false,
  transport: null,
  dual_link_bt_coils: false,
  battery: 0,
  charging: false,
  fast_link_7_5ms: false,
  desktop_enabled: false,
  active_profile_name: '',
  front_app_bundle_id: null,
  passthrough_active: false,
  mic_open: false,
  mic_reason: '',
  hal_lease_active: false,
  voice_level: 0,
  lightbar_rgb: [0, 0, 0],
  left_x: 0,
  left_y: 0,
  right_x: 0,
  right_y: 0,
  l2: 0,
  r2: 0,
  pressed_buttons: [],
}

export const EMPTY_DRIVER: AudioDriverStatus = {
  helper_installed: false,
  helper_connected: false,
  hal_plugin_installed: false,
  legacy_driver_detected: false,
  legacy_details: [],
  current_default_input: null,
  dualsense_mic_available: false,
}
