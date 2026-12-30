/**
 * Figures of the benchmarks, taken from the reports in `docs/bench/`.
 * `scripts/bench-web.mjs` writes the JSON: no component writes a figure.
 */
import {
  compare as compareData,
  release as releaseData
} from "@/config/benchmarks.json"
import type { Locale } from "@/libs/i18n"

export type AppId = "xlr8" | "warp" | "vscode"

export interface Figure {
  median: number
  min: number
  max: number
  runs: number
}

export type MetricId =
  "startup_ms" | "idle_memory_bytes" | "idle_cpu_pct" | "dump_seconds"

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
  { id: "warp", name: "Warp" },
  { id: "vscode", name: "VS Code" }
]

type Unit = "ms" | "s" | "MiB" | "%"

export interface Metric {
  id: MetricId
  name: string
  unit: Unit
}

const METRICS: readonly {
  id: MetricId
  unit: Unit
  text: Record<Locale, string>
}[] = [
  {
    id: "startup_ms",
    unit: "ms",
    text: { en: "Startup", es: "Arranque" }
  },
  {
    id: "idle_memory_bytes",
    unit: "MiB",
    text: { en: "Memory at rest", es: "Memoria en reposo" }
  },
  {
    id: "idle_cpu_pct",
    unit: "%",
    text: { en: "CPU at rest, of one core", es: "CPU en reposo, de un núcleo" }
  },
  {
    id: "dump_seconds",
    unit: "s",
    text: { en: "Printing 100 MB of text", es: "Imprimir 100 MB de texto" }
  }
]

export function getMetrics(locale: Locale): Metric[] {
  return METRICS.map(({ id, unit, text }) => ({
    id,
    unit,
    name: text[locale]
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

/** Short, with its unit: "1.7 s" or "78 MiB". For the landing page. */
export function formatShort(
  id: MetricId,
  value: number,
  locale: Locale
): string {
  switch (id) {
    case "startup_ms":
      return `${formatNumber(value / 1000, 1, locale)} s`
    case "idle_memory_bytes":
      return `${formatNumber(value / 1024 / 1024, 0, locale)} MiB`
    case "idle_cpu_pct":
      return `${formatNumber(value, 1, locale)} %`
    case "dump_seconds":
      return `${formatNumber(value, 0, locale)} s`
  }
}

/** Whether every range overlaps the one of the lowest: there is no order. */
export function isTied(id: MetricId): boolean {
  const figures = APPS.flatMap((app) => compare.apps[app.id].figures[id] ?? [])
  const [lowest] = [...figures].sort((a, b) => a.median - b.median)
  return figures.every((figure) => figure.min <= lowest.max)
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
    text: {
      en: "First rows of a 50,000-file repository",
      es: "Primeras filas de un repo de 50.000 archivos"
    }
  },
  {
    key: "scm.actions.stage_file.settled_p95_ms",
    text: {
      en: "Staging a file, confirmed by git (p95)",
      es: "Preparar un archivo, confirmado por git (p95)"
    }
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
