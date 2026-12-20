/**
 * The Project section: what the project can run (saved commands and tasks),
 * what its `.env` lacks, and the history. Nothing runs from here: a choice
 * goes to the command field.
 */
import type { Panel } from "./panel"
import type { ProjectItem } from "./protocol"
import { button, el, sheet } from "./ui"
import { fill, usesEnv, variables } from "./variables"

export interface ProjectActions {
  /** The request's `seq`; `null` when the computer has no Project view. */
  ask(): number | null
  pick(command: string): void
  history: Panel
}

export function projectView(actions: ProjectActions): Panel {
  const node = el("div", { className: "changes" })
  const history = el("div", { className: "commands" }, ...actions.history.nodes)
  let tab: "run" | "history" = "run"
  let wanted = 0
  let content: HTMLElement[] = []

  const hint = (textContent: string) =>
    el("p", { className: "hint", textContent })

  const choose = (item: ProjectItem) => {
    const names = variables(item.command)
    if (!names.length) return actions.pick(item.command)
    const inputs = names.map((name) =>
      el("input", {
        value: item.defaults[name] ?? "",
        autocapitalize: "off",
        spellcheck: false
      })
    )
    const use = () => {
      const values = Object.fromEntries(
        names.map((name, i) => [name, inputs[i].value])
      )
      close()
      actions.pick(fill(item.command, values))
    }
    const close: () => void = sheet(
      item.name,
      ...names.map((name, i) => el("label", { textContent: name }, inputs[i])),
      button("Use command", use, "button primary")
    )
  }

  const row = (item: ProjectItem) => {
    const locked = usesEnv(item.command)
    const pick = el(
      "button",
      { type: "button", className: "pick", disabled: locked },
      el("strong", { textContent: item.name }),
      el("code", { textContent: item.command }),
      locked &&
        el("small", { textContent: "Uses .env: run it on the computer" })
    )
    pick.onclick = () => choose(item)
    return el("div", { className: "command" }, pick)
  }

  const draw = () => {
    const option = (name: typeof tab, label: string) => {
      const choice = el("button", { type: "button", textContent: label })
      choice.setAttribute("aria-pressed", String(tab === name))
      choice.onclick = () => {
        tab = name
        draw()
      }
      return choice
    }
    node.replaceChildren(
      el(
        "div",
        { className: "segments" },
        option("run", "Run"),
        option("history", "History")
      ),
      ...(tab === "run" ? content : [history])
    )
  }

  const load = () => {
    const seq = actions.ask()
    // An older computer only has the history.
    if (seq === null) {
      node.replaceChildren(history)
      return
    }
    wanted = seq
    content = [hint(seq ? "Loading…" : "Not connected.")]
    draw()
  }

  load()

  return {
    nodes: [node],
    message: (message) => {
      actions.history.message(message)
      if (!("seq" in message) || message.seq !== wanted) return
      if (message.t === "error") content = [hint(message.message)]
      else if (message.t === "project") {
        const groups = new Map<string, ProjectItem[]>()
        for (const item of message.items)
          groups.set(item.group, [...(groups.get(item.group) ?? []), item])
        content = [...groups].flatMap(([group, items]) => [
          el("h3", { textContent: group }),
          el("div", { className: "list" }, ...items.map(row))
        ])
        if (message.missing.length)
          content.unshift(
            el("h3", { textContent: "Missing in .env" }),
            el("p", {
              className: "message",
              textContent: message.missing.join("\n")
            })
          )
        if (!content.length)
          content = [
            hint("No saved commands or tasks in this terminal's project.")
          ]
      } else return
      draw()
    },
    refresh: () => {
      load()
      actions.history.refresh()
    }
  }
}
