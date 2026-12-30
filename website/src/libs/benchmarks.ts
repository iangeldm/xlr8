/**
 * Figures of the benchmarks, taken from the reports in `docs/bench/`.
 * `scripts/bench-web.mjs` writes the JSON: no component writes a figure.
 */
import {
  compare as compareData,
  release as releaseData
} from "@/config/benchmarks.json"
import type { Locale } from "@/libs/i18n"

export type AppId =
  "xlr8" | "windows-terminal" | "alacritty" | "wezterm" | "warp" | "vscode"

export interface Figure {
  median: number
  min: number
  max: number
  runs: number
}

export type MetricId =
  | "startup_ms"
  | "idle_memory_bytes"
  | "idle_cpu_pct"
  | "idle_gpu_pct"
  | "dump_seconds"
  | "dump_cpu_seconds"
  | "dump_gpu_pct"
  | "dump_memory_peak_bytes"
  | "install_bytes"

export interface AppReport {
  version: string
  /** Columns and rows it was measured with, like "120x30". */
  grid: string
  figures: Record<MetricId, Figure | null>
  /** Why a figure is missing. */
  note: string | null
}

export interface Benchmarks {
  compare: {
    /** YYYY-MM-DD */
    date: string
    machine: {
      cpu: string
      ram_gb: number
      gpu: string
      driver: string
      display: string
      os: string
    }
    rounds: number
    apps: Record<AppId, AppReport>
  }
  release: { version: string; date: string; figures: Record<string, Figure> }
}

export const compare: Benchmarks["compare"] = compareData
export const release: Benchmarks["release"] = releaseData

export const APPS: readonly { id: AppId; name: string }[] = [
  { id: "xlr8", name: "xlr8" },
  { id: "windows-terminal", name: "Windows Terminal" },
  { id: "alacritty", name: "Alacritty" },
  { id: "wezterm", name: "WezTerm" },
  { id: "warp", name: "Warp" },
  { id: "vscode", name: "VS Code" }
]

type Unit = "ms" | "s" | "MiB" | "%"

export interface Metric {
  id: MetricId
  name: string
  unit: Unit
  /** What the figure is, in a few words. */
  hint: string
}

const METRICS: readonly {
  id: MetricId
  unit: Unit
  text: Record<Locale, [name: string, hint: string]>
}[] = [
  {
    id: "startup_ms",
    unit: "ms",
    text: {
      en: ["Startup", "Until the shell runs"],
      es: ["Arranque", "Hasta que la shell responde"]
    }
  },
  {
    id: "idle_memory_bytes",
    unit: "MiB",
    text: {
      en: ["Memory at rest", "One tab, private memory"],
      es: ["Memoria en reposo", "Una pestaña, memoria privada"]
    }
  },
  {
    id: "idle_cpu_pct",
    unit: "%",
    text: {
      en: ["CPU at rest", "Of one core, for 30 s"],
      es: ["CPU en reposo", "De un núcleo, durante 30 s"]
    }
  },
  {
    id: "idle_gpu_pct",
    unit: "%",
    text: {
      en: ["GPU at rest", "For 30 s"],
      es: ["GPU en reposo", "Durante 30 s"]
    }
  },
  {
    id: "dump_seconds",
    unit: "s",
    text: {
      en: ["100 MB of text", "Time to print it"],
      es: ["100 MB de texto", "Tiempo en imprimirlos"]
    }
  },
  {
    id: "dump_cpu_seconds",
    unit: "s",
    text: {
      en: ["CPU of the 100 MB", "Processor time, all cores"],
      es: ["CPU de los 100 MB", "Tiempo de procesador, todos los núcleos"]
    }
  },
  {
    id: "dump_gpu_pct",
    unit: "%",
    text: {
      en: ["GPU of the 100 MB", "While the text goes by"],
      es: ["GPU de los 100 MB", "Mientras pasa el texto"]
    }
  },
  {
    id: "dump_memory_peak_bytes",
    unit: "MiB",
    text: {
      en: ["Memory peak", "While the text goes by"],
      es: ["Pico de memoria", "Mientras pasa el texto"]
    }
  },
  {
    id: "install_bytes",
    unit: "MiB",
    text: {
      en: ["Size on disk", "The program, without its profile"],
      es: ["Tamaño en disco", "El programa, sin su perfil"]
    }
  }
]

export function getMetrics(locale: Locale): Metric[] {
  return METRICS.map(({ id, unit, text }) => ({
    id,
    unit,
    name: text[locale][0],
    hint: text[locale][1]
  }))
}

export function formatNumber(
  value: number,
  digits: number,
  locale: Locale
): string {
  return value.toLocaleString(locale === "es" ? "es-ES" : "en-US", {
    minimumFractionDigits: digits,
    maximumFractionDigits: digits
  })
}

/** Value of a metric in its unit, without the unit. */
export function formatMetric(
  id: MetricId,
  value: number,
  locale: Locale
): string {
  if (id.endsWith("_bytes")) {
    const mib = value / 1024 / 1024
    return formatNumber(mib, mib < 100 ? 1 : 0, locale)
  }
  const digits = id === "startup_ms" ? 0 : id.startsWith("idle_") ? 2 : 1
  return formatNumber(value, digits, locale)
}

/** "77.7 – 79.0", or null when every round gave the same. */
export function formatRange(
  id: MetricId,
  figure: Figure,
  locale: Locale
): string | null {
  const min = formatMetric(id, figure.min, locale)
  const max = formatMetric(id, figure.max, locale)
  return min === max ? null : `${min} – ${max}`
}

export interface RankedApp {
  id: AppId
  name: string
  figure: Figure | null
  /** The lowest, or one whose range overlaps the range of the lowest. */
  best: boolean
  /** Length of its bar, from 0 to 100. */
  percent: number
}

/** The programs from best to worst. Those without a figure go last. */
export function rankApps(id: MetricId): RankedApp[] {
  const rows = APPS.map((app) => ({
    ...app,
    figure: compare.apps[app.id].figures[id]
  }))
  const measured = rows
    .flatMap(({ figure, ...app }) => (figure ? [{ ...app, figure }] : []))
    .sort((a, b) => a.figure.median - b.figure.median)
  const first = measured[0]?.figure
  const top = measured.at(-1)?.figure.median ?? 0

  return [
    ...measured.map((row) => ({
      ...row,
      best: first !== undefined && row.figure.min <= first.max,
      percent: top > 0 ? (100 * row.figure.median) / top : 0
    })),
    ...rows
      .filter((row) => !row.figure)
      .map((row) => ({ ...row, best: false, percent: 0 }))
  ]
}

/** Figure of xlr8 alone, by its key in the report of the release. */
export function getReleaseFigure(key: string): Figure {
  const figure = release.figures[key]
  if (!figure) throw new Error(`benchmarks.json has no "${key}"`)
  return figure
}

export interface ReleaseMetric {
  /** Its key in the report, always in milliseconds. */
  key: string
  name: string
  /** The key of its 99th percentile, when it goes with the mean. */
  p99?: string
  /** Shown in the landing page. */
  featured: boolean
}

const RELEASE_METRICS: readonly {
  key: string
  p99?: string
  featured?: boolean
  text: Record<Locale, string>
}[] = [
  {
    key: "typing.key_to_present_editor_ms_mean",
    p99: "typing.key_to_present_editor_ms_p99",
    featured: true,
    text: {
      en: "From the key to the screen, in the editor",
      es: "De la tecla a la pantalla, en el editor"
    }
  },
  {
    key: "throughput.frame_p99_ms",
    featured: true,
    text: {
      en: "p99 per frame, printing 100 MB",
      es: "p99 por fotograma, imprimiendo 100 MB"
    }
  },
  {
    key: "perf.first_frame_ms",
    featured: true,
    text: { en: "First frame", es: "Primer fotograma" }
  },
  {
    key: "files.open_10k_lines_ms",
    featured: true,
    text: {
      en: "Opening a 10,000-line file",
      es: "Abrir un archivo de 10.000 líneas"
    }
  },
  {
    key: "files.tree_first_rows_ms",
    featured: true,
    text: {
      en: "First rows of a 50,000-file repository",
      es: "Primeras filas de un repo de 50.000 archivos"
    }
  },
  {
    key: "scm.actions.stage_file.settled_p95_ms",
    featured: true,
    text: {
      en: "Staging a file, confirmed by git (p95)",
      es: "Preparar un archivo, confirmado por git (p95)"
    }
  },
  {
    key: "perf.tab_uncached_ms",
    text: {
      en: "Tab in a folder it has not read",
      es: "Tab en una carpeta que no ha leído"
    }
  },
  {
    key: "files.scroll_frame_p99_ms",
    text: {
      en: "p99 per frame, scrolling a file",
      es: "p99 por fotograma, al desplazar un archivo"
    }
  },
  {
    key: "files.index_50k_ms",
    text: {
      en: "Indexing 50,000 files",
      es: "Indexar 50.000 archivos"
    }
  },
  {
    key: "files.diff_large_ms",
    text: { en: "A large diff", es: "Un diff grande" }
  }
]

/** What only xlr8 can measure of itself. */
export function getReleaseMetrics(locale: Locale): ReleaseMetric[] {
  return RELEASE_METRICS.map(({ key, p99, featured = false, text }) => ({
    key,
    p99,
    featured,
    name: text[locale]
  }))
}

/** "1.26 ms", with fewer decimals the larger it is. */
export function formatMilliseconds(value: number, locale: Locale): string {
  const digits = value < 10 ? 2 : value < 100 ? 1 : 0
  return `${formatNumber(value, digits, locale)} ms`
}

/** "December 29, 2026" from "2026-12-29". */
export function formatDate(date: string, locale: Locale): string {
  return new Date(`${date}T00:00:00Z`).toLocaleDateString(
    locale === "es" ? "es-ES" : "en-US",
    { dateStyle: "long", timeZone: "UTC" }
  )
}
