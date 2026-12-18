/** The Terminal section: the live screen, its keys and the command field. */
import type { Client } from "./client"
import { keys } from "./keys"
import { FRAME_SNAPSHOT, type OutputFrame, type ThemeColors } from "./protocol"
import type { Screen } from "./terminal"
import { button, el, sheet, toast } from "./ui"

export interface Preferences {
  fontSize: number
  fitWidth: boolean
}

export interface TerminalView {
  nodes: HTMLElement[]
  output(frame: OutputFrame): void
  size(cols: number, rows: number, fitted: boolean): void
  theme(colors: ThemeColors): void
  title(text: string): void
  /** Opens the terminal again (after a reconnection, or «Refresh»). */
  reopen(): void
  destroy(): void
}

export function terminalView(
  client: Client,
  tab: number,
  preferences: Preferences,
  theme: ThemeColors | null,
  command: { text: string }
): TerminalView {
  const container = el("div", { className: "viewport" })
  const title = el("strong")
  let screen: Screen | null = null
  let pending: (() => void)[] = []
  let fitted = false
  let gone = false
  const readOnly = client.permission === "read_only"

  const whenReady = (action: (screen: Screen) => void) => {
    if (screen) action(screen)
    else pending.push(() => screen && action(screen))
  }
  const open = () => client.send({ t: "open", tab })
  void import("./terminal").then((module) => {
    if (gone) return
    screen = module.screen(container)
    if (theme) screen.theme(theme)
    screen.font(preferences.fontSize, preferences.fitWidth)
    pending.forEach((run) => run())
    pending = []
    open()
  })

  const capture = keys((press) => client.send({ t: "key", tab, press }))
  if (!readOnly) container.addEventListener("click", () => capture.focus())

  const field = el("textarea", {
    rows: 1,
    placeholder: "Command…",
    autocapitalize: "off",
    spellcheck: false,
    value: command.text
  })
  const changed = () => {
    command.text = field.value
    field.rows = Math.min(4, field.value.split("\n").length)
  }
  field.oninput = changed
  const run = () => {
    if (!field.value) return
    // Kept in the field when it cannot be sent; never sent on its own.
    if (!client.send({ t: "run", tab, text: field.value })) {
      toast("Not connected.")
      return
    }
    field.value = ""
    changed()
  }

  const fit = () => {
    const size = screen?.capacity(preferences.fontSize)
    if (size) client.send({ t: "fit", tab, ...size })
  }
  const fitButton = button("Fit to my screen", () => {
    if (fitted) client.send({ t: "unfit" })
    else fit()
  })
  const paste = async () => {
    let text: string
    try {
      text = await navigator.clipboard.readText()
    } catch {
      toast("Cannot read the clipboard.")
      return
    }
    if (!text) return
    if (
      text.includes("\n") &&
      !screen?.bracketedPaste() &&
      !window.confirm("Paste several lines? Each one may run as a command.")
    )
      return
    client.send({ t: "paste", tab, text })
  }
  const copy = () => {
    const text = screen?.text() ?? ""
    sheet(
      "Copy",
      button("Copy all", () => {
        void navigator.clipboard
          .writeText(text)
          .then(() => toast("Copied."))
          .catch(() => toast("Cannot write the clipboard."))
      }),
      el("pre", { textContent: text })
    )
  }

  const toolbar = el(
    "div",
    { className: "toolbar" },
    title,
    !readOnly && fitButton,
    button("Copy", copy),
    !readOnly && button("Paste", () => void paste()),
    button("Refresh", () => open())
  )
  const nodes: HTMLElement[] = [toolbar, container]
  if (readOnly) {
    nodes.push(
      el("p", {
        className: "hint composer",
        textContent: "Read only: you can watch."
      })
    )
  } else {
    nodes.push(
      capture.capture,
      capture.bar,
      el(
        "div",
        { className: "composer" },
        field,
        button("Send", run, "button primary")
      )
    )
  }

  // A fitted terminal follows the keyboard and the rotation.
  let resizing = 0
  const observer = new ResizeObserver(() => {
    window.clearTimeout(resizing)
    resizing = window.setTimeout(() => {
      if (fitted) fit()
      else screen?.font(preferences.fontSize, preferences.fitWidth)
    }, 250)
  })
  observer.observe(container)

  return {
    nodes,
    output: (frame) => {
      if (frame.tab !== tab) return
      whenReady((s) => {
        // The snapshot starts with a reset of its own.
        s.write(frame.content)
        if (frame.kind === FRAME_SNAPSHOT) container.scrollTop = 1e9
      })
    },
    size: (cols, rows, byPhone) => {
      fitted = byPhone
      fitButton.textContent = byPhone ? "Give back size" : "Fit to my screen"
      whenReady((s) => s.resize(cols, rows))
    },
    theme: (colors) => whenReady((s) => s.theme(colors)),
    title: (text) => {
      title.textContent = text
    },
    reopen: () => whenReady(() => open()),
    destroy: () => {
      gone = true
      observer.disconnect()
      screen?.destroy()
      screen = null
    }
  }
}
