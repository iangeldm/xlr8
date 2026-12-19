/** The Commands section: xlr8's history and the phone's favorites. */
import {
  getStorageItem,
  removeStorageItem,
  setStorageItem
} from "@/libs/storage"
import { filterFavorites, toggleFavorite } from "./favorites"
import type { HistoryItem } from "./protocol"
import { el, iconButton, toast } from "./ui"

const KEY = "xlr8-remote-favorites"
/** Typing stops for this long before the computer is asked. */
const ASK_AFTER_MS = 200

export const forgetFavorites = () => removeStorageItem(KEY)

export interface CommandsActions {
  /**
   * Asks for the history; the request's `seq`, or `0` when there is no
   * history to ask (not connected, or no terminal).
   */
  ask(query: string): number
  /** Puts `command` in the command field. It is never run from here. */
  pick(command: string): void
}

export interface CommandsView {
  nodes: HTMLElement[]
  history(seq: number, entries: HistoryItem[], paused: boolean): void
  /** Asks again: after a reconnection. */
  refresh(): void
}

export function commandsView(actions: CommandsActions): CommandsView {
  let favorites = getStorageItem<string[]>(KEY, [])
  let entries: HistoryItem[] | null = null
  let paused = false
  let asked = 0
  let timer = 0

  const filter = el("input", {
    type: "search",
    placeholder: "Filter commands",
    ariaLabel: "Filter commands",
    autocapitalize: "off",
    spellcheck: false
  })
  const list = el("div", { className: "commands" })

  const row = (command: string, inProject = false) => {
    const pick = el(
      "button",
      { type: "button", className: "pick" },
      el("code", { textContent: command }),
      inProject && el("small", { textContent: "This project" })
    )
    pick.onclick = () => actions.pick(command)
    const saved = favorites.includes(command)
    const star = iconButton(
      "star",
      saved ? "Remove from favorites" : "Add to favorites",
      () => {
        const next = toggleFavorite(favorites, command)
        if (!next) {
          toast("Favorites are full.")
          return
        }
        favorites = next
        setStorageItem(KEY, favorites)
        draw()
      }
    )
    star.setAttribute("aria-pressed", String(saved))
    return el("div", { className: "command" }, pick, star)
  }

  const section = (title: string, rows: HTMLElement[]) => [
    el("h3", { textContent: title }),
    el("div", { className: "list" }, ...rows)
  ]
  const hint = (textContent: string) =>
    el("p", { className: "hint", textContent })

  const draw = () => {
    const starred = filterFavorites(favorites, filter.value)
    const nodes: HTMLElement[] = []
    if (starred.length)
      nodes.push(
        ...section(
          "Favorites",
          starred.map((command) => row(command))
        )
      )
    if (paused)
      nodes.push(hint("History is paused or turned off on the computer."))
    if (entries?.length)
      nodes.push(
        ...section(
          "History",
          entries.map((e) => row(e.command, e.project))
        )
      )
    else if (entries) nodes.push(hint("Nothing in the history matches."))
    if (!nodes.length)
      nodes.push(hint("Commands you mark with a star stay on this phone."))
    list.replaceChildren(...nodes)
  }

  const ask = () => {
    asked = actions.ask(filter.value)
  }
  filter.oninput = () => {
    draw()
    window.clearTimeout(timer)
    timer = window.setTimeout(ask, ASK_AFTER_MS)
  }

  draw()
  ask()

  return {
    nodes: [el("h1", { textContent: "Commands" }), filter, list],
    history: (seq, items, isPaused) => {
      // An older answer must not replace what a newer filter shows.
      if (seq !== asked) return
      entries = items
      paused = isPaused
      draw()
    },
    refresh: ask
  }
}
