import type { StarlightUserConfig } from "@astrojs/starlight/types"

const AUTO_LOCALE_REDIRECT_SCRIPT = `(function(){try{var K="xlr8_i18n_init",p=window.location.pathname||"/",isEs=p==="/es"||p.indexOf("/es/")===0;if(isEs){sessionStorage.setItem(K,"1");return}if(sessionStorage.getItem(K)==="1")return;sessionStorage.setItem(K,"1");var ls=navigator.languages&&navigator.languages.length?navigator.languages:[navigator.language||""],esLang=false;for(var i=0;i<ls.length;i++){if(String(ls[i]).toLowerCase().indexOf("es")===0){esLang=true;break}}var tz="";try{tz=Intl.DateTimeFormat().resolvedOptions().timeZone||""}catch(e){}var esTz=/^(Europe\\/Madrid|Atlantic\\/Canary|Africa\\/Ceuta|America\\/(Mexico_City|Cancun|Merida|Monterrey|Matamoros|Chihuahua|Ciudad_Juarez|Ojinaga|Mazatlan|Bahia_Banderas|Hermosillo|Tijuana|Bogota|Lima|Santiago|Punta_Arenas|Easter|Argentina\\/|Buenos_Aires|Caracas|La_Paz|Asuncion|Montevideo|Guayaquil|Galapagos|Guatemala|Tegucigalpa|El_Salvador|Managua|Costa_Rica|Panama|Havana|Santo_Domingo|Puerto_Rico))/;if(!esLang&&!esTz.test(tz))return;window.location.replace("/es"+(p==="/"?"":p)+window.location.search+window.location.hash)}catch(e){}})();`

// Starlight documentation integration configuration.
export const STARLIGHT_CONFIG: StarlightUserConfig = {
  title: "xlr8 Docs",
  description:
    "Complete official documentation for xlr8 — the all-in-one, GPU-accelerated terminal built in Rust.",
  favicon: "/favicon.svg",
  defaultLocale: "root",
  locales: {
    root: {
      label: "English",
      lang: "en"
    },
    es: {
      label: "Español",
      lang: "es"
    }
  },
  head: [
    {
      tag: "link",
      attrs: {
        rel: "preload",
        href: "/fonts/Geist-Variable.woff2",
        as: "font",
        type: "font/woff2",
        crossorigin: "anonymous"
      }
    },
    {
      tag: "link",
      attrs: {
        rel: "preload",
        href: "/fonts/GeistMono-Variable.woff2",
        as: "font",
        type: "font/woff2",
        crossorigin: "anonymous"
      }
    },
    {
      tag: "link",
      attrs: {
        rel: "preload",
        href: "/fonts/GeistPixel-Square.woff2",
        as: "font",
        type: "font/woff2",
        crossorigin: "anonymous"
      }
    },
    {
      tag: "script",
      content: AUTO_LOCALE_REDIRECT_SCRIPT
    }
  ],
  logo: {
    src: "./src/assets/xlr8-logo.svg",
    alt: "xlr8"
  },
  social: [
    {
      icon: "github",
      label: "GitHub",
      href: "https://github.com/iangelmanuel/xlr8"
    }
  ],
  customCss: ["./src/styles/starlight.css"],
  components: {
    LanguageSelect:
      "./src/features/documentation/components/StarlightLanguageSelect.astro",
    SiteTitle:
      "./src/features/documentation/components/StarlightSiteTitle.astro",
    ThemeProvider:
      "./src/features/documentation/components/StarlightThemeProvider.astro",
    ThemeSelect:
      "./src/features/documentation/components/StarlightThemeSelect.astro"
  },
  sidebar: [
    {
      label: "Getting Started",
      translations: { es: "Primeros pasos" },
      items: [
        {
          label: "Introduction to xlr8",
          translations: { es: "Introducción a xlr8" },
          slug: "docs"
        },
        {
          label: "Installation",
          translations: { es: "Instalación" },
          slug: "docs/getting-started/installation"
        },
        {
          label: "Quick Start",
          translations: { es: "Inicio rápido" },
          slug: "docs/getting-started/quick-start"
        }
      ]
    },
    {
      label: "Daily Use & Features",
      translations: { es: "Uso diario y funciones" },
      items: [
        {
          label: "Interface, Tabs & Panels",
          translations: { es: "Interfaz, pestañas y paneles" },
          slug: "docs/daily-use/interface-and-panels"
        },
        {
          label: "Blocks & Multiline Editor",
          translations: { es: "Bloques y editor multilínea" },
          slug: "docs/daily-use/blocks-and-editor"
        },
        {
          label: "History & Autocomplete",
          translations: { es: "Historial y autocompletado" },
          slug: "docs/daily-use/history-and-autocomplete"
        },
        {
          label: "Explorer, Viewer & Diff",
          translations: { es: "Explorador, visor y diff" },
          slug: "docs/daily-use/explorer-viewer-and-diff"
        },
        {
          label: "Integrated Browser & Ports",
          translations: { es: "Navegador integrado y puertos" },
          slug: "docs/daily-use/integrated-browser"
        },
        {
          label: "API Client",
          translations: { es: "Cliente de APIs" },
          slug: "docs/daily-use/api-client"
        },
        {
          label: "SQL Client",
          translations: { es: "Cliente SQL" },
          slug: "docs/daily-use/sql-client"
        },
        {
          label: "Quick Search & Project",
          translations: { es: "Buscador rápido y proyecto" },
          slug: "docs/daily-use/project-panel"
        },
        {
          label: "Project Search & Replace",
          translations: { es: "Búsqueda y reemplazo" },
          slug: "docs/daily-use/project-search"
        },
        {
          label: "Splits & Dropped Files",
          translations: { es: "Splits y archivos soltados" },
          slug: "docs/daily-use/splits-and-drops"
        },
        {
          label: "Utilities",
          translations: { es: "Utilidades" },
          slug: "docs/daily-use/utilities"
        },
        {
          label: "SSH Profiles",
          translations: { es: "Perfiles SSH" },
          slug: "docs/daily-use/ssh"
        },
        {
          label: "Remote (phone)",
          translations: { es: "Remote (teléfono)" },
          slug: "docs/daily-use/remote"
        },
        {
          label: "Stats & AI Agents",
          translations: { es: "Estadísticas y agentes de IA" },
          slug: "docs/daily-use/stats-and-ai-agents"
        },
        {
          label: "Sessions, Safe Shutdown & Notifications",
          translations: { es: "Sesiones, cierre seguro y notificaciones" },
          slug: "docs/daily-use/sessions-shutdown-and-notifications"
        }
      ]
    },
    {
      label: "Configuration",
      translations: { es: "Configuración" },
      items: [
        {
          label: "Visual Settings Center",
          translations: { es: "Centro de configuración visual" },
          slug: "docs/configuration/settings-center"
        },
        {
          label: "config.json Reference",
          translations: { es: "Referencia de config.json" },
          slug: "docs/configuration/config-json"
        },
        {
          label: "Shell Profiles",
          translations: { es: "Perfiles de shell" },
          slug: "docs/configuration/shell-profiles"
        },
        {
          label: "Shell Integration (OSC)",
          translations: { es: "Integración de shell (OSC)" },
          slug: "docs/configuration/shell-integration"
        },
        {
          label: "Themes & Visual Tokens",
          translations: { es: "Temas y tokens visuales" },
          slug: "docs/configuration/themes"
        },
        {
          label: "Keybindings & Command Palette",
          translations: { es: "Atajos de teclado y paleta" },
          slug: "docs/configuration/keybindings"
        }
      ]
    },
    {
      label: "Portability, Migration & CLI",
      translations: { es: "Portabilidad, migración y CLI" },
      items: [
        {
          label: "Export & Import",
          translations: { es: "Exportar e importar" },
          slug: "docs/portability/export-and-import"
        },
        {
          label: "Migration Guide",
          translations: { es: "Guía de migración" },
          slug: "docs/portability/migration"
        },
        {
          label: "CLI, Environment & Files",
          translations: { es: "CLI, variables y archivos" },
          slug: "docs/portability/cli-and-variables"
        }
      ]
    },
    {
      label: "Advanced Guides",
      translations: { es: "Guías avanzadas" },
      items: [
        {
          label: "Best Practices",
          translations: { es: "Buenas prácticas" },
          slug: "docs/advanced/best-practices"
        },
        {
          label: "Performance & Benchmarks",
          translations: { es: "Rendimiento y benchmarks" },
          slug: "docs/advanced/performance-and-benchmarks"
        },
        {
          label: "Troubleshooting",
          translations: { es: "Solución de problemas" },
          slug: "docs/advanced/troubleshooting"
        }
      ]
    }
  ]
}
