/** Wires the connection to the screen. */
import { $, $$ } from "@/libs/dom"
import { Client, type ConnectionState } from "./client"
import { installView, needsInstall, pairView } from "./pair"
import {
  type PairTarget,
  type ServerMessage,
  type ThemeColors,
  parsePairLink
} from "./protocol"
import { loadIdentity } from "./store"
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

export function applyTheme(theme: ThemeColors): void {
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

export async function start(): Promise<void> {
  const screen = $("#screen")
  const status = $("#status")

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
  }

  const client = new Client(
    {
      state: showStatus,
      message: (message: ServerMessage) => {
        if (message.t === "theme") applyTheme(message)
        else if (message.t === "error") toast(message.message)
      },
      output: () => {},
      unlock: async () => null
    },
    await loadIdentity()
  )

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
    const pair = pairView((request) => client.pair(request))
    screen.replaceChildren(...pair)
    if (linked) {
      const [address, code] = $$<HTMLInputElement>("input[placeholder]", screen)
      address.value = linked.host
      code.value = linked.code
    }
  }
}
