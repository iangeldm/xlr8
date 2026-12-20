/**
 * The Web section: the servers xlr8's terminals run. Sharing one publishes it
 * to the tailnet, and the phone's browser opens the real page.
 */
import type { Panel } from "./panel"
import type { PortItem } from "./protocol"
import { button, el, iconButton } from "./ui"

export interface WebActions {
  /** Each returns the request's `seq`, or `0` when nothing was sent. */
  list(): number
  act(what: "share" | "unshare" | "kill", port: number): number
}

export function webView(actions: WebActions): Panel {
  const node = el("div", { className: "changes" })
  const note = el("p", { className: "hint", role: "status" })
  let wanted = 0

  const hint = (textContent: string) =>
    el("p", { className: "hint", textContent })

  const send = (seq: number, waiting: string) => {
    wanted = seq
    note.textContent = seq ? waiting : "Not connected."
  }

  const load = () => {
    node.replaceChildren(header(), note)
    send(actions.list(), "Looking…")
  }

  const header = () =>
    el(
      "header",
      { className: "screen-title" },
      el("h1", { textContent: "Web" }),
      iconButton("refresh", "Look again", load)
    )

  const row = (item: PortItem, host: string, sharing: boolean) => {
    const tools = el("div", { className: "block-actions" })
    if (item.shared)
      tools.append(
        el("a", {
          className: "button primary",
          href: `https://${host}:${item.port}/`,
          target: "_blank",
          rel: "noopener noreferrer",
          textContent: "Open"
        }),
        button("Stop sharing", () =>
          send(actions.act("unshare", item.port), "Removing…")
        )
      )
    else if (sharing)
      tools.append(
        button(
          "Share",
          () => send(actions.act("share", item.port), "Sharing…"),
          "button primary"
        )
      )
    tools.append(
      button(
        "Kill process",
        () => {
          if (window.confirm(`Kill "${item.process}" on port ${item.port}?`))
            send(actions.act("kill", item.port), "Stopping…")
        },
        "button destructive"
      )
    )
    return el(
      "div",
      { className: "port" },
      el(
        "div",
        {},
        el("strong", { textContent: `:${item.port}` }),
        el("small", {
          textContent: [item.process, item.terminal].filter(Boolean).join(" · ")
        })
      ),
      tools
    )
  }

  load()

  return {
    nodes: [node],
    message: (message) => {
      if (!("seq" in message) || message.seq !== wanted) return
      if (message.t === "error") {
        note.textContent = message.message
        return
      }
      if (message.t !== "ports") return
      note.textContent = ""
      const { ports, host, sharing } = message
      node.replaceChildren(
        header(),
        note,
        !sharing
          ? hint(
              "To open a server here, turn on Share local servers in xlr8: " +
                "Settings › Remote."
            )
          : "",
        ...ports.map((item) => row(item, host, sharing)),
        ports.length
          ? hint("A server that refuses this address must allow " + host + ".")
          : hint("No terminal is listening on a port right now.")
      )
    },
    refresh: load
  }
}
