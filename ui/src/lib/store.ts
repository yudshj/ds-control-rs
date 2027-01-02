import { useSyncExternalStore } from 'react'
import { api, errorMessage, listenStatus } from './api'
import type { AppProfile, AudioDriverStatus, ConfigBundle, LiveStatus, PermissionStatus, Preferences, Profile, ProfilesConfig } from './api'
import { DEFAULT_PREFERENCES, DEFAULT_PROFILES, EMPTY_DRIVER, EMPTY_STATUS } from './defaults'
import { cachedLanguage, rememberLanguage } from './lang'

function createStore<S extends object>(initial: S) {
  let state = initial
  const listeners = new Set<() => void>()
  const subscribe = (fn: () => void) => {
    listeners.add(fn)
    return () => void listeners.delete(fn)
  }
  return {
    get: () => state,
    set(patch: Partial<S>) {
      state = { ...state, ...patch }
      listeners.forEach((fn) => fn())
    },
    subscribe,
    /** Selectors must return a primitive or a reference already held in state. */
    use<R>(select: (s: S) => R): R {
      return useSyncExternalStore(subscribe, () => select(state))
    },
  }
}

export type Route = 'overview' | 'bindings' | 'feel' | 'audio' | 'settings'
export interface Toast {
  id: number
  tone: 'ok' | 'bad'
  zh: string
  en: string
}

interface AppState {
  phase: 'loading' | 'ready' | 'failed'
  failure: string
  route: Route
  prefs: Preferences
  profiles: ProfilesConfig
  driver: AudioDriverStatus
  permissions: PermissionStatus
  /** Bundle ID of the app profile being edited; null edits the global profile. */
  editing: string | null
  /** Binding to expand when the Bindings page opens. */
  openBinding: string | null
  /** Last foreground app that is not DS Control itself. */
  lastFrontApp: string | null
  toasts: Toast[]
}

export const app = createStore<AppState>({
  phase: 'loading',
  failure: '',
  route: 'overview',
  prefs: { ...DEFAULT_PREFERENCES, language: cachedLanguage() },
  profiles: DEFAULT_PROFILES,
  driver: EMPTY_DRIVER,
  permissions: { accessibility: false, input_monitoring: false },
  editing: null,
  openBinding: null,
  lastFrontApp: null,
  toasts: [],
})

/** Kept apart from `app`: this one changes about 30 times a second. */
export const live = createStore<LiveStatus>(EMPTY_STATUS)

/* ---------------------------- toasts ---------------------------- */

let toastId = 0
export function toast(tone: Toast['tone'], zh: string, en = zh) {
  const id = ++toastId
  app.set({ toasts: [...app.get().toasts.slice(-2), { id, tone, zh, en }] })
  setTimeout(() => dismissToast(id), tone === 'bad' ? 7000 : 2800)
}
export function dismissToast(id: number) {
  app.set({ toasts: app.get().toasts.filter((x) => x.id !== id) })
}

/** Runs a command; failures always reach the user. Returns undefined on failure. */
export async function attempt<R>(work: () => Promise<R>): Promise<R | undefined> {
  try {
    return await work()
  } catch (error) {
    toast('bad', errorMessage(error))
    return undefined
  }
}

/* ---------------------------- saving ---------------------------- */

/** Coalesces rapid edits (slider drags) and never runs two saves at once. */
class Saver {
  private timer: ReturnType<typeof setTimeout> | undefined
  private dirty = false
  private running: Promise<void> | null = null
  private readonly save: () => Promise<void>
  private readonly reload: () => Promise<void>

  constructor(save: () => Promise<void>, reload: () => Promise<void>) {
    this.save = save
    this.reload = reload
  }
  get pending() {
    return this.dirty || this.running !== null
  }
  touch() {
    this.dirty = true
    clearTimeout(this.timer)
    this.timer = setTimeout(() => void this.flush(), 160)
  }
  async flush(): Promise<void> {
    clearTimeout(this.timer)
    if (this.running) await this.running
    if (!this.dirty) return
    this.dirty = false
    this.running = this.save()
      .catch(async (error: unknown) => {
        const message = errorMessage(error)
        toast('bad', `未能保存：${message}`, `Couldn’t save: ${message}`)
        // Show what is really stored, unless the user has already edited again.
        if (!this.dirty) await this.reload().catch(() => undefined)
      })
      .finally(() => {
        this.running = null
      })
    await this.running
    if (this.dirty) await this.flush()
  }
}

const prefsSaver = new Saver(
  () => api.savePreferences(app.get().prefs),
  async () => setPrefs(await api.getPreferences()),
)
const profilesSaver = new Saver(
  () => api.saveProfiles(app.get().profiles),
  async () => setProfiles(await api.getProfiles()),
)

function setPrefs(prefs: Preferences) {
  rememberLanguage(prefs.language)
  app.set({ prefs })
}

function setProfiles(profiles: ProfilesConfig) {
  const { editing } = app.get()
  app.set({ profiles, editing: profiles.apps.some((a) => a.bundle_id === editing) ? editing : null })
}

export function updatePrefs(patch: Partial<Preferences>) {
  setPrefs({ ...app.get().prefs, ...patch })
  prefsSaver.touch()
}
export const updateLight = (patch: Partial<Preferences['light']>) => updatePrefs({ light: { ...app.get().prefs.light, ...patch } })
export const updateMicPolicy = (patch: Partial<Preferences['mic_policy']>) =>
  updatePrefs({ mic_policy: { ...app.get().prefs.mic_policy, ...patch } })

export function updateProfiles(next: ProfilesConfig) {
  setProfiles(next)
  profilesSaver.touch()
}
export function updateApp(bundleId: string, patch: Partial<AppProfile>) {
  const { profiles } = app.get()
  updateProfiles({ ...profiles, apps: profiles.apps.map((a) => (a.bundle_id === bundleId ? { ...a, ...patch } : a)) })
}

export interface EditTarget {
  /** null when editing the global profile */
  app: AppProfile | null
  /** What applies: the app's own profile, or the global one it inherits. */
  profile: Profile
  inherited: boolean
}

function resolveTarget(profiles: ProfilesConfig, editing: string | null): EditTarget {
  const found = profiles.apps.find((a) => a.bundle_id === editing) ?? null
  return { app: found, profile: found?.override_profile ?? profiles.global, inherited: found !== null && found.override_profile === null }
}

export function useEditTarget(): EditTarget {
  const profiles = app.use((s) => s.profiles)
  const editing = app.use((s) => s.editing)
  return resolveTarget(profiles, editing)
}

/** Edits the selected profile. An inheriting app is read-only until it gets its own copy. */
export function updateProfile(change: (p: Profile) => Partial<Profile>) {
  const { profiles, editing } = app.get()
  const target = resolveTarget(profiles, editing)
  if (target.inherited) return
  const next = { ...target.profile, ...change(target.profile) }
  if (target.app) updateApp(target.app.bundle_id, { override_profile: next })
  else updateProfiles({ ...profiles, global: next })
}

export async function flushSaves() {
  await Promise.all([prefsSaver.flush(), profilesSaver.flush()])
}

export function applyBundle(bundle: ConfigBundle) {
  setPrefs(bundle.preferences)
  setProfiles(bundle.profiles)
}

/* ------------------------- live commands ------------------------ */

async function refreshLive() {
  live.set(await api.getLiveStatus())
}
export const setDesktop = (enabled: boolean) => attempt(() => api.setDesktopEnabled(enabled).then(refreshLive))
export const setMic = (open: boolean) => attempt(() => api.setManualMic(open).then(refreshLive))

export async function refreshDriver() {
  const driver = await api.getAudioDriverStatus()
  app.set({ driver })
}
export async function refreshPermissions() {
  const next = await api.getPermissions()
  const now = app.get().permissions
  if (next.accessibility !== now.accessibility || next.input_monitoring !== now.input_monitoring) app.set({ permissions: next })
}

/* ---------------------------- startup --------------------------- */

function receiveLive(status: LiveStatus) {
  live.set(status)
  const front = status.front_app_bundle_id
  if (front && front !== 'com.hanyd.ds-control' && front !== app.get().lastFrontApp) app.set({ lastFrontApp: front })
}

export async function load() {
  app.set({ phase: 'loading', failure: '' })
  try {
    const [prefs, profiles] = await Promise.all([api.getPreferences(), api.getProfiles()])
    setPrefs(prefs)
    setProfiles(profiles)
    app.set({ phase: 'ready' })
  } catch (error) {
    app.set({ phase: 'failed', failure: errorMessage(error) })
    return
  }
  // Secondary facts: a failure here must not block the window.
  void attempt(refreshDriver)
  void attempt(refreshPermissions)
  void attempt(refreshLive)
}

/** Subscribes to controller status and refreshes facts that change outside the app. */
export function connect(): () => void {
  let stop: (() => void) | null = null
  let closed = false
  void attempt(async () => {
    const unlisten = await listenStatus(receiveLive)
    if (closed) unlisten()
    else stop = unlisten
  })
  const onFocus = () => {
    if (app.get().phase !== 'ready') return
    void refreshPermissions().catch(() => undefined)
    void refreshDriver().catch(() => undefined)
    // The tray menu can change preferences while the window is in the background.
    if (!prefsSaver.pending)
      void api.getPreferences().then((p) => {
        if (!prefsSaver.pending) setPrefs(p)
      }, () => undefined)
  }
  const onVisibility = () => {
    const visible = document.visibilityState === 'visible'
    if (!visible) void flushSaves()
    // The backend stops streaming status to a window nobody can see.
    void api.setUiVisible(visible).then(() => (visible ? refreshLive() : undefined)).catch(() => undefined)
  }
  onVisibility()
  window.addEventListener('focus', onFocus)
  document.addEventListener('visibilitychange', onVisibility)
  return () => {
    closed = true
    stop?.()
    window.removeEventListener('focus', onFocus)
    document.removeEventListener('visibilitychange', onVisibility)
  }
}
