/** Wires the connection to the sections. */
import { $, $$, on } from "@/libs/dom"
import { getStorageItem, setStorageItem } from "@/libs/storage"
import { changesView } from "./changes"
import { type Assertion, Client, type ConnectionState } from "./client"
import { commandsView, forgetFavorites } from "./commands"
import { filesView } from "./files"
import { neighbor } from "./gestures"
import { icon } from "./icons"
import { register, unlock } from "./lock"
import { installView, needsInstall, pairView } from "./pair"
import type { Panel, PanelName } from "./panel"
import { projectView } from "./project"
import {
  type Command,
  FRAME_FILE,
  type PairTarget,
  type ServerMessage,
  type ThemeColors,
  parsePairLink
} from "./protocol"
import { type SessionList, sessionsView } from "./sessions"
import { loadPreferences, settingsView } from "./settings"
import { forgetIdentity, loadIdentity, saveIdentity } from "./store"
import { type TerminalView, terminalView } from "./terminal-view"
import { button, el, iconButton, sheet, toast } from "./ui"
import { webView } from "./web"

const STATE_TITLES: Record<ConnectionState, string> = {
  connecting: "Connecting…",
  approval: "Waiting for approval",
  locked: "Locked",
  connected: "Connected",
  reconnecting: "Reconnecting…",
  unreachable: "Computer unreachable",
  replaced: "Replaced by another device",
  disconnected: "Disconnected",
  revoked: "Device revoked",
  denied: "Not allowed",
  incompatible: "Update needed"
}

/** What helps when there is no connection. */
const HINTS: Partial<Record<ConnectionState, string>> = {
  unreachable:
    "Check that the computer is awake, xlr8 is open with Remote on and " +
    "Tailscale is connected on both. The browser may ask for access to the " +
    "local network: allow it."
}

type View = "sessions" | "terminal" | "settings" | PanelName

/** The terminal on screen, so a reload comes back to it. */
const OPEN_KEY = "xlr8-remote-open"
/** Whether the computer had the history, to show favorites without it. */
const COMMANDS_KEY = "xlr8-remote-commands"

function applyTheme(theme: ThemeColors): void {
  const root = document.documentElement
  for (const [name, value] of [
    ["--bg", theme.background],
    ["--fg", theme.foreground],
    ["--panel", theme.panel],
    ["--border", theme.border],
    ["--muted", theme.muted],
    ["--accent", theme.accent]
  ]) {
    root.style.setProperty(name, value)
  }
  root.style.colorScheme = theme.dark ? "dark" : "light"
}

/**
 * The app is as tall as what the soft keyboard leaves, and says when it is
 * up so the tab bar can give its room to the terminal.
 */
function followKeyboard(): void {
  const viewport = window.visualViewport
  if (!viewport) return
  const root = document.documentElement
  /** The tallest seen at this width: the height with no keyboard. */
  const full = new Map<number, number>()
  const apply = () => {
    const width = Math.round(viewport.width)
    const tallest = Math.max(full.get(width) ?? 0, viewport.height)
    full.set(width, tallest)
    root.toggleAttribute("data-keyboard", tallest - viewport.height > 150)
    root.style.setProperty("--height", `${viewport.height}px`)
    window.scrollTo(0, 0)
  }
  viewport.addEventListener("resize", apply)
  viewport.addEventListener("scroll", apply)
  apply()
}

export async function start(): Promise<void> {
  const screen = $("#screen")
  const status = $("#status")
  const tabs = $("#tabs")
  const sidebar = $("#sidebar")
  /** A wide window with a mouse: sessions stay beside the terminal. */
  const desktop = matchMedia("(min-width: 900px) and (pointer: fine)")
  const preferences = loadPreferences()
  /** The command field's text, kept across views and reconnections. */
  const command = { text: "" }

  let view: View = "sessions"
  let list: SessionList = { groups: [], profiles: [] }
  let theme: ThemeColors | null = null
  let open: number | null = getStorageItem<number | null>(
    OPEN_KEY,
    null,
    sessionStorage
  )
  if (open !== null) view = "terminal"
  let computer = ""
  let terminal: TerminalView | null = null
  let panel: Panel | null = null
  /** The panel `panel` is. */
  let shown: PanelName | null = null
  let hasCommands = getStorageItem(COMMANDS_KEY, false)
  /** Whether the computer accepted this device at least once. */
  let ready = false
  let locked = false

  const sessionOf = (tab: number) =>
    list.groups.flatMap((g) => g.sessions).find((s) => s.tab === tab)

  const leaveTerminal = () => {
    if (!terminal) return
    terminal.destroy()
    terminal = null
    client.send({ t: "leave" })
  }

  const show = (tab: number) => {
    leaveTerminal()
    open = tab
    setStorageItem(OPEN_KEY, tab, sessionStorage)
    view = "terminal"
    render()
  }

  /** The previous or next terminal, in the list's order. */
  const go = (step: -1 | 1) => {
    const tabs = list.groups.flatMap((g) => g.sessions).map((s) => s.tab)
    const next = neighbor(tabs, open, step)
    if (next !== null) show(next)
  }

  const sessionNodes = (pick = show) => sessionsView(client, list, pick, open)

  const settings = () => {
    view = "settings"
    render()
  }
  const settingsButton = (before = () => {}) =>
    iconButton("settings", "Settings", () => {
      before()
      settings()
    })

  /** On a phone, the terminal's name opens the list over it. */
  const switcher = () => {
    if (desktop.matches) return
    const body = el("div", { className: "switcher" })
    const close: () => void = sheet("Terminals", body)
    refreshSwitcher = () =>
      body.replaceChildren(
        ...sessionNodes((tab) => {
          close()
          show(tab)
        }),
        button("Settings", () => {
          close()
          settings()
        })
      )
    refreshSwitcher()
  }
  /** Redraws the open list, if any, when the terminals change. */
  let refreshSwitcher = () => {}

  const renderSidebar = () => {
    if (!sidebar.hidden)
      sidebar.replaceChildren(panelHeader(), ...sessionNodes())
  }

  /** The sidebar's title, and the computer it is connected to. */
  const panelHeader = () =>
    el(
      "header",
      { className: "panel-header" },
      icon("terminal"),
      el("strong", { textContent: "Sessions" }),
      el("small", { textContent: computer }),
      settingsButton()
    )

  /** Fills the command field and goes to the terminal it will run in. */
  const pick = (text: string) => {
    command.text = text
    if (!ready) {
      toast("Kept in the command field until the computer is back.")
      return
    }
    open ??= list.groups[0]?.sessions[0]?.tab ?? null
    view = "terminal"
    render()
  }

  /** The terminal a panel is about: the open one, else the first. */
  const current = () => open ?? list.groups[0]?.sessions[0]?.tab

  /** Where Files was, per terminal. */
  const places = new Map<number, { path: string }>()
  /** Asks about the current terminal; `0` when there is none to ask. */
  const ask = (command: (tab: number) => Command) => {
    const tab = current()
    return ready && tab !== undefined ? client.send(command(tab)) : 0
  }

  const panels: Partial<Record<PanelName, () => Panel>> = {
    web: () =>
      webView({
        list: () => (ready ? client.send({ t: "ports" }) : 0),
        act: (what, port) => (ready ? client.send({ t: what, port }) : 0)
      }),
    changes: () =>
      changesView({
        changes: () => ask((tab) => ({ t: "changes", tab })),
        log: () => ask((tab) => ({ t: "log", tab })),
        commit: (hash) => ask((tab) => ({ t: "commit", tab, hash })),
        diff: (path, staged, commit) =>
          ask((tab) => ({ t: "diff", tab, path, staged, commit }))
      }),
    files: () => {
      const tab = current() ?? 0
      const place = places.get(tab) ?? { path: "" }
      places.set(tab, place)
      return filesView({
        list: (path) => ask((tab) => ({ t: "list", tab, path })),
        read: (path, offset) =>
          ask((tab) => ({ t: "read", tab, path, offset })),
        place
      })
    },
    project: () =>
      projectView({
        ask: () =>
          client.protocol >= 3 ? ask((tab) => ({ t: "project", tab })) : null,
        pick,
        history: commandsView({
          ask: (query) => ask((tab) => ({ t: "history", tab, query })),
          pick
        })
      })
  }

  /** What this computer and this device's permission allow. */
  const offered = (name: PanelName) => {
    // The files of an SSH terminal are on another machine.
    if (name !== "web" && open !== null && sessionOf(open)?.ssh) return false
    if (name === "project") return hasCommands
    if (name === "files" || name === "changes" || name === "web")
      return client.protocol >= 3 && client.permission === "full"
    return false
  }

  /** The history needs protocol 2 and full control. */
  const offer = () => {
    hasCommands = client.protocol >= 2 && client.permission === "full"
    setStorageItem(COMMANDS_KEY, hasCommands)
    if (view !== "terminal" && view !== "sessions" && view !== "settings")
      if (!offered(view)) view = "terminal"
  }

  const leavePanel = () => {
    panel?.destroy?.()
    panel = null
    shown = null
  }

  const render = () => {
    const identity = client.paired
    sidebar.hidden = !ready || !desktop.matches
    if (desktop.matches && view === "sessions") view = "terminal"
    renderSidebar()
    let destinations = 0
    for (const tab of $$<HTMLButtonElement>("button", tabs)) {
      const name = tab.dataset.view as View
      // The sessions and the settings are under the Terminal tab on a phone.
      const at = view === "sessions" || view === "settings" ? "terminal" : view
      tab.setAttribute("aria-current", name === at ? "page" : "false")
      tab.hidden = name !== "terminal" && !offered(name as PanelName)
      if (!tab.hidden) destinations += 1
    }
    // A bar with one place to go is no bar.
    tabs.hidden = !ready || destinations < 2
    if (view !== "terminal") leaveTerminal()
    if (view !== shown) leavePanel()
    screen.classList.toggle("terminal-screen", view === "terminal")
    if (!ready || !identity) return
    if (view === "sessions") {
      screen.replaceChildren(
        el(
          "header",
          { className: "screen-title" },
          el("h1", { textContent: "Terminals" }),
          settingsButton()
        ),
        ...sessionNodes()
      )
    } else if (
      view === "files" ||
      view === "changes" ||
      view === "web" ||
      view === "project"
    ) {
      // Kept while it is on screen: its place and focus survive updates.
      if (!panel) {
        const create = panels[view]
        if (!create) return
        panel = create()
        shown = view
        screen.replaceChildren(...panel.nodes)
      }
    } else if (view === "settings") {
      screen.replaceChildren(
        iconButton("back", "Back", () => {
          view = open === null ? "sessions" : "terminal"
          render()
        }),
        ...settingsView(identity, preferences, {
          locked,
          setLock: async (on) => {
            if (!on) {
              client.send({ t: "lock_set", credential: null })
              return
            }
            const credential = await register(identity.name).catch(() => null)
            if (!credential) {
              toast("The lock was not set up.")
              render()
              return
            }
            identity.credentialId = credential.id
            void saveIdentity(identity)
            client.send({ t: "lock_set", credential })
          },
          rename: (name) => {
            identity.name = name
            identity.renamed = true
            void saveIdentity(identity)
            toast("The computer gets the name on the next connection.")
          },
          forget: () => {
            forgetFavorites()
            setStorageItem(COMMANDS_KEY, false)
            client.forget()
            void forgetIdentity().then(() => location.reload())
          }
        })
      )
    } else if (open === null) {
      screen.replaceChildren(
        el("p", {
          className: "hint",
          textContent: desktop.matches
            ? "Choose a terminal on the left."
            : "Open a terminal from Sessions."
        })
      )
    } else if (!terminal) {
      terminal = terminalView(
        client,
        open,
        preferences,
        theme,
        command,
        switcher,
        go
      )
      const info = sessionOf(open)
      if (info) terminal.session(info)
      screen.replaceChildren(...terminal.nodes)
    }
  }

  const showStatus = (state: ConnectionState, detail: string) => {
    status.hidden = state === "connected"
    status.replaceChildren(
      el("strong", { textContent: STATE_TITLES[state] }),
      el("p", { textContent: HINTS[state] ?? detail })
    )
    if (
      [
        "connecting",
        "reconnecting",
        "unreachable",
        "replaced",
        "disconnected"
      ].includes(state) &&
      client.paired
    ) {
      status.append(button("Reconnect", () => client.connect()))
    }
    if (state === "revoked" || state === "denied") {
      status.append(
        button("Pair again", () => {
          client.forget()
          void forgetIdentity().then(() => location.reload())
        })
      )
    }
  }

  const onMessage = (message: ServerMessage) => {
    switch (message.t) {
      case "ready": {
        const first = !ready
        const reconnected = terminal !== null && locked === message.lock
        ready = true
        computer = message.pc
        locked = message.lock
        const before = hasCommands
        offer()
        if (first || view === "settings" || before !== hasCommands) {
          // What was drawn without the computer is drawn again.
          if (first) leavePanel()
          render()
        } else if (reconnected) terminal?.reopen()
        else panel?.refresh()
        break
      }
      case "theme":
        theme = message
        applyTheme(message)
        terminal?.theme(message)
        break
      case "sessions":
        list = { groups: message.groups, profiles: message.profiles }
        if (open !== null) {
          const info = sessionOf(open)
          if (!info) {
            open = null
            leaveTerminal()
            if (view === "terminal") view = "sessions"
            render()
          } else terminal?.session(info)
        }
        refreshSwitcher()
        // Asked before the list arrived, with no terminal to name.
        if (view === "project" && open === null) panel?.refresh()
        // After a reload the terminal is restored once the list is known.
        if (view === "sessions" || (view === "terminal" && !terminal)) render()
        else renderSidebar()
        break
      case "history":
      case "dir":
      case "changes":
      case "diff":
      case "log":
      case "commit":
      case "project":
      case "ports":
        panel?.message(message)
        break
      case "size":
        if (message.tab === open)
          terminal?.size(message.cols, message.rows, message.fitted)
        break
      case "blocks":
      case "output":
        terminal?.answer(message)
        break
      case "error":
        panel?.message(message)
        terminal?.answer(message)
        toast(message.message)
        break
    }
  }

  /** A tap starts WebAuthn: browsers ask for a gesture. */
  const askUnlock = (challenge: string, credentialId: string) =>
    new Promise<Assertion | null>((resolve) => {
      status.append(
        button("Unlock", () => {
          unlock(challenge, credentialId).then(resolve, () => resolve(null))
        })
      )
    })

  const client = new Client(
    {
      state: showStatus,
      message: onMessage,
      output: (frame) => {
        if (frame.kind !== FRAME_FILE) return terminal?.output(frame)
        // The offset, then the size and the bytes.
        const view = new DataView(
          frame.content.buffer,
          frame.content.byteOffset
        )
        panel?.chunk?.(
          frame.tab,
          Number(view.getBigUint64(0)),
          frame.content.subarray(8)
        )
      },
      unlock: askUnlock
    },
    await loadIdentity()
  )

  followKeyboard()
  desktop.addEventListener("change", render)
  for (const tab of $$<HTMLButtonElement>("button", tabs))
    on(tab, "click", () => {
      const next = tab.dataset.view as View
      // Terminal again, or with none open: the list of them.
      if (next === "terminal" && (view === "terminal" || open === null))
        view = "sessions"
      else view = next
      render()
    })

  // `Alt+↑` and `Alt+↓` walk the terminals. Taken before the terminal's own
  // keys, so the program never gets them.
  window.addEventListener(
    "keydown",
    (event) => {
      if (!desktop.matches || !ready) return
      if (!event.altKey || event.ctrlKey || event.metaKey || event.shiftKey)
        return
      const step =
        event.key === "ArrowUp" ? -1 : event.key === "ArrowDown" ? 1 : 0
      if (!step) return
      event.preventDefault()
      event.stopPropagation()
      go(step)
    },
    { capture: true }
  )

  // A link from the camera app; the fragment never leaves the browser.
  const linked: PairTarget | null = parsePairLink(location.hash)
  if (location.hash)
    history.replaceState(null, "", location.pathname + location.search)

  const begin = () => {
    if (client.paired) {
      // Favorites are on the phone: usable before, or without, the computer.
      // The history's own view: favorites work with no computer.
      if (hasCommands)
        screen.replaceChildren(...commandsView({ ask: () => 0, pick }).nodes)
      client.connect()
      return
    }
    screen.replaceChildren(...pairView((request) => client.pair(request)))
    if (!linked) return
    const [address, code] = $$<HTMLInputElement>("input[placeholder]", screen)
    address.value = linked.host
    code.value = linked.code
  }
  // Only before pairing: a paired browser goes straight to its terminals.
  // The code is left unused for the installed app.
  if (!client.paired && needsInstall())
    screen.replaceChildren(...installView(begin))
  else begin()
}
