/**
 * The terminal view's xterm.js, loaded when a terminal is opened and
 * destroyed when it is left. It only draws: it never answers the terminal's
 * queries, xlr8 already did.
 */
import { WebglAddon } from "@xterm/addon-webgl"
import { type ITheme, Terminal } from "@xterm/xterm"
import type { ThemeColors } from "./protocol"
import { type Cell, span } from "./span"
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
  /** What is selected, with the mouse or a finger. */
  selection(): string
  select(a: Cell, b: Cell): void
  unselect(): void
  /** The cell under a point of the page, kept inside the screen. */
  cellAt(x: number, y: number): Cell | null
  /** Where a cell is on the page, while it is on screen. */
  cellBox(cell: Cell): DOMRect | null
  cellHeight(): number
  /** The text of a row of the buffer. */
  line(row: number): string
  /** Moves through the history; negative is older. */
  scroll(lines: number): void
  atBottom(): boolean
  toBottom(): void
  /** A full-screen program, which keeps no history here. */
  alternate(): boolean
  /** Runs `changed` when the view moves or the text does. */
  watch(changed: () => void): void
  /** The mouse wheel on a full screen; positive scrolls up. */
  wheel(send: (lines: number) => void): void
  bracketedPaste(): boolean
  /** Scrolls the view so the cursor's line stays in sight. */
  reveal(): void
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

const FONT = '"xlr8 Term", "xlr8 Symbols", ui-monospace, Menlo, monospace'

/** The terminal's fonts have to be there before xterm measures a cell. */
export async function loadFonts(): Promise<void> {
  await Promise.all([
    document.fonts.load('14px "xlr8 Term"'),
    document.fonts.load('bold 14px "xlr8 Term"'),
    document.fonts.load('14px "xlr8 Symbols"', "\u273b\u23bf\u21b5")
  ]).catch(() => undefined)
}

/**
 * xterm sizes the WebGL canvas from the device-pixel box. Some browsers (and
 * device emulation) report it in CSS pixels, which draws the text several
 * times too big: there the DOM renderer is used instead.
 */
export function webglFits(element: HTMLElement): Promise<boolean> {
  return new Promise((resolve) => {
    const observer = new ResizeObserver(([entry]) => {
      observer.disconnect()
      const device = entry.devicePixelContentBoxSize?.[0]
      const expected = entry.contentRect.width * devicePixelRatio
      resolve(!device || Math.abs(device.inlineSize - expected) <= 2)
    })
    observer.observe(element)
  })
}

export function screen(container: HTMLElement, webgl: boolean): Screen {
  const term = new Terminal({
    disableStdin: true,
    scrollback: 1000,
    fontFamily: FONT,
    fontSize: 14,
    allowProposedApi: false
  })
  term.open(container)
  // Its input is never used; it must not raise the soft keyboard.
  term.textarea?.setAttribute("inputmode", "none")
  term.textarea?.setAttribute("tabindex", "-1")
  // WebGL draws blocks and box lines itself, so they join without seams.
  if (webgl) {
    try {
      const addon = new WebglAddon()
      addon.onContextLoss(() => addon.dispose())
      term.loadAddon(addon)
    } catch {
      // Without WebGL the DOM renderer stays.
    }
  }
  let size = 14
  let fitted = false

  const grid = () =>
    container.querySelector(".xterm-screen")?.getBoundingClientRect()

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
    selection: () => term.getSelection(),
    select: (a, b) => {
      const { col, row, length } = span(a, b, term.cols)
      term.select(col, row, length)
    },
    unselect: () => term.clearSelection(),
    cellAt: (x, y) => {
      const box = grid()
      if (!box) return null
      const clamp = (value: number, max: number) =>
        Math.min(max - 1, Math.max(0, Math.floor(value)))
      return {
        col: clamp(((x - box.left) / box.width) * term.cols, term.cols),
        row:
          term.buffer.active.viewportY +
          clamp(((y - box.top) / box.height) * term.rows, term.rows)
      }
    },
    cellBox: ({ col, row }) => {
      const box = grid()
      const at = row - term.buffer.active.viewportY
      if (!box || at < 0 || at >= term.rows) return null
      const width = box.width / term.cols
      const height = box.height / term.rows
      return new DOMRect(
        box.left + col * width,
        box.top + at * height,
        width,
        height
      )
    },
    cellHeight: () => (grid()?.height ?? term.rows * 16) / term.rows,
    line: (row) =>
      term.buffer.active.getLine(row)?.translateToString(false) ?? "",
    scroll: (lines) => term.scrollLines(lines),
    atBottom: () => term.buffer.active.viewportY >= term.buffer.active.baseY,
    toBottom: () => term.scrollToBottom(),
    alternate: () => term.buffer.active.type === "alternate",
    watch: (changed) => {
      term.onScroll(changed)
      term.onWriteParsed(changed)
      term.onResize(changed)
    },
    wheel: (send) =>
      term.attachCustomWheelEventHandler((event) => {
        if (term.buffer.active.type !== "alternate") return true
        event.preventDefault()
        if (event.deltaY) send(event.deltaY < 0 ? 3 : -3)
        return false
      }),
    bracketedPaste: () => term.modes.bracketedPasteMode,
    reveal: () => {
      const line = cell().height * (term.options.fontSize ?? size)
      // Two lines below the cursor: an agent's footer sits there.
      const bottom = (term.buffer.active.cursorY + 3) * line
      container.scrollTop = Math.max(0, bottom - container.clientHeight)
    },
    destroy: () => term.dispose()
  }
}
