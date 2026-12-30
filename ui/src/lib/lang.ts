import type { Language } from './api'

export type Lang = 'zh' | 'en'

const CACHE_KEY = 'ds-control.language'

export function resolveLanguage(language: Language): Lang {
  if (language === 'zh-Hans') return 'zh'
  if (language === 'en') return 'en'
  return navigator.language.toLowerCase().startsWith('zh') ? 'zh' : 'en'
}

/** Last known choice, so the first frame is already in the right language. */
export function cachedLanguage(): Language {
  try {
    const value = localStorage.getItem(CACHE_KEY)
    if (value === 'zh-Hans' || value === 'en') return value
  } catch {
    /* storage unavailable */
  }
  return 'system'
}

export function rememberLanguage(language: Language) {
  document.documentElement.lang = resolveLanguage(language) === 'zh' ? 'zh-Hans' : 'en'
  try {
    localStorage.setItem(CACHE_KEY, language)
  } catch {
    /* storage unavailable */
  }
}
