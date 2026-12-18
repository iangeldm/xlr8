/**
 * The terminal view's xterm.js, loaded when a terminal is opened and
 * destroyed when it is left. It only draws: it never answers the terminal's
 * queries, xlr8 already did.
 */
import { type ITheme, Terminal } from "@xterm/xterm"
import type { ThemeColors } from "./protocol"
import "@xterm/xterm/css/xterm.css"

export interface Screen {
  write(data: Uint8Array): void
  resize(cols: number, rows: number): void
  /** With `fit`, the font shrinks until the columns fit the width. */
  font(size: number, fit: boolean): void
  theme(colors: ThemeColors): void
  /** Columns and rows that would fill the view at `size`. */
  capacity(size: number): { cols: number; rows: number }
  /** The history and the screen as plain text. */
  text(): string
  bracketedPaste(): boolean
  destroy(): void
}

function xtermTheme(colors: ThemeColors): ITheme {
  const names = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "brightBlack",
    "brightRed",
    "brightGreen",
    "brightYellow",
    "brightBlue",
    "brightMagenta",
    "brightCyan",
    "brightWhite"
  ] as const
  const ansi = Object.fromEntries(
    names.map((name, i) => [name, colors.ansi[i]])
  )
  return {
    ...ansi,
    background: colors.background,
    foreground: colors.foreground,
    cursor: colors.cursor,
    selectionBackground: colors.selection
  }
}

export function screen(container: HTMLElement): Screen {
  const term = new Terminal({
    disableStdin: true,
    scrollback: 1000,
    fontFamily: "ui-monospace, Menlo, Consolas, monospace",
    fontSize: 14,
    allowProposedApi: false
  })
  term.open(container)
  let size = 14
  let fitted = false

  /** Width and height of one cell per pixel of font size. */
  const cell = () => {
    const grid = container.querySelector<HTMLElement>(".xterm-screen")
    const current = term.options.fontSize ?? size
    return {
      width: grid ? grid.offsetWidth / term.cols / current : 0.6,
      height: grid ? grid.offsetHeight / term.rows / current : 1.2
    }
  }
  const apply = () => {
    const width = cell().width || 0.6
    const wanted = fitted
      ? Math.min(size, container.clientWidth / (term.cols * width))
      : size
    term.options.fontSize = Math.max(4, Math.floor(wanted * 10) / 10)
  }

  return {
    write: (data) => term.write(data),
    resize: (cols, rows) => {
      term.resize(cols, rows)
      apply()
    },
    font: (next, fit) => {
      size = next
      fitted = fit
      apply()
    },
    theme: (colors) => {
      term.options.theme = xtermTheme(colors)
      container.style.background = colors.background
    },
    capacity: (next) => {
      const { width, height } = cell()
      return {
        cols: Math.floor(container.clientWidth / (next * (width || 0.6))),
        rows: Math.floor(container.clientHeight / (next * (height || 1.2)))
      }
    },
    text: () => {
      const buffer = term.buffer.active
      let text = ""
      for (let i = 0; i < buffer.length; i++) {
        const line = buffer.getLine(i)
        if (!line) continue
        if (i > 0 && !line.isWrapped) text += "\n"
        text += line.translateToString(!buffer.getLine(i + 1)?.isWrapped)
      }
      return text.replace(/\n+$/, "")
    },
    bracketedPaste: () => term.modes.bracketedPasteMode,
    destroy: () => term.dispose()
  }
}
