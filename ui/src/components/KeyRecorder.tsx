import { useEffect, useState } from 'react'
import { useT } from '../lib/i18n'
import { KEY_GROUPS, MODIFIERS, MODIFIER_KEYS, captureKey, keyLabel, modifierSymbol, withoutSelf } from '../lib/keys'
import { Button, Keycap, Select, cx } from './ui'

export function KeyCombo({ keyName, modifiers }: { keyName: string; modifiers: string[] }) {
  return (
    <span className="inline-flex items-center gap-1">
      {MODIFIERS.filter((m) => modifiers.includes(m.id)).map((m) => <Keycap key={m.id}>{modifierSymbol(m.id)}</Keycap>)}
      <Keycap>{keyLabel(keyName)}</Keycap>
    </span>
  )
}

/** Records a combination from the keyboard; every part can also be picked by hand,
 *  because the web view never sees Fn and macOS keeps some shortcuts for itself. */
export function KeyRecorder({ keyName, modifiers, onChange }: {
  keyName: string
  modifiers: string[]
  onChange: (key: string, modifiers: string[]) => void
}) {
  const t = useT()
  const [recording, setRecording] = useState(false)
  const [unsupported, setUnsupported] = useState(false)

  useEffect(() => {
    if (!recording) return
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault()
      e.stopPropagation()
      const got = captureKey(e)
      setUnsupported(got.type === 'unsupported')
      if (got.type !== 'key') return
      onChange(got.key, got.modifiers)
      setRecording(false)
    }
    const stop = () => setRecording(false)
    window.addEventListener('keydown', onKey, true)
    window.addEventListener('blur', stop)
    return () => {
      window.removeEventListener('keydown', onKey, true)
      window.removeEventListener('blur', stop)
    }
  }, [recording, onChange])

  const toggle = (id: string) => onChange(keyName, modifiers.includes(id) ? modifiers.filter((x) => x !== id) : [...modifiers, id])

  return (
    <div className="flex min-w-0 flex-col gap-2">
      <div className="flex flex-wrap items-center gap-2">
        <button
          type="button"
          aria-pressed={recording}
          onClick={() => {
            setUnsupported(false)
            setRecording(!recording)
          }}
          onBlur={() => setRecording(false)}
          className={cx(
            'field flex h-9 min-w-[196px] items-center justify-between gap-3 px-2.5',
            recording && 'border-ice/80! bg-ice/[0.08] shadow-[inset_0_1px_2px_rgb(0_0_0/0.35),0_0_0_3px_rgb(98_184_255/0.16)]',
          )}
        >
          {recording ? (
            <span className={cx('px-1 font-medium', unsupported ? 'text-warn' : 'text-ice')}>
              {unsupported ? t('不支持这个键，请换一个', 'That key isn’t supported') : t('请按下按键…', 'Press a key…')}
            </span>
          ) : (
            <>
              <KeyCombo keyName={keyName} modifiers={modifiers} />
              <span className="px-1 text-sm text-ink-3">{t('点按录制', 'Record')}</span>
            </>
          )}
        </button>
        <Button
          className={cx(
            'h-9 px-3',
            keyName === 'Fn' && 'border-ice/45! from-ice/[0.2]! to-ice/[0.1]! text-ice',
          )}
          aria-pressed={keyName === 'Fn'}
          onClick={() => onChange('Fn', [])}
        >
          {t('使用 Fn 键', 'Use Fn key')}
        </Button>
        <div
          role="group"
          aria-label={t('单独使用修饰键', 'Use a modifier on its own')}
          className="flex h-9 overflow-hidden rounded-[7px] border border-white/[0.1] bg-gradient-to-b from-[#282d39] to-[#1e222b] shadow-[inset_0_1px_0_rgb(255_255_255/0.1),0_1.5px_0_rgb(0_0_0/0.6)]"
        >
          {MODIFIER_KEYS.map((m) => (
            <button
              key={m.key}
              type="button"
              aria-pressed={keyName === m.key}
              aria-label={t(`单独使用 ${m.name}`, `Use ${m.name} on its own`)}
              title={t(`单独使用 ${m.name}`, `Use ${m.name} on its own`)}
              onClick={() => onChange(m.key, [])}
              className={cx(
                'w-9 border-l border-white/[0.07] font-medium transition-colors first:border-l-0 -outline-offset-2!',
                keyName === m.key
                  ? 'bg-ice/[0.18] text-ice shadow-[inset_0_1px_0_rgb(160_220_255/0.25)]'
                  : 'text-ink-2 hover:bg-white/[0.06] hover:text-ink',
              )}
            >
              {m.symbol}
            </button>
          ))}
        </div>
      </div>
      <div className="flex flex-wrap items-center gap-1.5">
        <span className="mr-0.5 text-sm text-ink-3">{t('组合键', 'Combine')}</span>
        {MODIFIERS.map((mod) => {
          const on = modifiers.includes(mod.id)
          return (
            <button
              key={mod.id}
              type="button"
              aria-pressed={on}
              aria-label={mod.name}
              title={mod.name}
              disabled={mod.id === keyName.toLowerCase()}
              onClick={() => toggle(mod.id)}
              className={cx(
                'h-7 w-8 rounded-[6px] border text-sm font-medium transition-[color,background-color,border-color,box-shadow] disabled:opacity-35',
                on
                  ? 'border-ice/45 bg-gradient-to-b from-ice/[0.2] to-ice/[0.1] text-ice shadow-[inset_0_1px_0_rgb(160_220_255/0.25),0_1px_0_rgb(0_0_0/0.55)]'
                  : 'border-white/[0.1] bg-gradient-to-b from-[#282d39] to-[#1e222b] text-ink-2 shadow-[inset_0_1px_0_rgb(255_255_255/0.09),0_1px_0_rgb(0_0_0/0.55)] hover:border-white/[0.16] hover:text-ink',
              )}
            >
              {mod.symbol}
            </button>
          )
        })}
        <span className="px-0.5 text-ink-3">+</span>
        <Select label={t('按键', 'Key')} value={keyName} onChange={(key) => onChange(key, withoutSelf(key, modifiers))} className="w-[140px]">
          {!KEY_GROUPS.some((g) => g.keys.includes(keyName)) && <option value={keyName}>{keyName}</option>}
          {KEY_GROUPS.map((g) => (
            <optgroup key={g.title[1]} label={t(...g.title)}>
              {g.keys.map((k) => <option key={k} value={k}>{keyLabel(k)}</option>)}
            </optgroup>
          ))}
        </Select>
      </div>
    </div>
  )
}
