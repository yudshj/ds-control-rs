import { resolveLanguage } from './lang'
import { app } from './store'

/** Both languages sit side by side at the call site, so neither can go missing. */
export type T = (zh: string, en: string) => string

const zhT: T = (zh) => zh
const enT: T = (_zh, en) => en

export function useT(): T {
  const lang = app.use((s) => resolveLanguage(s.prefs.language))
  return lang === 'zh' ? zhT : enT
}
