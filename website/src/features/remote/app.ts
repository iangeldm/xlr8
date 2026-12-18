/** Wires the connection to the sections. */
import { $, $$, on } from "@/libs/dom"
import { type Assertion, Client, type ConnectionState } from "./client"
import { register, unlock } from "./lock"
import { installView, needsInstall, pairView } from "./pair"
import {
  type PairTarget,
  type ServerMessage,
  type ThemeColors,
  parsePairLink
} from "./protocol"
import { type SessionList, sessionsView } from "./sessions"
import { loadPreferences, settingsView } from "./settings"
import { forgetIdentity, loadIdentity, saveIdentity } from "./store"
import { type TerminalView, terminalView } from "./terminal-view"
import { button, el, toast } from "./ui"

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

type View = "sessions" | "terminal" | "settings"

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

/** The app is as tall as what the soft keyboard leaves. */
function followKeyboard(): void {
  const viewport = window.visualViewport
  if (!viewport) return
  const apply = () => {
    document.documentElement.style.setProperty(
      "--height",
      `${viewport.height}px`
    )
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
  const preferences = loadPreferences()
  /** The command field's text, kept across views and reconnections. */
  const command = { text: "" }

  let view: View = "sessions"
  let list: SessionList = { groups: [], profiles: [] }
  let theme: ThemeColors | null = null
  let open: number | null = null
  let terminal: TerminalView | null = null
  /** Whether the computer accepted this device at least once. */
  let ready = false
  let locked = false

  const titleOf = (tab: number) =>
    list.groups.flatMap((g) => g.sessions).find((s) => s.tab === tab)?.title

  const leaveTerminal = () => {
    if (!terminal) return
    terminal.destroy()
    terminal = null
    client.send({ t: "leave" })
  }

  const render = () => {
    const identity = client.paired
    tabs.hidden = !ready
    for (const tab of $$<HTMLButtonElement>("button", tabs))
      tab.setAttribute(
        "aria-current",
        tab.dataset.view === view ? "page" : "false"
      )
    if (view !== "terminal") leaveTerminal()
    screen.classList.toggle("terminal-screen", view === "terminal")
    if (!ready || !identity) return
    if (view === "sessions") {
      screen.replaceChildren(
        ...sessionsView(client, list, (tab) => {
          leaveTerminal()
          open = tab
          view = "terminal"
          render()
        })
      )
    } else if (view === "settings") {
      screen.replaceChildren(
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
            client.forget()
            void forgetIdentity().then(() => location.reload())
          }
        })
      )
    } else if (open === null) {
      screen.replaceChildren(
        el("p", {
          className: "hint",
          textContent: "Open a terminal from Sessions."
        })
      )
    } else if (!terminal) {
      terminal = terminalView(client, open, preferences, theme, command)
      terminal.title(titleOf(open) ?? "")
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
      ["unreachable", "replaced", "disconnected"].includes(state) &&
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
        locked = message.lock
        if (first || view === "settings") render()
        else if (reconnected) terminal?.reopen()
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
          const title = titleOf(open)
          if (title === undefined) {
            open = null
            leaveTerminal()
            if (view === "terminal") view = "sessions"
            render()
          } else terminal?.title(title)
        }
        if (view === "sessions") render()
        break
      case "size":
        if (message.tab === open)
          terminal?.size(message.cols, message.rows, message.fitted)
        break
      case "error":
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
      output: (frame) => terminal?.output(frame),
      unlock: askUnlock
    },
    await loadIdentity()
  )

  followKeyboard()
  for (const tab of $$<HTMLButtonElement>("button", tabs))
    on(tab, "click", () => {
      view = tab.dataset.view as View
      render()
    })

  // A link from the camera app; the fragment never leaves the browser.
  const linked: PairTarget | null = parsePairLink(location.hash)
  if (location.hash)
    history.replaceState(null, "", location.pathname + location.search)

  if (needsInstall()) {
    // The code is left unused for the installed app.
    screen.replaceChildren(...installView())
    return
  }
  if (client.paired) client.connect()
  else {
    screen.replaceChildren(...pairView((request) => client.pair(request)))
    if (linked) {
      const [address, code] = $$<HTMLInputElement>("input[placeholder]", screen)
      address.value = linked.host
      code.value = linked.code
    }
  }
}
