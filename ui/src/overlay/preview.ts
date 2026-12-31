import { APP_SWITCHER_BINDING, L1_LAYER_BINDINGS } from '../lib/defaults'
import type { Action, InputId, Language } from '../lib/api'
import type { OverlayBinding, OverlaySnapshot } from './snapshot'

/** Browser preview: `/?lang=en&active=cross&extra=4#overlay`. */
export function previewOverlay(handler: (snapshot: OverlaySnapshot) => void): () => void {
  const query = new URLSearchParams(location.search)
  const extras: [InputId, Action][] = [
    ['l3', { kind: 'key_tap', key: 'S', modifiers: ['cmd'] }],
    ['options', { kind: 'media', key: 'play_pause' }],
    ['r2', { kind: 'key_tap', key: 'Return', modifiers: ['cmd'] }],
    ['mute', { kind: 'toggle_mic' }],
  ]
  const bindings: OverlayBinding[] = [
    ...[APP_SWITCHER_BINDING, ...L1_LAYER_BINDINGS].map((b): OverlayBinding => ({
      id: b.id,
      partner: b.chord_with!,
      slot: b.action.kind === 'app_switcher' ? 'header' : 'diamond',
      action: b.action,
    })),
    ...extras.slice(0, Number(query.get('extra') ?? 0)).map(([partner, action]): OverlayBinding => ({
      id: `extra-${partner}`, partner, slot: 'extra', action,
    })),
  ]
  handler({
    visible: true,
    language: (query.get('lang') ?? 'zh-Hans') as Language,
    active_partners: (query.get('active')?.split(',') ?? []) as InputId[],
    extra_rows: Math.ceil(bindings.filter((b) => b.slot === 'extra').length / 3),
    bindings,
  })
  return () => {}
}
