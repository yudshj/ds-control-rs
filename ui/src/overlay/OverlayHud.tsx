import { useEffect, useState } from 'react'
import { GLYPH_PATHS, GLYPH_TEXT } from '../components/InputGlyph'
import type { InputId } from '../lib/api'
import type { T } from '../lib/i18n'
import { resolveLanguage } from '../lib/lang'
import { hudLabel } from './labels'
import { listenOverlay } from './snapshot'
import type { OverlayBinding, OverlaySnapshot } from './snapshot'
import './overlay.css'

const DPAD: InputId[] = ['dpad_up', 'dpad_left', 'dpad_right', 'dpad_down']
const FACE: InputId[] = ['triangle', 'square', 'circle', 'cross']
/** Same order as the lists above. */
const PLACES = ['up', 'left', 'right', 'down']

function Key({ id, round }: { id: InputId; round?: boolean }) {
  const drawing = GLYPH_PATHS[id]
  return (
    <span className="hud-key" data-round={round || undefined}>
      {drawing ? <svg viewBox="0 0 16 16" aria-hidden>{drawing}</svg> : GLYPH_TEXT[id]}
    </span>
  )
}

function Label({ binding, t }: { binding: OverlayBinding; t: T }) {
  const { title, detail } = hudLabel(binding.action, t)
  return (
    <span className="hud-label">
      <b>{title}</b>
      {detail && <i>{detail}</i>}
    </span>
  )
}

export function OverlayHud() {
  const [hud, setHud] = useState<OverlaySnapshot>()
  useEffect(() => listenOverlay(setHud), [])
  if (!hud) return null

  const zh = resolveLanguage(hud.language) === 'zh'
  const t: T = (zhText, en) => (zh ? zhText : en)
  const active = (id: InputId) => hud.active_partners.includes(id) || undefined
  const header = hud.bindings.find((b) => b.slot === 'header')
  const extras = hud.bindings.filter((b) => b.slot === 'extra')

  const wing = (side: 'left' | 'right', ids: InputId[]) => (
    <div className="hud-wing" data-side={side}>
      {ids.map((id, i) => {
        const binding = hud.bindings.find((b) => b.slot === 'diamond' && b.partner === id)
        return (
          <div key={id} className="hud-slot" data-place={PLACES[i]} data-active={active(id)} data-empty={!binding || undefined}>
            <Key id={id} round={side === 'right'} />
            {binding && <Label binding={binding} t={t} />}
          </div>
        )
      })}
    </div>
  )

  return (
    <div className="hud" lang={zh ? 'zh-Hans' : 'en'} data-visible={hud.visible || undefined}>
      <div className="hud-body">
        <header>
          <span className="hud-key hud-hold">L1</span>
          <strong>{t('编辑与导航', 'Edit & Nav')}</strong>
          {header && (
            <span className="hud-switch">
              + <Key id={header.partner} /> {t('切换应用', 'App Switcher')}
            </span>
          )}
        </header>
        <div className="hud-wings">
          {wing('left', DPAD)}
          {wing('right', FACE)}
        </div>
        {extras.length > 0 && (
          <div className="hud-extras">
            {extras.map((b, index) => (
              <div key={b.id || `${b.partner}-${index}`} className="hud-chip" data-active={active(b.partner)}>
                <Key id={b.partner} />
                <Label binding={b} t={t} />
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  )
}
