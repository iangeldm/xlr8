/** The Sessions section: groups, terminals, create and close. */
import { brandMark } from "./brands"
import type { Client } from "./client"
import type { GroupInfo, SessionInfo } from "./protocol"
import { button, el, iconButton, sheet } from "./ui"

export interface SessionList {
  groups: GroupInfo[]
  profiles: string[]
}

function newTerminal(client: Client, list: SessionList): void {
  const group = el(
    "select",
    {},
    ...list.groups.map((g) =>
      el("option", { value: String(g.group), textContent: g.name })
    ),
    el("option", { value: "", textContent: "New group" })
  )
  const profile = el(
    "select",
    {},
    ...list.profiles.map((name) => el("option", { textContent: name }))
  )
  const create = () => {
    client.send({
      t: "new",
      group: group.value ? Number(group.value) : null,
      profile: profile.value
    })
    close()
  }
  const close = sheet(
    "New terminal",
    el("label", { textContent: "Group" }, group),
    el("label", { textContent: "Profile" }, profile),
    button("Create", create, "button primary")
  )
}

export function sessionsView(
  client: Client,
  list: SessionList,
  open: (tab: number) => void,
  current: number | null
): HTMLElement[] {
  const full = client.permission === "full"
  const count = list.groups.reduce((n, g) => n + g.sessions.length, 0)

  const close = (session: SessionInfo) => {
    const question = session.command
      ? `"${session.command}" is running. Close "${session.title}"?`
      : `Close "${session.title}"?`
    if (window.confirm(question)) client.send({ t: "close", tab: session.tab })
  }

  const row = (session: SessionInfo) => {
    const openButton = button("", () => open(session.tab), "open")
    if (session.tab === current) openButton.ariaCurrent = "true"
    openButton.append(
      el(
        "span",
        { className: session.activity ? "mark active" : "mark" },
        brandMark(session)
      ),
      el("strong", { textContent: session.title }),
      el("small", { textContent: session.cwd || session.profile })
    )
    return el(
      "div",
      { className: "session" },
      openButton,
      // The last terminal stays: closing it would close xlr8.
      full &&
        count > 1 &&
        iconButton("close", `Close ${session.title}`, () => close(session))
    )
  }

  const nodes: HTMLElement[] = []
  // First, as in xlr8: what creates sits over what is listed.
  if (full) {
    nodes.push(
      iconButton(
        "plus",
        "New terminal",
        () => newTerminal(client, list),
        "button primary new"
      )
    )
  }
  for (const group of list.groups) {
    nodes.push(
      el(
        "h3",
        {},
        group.name,
        el("span", { textContent: String(group.sessions.length) })
      ),
      el("div", { className: "list" }, ...group.sessions.map(row))
    )
  }
  return nodes
}
