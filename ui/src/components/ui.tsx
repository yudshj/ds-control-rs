import { useEffect, useId, useRef } from 'react'
import type { ButtonHTMLAttributes, CSSProperties, ReactNode } from 'react'
import { ChevronsUpDown, LoaderCircle, X } from 'lucide-react'
import { useT } from '../lib/i18n'

export const cx = (...parts: (string | false | null | undefined)[]) => parts.filter(Boolean).join(' ')

/* ---------------------------- layout ---------------------------- */

export function Page({ title, actions, children, compact }: { title: string; actions?: ReactNode; children: ReactNode; compact?: boolean }) {
  return (
    <div className="flex h-full min-w-0 flex-col">
      <header data-tauri-drag-region className="h-14 shrink-0 px-6">
        <div data-tauri-drag-region className="mx-auto flex h-full max-w-[960px] items-center justify-between gap-4">
          <h1 data-tauri-drag-region className="truncate text-lg font-semibold tracking-[-0.015em]">
            {title}
          </h1>
          {actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
        </div>
      </header>
      <div className={cx('@container min-h-0 flex-1 overflow-y-auto px-6', compact ? 'pb-5' : 'pb-8')}>
        <div className="mx-auto flex max-w-[960px] flex-col gap-4">{children}</div>
      </div>
    </div>
  )
}

export function Card({ title, hint, trailing, children, className }: {
  title?: ReactNode
  hint?: ReactNode
  trailing?: ReactNode
  children?: ReactNode
  className?: string
}) {
  return (
    <section className={cx('card min-w-0', className)}>
      {title !== undefined && (
        <div className="flex min-h-12 items-center justify-between gap-4 px-4 py-2.5">
          <div className="min-w-0">
            <h2 className="font-semibold">{title}</h2>
            {hint && <p className="mt-0.5 text-sm text-ink-3">{hint}</p>}
          </div>
          {trailing && <div className="flex shrink-0 items-center gap-2">{trailing}</div>}
        </div>
      )}
      {children}
    </section>
  )
}

/** One setting per line, separated by hairlines. */
export function Row({ label, hint, children, dim }: { label: ReactNode; hint?: ReactNode; children?: ReactNode; dim?: boolean }) {
  return (
    <div className="mx-4 flex min-h-11 items-center justify-between gap-6 border-t border-white/[0.055] py-2 first:border-t-0">
      <div className={cx('min-w-0 transition-opacity', dim && 'opacity-45')}>
        <div>{label}</div>
        {hint && <div className="mt-0.5 text-sm text-ink-3">{hint}</div>}
      </div>
      {children && <div className="flex shrink-0 items-center gap-2">{children}</div>}
    </div>
  )
}

export function SliderRow({ label, hint, display, disabled, ...slider }: SliderProps & { hint?: ReactNode; display: string }) {
  return (
    <div className={cx('mx-4 border-t border-white/[0.055] py-2 transition-opacity first:border-t-0', disabled && 'opacity-45')}>
      <div className="flex items-baseline justify-between gap-4">
        <span>{label}</span>
        <span className="text-sm text-ink-2 tabular-nums">{display}</span>
      </div>
      <Slider label={label} display={display} disabled={disabled} {...slider} />
      {hint && <div className="text-sm text-ink-3">{hint}</div>}
    </div>
  )
}

/* --------------------------- controls --------------------------- */

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  tone?: 'plain' | 'primary' | 'danger' | 'ghost'
  busy?: boolean
}
const BUTTON_TONES = {
  plain: 'border border-white/[0.08] bg-gradient-to-b from-white/[0.095] to-white/[0.055] hover:border-white/[0.14] hover:from-white/[0.13] hover:to-white/[0.08] active:scale-[0.98] active:from-white/[0.06] active:to-white/[0.04] shadow-[inset_0_0.5px_0_rgb(255_255_255/0.12),0_1px_2px_rgb(0_0_0/0.25)]',
  primary: 'border border-ice/40 bg-gradient-to-b from-[#74c2ff] to-[#46a2f2] text-[#04121f] font-medium hover:from-[#86cbff] hover:to-[#56acf7] active:scale-[0.98] active:from-[#5cb3f8] active:to-[#3b96e6] shadow-[inset_0_1px_0_rgb(255_255_255/0.35),0_1px_3px_rgb(0_0_0/0.32)]',
  danger: 'border border-bad/20 bg-bad/[0.13] text-[#ff969e] hover:border-bad/35 hover:bg-bad/[0.22] active:scale-[0.98] active:bg-bad/[0.1]',
  ghost: 'text-ink-2 hover:bg-white/[0.07] hover:text-ink active:bg-white/[0.04]',
}
export function Button({ tone = 'plain', busy, className, children, disabled, ...rest }: ButtonProps) {
  return (
    <button
      type="button"
      disabled={disabled || busy}
      className={cx(
        'inline-flex h-7 shrink-0 items-center justify-center gap-1.5 rounded-[7px] px-2.5 whitespace-nowrap transition-[color,background-color,border-color,box-shadow,transform] duration-150 disabled:pointer-events-none disabled:opacity-45 [&_svg]:size-3.5',
        BUTTON_TONES[tone],
        className,
      )}
      {...rest}
    >
      {busy && <LoaderCircle className="animate-spin" />}
      {children}
    </button>
  )
}

export function IconButton({ label, className, ...rest }: ButtonHTMLAttributes<HTMLButtonElement> & { label: string }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      className={cx('grid size-7 shrink-0 place-items-center rounded-[7px] text-ink-3 transition-colors hover:bg-white/[0.07] hover:text-ink disabled:opacity-40 [&_svg]:size-3.5', className)}
      {...rest}
    />
  )
}

export function Switch({ checked, onChange, label, disabled }: { checked: boolean; onChange: (v: boolean) => void; label: string; disabled?: boolean }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cx(
        'relative h-[20px] w-[34px] shrink-0 rounded-full transition-[background-color,box-shadow] duration-150 disabled:opacity-45',
        checked
          ? 'bg-gradient-to-b from-[#3b98f0] to-[#267fd8] shadow-[inset_0_1px_1px_rgb(0_0_0/0.25),0_0_0_0.5px_rgb(98_184_255/0.35)]'
          : 'bg-white/[0.14] shadow-[inset_0_1px_2px_rgb(0_0_0/0.45),0_0_0_0.5px_rgb(255_255_255/0.06)] hover:bg-white/[0.19]',
      )}
    >
      <span
        className={cx(
          'absolute top-[2px] left-[2px] size-4 rounded-full bg-gradient-to-b from-white to-[#eef1f6] shadow-[0_1px_3px_rgb(0_0_0/0.45),0_0_0_0.5px_rgb(0_0_0/0.15)] transition-transform duration-150',
          checked && 'translate-x-[14px]',
        )}
      />
    </button>
  )
}

interface SliderProps {
  label: string
  value: number
  min: number
  max: number
  step: number
  onChange: (v: number) => void
  disabled?: boolean
  display?: string
}
export function Slider({ label, value, min, max, step, onChange, disabled, display }: SliderProps) {
  const p = `${Math.max(0, Math.min(1, (value - min) / (max - min))) * 100}%`
  return (
    <input
      type="range"
      className="range"
      aria-label={label}
      aria-valuetext={display}
      min={min}
      max={max}
      step={step}
      value={value}
      disabled={disabled}
      style={{ '--p': p } as CSSProperties}
      onChange={(e) => onChange(Number(e.target.value))}
    />
  )
}

export function Segmented<V extends string>({ value, options, onChange, label, className }: {
  value: V
  options: { value: V; label: ReactNode }[]
  onChange: (v: V) => void
  label: string
  className?: string
}) {
  return (
    <div role="radiogroup" aria-label={label} className={cx('flex rounded-[8px] bg-well p-[2px] shadow-[inset_0_1px_2px_rgb(0_0_0/0.5)] ring-1 ring-white/[0.07]', className)}>
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          role="radio"
          aria-checked={o.value === value}
          onClick={() => onChange(o.value)}
          className={cx(
            'h-6 min-w-0 flex-auto rounded-[6px] px-2.5 text-sm whitespace-nowrap transition-[color,background-color,box-shadow] duration-150',
            o.value === value
              ? 'bg-gradient-to-b from-white/[0.16] to-white/[0.11] font-medium text-ink shadow-[inset_0_1px_0_rgb(255_255_255/0.12),0_1px_2px_rgb(0_0_0/0.4)]'
              : 'text-ink-2 hover:text-ink',
          )}
        >
          {o.label}
        </button>
      ))}
    </div>
  )
}

export function Select({ value, onChange, label, children, className }: {
  value: string
  onChange: (v: string) => void
  label: string
  children: ReactNode
  className?: string
}) {
  return (
    <span className={cx('relative inline-flex', className)}>
      <select
        aria-label={label}
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className="field h-7 w-full appearance-none truncate pr-7 pl-2.5"
      >
        {children}
      </select>
      <ChevronsUpDown className="pointer-events-none absolute top-2 right-2 size-3 text-ink-3" />
    </span>
  )
}

/* --------------------------- feedback --------------------------- */

export function Dot({ tone }: { tone: 'ok' | 'warn' | 'bad' | 'off' }) {
  const color = {
    ok: 'bg-ok shadow-[0_0_6px_rgb(85_197_140/0.5)]',
    warn: 'bg-warn shadow-[0_0_6px_rgb(233_169_74/0.45)]',
    bad: 'bg-bad shadow-[0_0_6px_rgb(240_112_122/0.45)]',
    off: 'bg-white/20',
  }[tone]
  return <span className={cx('inline-block size-[7px] shrink-0 rounded-full', color)} />
}

export function Tag({ children, tone = 'plain', title, className }: { children: ReactNode; tone?: 'plain' | 'ice' | 'violet' | 'ok' | 'warn'; title?: string; className?: string }) {
  const tones = {
    plain: 'border-white/[0.08] bg-white/[0.06] text-ink-2',
    ice: 'border-ice/25 bg-ice/[0.12] text-ice',
    violet: 'border-violet/30 bg-violet/[0.13] text-[#c4b5fd]',
    ok: 'border-ok/25 bg-ok/[0.12] text-ok',
    warn: 'border-warn/25 bg-warn/[0.13] text-warn',
  }
  return (
    <span title={title} className={cx('inline-flex h-5 shrink-0 items-center gap-1 rounded-[5px] border px-1.5 text-xs font-medium whitespace-nowrap [&_svg]:size-3', tones[tone], className)}>
      {children}
    </span>
  )
}

export function Notice({ tone = 'plain', icon, title, children, actions }: {
  tone?: 'plain' | 'warn' | 'bad'
  icon: ReactNode
  title: ReactNode
  children?: ReactNode
  actions?: ReactNode
}) {
  const tones = {
    plain: 'border-white/[0.07] bg-white/[0.03] [&>svg]:text-ink-2',
    warn: 'border-warn/25 bg-warn/[0.07] [&>svg]:text-warn',
    bad: 'border-bad/30 bg-bad/[0.08] [&>svg]:text-bad',
  }
  return (
    <div className={cx('flex items-start gap-3 rounded-[12px] border px-4 py-3 [&>svg]:mt-px [&>svg]:size-4 [&>svg]:shrink-0', tones[tone])}>
      {icon}
      <div className="min-w-0 flex-1">
        <div className="font-medium">{title}</div>
        {children && <div className="mt-0.5 text-sm text-ink-2">{children}</div>}
      </div>
      {actions && <div className="flex shrink-0 items-center gap-2 self-center">{actions}</div>}
    </div>
  )
}

export function Keycap({ children, size = 'md' }: { children: ReactNode; size?: 'sm' | 'md' }) {
  return (
    <kbd
      className={cx(
        'inline-flex items-center justify-center rounded-[5px] border border-white/[0.13] bg-gradient-to-b from-[#2c313d] to-[#20242e] font-sans font-medium whitespace-nowrap text-ink shadow-[inset_0_1px_0_rgb(255_255_255/0.14),0_1.5px_0_rgb(0_0_0/0.72),0_2px_3px_rgb(0_0_0/0.35)]',
        size === 'sm' ? 'h-[19px] min-w-[19px] px-1 text-xs' : 'h-[22px] min-w-[22px] px-1.5 text-sm',
      )}
    >
      {children}
    </kbd>
  )
}

/** Native modal: focus trapping and Escape come from the platform. */
export function Dialog({ title, onClose, children, footer, width = 420 }: {
  title: string
  onClose: () => void
  children: ReactNode
  footer: ReactNode
  width?: number
}) {
  const ref = useRef<HTMLDialogElement>(null)
  const titleId = useId()
  const t = useT()
  useEffect(() => {
    const node = ref.current
    if (node && !node.open) node.showModal()
    return () => node?.close()
  }, [])
  return (
    <dialog
      ref={ref}
      aria-labelledby={titleId}
      onCancel={(e) => {
        e.preventDefault()
        onClose()
      }}
      onMouseDown={(e) => e.target === ref.current && onClose()}
      style={{ width }}
      className="m-auto max-w-[calc(100vw-48px)] rounded-[14px] border border-white/[0.11] bg-gradient-to-b from-[#1d212b] to-[#161921] p-0 text-ink shadow-[inset_0_1px_0_rgb(255_255_255/0.08),0_24px_64px_rgb(0_0_0/0.62)]"
    >
      <div className="flex items-center justify-between py-3 pr-3 pl-5">
        <h2 id={titleId} className="font-semibold">{title}</h2>
        <IconButton label={t('关闭', 'Close')} onClick={onClose}><X /></IconButton>
      </div>
      <div className="px-5 pb-4">{children}</div>
      <div className="flex justify-end gap-2 border-t border-white/[0.06] px-5 py-3">{footer}</div>
    </dialog>
  )
}
