/**
 * The finger on the terminal: dragging scrolls the history (or the program,
 * on a full screen), a long press selects in place with two handles. Nothing
 * replaces or pauses the live view.
 */
import { type Cell, ordered, wordAt } from "./span"
import type { Screen } from "./terminal"
import { button, el, toast } from "./ui"

/** Less than this is a tap or a long press. */
const SLOP_PX = 8
const LONG_PRESS_MS = 450
/** Speed kept per frame after the finger lifts. */
const FRICTION = 0.94

export interface TouchActions {
  screen(): Screen | null
  /** Sends `lines` to a full-screen program; positive scrolls up. */
  wheel: ((lines: number) => void) | null
  copy(text: string): void
}

export interface Touch {
  /** The bar of the selection and «Latest», over the terminal. */
  nodes: HTMLElement[]
  /** The terminal moved or changed: place what floats over it. */
  place(): void
  destroy(): void
}

export function touch(container: HTMLElement, actions: TouchActions): Touch {
  /** The ends of the selection, while there is one made by a finger. */
  let ends: [Cell, Cell] | null = null
  let timer = 0
  let frame = 0
  let start = { x: 0, y: 0 }
  let last = { y: 0, at: 0 }
  let speed = 0
  let rest = 0
  let mode: "idle" | "press" | "scroll" | "select" = "idle"
  /** This touch selected: its release is not a click. */
  let held = false

  const stop = () => cancelAnimationFrame(frame)

  /** Moves by `dy` pixels: the pane first when it overflows, then lines. */
  const move = (dy: number) => {
    const screen = actions.screen()
    if (!screen) return
    const room =
      dy > 0
        ? container.scrollTop
        : container.scrollHeight - container.clientHeight - container.scrollTop
    // Going down, the history comes back to the present before the pane moves.
    const paneFirst = dy > 0 || screen.atBottom()
    const pane = paneFirst ? Math.min(Math.abs(dy), Math.max(0, room)) : 0
    container.scrollTop -= Math.sign(dy) * pane
    rest += dy - Math.sign(dy) * pane
    const lines = Math.trunc(rest / screen.cellHeight())
    if (!lines) return
    rest -= lines * screen.cellHeight()
    if (!screen.alternate()) screen.scroll(-lines)
    else actions.wheel?.(lines)
    place()
  }

  const glide = () => {
    speed *= FRICTION
    if (Math.abs(speed) < 0.5) return
    move(speed)
    frame = requestAnimationFrame(glide)
  }

  const handles = [0, 1].map((end) => {
    const node = el("div", { className: "handle", hidden: true })
    node.addEventListener("pointerdown", (event) => {
      event.preventDefault()
      event.stopPropagation()
      node.setPointerCapture(event.pointerId)
    })
    node.addEventListener("pointermove", (event) => {
      if (!ends || !node.hasPointerCapture(event.pointerId)) return
      const screen = actions.screen()
      // The handle hangs under its cell: aim half a line above the finger.
      const cell = screen?.cellAt(
        event.clientX,
        event.clientY - screen.cellHeight()
      )
      if (!cell) return
      ends[end] = cell
      screen!.select(...ends)
      place()
    })
    return node
  })

  const clear = () => {
    ends = null
    actions.screen()?.unselect()
    place()
  }
  const copyIt = (text: string) => {
    if (text) actions.copy(text)
    else toast("Nothing to copy.")
    clear()
  }
  const copy = button(
    "Copy",
    () => copyIt(actions.screen()?.selection() ?? ""),
    "button primary"
  )
  const bar = el(
    "div",
    { className: "selection-bar", hidden: true },
    copy,
    button("Copy all", () => copyIt(actions.screen()?.text() ?? "")),
    button("Done", clear)
  )
  const latest = button(
    "Latest",
    () => {
      stop()
      actions.screen()?.toBottom()
      container.scrollTop = 1e9
      place()
    },
    "button latest"
  )
  latest.hidden = true

  const place = () => {
    const screen = actions.screen()
    latest.hidden = !screen || screen.atBottom() || ends !== null
    bar.hidden = ends === null
    const shown = ends && ordered(...ends)
    handles.forEach((node, end) => {
      const at = shown && screen?.cellBox(shown[end])
      node.hidden = !at
      if (!at) return
      const box = container.getBoundingClientRect()
      const x = end === 0 ? at.left : at.right
      node.style.left = `${x - box.left + container.scrollLeft}px`
      node.style.top = `${at.bottom - box.top + container.scrollTop}px`
    })
    // The handles keep their ends: the first one dragged is the first shown.
    if (shown) ends = shown
  }

  const select = () => {
    const screen = actions.screen()
    const cell = screen?.cellAt(start.x, start.y)
    if (!screen || !cell) return
    mode = "select"
    held = true
    const [from, to] = wordAt(screen.line(cell.row), cell.col)
    ends = [
      { col: from, row: cell.row },
      { col: to, row: cell.row }
    ]
    screen.select(...ends)
    navigator.vibrate?.(10)
    place()
  }

  const end = () => {
    window.clearTimeout(timer)
    if (mode === "scroll" && Math.abs(speed) > 2)
      frame = requestAnimationFrame(glide)
    else if (mode === "press" && ends) clear()
    mode = "idle"
  }

  container.addEventListener("pointerdown", (event) => {
    if (event.pointerType !== "touch" || !event.isPrimary) return
    stop()
    mode = "press"
    held = false
    start = { x: event.clientX, y: event.clientY }
    last = { y: event.clientY, at: event.timeStamp }
    speed = 0
    rest = 0
    timer = window.setTimeout(select, LONG_PRESS_MS)
  })
  container.addEventListener("pointermove", (event) => {
    if (event.pointerType !== "touch" || !event.isPrimary) return
    if (mode === "select") {
      // Still holding: the selection follows the finger.
      const cell = actions.screen()?.cellAt(event.clientX, event.clientY)
      if (!cell || !ends) return
      ends = [ends[0], cell]
      actions.screen()?.select(...ends)
      return place()
    }
    if (mode === "press") {
      const far = Math.hypot(event.clientX - start.x, event.clientY - start.y)
      if (far < SLOP_PX) return
      window.clearTimeout(timer)
      mode = "scroll"
      container.setPointerCapture(event.pointerId)
      // A sideways drag is the pane's own scroll.
      last = { y: event.clientY, at: event.timeStamp }
    }
    if (mode !== "scroll") return
    const dy = event.clientY - last.y
    const elapsed = Math.max(1, event.timeStamp - last.at)
    speed = (dy / elapsed) * 16
    last = { y: event.clientY, at: event.timeStamp }
    move(dy)
  })
  // No mouse events after a long press: xterm would take them as a click
  // and drop the selection.
  container.addEventListener("touchend", (event) => {
    if (held && event.cancelable) event.preventDefault()
  })
  container.addEventListener("pointerup", end)
  container.addEventListener("pointercancel", end)
  // The long press is ours, not the browser's menu.
  container.addEventListener("contextmenu", (event) => {
    if (mode !== "idle" || ends) event.preventDefault()
  })
  container.addEventListener("scroll", () => place())

  return {
    nodes: [...handles, bar, latest],
    place,
    destroy: () => {
      stop()
      window.clearTimeout(timer)
    }
  }
}
