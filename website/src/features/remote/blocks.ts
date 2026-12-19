/**
 * The Blocks view of a terminal: its last commands and, on demand, the plain
 * text each one printed.
 */
import type { BlockItem, ServerMessage } from "./protocol"
import { button, el } from "./ui"

type OutputMessage = Extract<ServerMessage, { t: "output" }>
type BlocksMessage = Extract<ServerMessage, { t: "blocks" }>

export interface BlocksActions {
  /** Asks for a block's output; the request's `seq`, or `0` if not sent. */
  ask(block: number): number
  copy(text: string): void
  /** `null` on a read-only device. */
  runAgain: ((command: string) => void) | null
}

export interface BlocksView {
  node: HTMLElement
  list(message: BlocksMessage): void
  output(message: OutputMessage): void
  /** The computer refused the request `seq`. */
  refused(seq: number, why: string): void
}

/** What was asked for one block and what came back. */
interface Asked {
  seq: number
  state: BlockItem["state"]
  answer: OutputMessage | null
  refusal: string
}

function duration(ms: number): string {
  if (ms < 1000) return `${ms} ms`
  const seconds = ms / 1000
  if (seconds < 60) return `${seconds.toFixed(1)} s`
  const minutes = Math.floor(seconds / 60)
  return `${minutes} m ${Math.round(seconds - minutes * 60)} s`
}

function status(item: BlockItem): string {
  if (item.state === "running") return "Running"
  if (item.state === "interrupted") return "Interrupted"
  if (item.state === "failed")
    return item.exit === null ? "Failed" : `Exit ${item.exit}`
  return "Done"
}

export function blocksView(actions: BlocksActions): BlocksView {
  const node = el("div", { className: "blocks" })
  let items: BlockItem[] = []
  let integrated = true
  let open: number | null = null
  /** The open block's output. */
  let asked: Asked | null = null

  const ask = (item: BlockItem) => {
    asked = {
      seq: actions.ask(item.id),
      state: item.state,
      answer: null,
      refusal: ""
    }
  }

  const hint = (textContent: string) =>
    el("p", { className: "hint", textContent })

  const details = (item: BlockItem): HTMLElement => {
    const answer = asked?.answer
    const body: HTMLElement[] = []
    if (asked?.refusal) body.push(hint(asked.refusal))
    else if (!answer) body.push(hint("Loading…"))
    else if (answer.gone)
      body.push(hint("The output already left the terminal's history."))
    else {
      if (answer.truncated)
        body.push(hint("Only the end of the output is shown."))
      body.push(
        answer.text
          ? el("pre", { textContent: answer.text })
          : hint("No output.")
      )
    }
    const bar = el("div", { className: "block-actions" })
    if (item.command)
      bar.append(button("Copy command", () => actions.copy(item.command)))
    if (answer && !answer.gone && answer.text)
      bar.append(button("Copy output", () => actions.copy(answer.text)))
    const again = actions.runAgain
    if (again && item.command)
      bar.append(button("Run again", () => again(item.command)))
    return el("div", { className: "block-body" }, ...body, bar)
  }

  const row = (item: BlockItem) => {
    const head = el(
      "button",
      { type: "button", className: "block-head" },
      el("code", { textContent: item.command || "(unknown command)" }),
      el(
        "small",
        {},
        el("b", { textContent: status(item) }),
        item.duration_ms !== null && duration(item.duration_ms),
        el("span", { textContent: item.cwd })
      )
    )
    head.ariaExpanded = String(item.id === open)
    head.onclick = () => {
      open = open === item.id ? null : item.id
      asked = null
      if (open !== null) ask(item)
      draw()
    }
    return el(
      "div",
      { className: `block ${item.state}` },
      head,
      item.id === open && details(item)
    )
  }

  const draw = () => {
    // Follows the newest command unless the user scrolled up.
    const atEnd =
      node.scrollHeight - node.scrollTop - node.clientHeight < 40 ||
      !node.firstElementChild?.classList.contains("block")
    const top = node.scrollTop
    if (!integrated)
      node.replaceChildren(
        hint(
          "No blocks here: this terminal has no shell integration, so xlr8 " +
            "cannot tell where a command starts and ends."
        )
      )
    else if (!items.length) node.replaceChildren(hint("No commands yet."))
    else node.replaceChildren(...items.map(row))
    node.scrollTop = atEnd && open === null ? node.scrollHeight : top
  }

  node.append(hint("Loading…"))

  return {
    node,
    list: (message) => {
      items = message.items
      integrated = message.integrated
      const current = items.find((item) => item.id === open)
      // It finished since its output was asked for: ask again.
      if (current && asked && asked.state !== current.state) ask(current)
      draw()
    },
    output: (message) => {
      if (!asked || message.seq !== asked.seq) return
      asked.answer = message
      draw()
    },
    refused: (seq, why) => {
      if (!asked || seq !== asked.seq) return
      asked.refusal = why
      draw()
    }
  }
}
