import { useMemo, useState } from "preact/hooks"
import { copyToClipboard } from "@/libs/clipboard"
import type { Locale } from "@/libs/i18n"

interface ThemePreset {
  id: string
  name: string
  bg: string
  surface: string
  border: string
  fg: string
  muted: string
  accent: string
  green: string
}

/** The two of xlr8 have the colors of assets/themes/xlr8-{dark,light}.json. */
const PRESETS: ThemePreset[] = [
  {
    id: "xlr8-dark",
    name: "xlr8 Dark",
    bg: "#000000",
    surface: "#0e0e0e",
    border: "#202020",
    fg: "#f5f5f5",
    muted: "#a3a3a3",
    accent: "#61a4ff",
    green: "#3fb950"
  },
  {
    id: "tokyo-night",
    name: "Tokyo Night",
    bg: "#1a1b26",
    surface: "#16161e",
    border: "#292e42",
    fg: "#c0caf5",
    muted: "#7aa2f7",
    accent: "#7aa2f7",
    green: "#9ece6a"
  },
  {
    id: "catppuccin",
    name: "Catppuccin",
    bg: "#1e1e2e",
    surface: "#181825",
    border: "#313244",
    fg: "#cdd6f4",
    muted: "#a6adc8",
    accent: "#cba6f7",
    green: "#a6e3a1"
  },
  {
    id: "nord",
    name: "Nord",
    bg: "#2e3440",
    surface: "#272c36",
    border: "#3b4252",
    fg: "#eceff4",
    muted: "#88c0d0",
    accent: "#88c0d0",
    green: "#a3be8c"
  },
  {
    id: "gruvbox",
    name: "Gruvbox",
    bg: "#1d2021",
    surface: "#181a1b",
    border: "#3c3836",
    fg: "#ebdbb2",
    muted: "#a89984",
    accent: "#fabd2f",
    green: "#b8bb26"
  },
  {
    id: "xlr8-light",
    name: "xlr8 Light",
    bg: "#ffffff",
    surface: "#f0f0f0",
    border: "#dbdbdb",
    fg: "#0a0a0a",
    muted: "#5c5c5c",
    accent: "#61a4ff",
    green: "#1a7f37"
  }
]

const ACCENT_SWATCHES = {
  en: [
    { label: "Blue", hex: "#61a4ff" },
    { label: "Violet", hex: "#bc8cff" },
    { label: "Emerald", hex: "#3fb950" },
    { label: "Amber", hex: "#f69220" },
    { label: "Coral", hex: "#ff5f57" },
    { label: "Cyan", hex: "#39c5cf" }
  ],
  es: [
    { label: "Azul", hex: "#61a4ff" },
    { label: "Violeta", hex: "#bc8cff" },
    { label: "Esmeralda", hex: "#3fb950" },
    { label: "Ámbar", hex: "#f69220" },
    { label: "Coral", hex: "#ff5f57" },
    { label: "Cian", hex: "#39c5cf" }
  ]
} as const

type SidebarPos = "left" | "right" | "hidden"

interface Props {
  locale?: Locale
}

export default function ThemePlayground({ locale = "en" }: Props) {
  const [presetId, setPresetId] = useState<string>("xlr8-dark")
  const [customAccent, setCustomAccent] = useState<string | null>(null)
  const [sidebarPos, setSidebarPos] = useState<SidebarPos>("left")
  const [fontSize, setFontSize] = useState<number>(15)
  const [copied, setCopied] = useState<boolean>(false)

  const copy =
    locale === "es"
      ? {
          accentGroup: "Color de acento",
          accentPrefix: "Acento",
          positions: [
            { id: "left" as const, label: "Izq" },
            { id: "right" as const, label: "Der" },
            { id: "hidden" as const, label: "Oculto" }
          ],
          copyLabel: "Copiar",
          copiedLabel: "Copiado ✓",
          note: "Guardas el archivo y la terminal aplica tu tema al instante."
        }
      : {
          accentGroup: "Accent color",
          accentPrefix: "Accent",
          positions: [
            { id: "left" as const, label: "Left" },
            { id: "right" as const, label: "Right" },
            { id: "hidden" as const, label: "Hidden" }
          ],
          copyLabel: "Copy",
          copiedLabel: "Copied ✓",
          note: "Save the file and the terminal applies your theme instantly."
        }

  const swatches = ACCENT_SWATCHES[locale] ?? ACCENT_SWATCHES.en

  const preset = useMemo(
    () => PRESETS.find((p) => p.id === presetId) ?? PRESETS[0],
    [presetId]
  )

  const activeAccent = customAccent ?? preset.accent

  const configJson = useMemo(() => {
    return JSON.stringify(
      {
        theme: preset.name,
        colors: {
          accent: activeAccent,
          background: preset.bg
        },
        font: {
          family: "Geist Mono",
          size: fontSize
        },
        sidebar: {
          position: sidebarPos
        }
      },
      null,
      2
    )
  }, [preset, activeAccent, fontSize, sidebarPos])

  const handleCopy = async () => {
    await copyToClipboard(configJson)
    setCopied(true)
    window.setTimeout(() => setCopied(false), 1500)
  }

  return (
    <div class="space-y-8">
      {/* Clean inline studio controls — no heavy boxes */}
      <div class="flex flex-wrap items-center justify-between gap-6">
        {/* Theme selector pills */}
        <div class="flex flex-wrap items-center gap-1.5">
          {PRESETS.map((p) => {
            const active = p.id === preset.id
            return (
              <button
                key={p.id}
                type="button"
                onClick={() => {
                  setPresetId(p.id)
                  setCustomAccent(null)
                }}
                class={`inline-flex items-center gap-2 rounded-md px-3 py-1.5 text-xs transition-colors ${
                  active
                    ? "bg-xlr8-elevated font-medium text-xlr8-fg"
                    : "text-xlr8-muted hover:text-xlr8-fg"
                }`}
              >
                <span
                  class="h-2.5 w-2.5 rounded-full ring-1 ring-xlr8-fg/20"
                  style={{ backgroundColor: p.bg }}
                  aria-hidden="true"
                />
                <span>{p.name}</span>
              </button>
            )
          })}
        </div>

        {/* Accent swatches + Layout + Font size */}
        <div class="flex flex-wrap items-center gap-5">
          <div
            class="flex items-center gap-2"
            role="group"
            aria-label={copy.accentGroup}
          >
            {swatches.map((sw) => {
              const selected = activeAccent.toLowerCase() === sw.hex
              return (
                <button
                  key={sw.hex}
                  type="button"
                  title={sw.label}
                  aria-label={`${copy.accentPrefix} ${sw.label}`}
                  onClick={() => setCustomAccent(sw.hex)}
                  class={`h-4 w-4 rounded-full transition-transform hover:scale-125 ${
                    selected
                      ? "scale-125 ring-2 ring-xlr8-fg ring-offset-2 ring-offset-xlr8-bg"
                      : ""
                  }`}
                  style={{ backgroundColor: sw.hex }}
                />
              )
            })}
          </div>

          <div class="flex items-center gap-1 font-mono text-[11px]">
            {copy.positions.map((opt) => (
              <button
                key={opt.id}
                type="button"
                onClick={() => setSidebarPos(opt.id)}
                class={`rounded-md px-2.5 py-1 transition-colors ${
                  sidebarPos === opt.id
                    ? "bg-xlr8-elevated text-xlr8-fg"
                    : "text-xlr8-dim hover:text-xlr8-fg"
                }`}
              >
                {opt.label}
              </button>
            ))}
          </div>

          <div class="flex items-center gap-1 font-mono text-[11px]">
            {[14, 15, 16].map((sz) => (
              <button
                key={sz}
                type="button"
                onClick={() => setFontSize(sz)}
                class={`rounded-md px-2 py-1 tabular-nums transition-colors ${
                  fontSize === sz
                    ? "bg-xlr8-elevated text-xlr8-fg"
                    : "text-xlr8-dim hover:text-xlr8-fg"
                }`}
              >
                {sz}px
              </button>
            ))}
          </div>
        </div>
      </div>

      {/* Live Preview Canvas + Live config.json (seamless split) */}
      <div class="grid gap-8 lg:grid-cols-12 lg:items-stretch">
        {/* Live themed xlr8 miniature window */}
        <div
          class="flex flex-col overflow-hidden rounded-[10px] border transition-colors duration-300 lg:col-span-8"
          style={{
            backgroundColor: preset.bg,
            borderColor: preset.border,
            color: preset.fg
          }}
        >
          {/* Titlebar */}
          <div class="flex h-10 items-center justify-between px-3.5">
            <div class="flex items-center gap-2">
              <span class="h-2.5 w-2.5 rounded-full bg-[#ff5f57]" />
              <span class="h-2.5 w-2.5 rounded-full bg-[#febc2e]" />
              <span class="h-2.5 w-2.5 rounded-full bg-[#28c840]" />
              <span
                class="ml-2 font-mono text-xs"
                style={{ color: preset.muted }}
              >
                {preset.name}
              </span>
            </div>
            <span
              class="font-mono text-[11px]"
              style={{ color: activeAccent }}
            >
              hot-reload · 35 ms
            </span>
          </div>

          {/* Workspace body */}
          <div class="flex min-h-[280px] flex-1">
            {sidebarPos === "left" && (
              <div class="hidden w-40 shrink-0 p-3 font-mono text-xs sm:block">
                <div
                  class="mb-2 text-[10px] tracking-wider uppercase"
                  style={{ color: preset.muted }}
                >
                  Sessions
                </div>
                <div
                  class="rounded-md px-2 py-1.5 font-medium transition-colors duration-300"
                  style={{
                    backgroundColor: preset.surface,
                    color: preset.fg
                  }}
                >
                  Claude Code
                </div>
                <div
                  class="mt-1 px-2 py-1.5"
                  style={{ color: preset.muted }}
                >
                  pnpm dev
                </div>
                <div
                  class="mt-1 px-2 py-1.5"
                  style={{ color: preset.muted }}
                >
                  xlr8
                </div>
              </div>
            )}

            <div
              class="flex flex-1 flex-col justify-between p-5 font-mono transition-all duration-200"
              style={{ fontSize: `${fontSize - 2}px` }}
            >
              <div class="space-y-3">
                <div
                  class="flex items-center justify-between text-[11px]"
                  style={{ color: preset.muted }}
                >
                  <span>~/dev/app · main</span>
                  <span style={{ color: preset.green }}>✓ 12 ms</span>
                </div>
                <div class="font-medium">cargo build --release</div>
                <div style={{ color: preset.green }}>
                  Finished `release` profile [optimized] in 2.14s
                </div>
              </div>

              <div
                class="mt-6 rounded-[10px] px-3.5 py-2.5 transition-colors duration-300"
                style={{ backgroundColor: preset.surface }}
              >
                <div class="flex items-center gap-2">
                  <span
                    class="font-bold"
                    style={{ color: activeAccent }}
                  >
                    &gt;
                  </span>
                  <span>xlr8 --theme &quot;{preset.name}&quot;</span>
                  <span
                    class="inline-block h-3.5 w-1.5 animate-pulse"
                    style={{ backgroundColor: activeAccent }}
                  />
                </div>
              </div>
            </div>

            {sidebarPos === "right" && (
              <div class="hidden w-40 shrink-0 p-3 font-mono text-xs sm:block">
                <div
                  class="mb-2 text-[10px] tracking-wider uppercase"
                  style={{ color: preset.muted }}
                >
                  Sessions
                </div>
                <div
                  class="rounded-md px-2 py-1.5 font-medium transition-colors duration-300"
                  style={{
                    backgroundColor: preset.surface,
                    color: preset.fg
                  }}
                >
                  Claude Code
                </div>
                <div
                  class="mt-1 px-2 py-1.5"
                  style={{ color: preset.muted }}
                >
                  pnpm dev
                </div>
                <div
                  class="mt-1 px-2 py-1.5"
                  style={{ color: preset.muted }}
                >
                  xlr8
                </div>
              </div>
            )}
          </div>
        </div>

        {/* Live generated config.json — clean borderless code column */}
        <div class="flex flex-col justify-between rounded-[10px] bg-xlr8-elevated p-5 lg:col-span-4">
          <div>
            <div class="flex items-center justify-between font-mono text-xs">
              <span class="text-xlr8-fg">config.json</span>
              <button
                type="button"
                onClick={handleCopy}
                class="text-xlr8-blue transition-opacity hover:opacity-80"
              >
                {copied ? copy.copiedLabel : copy.copyLabel}
              </button>
            </div>
            <pre class="mt-4 overflow-x-auto font-mono text-xs leading-relaxed text-xlr8-muted">
              <code>{configJson}</code>
            </pre>
          </div>
          <p class="mt-6 font-mono text-[11px] text-xlr8-dim">{copy.note}</p>
        </div>
      </div>
    </div>
  )
}
