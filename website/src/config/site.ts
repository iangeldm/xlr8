import type { Locale } from "@/libs/i18n"

/** Global site identity and SEO configuration. */

export interface Service {
  id: string
  eyebrow: string
  h3: string
  body: string
  items: string[]
}

export interface FaqItem {
  q: string
  a: string
}

const SITE_URL = (import.meta.env.SITE ?? "http://localhost:4321").replace(
  /\/$/,
  ""
)

const DESCRIPTION_EN =
  "xlr8 is an all-in-one, GPU-accelerated terminal built in Rust: command blocks, multiline editor, git diffs, file explorer, integrated browser, and AI agent stats in a single local app."

const DESCRIPTION_ES =
  "xlr8 es una terminal todo en uno, acelerada por GPU y escrita en Rust: bloques de comandos, editor multilínea, git, explorador de archivos, navegador integrado y estadísticas de IA en una sola app local."

export const SITE_I18N: Record<
  Locale,
  {
    lang: string
    locale: string
    ogLocale: string
    title: string
    description: string
    slogan: string
    imageAlt: string
  }
> = {
  en: {
    lang: "en",
    locale: "en-US",
    ogLocale: "en_US",
    title: "xlr8 — The all-in-one GPU-accelerated terminal",
    description: DESCRIPTION_EN,
    slogan:
      "accelerate, shortened. The all-in-one terminal for daily development and AI agents.",
    imageAlt:
      "xlr8 — all-in-one GPU-accelerated terminal for daily development and AI agents"
  },
  es: {
    lang: "es",
    locale: "es-ES",
    ogLocale: "es_ES",
    title: "xlr8 — La terminal todo en uno acelerada por GPU",
    description: DESCRIPTION_ES,
    slogan:
      "accelerate, shortened. La terminal todo en uno para desarrollo diario y agentes de IA.",
    imageAlt:
      "xlr8 — terminal todo en uno acelerada por GPU para desarrollo diario y agentes de IA"
  }
}

export function getSiteLocaleMeta(locale: Locale) {
  return SITE_I18N[locale] ?? SITE_I18N.en
}

/**
 * Single source of truth for site identity metadata.
 */
export const SITE = {
  name: "xlr8",
  description: DESCRIPTION_EN,
  locale: "en",
  info: {
    name: "xlr8",
    legalName: "Verlun",
    description: DESCRIPTION_EN,
    slogan: SITE_I18N.en.slogan,
    founded: null as number | null,
    founders: [{ name: "iangeldm", role: null as string | null }],
    teams: null as Array<{ name: string; lead: string }> | null,
    author: "iangeldm"
  },
  site: {
    url: SITE_URL,
    locale: "en-US",
    lang: "en",
    timezone: "UTC",
    currency: null as string | null
  },
  location: {
    address: null as string | null,
    city: null as string | null,
    state: null as string | null,
    country: null as string | null,
    countryCode: null as string | null,
    postalCode: null as string | null,
    timezone: "UTC",
    display: null as string | null
  },
  contact: {
    email: null as string | null,
    countryCode: null as string | null,
    phone: null as string | null,
    phoneDisplay: () => null as string | null,
    whatsapp: () => null as string | null,
    landline: null as string | null
  },
  whatsAppMessage: {
    general: null as string | null,
    service: (_service: string) => null as string | null,
    appointment: null as string | null
  },
  social: {
    instagram: null as string | null,
    linkedin: null as string | null,
    x: null as string | null,
    github: "https://github.com/iangeldm/xlr8",
    tiktok: null as string | null,
    youtube: null as string | null
  },
  businessHours: null as Array<{
    day: string
    open: string | null
    close: string | null
  }> | null,
  legal: null as Array<{
    slug: string
    title: string
    updatedAt: string
  }> | null,
  navigation: {
    main: [
      { name: "Docs", href: "/docs" },
      { name: "Blog", href: "/blog" }
    ] as Array<{ name: string; href: string }>,
    cta: {
      label: "GitHub",
      href: "https://github.com/iangeldm/xlr8"
    } as { label: string; href: string }
  },
  stats: null as Array<{
    value: string
    label: string
    sublabel: string
  }> | null,
  seo: {
    title: SITE_I18N.en.title,
    description: DESCRIPTION_EN,
    keywords: [
      "xlr8",
      "terminal",
      "GPU",
      "Rust",
      "wgpu",
      "vibecoding",
      "Claude Code",
      "Gemini CLI",
      "Codex CLI",
      "git",
      "developer tools",
      "Windows",
      "Linux",
      "macOS"
    ],
    author: "iangeldm",
    creator: "iangeldm",
    publisher: "Verlun",
    url: SITE_URL,
    locale: "en-US",
    lang: "en",
    currency: null as string | null,
    contactRegion: null as string | null,
    languages: ["English", "Spanish"],
    locales: [
      { hreflang: "en", default: true },
      { hreflang: "es", default: false }
    ] as const,
    geo: {
      region: null as string | null,
      latitude: null as number | null,
      longitude: null as number | null
    },
    image: "/opengraph-image.png",
    imageAlt: SITE_I18N.en.imageAlt,
    imageWidth: 1200,
    imageHeight: 630,
    logo: "/icon.svg",
    ogType: "website" as "website" | "article",
    twitterAuthor: null as string | null,
    twitterHandle: null as string | null,
    twitterCard: "summary_large_image" as
      "summary" | "summary_large_image" | "app" | "player",
    /** Local fallback must not be indexed; deployment defines SITE explicitly. */
    noindex: SITE_URL === "http://localhost:4321",
    category: "technology",
    classification: "Developer Tools",
    priceRange: null as string | null,
    themeColor: { light: "#ffffff", dark: "#000000" },
    manifestCategories: ["developer-tools", "productivity", "utilities"],
    areaServed: null as Array<{ type: string; name: string }> | null
  }
} as const

export const SERVICES: Service[] = []

export const FAQ_ITEMS: FaqItem[] = []

export function whatsAppMessage(message: string) {
  const phone = SITE.contact.whatsapp()
  return phone
    ? `https://wa.me/${phone}?text=${encodeURIComponent(message)}`
    : null
}
