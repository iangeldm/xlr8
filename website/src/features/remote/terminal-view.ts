/** The Terminal section: the live screen, its keys and the command field. */
import { type BlocksView, blocksView } from "./blocks"
import { brandMark } from "./brands"
import type { Client } from "./client"
import { onSwipe } from "./gestures"
import { type IconName, icon } from "./icons"
import { keys } from "./keys"
import { processControl } from "./process"
import {
  FRAME_SNAPSHOT,
  type OutputFrame,
  type ServerMessage,
  type SessionInfo,
  type ThemeColors
} from "./protocol"
import type { Screen } from "./terminal"
import { touch } from "./touch"
import { el, iconButton, sheet, toast } from "./ui"

export interface Preferences {
  fontSize: number
  fitWidth: boolean
  /** Each terminal takes this screen's size, whatever its pane has. */
  autoFit?: boolean
}

export interface TerminalView {
  nodes: HTMLElement[]
  output(frame: OutputFrame): void
  size(cols: number, rows: number, fitted: boolean): void
  theme(colors: ThemeColors): void
  /** Names the terminal and what runs in it. */
  session(info: SessionInfo): void
  /** Blocks, outputs and refusals of its requests. */
  answer(message: ServerMessage): void
  /** Opens the terminal again (after a reconnection, or «Refresh»). */
  reopen(): void
  destroy(): void
}

export function terminalView(
  client: Client,
  tab: number,
  preferences: Preferences,
  theme: ThemeColors | null,
  command: { text: string },
  switcher: () => void,
  /** Goes to the previous or the next terminal. */
  go: (step: -1 | 1) => void
): TerminalView {
  const container = el("div", { className: "viewport" })
  const title = el("strong")
  const mark = el("span", { className: "mark" })
  // The status line: shell, folder and grid, as under xlr8's terminal.
  const shell = el("span")
  const path = el("span")
  const grid = el("span", { className: "grid" })
  let screen: Screen | null = null
  let pending: (() => void)[] = []
  let fitted = false
  let gone = false
  const readOnly = client.permission === "read_only"
  const autoFit = () => !readOnly && preferences.autoFit !== false
  /** Set on each opening: the first size that arrives is replaced by ours. */
  let wantFit = false

  const whenReady = (action: (screen: Screen) => void) => {
    if (screen) action(screen)
    else pending.push(() => screen && action(screen))
  }
  /** The Blocks view while it is on screen, instead of the live one. */
  let blocks: BlocksView | null = null
  const open = () => {
    wantFit = autoFit()
    client.send({ t: "open", tab })
    // A new connection forgot that the list was open.
    if (blocks) client.send({ t: "blocks", tab, on: true })
  }
  void import("./terminal").then(async (module) => {
    const [webgl] = await Promise.all([
      module.webglFits(container),
      module.loadFonts()
    ])
    if (gone) return
    screen = module.screen(container, webgl)
    if (theme) screen.theme(theme)
    screen.font(preferences.fontSize, preferences.fitWidth)
    screen.watch(() => finger.place())
    if (wheel) screen.wheel(wheel)
    pending.forEach((run) => run())
    pending = []
    open()
    // With a mouse, typing goes to the terminal just opened.
    if (!readOnly && matchMedia("(pointer: fine)").matches) capture.focus()
  })

  const capture = keys(
    (press) => client.send({ t: "key", tab, press }),
    () => {
      // Enter sends the message being written, if any.
      if (document.activeElement !== field || !field.value) return false
      run()
      return true
    }
  )
  if (!readOnly) container.addEventListener("click", () => capture.focus())

  const field = el("textarea", {
    rows: 1,
    placeholder: "Run a command…",
    ariaLabel: "Command or message",
    autocapitalize: "off",
    spellcheck: false,
    value: command.text
  })
  const changed = () => {
    command.text = field.value
    field.rows = Math.min(4, field.value.split("\n").length)
  }
  field.oninput = changed
  // A command picked from Commands may hold several lines.
  changed()
  // The computer may have taken the size back since: ask for it again.
  field.onfocus = () => {
    if (autoFit() && !fitted) fit()
  }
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

  // On a physical keyboard Enter sends and Shift+Enter breaks the line.
  field.onkeydown = (event) => {
    if (event.key !== "Enter" || event.shiftKey || event.isComposing) return
    if (!matchMedia("(pointer: fine)").matches) return
    event.preventDefault()
    run()
  }

  const fit = () => {
    const size = screen?.capacity(preferences.fontSize)
    if (size) client.send({ t: "fit", tab, ...size })
  }
  const fitButton = iconButton("fit", "Fit to my screen", () => {
    wantFit = false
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
  const write = (text: string) =>
    void navigator.clipboard
      .writeText(text)
      .then(() => toast("Copied."))
      .catch(() => toast("Cannot write the clipboard."))

  // A full-screen program scrolls itself. Computers before 1.9 do not take
  // the wheel, so they get the arrows it stands for.
  const wheel = readOnly
    ? null
    : (lines: number) => {
        const amount = Math.max(-20, Math.min(20, lines))
        if (client.protocol >= 3)
          client.send({ t: "scroll", tab, lines: amount })
        else {
          const key = amount > 0 ? "ArrowUp" : "ArrowDown"
          for (let i = 0; i < Math.abs(amount); i++)
            client.send({ t: "key", tab, press: { key } })
        }
      }
  const finger = touch(container, {
    screen: () => screen,
    wheel,
    copy: write
  })
  /** The button's copy: what is selected, else everything. */
  const copy = () => {
    const text = screen?.selection() || screen?.text()
    if (text) write(text)
  }

  // Ctrl+C copies a mouse selection instead of interrupting, as xlr8 does.
  capture.capture.addEventListener(
    "keydown",
    (event) => {
      const selected = screen?.selection()
      if (!selected || !(event.ctrlKey || event.metaKey)) return
      if (event.key.toLowerCase() !== "c") return
      event.preventDefault()
      event.stopImmediatePropagation()
      write(selected)
    },
    { capture: true }
  )

  const job = processControl(
    () => client.send({ t: "key", tab, press: { key: "c", ctrl: true } }),
    (command) => client.send({ t: "run", tab, text: command }),
    toast
  )
  const stopButton = iconButton("stop", "Stop", () => job.stop(), "tool stop")
  const restartButton = iconButton("restart", "Restart", () => job.restart())
  restartButton.hidden = true

  const blocksButton = iconButton("blocks", "Blocks", () => {
    const on = !blocks
    if (on) {
      blocks = blocksView({
        ask: (block) => client.send({ t: "output", tab, block }),
        copy: write,
        runAgain: readOnly
          ? null
          : (text) => {
              field.value = text
              changed()
              toast("In the command field. Send runs it.")
            }
      })
      container.before(blocks.node)
    } else {
      blocks?.node.remove()
      blocks = null
    }
    container.hidden = on
    blocksButton.setAttribute("aria-pressed", String(on))
    blocksButton.title = blocksButton.ariaLabel = on ? "Live" : "Blocks"
    capture.bar.hidden = on
    client.send({ t: "blocks", tab, on })
    if (!on) screen?.reveal()
  })
  blocksButton.setAttribute("aria-pressed", "false")

  const heading = el(
    "button",
    { type: "button", className: "heading", onclick: switcher },
    mark,
    title,
    icon("chevron")
  )
  /** What is used less: buttons with room for them, else behind «More». */
  const extras: [IconName, string, () => void][] = [["copy", "Copy", copy]]
  if (!readOnly) extras.push(["paste", "Paste", () => void paste()])
  extras.push(["refresh", "Refresh", () => open()])
  const more = () => {
    const rows = [...extras]
    if (!readOnly && !restartButton.hidden)
      rows.unshift(["restart", "Restart", () => job.restart()])
    const close: () => void = sheet(
      title.textContent ?? "Terminal",
      el(
        "div",
        { className: "menu" },
        ...rows.map(([name, label, run]) =>
          iconButton(
            name,
            label,
            () => {
              close()
              run()
            },
            "menu-item"
          )
        )
      )
    )
  }
  restartButton.classList.add("extra")
  const toolbar = el(
    "div",
    { className: "toolbar" },
    heading,
    client.protocol >= 2 && blocksButton,
    !readOnly && stopButton,
    !readOnly && restartButton,
    !readOnly && fitButton,
    ...extras.map(([name, label, run]) =>
      iconButton(name, label, run, "tool extra")
    ),
    iconButton("more", "More", more, "tool more")
  )
  onSwipe(toolbar, go)
  const line = el(
    "footer",
    { className: "statusline" },
    shell,
    el("span", { className: "path" }, icon("folder"), path),
    grid
  )
  // Over the terminal and scrolling with it.
  container.append(...finger.nodes)
  const nodes: HTMLElement[] = [toolbar, container]
  if (readOnly) {
    nodes.push(
      el("p", {
        className: "hint composer",
        textContent: "Read only: you can watch."
      })
    )
  } else {
    // Types straight into the terminal, key by key: menus and prompts.
    const typing = iconButton(
      "keyboard",
      "Type in the terminal",
      () => {
        if (document.activeElement === capture.capture) capture.capture.blur()
        else capture.focus()
      },
      "tool typing"
    )
    typing.setAttribute("aria-pressed", "false")
    capture.capture.addEventListener("focus", () =>
      typing.setAttribute("aria-pressed", "true")
    )
    capture.capture.addEventListener("blur", () =>
      typing.setAttribute("aria-pressed", "false")
    )
    const send = iconButton("send", "Send", run, "tool send")
    // Tapping them must not move the focus, so the keyboard stays.
    for (const node of [typing, send])
      node.addEventListener("pointerdown", (event) => event.preventDefault())
    nodes.push(
      capture.capture,
      capture.bar,
      el(
        "div",
        { className: "composer" },
        typing,
        el("div", { className: "well" }, icon("prompt"), field),
        send
      )
    )
  }

  nodes.push(line)

  // A fitted terminal follows the keyboard and the rotation.
  let resizing = 0
  const observer = new ResizeObserver(() => {
    // Hidden under the blocks: there is no size to ask for.
    if (container.hidden) return
    screen?.reveal()
    window.clearTimeout(resizing)
    resizing = window.setTimeout(() => {
      // The keyboard only scrolls: resizing for it would redraw the program.
      if (document.documentElement.hasAttribute("data-keyboard")) return
      if (container.hidden) return
      if (fitted) fit()
      else screen?.font(preferences.fontSize, preferences.fitWidth)
      screen?.reveal()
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
      grid.textContent = `${cols}×${rows}`
      const label = byPhone ? "Give back size" : "Fit to my screen"
      fitButton.replaceChildren(
        icon(byPhone ? "unfit" : "fit"),
        el("span", { textContent: label })
      )
      fitButton.title = fitButton.ariaLabel = label
      fitButton.setAttribute("aria-pressed", String(byPhone))
      whenReady((s) => {
        s.resize(cols, rows)
        if (!wantFit) return
        wantFit = false
        // Once the new grid is laid out, its cell can be measured.
        requestAnimationFrame(() => {
          if (!gone) fit()
        })
      })
    },
    theme: (colors) => whenReady((s) => s.theme(colors)),
    answer: (message) => {
      if (message.t === "blocks" && message.tab === tab) blocks?.list(message)
      else if (message.t === "output" && message.tab === tab)
        blocks?.output(message)
      else if (message.t === "error" && message.seq !== null)
        blocks?.refused(message.seq, message.message)
    },
    session: (info) => {
      restartButton.hidden = info.command === null
      stopButton.classList.toggle("live", info.command !== null)
      job.update(info.command)
      title.textContent = info.title
      mark.replaceChildren(brandMark(info))
      shell.replaceChildren(
        brandMark({ ...info, command: null, brand: null }),
        info.profile
      )
      path.textContent = info.cwd || "~"
      path.title = info.cwd
      // What runs gets the text: a shell a command, an agent a message.
      field.placeholder = info.command
        ? `Message ${info.title}…`
        : "Run a command…"
    },
    reopen: () => whenReady(() => open()),
    destroy: () => {
      gone = true
      job.destroy()
      finger.destroy()
      observer.disconnect()
      screen?.destroy()
      screen = null
    }
  }
}
