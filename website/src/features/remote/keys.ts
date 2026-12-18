/**
 * Keys: the bar over the soft keyboard with its sticky Ctrl and Alt, the
 * hidden field that takes the soft keyboard, and a physical keyboard. All of
 * them send key names; xlr8 encodes them for the terminal.
 */
import type { KeyPress } from "./protocol"
import { button, el } from "./ui"

type Modifier = "off" | "once" | "locked"

const BAR: [label: string, key: string, ctrl?: boolean][] = [
  ["Esc", "Escape"],
  ["Tab", "Tab"],
  ["←", "ArrowLeft"],
  ["↓", "ArrowDown"],
  ["↑", "ArrowUp"],
  ["→", "ArrowRight"],
  ["^C", "c", true],
  ["|", "|"],
  ["/", "/"],
  ["~", "~"]
]

const NAMED = new Set([
  "Enter",
  "Tab",
  "Escape",
  "Backspace",
  "Delete",
  "Insert",
  "Home",
  "End",
  "PageUp",
  "PageDown",
  "ArrowUp",
  "ArrowDown",
  "ArrowLeft",
  "ArrowRight",
  "F1",
  "F2",
  "F3",
  "F4",
  "F5",
  "F6",
  "F7",
  "F8",
  "F9",
  "F10",
  "F11",
  "F12"
])

export interface Keys {
  bar: HTMLElement
  capture: HTMLTextAreaElement
  /** Opens the soft keyboard. */
  focus(): void
}

export function keys(send: (press: KeyPress) => void): Keys {
  const modifiers: Record<"ctrl" | "alt", Modifier> = {
    ctrl: "off",
    alt: "off"
  }
  const toggles: Partial<Record<"ctrl" | "alt", HTMLButtonElement>> = {}
  const show = () => {
    for (const name of ["ctrl", "alt"] as const) {
      const toggle = toggles[name]
      toggle?.setAttribute("aria-pressed", String(modifiers[name] !== "off"))
      toggle?.classList.toggle("primary", modifiers[name] === "locked")
    }
  }
  const press = (key: string, extra: Partial<KeyPress> = {}) => {
    send({
      key,
      ctrl: extra.ctrl || modifiers.ctrl !== "off",
      alt: extra.alt || modifiers.alt !== "off",
      shift: extra.shift
    })
    for (const name of ["ctrl", "alt"] as const)
      if (modifiers[name] === "once") modifiers[name] = "off"
    show()
  }

  const capture = el("textarea", {
    className: "capture",
    autocapitalize: "off",
    spellcheck: false,
    ariaLabel: "Terminal input"
  })
  capture.setAttribute("autocorrect", "off")
  capture.setAttribute("autocomplete", "off")
  capture.addEventListener("keydown", (event) => {
    if (event.isComposing) return
    const ctrl = event.ctrlKey
    const alt = event.altKey
    // Printable keys without Ctrl or Alt arrive as `input`.
    if (NAMED.has(event.key)) press(event.key, { shift: event.shiftKey })
    else if (event.key.length === 1 && (ctrl || alt) && !event.metaKey)
      press(event.key, { ctrl, alt })
    else return
    event.preventDefault()
  })
  capture.addEventListener("beforeinput", (event) => {
    if (event.inputType === "deleteContentBackward") {
      event.preventDefault()
      press("Backspace")
    } else if (event.inputType === "insertLineBreak") {
      event.preventDefault()
      press("Enter")
    }
  })
  const flush = () => {
    for (const char of capture.value) press(char === "\n" ? "Enter" : char)
    capture.value = ""
  }
  capture.addEventListener("input", (event) => {
    if (!(event as InputEvent).isComposing) flush()
  })
  capture.addEventListener("compositionend", flush)

  const bar = el("div", { className: "keys", role: "toolbar" })
  for (const name of ["ctrl", "alt"] as const) {
    let tapped = 0
    const toggle = button(name === "ctrl" ? "Ctrl" : "Alt", () => {
      const double = Date.now() - tapped < 350
      tapped = Date.now()
      if (double) modifiers[name] = "locked"
      else modifiers[name] = modifiers[name] === "off" ? "once" : "off"
      show()
    })
    toggles[name] = toggle
  }
  const fixed = BAR.map(([label, key, ctrl]) =>
    button(label, () => press(key, { ctrl }))
  )
  bar.append(...fixed.slice(0, 2), toggles.ctrl!, toggles.alt!)
  bar.append(...fixed.slice(2))
  // A tap on the bar must not take the focus from the keyboard.
  bar.addEventListener("pointerdown", (event) => event.preventDefault())

  return { bar, capture, focus: () => capture.focus({ preventScroll: true }) }
}
