/** Small DOM builders. Text is always set as text, never as markup. */
import { type IconName, icon } from "./icons"

type Child = Node | string | null | false | undefined

export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<HTMLElementTagNameMap[K]> = {},
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const node = Object.assign(document.createElement(tag), props)
  node.append(...children.filter((c): c is Node | string => Boolean(c)))
  return node
}

export function button(
  label: string,
  onClick: () => void,
  className = "button"
): HTMLButtonElement {
  return el("button", {
    type: "button",
    className,
    textContent: label,
    onclick: onClick
  })
}

/** A sheet over the screen; returns the function that closes it. */
export function sheet(title: string, ...children: Child[]): () => void {
  const dialog = el("dialog", { className: "sheet" })
  const close = () => dialog.remove()
  dialog.append(
    el(
      "header",
      {},
      el("h2", { textContent: title }),
      iconButton("close", "Close", close)
    ),
    ...children.filter((c): c is Node | string => Boolean(c))
  )
  document.body.append(dialog)
  dialog.showModal()
  dialog.addEventListener("cancel", close)
  // A tap outside closes it, as any menu.
  dialog.addEventListener("click", (event) => {
    if (event.target !== dialog) return
    const box = dialog.getBoundingClientRect()
    if (event.clientY < box.top || event.clientY > box.bottom) close()
    else if (event.clientX < box.left || event.clientX > box.right) close()
  })
  return close
}

export function toast(message: string): void {
  const note = el("output", { className: "toast", textContent: message })
  document.body.append(note)
  window.setTimeout(() => note.remove(), 4000)
}

/** A button that shows an icon; `label` names it and shows where there is room. */
export function iconButton(
  name: IconName,
  label: string,
  onClick: () => void,
  className = "tool"
): HTMLButtonElement {
  const node = button("", onClick, className)
  node.title = label
  node.ariaLabel = label
  node.append(icon(name), el("span", { textContent: label }))
  return node
}
