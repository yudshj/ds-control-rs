import { useEffect } from 'react'
import { CircleAlert } from 'lucide-react'
import { ROUTES, Sidebar } from './components/Sidebar'
import { Toasts } from './components/Toasts'
import { Button } from './components/ui'
import { useT } from './lib/i18n'
import { app, connect, load } from './lib/store'
import { AudioPage } from './pages/AudioPage'
import { BindingsPage } from './pages/BindingsPage'
import { FeelPage } from './pages/FeelPage'
import { OverviewPage } from './pages/OverviewPage'
import { SettingsPage } from './pages/SettingsPage'

const PAGES = { overview: OverviewPage, bindings: BindingsPage, feel: FeelPage, audio: AudioPage, settings: SettingsPage }

export function App() {
  const t = useT()
  const route = app.use((s) => s.route)
  const phase = app.use((s) => s.phase)
  const failure = app.use((s) => s.failure)

  useEffect(() => {
    void load()
    return connect()
  }, [])

  // ⌘1…⌘5 move between pages.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.metaKey && !e.shiftKey && !e.altKey && !e.ctrlKey ? ROUTES[Number(e.key) - 1] : undefined
      if (!target) return
      e.preventDefault()
      app.set({ route: target.id })
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  const Current = PAGES[route]
  return (
    <div className="flex h-full">
      <Sidebar />
      <main className="min-w-0 flex-1 bg-[radial-gradient(ellipse_90%_42%_at_50%_-8%,rgb(98_184_255/0.04),transparent_68%),var(--color-canvas)]">
        {phase === 'ready' && <Current key={route} />}
        {phase !== 'ready' && (
          <div data-tauri-drag-region className="grid h-full place-items-center px-10">
            {phase === 'failed' && (
              <div className="flex max-w-[380px] flex-col items-center gap-3 text-center">
                <CircleAlert className="size-6 text-bad" />
                <div className="font-semibold">{t('未能读取设置', 'Couldn’t read your settings')}</div>
                <p className="selectable text-sm [overflow-wrap:anywhere] text-ink-2">{failure}</p>
                <Button onClick={() => void load()}>{t('重试', 'Try again')}</Button>
              </div>
            )}
          </div>
        )}
      </main>
      <Toasts />
    </div>
  )
}
