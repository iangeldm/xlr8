/*
 * The colors of a theme with the overrides of `appearance`, resolved in the
 * same way as the app: `ColorOverrides::apply` (src/config/appearance.rs) and
 * `resolve_ui` (src/config/theme.rs).
 */
import type { Settings } from "./options"

export interface Theme {
  name: string
  variant: string
  ansi: Record<string, string>
  foreground: string
  terminal_foreground?: string
  background: string
  cursor: string
  cursor_text: string
  ui: {
    surface: string
    surface_elevated: string
    border: string
    accent: string
    text_muted: string
    success: string
    accent_soft?: string
    chip_background?: string
    chip_text?: string
    chrome?: string
    fill?: string
    syntax?: Record<string, string>
  }
}

export interface Colors {
  light: boolean
  /** Background of the terminal and the editor. */
  stage: string
  surface: string
  chrome: string
  fill: string
  selected: string
  border: string
  accent: string
  text: string
  terminalText: string
  muted: string
  success: string
  chip: string
  chipText: string
  cursor: string
  cursorText: string
  ansi: Record<string, string>
  syntax: {
    comment: string
    string: string
    number: string
    keyword: string
    fn: string
    type: string
    property: string
    punctuation: string
    heading: string
  }
}

const channels = (hex: string) =>
  [1, 3, 5].map((at) => Number.parseInt(hex.slice(at, at + 2), 16))

/** `t = 0` is `a`, `t = 1` is `b`, in sRGB. */
export function mix(a: string, b: string, t: number): string {
  const to = channels(b)
  return (
    "#" +
    channels(a)
      .map((from, i) =>
        Math.round(from + (to[i] - from) * t)
          .toString(16)
          .padStart(2, "0")
      )
      .join("")
  )
}

export function resolveColors(theme: Theme, settings: Settings): Colors {
  const own = (key: string) =>
    (settings[`appearance.${theme.variant}.${key}`] as string | null) ??
    undefined
  const { ui, ansi } = theme
  const syntax = ui.syntax ?? {}

  const stage = own("stage") ?? theme.background
  const text = own("text") ?? theme.foreground
  const surface = own("surface") ?? ui.surface
  const elevated = own("surface") ?? ui.surface_elevated
  const accent = own("accent") ?? ui.accent
  const muted = own("text_muted") ?? ui.text_muted
  const string = syntax.string ?? ansi.green
  const parameter = syntax.parameter ?? ansi.bright_red

  return {
    light: theme.variant === "light",
    stage,
    surface,
    chrome: own("surface") ?? ui.chrome ?? surface,
    fill: own("fill") ?? ui.fill ?? mix(surface, text, 0.08),
    selected: own("fill") ?? ui.accent_soft ?? mix(surface, accent, 0.18),
    border: own("border") ?? ui.border,
    accent,
    text,
    terminalText: own("text") ?? theme.terminal_foreground ?? text,
    muted,
    success: own("success") ?? ui.success,
    chip: own("fill") ?? ui.chip_background ?? elevated,
    chipText: own("text_muted") ?? ui.chip_text ?? mix(muted, text, 0.5),
    cursor: theme.cursor,
    cursorText: theme.cursor_text,
    ansi,
    syntax: {
      comment: syntax.comment ?? muted,
      string,
      number: syntax.number ?? ansi.yellow,
      keyword: syntax.keyword ?? ansi.magenta,
      fn: syntax.function ?? ansi.blue,
      type: syntax.type ?? ansi.cyan,
      property: syntax.property ?? parameter,
      punctuation: syntax.punctuation ?? mix(stage, text, 0.8),
      heading: syntax.heading ?? ansi.blue
    }
  }
}

/** The color of the theme that an override of `key` replaces. */
export function themeColor(theme: Theme, key: string): string {
  const colors = resolveColors(theme, {})
  const values: Record<string, string> = {
    ...{ accent: colors.accent, stage: colors.stage, surface: colors.surface },
    ...{ fill: colors.fill, border: colors.border, text: colors.text },
    ...{ text_muted: colors.muted, success: colors.success }
  }
  return values[key]
}
