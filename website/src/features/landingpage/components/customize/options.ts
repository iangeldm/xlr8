/*
 * The options of `config.json` the playground offers. Each key, default and
 * range is the one of the app: `options.test.ts` checks them against
 * `schemas/config.schema.json`.
 */
import type { Locale } from "@/libs/i18n"

type Value = string | number | boolean | string[] | null
export type Settings = Record<string, Value>
type Text = Record<Locale, string>

interface Base {
  /** Its path in config.json, like "font.size". */
  key: string
  label: Text
  /** What has to be known to use it. Shown once it is changed. */
  hint?: Text
  /** Behind “More options”. */
  more?: true
}

export type Option = Base &
  (
    | {
        kind: "range"
        value: number
        min: number
        max: number
        step: number
        unit?: string
      }
    /** A number that is `null` until it is chosen: `auto` is what it means. */
    | {
        kind: "auto-range"
        value: null
        min: number
        max: number
        step: number
        unit?: string
        auto: (settings: Settings) => number
      }
    | { kind: "choice"; value: string; choices: Record<string, Text | string> }
    | { kind: "switch"; value: boolean }
    | { kind: "font"; value: null }
    | { kind: "items"; value: string[]; choices: Record<string, Text> }
  )

export interface Group {
  id: "theme" | "text" | "interface" | "layout" | "terminal"
  label: Text
  options: Option[]
}

export const DEFAULT_THEME = "xlr8 Dark"

/** Size of the editor when `code_editor.font_size` is `null`. */
export const editorSize = (settings: Settings): number =>
  (settings["code_editor.font_size"] as number | null) ??
  Math.max(9, (settings["font.size"] as number) - 2)

export const GROUPS: Group[] = [
  { id: "theme", label: { en: "Theme", es: "Tema" }, options: [] },
  {
    id: "text",
    label: { en: "Text", es: "Texto" },
    options: [
      {
        key: "font.family",
        kind: "font",
        value: null,
        label: { en: "Font", es: "Fuente" },
        hint: {
          en: "It has to be installed on your computer.",
          es: "Tiene que estar instalada en tu equipo."
        }
      },
      {
        key: "font.size",
        kind: "range",
        value: 17,
        min: 6,
        max: 72,
        step: 1,
        unit: "px",
        label: { en: "Size", es: "Tamaño" }
      },
      {
        key: "font.line_height",
        kind: "range",
        value: 1.3,
        min: 1,
        max: 2,
        step: 0.05,
        label: { en: "Line height", es: "Interlineado" }
      },
      {
        key: "font.weight",
        kind: "range",
        value: 400,
        min: 100,
        max: 900,
        step: 100,
        label: { en: "Weight", es: "Grosor" }
      },
      {
        key: "font.bold_weight",
        more: true,
        kind: "range",
        value: 700,
        min: 100,
        max: 900,
        step: 100,
        label: { en: "Bold", es: "Negrita" }
      },
      {
        key: "code_editor.font_size",
        more: true,
        kind: "auto-range",
        value: null,
        min: 8,
        max: 32,
        step: 1,
        unit: "px",
        auto: editorSize,
        label: { en: "Editor", es: "Editor" }
      },
      {
        key: "code_editor.line_height",
        more: true,
        kind: "range",
        value: 1.5,
        min: 1,
        max: 2,
        step: 0.05,
        label: { en: "Editor lines", es: "Líneas del editor" }
      },
      {
        key: "code_editor.indent_guides",
        more: true,
        kind: "switch",
        value: true,
        label: { en: "Indent guides", es: "Guías de sangría" }
      },
      {
        key: "code_editor.word_wrap",
        more: true,
        kind: "switch",
        value: false,
        label: { en: "Wrap long lines", es: "Ajustar líneas largas" }
      }
    ]
  },
  {
    id: "interface",
    label: { en: "Interface", es: "Interfaz" },
    options: [
      {
        key: "ui_scale",
        kind: "range",
        value: 1.05,
        min: 0.5,
        max: 3,
        step: 0.05,
        label: { en: "Scale", es: "Escala" }
      },
      {
        key: "appearance.ui_font_size",
        more: true,
        kind: "auto-range",
        value: null,
        min: 11,
        max: 18,
        step: 1,
        unit: "px",
        auto: () => 13,
        label: { en: "Text", es: "Texto" }
      },
      {
        key: "appearance.density",
        kind: "choice",
        value: "normal",
        choices: {
          normal: "Normal",
          compact: { en: "Compact", es: "Compacta" }
        },
        label: { en: "Density", es: "Densidad" }
      },
      {
        key: "appearance.corner_radius",
        kind: "range",
        value: 1,
        min: 0,
        max: 2,
        step: 0.1,
        unit: "×",
        label: { en: "Corners", es: "Esquinas" }
      },
      {
        key: "appearance.opacity",
        kind: "range",
        value: 1,
        min: 0.3,
        max: 1,
        step: 0.05,
        label: { en: "Opacity", es: "Opacidad" }
      },
      {
        key: "appearance.backdrop",
        more: true,
        kind: "choice",
        value: "none",
        choices: {
          none: { en: "None", es: "Ninguno" },
          blur: { en: "Blur", es: "Desenfoque" },
          mica: "Mica"
        },
        label: { en: "Backdrop", es: "Fondo" },
        hint: {
          en: "It shows with an opacity below 1. Mica needs Windows 11.",
          es: "Se ve con una opacidad menor que 1. Mica necesita Windows 11."
        }
      }
    ]
  },
  {
    id: "layout",
    label: { en: "Layout", es: "Paneles" },
    options: [
      {
        key: "layout.mode",
        kind: "choice",
        value: "both",
        choices: {
          both: { en: "Both", es: "Ambos" },
          tabs: { en: "Tabs", es: "Pestañas" },
          sidebar: { en: "Panel", es: "Panel" }
        },
        label: { en: "Sessions", es: "Sesiones" }
      },
      {
        key: "layout.sidebar_open",
        more: true,
        kind: "switch",
        value: true,
        label: { en: "Panel open", es: "Panel abierto" }
      },
      {
        key: "layout.panels.sessions",
        kind: "choice",
        value: "left",
        choices: {
          left: { en: "Left", es: "Izquierda" },
          right: { en: "Right", es: "Derecha" }
        },
        label: { en: "Panel side", es: "Lado del panel" },
        hint: {
          en: "If you already moved your panels, use “Reset positions” in Settings.",
          es: "Si ya moviste tus paneles, usa «Reset positions» en Settings."
        }
      },
      {
        key: "layout.sidebar_width",
        more: true,
        kind: "range",
        value: 240,
        min: 160,
        max: 480,
        step: 10,
        unit: "px",
        label: { en: "Panel width", es: "Ancho del panel" }
      },
      {
        key: "layout.sessions_zoom",
        more: true,
        kind: "range",
        value: 1,
        min: 0.7,
        max: 1.6,
        step: 0.05,
        unit: "×",
        label: { en: "Panel zoom", es: "Zoom del panel" }
      },
      {
        key: "layout.content_zoom",
        more: true,
        kind: "range",
        value: 1,
        min: 0.7,
        max: 1.6,
        step: 0.05,
        unit: "×",
        label: { en: "Content zoom", es: "Zoom del contenido" }
      },
      {
        key: "layout.mosaic.gap",
        kind: "range",
        value: 6,
        min: 0,
        max: 16,
        step: 1,
        unit: "px",
        label: { en: "Gap", es: "Espacio" }
      },
      {
        key: "layout.mosaic.pane_headers",
        more: true,
        kind: "switch",
        value: true,
        label: { en: "Window headers", es: "Cabeceras de ventana" }
      },
      {
        key: "layout.mosaic.focus_border",
        more: true,
        kind: "switch",
        value: true,
        label: { en: "Active window border", es: "Borde de la activa" }
      },
      {
        key: "layout.status_bar.visible",
        kind: "switch",
        value: true,
        label: { en: "Status bar", es: "Barra de estado" }
      },
      {
        key: "layout.status_bar.items",
        more: true,
        kind: "items",
        value: ["profile", "cwd", "branch", "activity"],
        choices: {
          profile: { en: "Profile", es: "Perfil" },
          cwd: { en: "Folder", es: "Carpeta" },
          branch: { en: "Branch", es: "Rama" }
        },
        label: { en: "In the bar", es: "En la barra" }
      },
      {
        key: "ui.show_app_usage",
        more: true,
        kind: "switch",
        value: false,
        label: { en: "CPU, GPU and memory", es: "CPU, GPU y memoria" }
      }
    ]
  },
  {
    id: "terminal",
    label: { en: "Terminal", es: "Terminal" },
    options: [
      {
        key: "blocks.enabled",
        kind: "switch",
        value: true,
        label: { en: "Command blocks", es: "Bloques de comandos" }
      },
      {
        key: "cursor.shape",
        kind: "choice",
        value: "block",
        choices: {
          block: { en: "Block", es: "Bloque" },
          beam: { en: "Beam", es: "Barra" },
          underline: { en: "Underline", es: "Subrayado" }
        },
        label: { en: "Cursor", es: "Cursor" },
        hint: {
          en: "The one of classic terminals. The command field has its own.",
          es: "El de las terminales clásicas. El campo de comandos tiene el suyo."
        }
      },
      {
        key: "cursor.blink",
        kind: "switch",
        value: false,
        label: { en: "Blinking cursor", es: "Cursor parpadeante" }
      },
      {
        key: "padding",
        kind: "range",
        value: 4,
        min: 0,
        max: 64,
        step: 1,
        unit: "px",
        label: { en: "Margin", es: "Margen" },
        hint: { en: "In classic terminals.", es: "En las terminales clásicas." }
      }
    ]
  }
]

export const DEFAULTS: Settings = Object.fromEntries(
  GROUPS.flatMap((group) => group.options.map(({ key, value }) => [key, value]))
)

/** Colors of `appearance.dark` and `appearance.light` the playground offers. */
export const COLORS: { key: string; label: Text }[] = [
  { key: "accent", label: { en: "Accent", es: "Acento" } },
  { key: "stage", label: { en: "Terminal", es: "Terminal" } },
  { key: "surface", label: { en: "Bars and panels", es: "Barras y paneles" } },
  { key: "fill", label: { en: "Selected", es: "Seleccionado" } },
  { key: "border", label: { en: "Borders", es: "Bordes" } },
  { key: "text", label: { en: "Text", es: "Texto" } },
  {
    key: "text_muted",
    label: { en: "Secondary text", es: "Texto secundario" }
  },
  { key: "success", label: { en: "Success", es: "Éxito" } }
]

const same = (a: Value, b: Value) => JSON.stringify(a) === JSON.stringify(b)

/**
 * What to write in config.json: the theme and what differs from the defaults,
 * as xlr8 does. The colors are `appearance.<variant>.<color>` in `settings`.
 */
export function buildConfig(
  theme: string,
  settings: Settings
): Record<string, unknown> {
  const config: Record<string, unknown> = {
    $schema: "./config.schema.json",
    version: 1,
    theme
  }
  for (const [path, value] of Object.entries(settings)) {
    if (same(value, DEFAULTS[path] ?? null)) continue
    const keys = path.split(".")
    const last = keys.pop() as string
    let at = config
    for (const key of keys) at = (at[key] ??= {}) as Record<string, unknown>
    at[last] = value
  }
  return config
}
