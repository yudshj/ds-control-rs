import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type { Action, InputId, Language } from '../lib/api'

export interface OverlayBinding {
  id: string
  partner: InputId
  slot: 'diamond' | 'header' | 'extra'
  action: Action
}

/** Mirrors `OverlaySnapshot` in ds-core. Every event is a complete snapshot. */
export interface OverlaySnapshot {
  visible: boolean
  language: Language
  active_partners: InputId[]
  extra_rows: number
  bindings: OverlayBinding[]
}

export function listenOverlay(handler: (snapshot: OverlaySnapshot) => void): () => void {
  if (!('__TAURI_INTERNALS__' in window)) {
    let stop: (() => void) | undefined
    void import('./preview').then((m) => (stop = m.previewOverlay(handler)))
    return () => stop?.()
  }
  let disposed = false
  const unlisten = listen<OverlaySnapshot>('ds://l1-overlay', (event) => {
    if (!disposed) handler(event.payload)
  })
  void unlisten.then(() => {
    if (disposed) return
    void invoke<OverlaySnapshot | null>('get_l1_overlay_snapshot')
      .then((snap) => {
        if (!disposed && snap) handler(snap)
      })
      .catch(() => {})
  })
  return () => {
    disposed = true
    void unlisten.then((stop) => stop())
  }
}
