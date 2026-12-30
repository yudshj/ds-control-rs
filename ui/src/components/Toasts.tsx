import { CircleAlert, CircleCheck, X } from 'lucide-react'
import { useT } from '../lib/i18n'
import { app, dismissToast } from '../lib/store'
import { IconButton } from './ui'

export function Toasts() {
  const t = useT()
  const toasts = app.use((s) => s.toasts)
  return (
    <div aria-live="polite" className="pointer-events-none fixed right-0 bottom-5 left-[204px] z-50 flex flex-col items-center gap-2 px-6">
      {toasts.map((x) => (
        <div key={x.id} className="anim-rise pointer-events-auto flex max-w-[480px] items-center gap-2 rounded-[10px] border border-white/[0.11] bg-gradient-to-b from-[#252a36] to-[#1d212b] py-1.5 pr-1.5 pl-3 shadow-[inset_0_1px_0_rgb(255_255_255/0.09),0_10px_30px_rgb(0_0_0/0.5)]">
          {x.tone === 'ok' ? <CircleCheck className="size-4 shrink-0 text-ok" /> : <CircleAlert className="size-4 shrink-0 text-bad" />}
          <span className="selectable min-w-0 [overflow-wrap:anywhere]">{t(x.zh, x.en)}</span>
          <IconButton label={t('关闭', 'Dismiss')} onClick={() => dismissToast(x.id)}><X /></IconButton>
        </div>
      ))}
    </div>
  )
}
