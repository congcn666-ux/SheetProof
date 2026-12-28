import { createContext, useContext, useEffect, useMemo, useState, type ReactNode } from 'react'

export type Locale = 'zh' | 'en'
export type LanguagePref = 'auto' | Locale

const STORAGE_KEY = 'sheetproof.lang'

export function detectSystemLocale(): Locale {
  const candidates = Array.isArray(navigator.languages) && navigator.languages.length > 0
    ? navigator.languages
    : [navigator.language || '']
  for (const tag of candidates) {
    if (typeof tag === 'string' && /^zh(\b|-|_)/i.test(tag.trim())) {
      return 'zh'
    }
    if (typeof tag === 'string' && tag.trim().length > 0) {
      return 'en'
    }
  }
  return 'en'
}

function loadPref(): LanguagePref {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY)
    if (raw === 'zh' || raw === 'en' || raw === 'auto') return raw
  } catch {
    // Ignore storage access errors in restricted contexts.
  }
  return 'auto'
}

type I18nValue = {
  locale: Locale
  pref: LanguagePref
  systemLocale: Locale
  isEn: boolean
  setPref: (next: LanguagePref) => void
  t: (zh: string, en: string) => string
}

const I18nContext = createContext<I18nValue | null>(null)

export function I18nProvider({ children }: { children: ReactNode }) {
  const [pref, setPrefState] = useState<LanguagePref>(() => loadPref())
  const [systemLocale, setSystemLocale] = useState<Locale>(() => detectSystemLocale())

  useEffect(() => {
    const onLanguageChange = () => setSystemLocale(detectSystemLocale())
    window.addEventListener('languagechange', onLanguageChange)
    return () => window.removeEventListener('languagechange', onLanguageChange)
  }, [])

  const locale: Locale = pref === 'auto' ? systemLocale : pref

  useEffect(() => {
    document.documentElement.lang = locale === 'zh' ? 'zh-CN' : 'en'
    document.title = locale === 'zh'
      ? 'SheetProof · Excel 隐私核验'
      : 'SheetProof · Offline Excel Privacy & Statistics Verifier'
  }, [locale])

  const value = useMemo<I18nValue>(() => ({
    locale,
    pref,
    systemLocale,
    isEn: locale === 'en',
    setPref: (next: LanguagePref) => {
      setPrefState(next)
      try {
        window.localStorage.setItem(STORAGE_KEY, next)
      } catch {
        // Ignore storage errors.
      }
    },
    t: (zh: string, en: string) => (locale === 'en' ? en : zh),
  }), [locale, pref, systemLocale])

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>
}

export function useI18n(): I18nValue {
  const ctx = useContext(I18nContext)
  if (!ctx) throw new Error('useI18n must be used within I18nProvider')
  return ctx
}
