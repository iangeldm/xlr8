/** The Changes section: what changed and the commit graph. Read only. */
import type { Panel } from "./panel"
import type {
  ChangeItem,
  CommitItem,
  GraphItem,
  ServerMessage
} from "./protocol"
import { el, iconButton } from "./ui"

export interface ChangesActions {
  /** Each returns the request's `seq`, or `0` when nothing was sent. */
  changes(): number
  log(): number
  commit(hash: string): number
  diff(path: string, staged: boolean, commit: string | null): number
}

/** Lanes drawn; a repository with more piles them on the last one. */
const LANES = 8
const LANE = 12
const ROW = 48
const COLORS = ["#61a4ff", "#3fb950", "#d29922", "#bc8cff", "#f778ba"]

const SVG = "http://www.w3.org/2000/svg"

const x = (lane: number) => Math.min(lane, LANES - 1) * LANE + LANE / 2 + 2

/** The lines inside one row's height, and the commit's dot. */
function lanes(item: GraphItem, width: number): SVGSVGElement {
  const svg = document.createElementNS(SVG, "svg")
  svg.setAttribute("width", String(width))
  svg.setAttribute("aria-hidden", "true")
  const shape = (name: string, attributes: Record<string, string>) => {
    const node = document.createElementNS(SVG, name)
    for (const [key, value] of Object.entries(attributes))
      node.setAttribute(key, value)
    svg.append(node)
  }
  const color = (lane: number) => COLORS[lane % COLORS.length]
  for (const [from, to, kind] of item.edges) {
    const [top, bottom] =
      kind === 0 ? [0, ROW] : kind === 1 ? [0, ROW / 2] : [ROW / 2, ROW]
    const middle = (top + bottom) / 2
    shape("path", {
      d: `M${x(from)} ${top}C${x(from)} ${middle} ${x(to)} ${middle} ${x(to)} ${bottom}`,
      stroke: color(kind === 2 ? to : from)
    })
  }
  shape("circle", {
    cx: String(x(item.lane)),
    cy: String(ROW / 2),
    r: "3.5",
    fill: color(item.lane)
  })
  return svg
}

function age(time: number): string {
  const seconds = Date.now() / 1000 - time
  if (seconds < 3600) return `${Math.max(1, Math.round(seconds / 60))}m`
  if (seconds < 86_400) return `${Math.round(seconds / 3600)}h`
  if (seconds < 30 * 86_400) return `${Math.round(seconds / 86_400)}d`
  return new Date(time * 1000).toLocaleDateString()
}

function stat(lines: [number, number] | null): HTMLElement {
  return lines
    ? el(
        "small",
        {},
        el("span", { className: "added", textContent: `+${lines[0]}` }),
        " ",
        el("span", { className: "removed", textContent: `−${lines[1]}` })
      )
    : el("small", { textContent: "binary" })
}

function diffLines(text: string): HTMLElement {
  const rows = text.replace(/\n$/, "").split("\n")
  // Git's header repeats the path already in the bar.
  const start = rows.findIndex((row) => row.startsWith("@@"))
  return el(
    "div",
    { className: "diff" },
    ...rows.slice(Math.max(0, start)).map((row) =>
      el("div", {
        className: row.startsWith("+")
          ? "added"
          : row.startsWith("-")
            ? "removed"
            : row.startsWith("@@")
              ? "hunk"
              : "",
        textContent: row
      })
    )
  )
}

export function changesView(actions: ChangesActions): Panel {
  const node = el("div", { className: "changes" })
  let tab: "files" | "graph" = "files"
  /** The request on screen: a later screen ignores older answers. */
  let wanted = 0
  /** Where Back goes from a diff or a commit. */
  let back: () => void = () => {}

  const hint = (textContent: string) =>
    el("p", { className: "hint", textContent })

  const bar = (title: string, goBack: () => void) =>
    el(
      "header",
      { className: "files-bar" },
      iconButton("back", "Back", goBack),
      el("strong", { textContent: title })
    )

  const segments = () => {
    const option = (name: typeof tab, label: string) => {
      const button = el("button", { type: "button", textContent: label })
      button.setAttribute("aria-pressed", String(tab === name))
      button.onclick = () => {
        tab = name
        overview()
      }
      return button
    }
    return el(
      "div",
      { className: "segments" },
      option("files", "Changes"),
      option("graph", "Graph")
    )
  }

  const request = (seq: number, ...above: HTMLElement[]) => {
    wanted = seq
    node.replaceChildren(...above, hint(seq ? "Loading…" : "Not connected."))
  }

  const overview = () => {
    back = overview
    request(tab === "files" ? actions.changes() : actions.log(), segments())
  }

  const file = (
    path: string,
    kind: string,
    lines: [number, number] | null,
    open: () => void
  ) => {
    const badge = el("b", { textContent: kind })
    badge.dataset.kind = kind
    const row = el(
      "button",
      { type: "button", className: "entry changed" },
      badge,
      el("span", { textContent: path }),
      stat(lines)
    )
    row.onclick = open
    return row
  }

  const openDiff = (
    path: string,
    staged: boolean,
    commit: string | null,
    from: () => void
  ) => {
    back = from
    request(actions.diff(path, staged, commit), bar(path, from))
  }

  const changes = (branch: string, files: ChangeItem[]) => {
    const group = (title: string, staged: boolean) => {
      const rows = files.filter((f) => (staged ? f.staged : f.unstaged))
      if (!rows.length) return []
      return [
        el("h3", {}, title, el("span", { textContent: String(rows.length) })),
        ...rows.map((f) =>
          file(
            f.path,
            (staged ? f.staged : f.unstaged)!,
            staged ? f.staged_stat : f.unstaged_stat,
            () => openDiff(f.path, staged, null, overview)
          )
        )
      ]
    }
    node.replaceChildren(
      segments(),
      hint(`On ${branch || "no branch"}`),
      ...group("Staged", true),
      ...group("Changes", false),
      files.length ? "" : hint("Nothing has changed.")
    )
  }

  const graph = (commits: GraphItem[]) => {
    const used = commits.reduce(
      (most, c) =>
        Math.max(
          most,
          c.lane + 1,
          ...c.edges.map((e) => Math.max(e[0], e[1]) + 1)
        ),
      1
    )
    const width = Math.min(used, LANES) * LANE + 4
    const rows = commits.map((item) => {
      const row = el(
        "button",
        { type: "button", className: "graph-row" },
        lanes(item, width) as unknown as HTMLElement,
        el(
          "span",
          {},
          el("strong", { textContent: item.subject }),
          el(
            "small",
            {},
            ...item.refs.map((ref) =>
              el("span", { className: "ref", textContent: ref })
            ),
            `${item.author} · ${age(item.time)}`
          )
        )
      )
      row.onclick = () => openCommit(item.hash)
      return row
    })
    node.replaceChildren(
      segments(),
      el("div", { className: "graph-list" }, ...rows),
      commits.length ? "" : hint("No commits yet.")
    )
  }

  const openCommit = (hash: string) => {
    back = overview
    request(actions.commit(hash), bar(hash.slice(0, 8), overview))
  }

  const commit = (hash: string, message: string, files: CommitItem[]) => {
    const again = () => openCommit(hash)
    node.replaceChildren(
      bar(hash.slice(0, 8), overview),
      el("p", { className: "message", textContent: message }),
      ...files.map((f) =>
        file(f.path, "M", f.stat, () => openDiff(f.path, false, hash, again))
      )
    )
  }

  const answer = (message: ServerMessage) => {
    if (message.t === "changes") changes(message.branch, message.files)
    else if (message.t === "log") graph(message.commits)
    else if (message.t === "commit")
      commit(message.hash, message.message, message.files)
    else if (message.t === "diff")
      node.replaceChildren(
        bar(message.path, back),
        message.truncated ? hint("Only the start of the diff is shown.") : "",
        message.text ? diffLines(message.text) : hint("No text changes.")
      )
    // The header stays: it holds the way back.
    else if (message.t === "error")
      node.replaceChildren(node.firstElementChild!, hint(message.message))
  }

  overview()

  return {
    nodes: [node],
    message: (message) => {
      if ("seq" in message && message.seq === wanted) answer(message)
    },
    refresh: overview
  }
}
