/** The Files section: the project's folders, a viewer and the download. */
import { iconFor } from "@/libs/file-icons"
import { Transfers } from "./download"
import { hiddenLines, holdsValues } from "./env"
import { fileType, sizeLabel } from "./file-types"
import { icon } from "./icons"
import { type Block, type Span, blocks } from "./markdown"
import type { Panel } from "./panel"
import type { DirEntry } from "./protocol"
import { button, el, iconButton, toast } from "./ui"

/** Text longer than this is only downloaded. */
const TEXT_LIMIT = 2 * 1024 * 1024
/** Media longer than this is not shown before being asked. */
const PREVIEW_LIMIT = 50 * 1024 * 1024

export interface FilesActions {
  /** Both return the request's `seq`, or `0` when nothing was sent. */
  list(path: string): number
  read(path: string, offset: number): number
  /** The folder on screen, kept across visits. */
  place: { path: string }
}

function inline(span: Span): Node | string {
  if (span.kind === "text") return span.text
  if (span.kind === "link")
    return el("a", {
      href: span.href,
      textContent: span.text,
      target: "_blank",
      rel: "noopener noreferrer"
    })
  return el(span.kind, { textContent: span.text })
}

function markdown(block: Block): HTMLElement {
  if (block.kind === "rule") return el("hr")
  if (block.kind === "code") return el("pre", { textContent: block.text })
  if (block.kind === "list")
    return el(
      block.ordered ? "ol" : "ul",
      {},
      ...block.items.map((item) => el("li", {}, ...item.map(inline)))
    )
  const tag =
    block.kind === "heading"
      ? (`h${block.level}` as "h1")
      : block.kind === "quote"
        ? "blockquote"
        : "p"
  return el(tag, {}, ...block.spans.map(inline))
}

export function filesView(actions: FilesActions): Panel {
  const node = el("div", { className: "files" })
  const transfers = new Transfers((path, offset) => actions.read(path, offset))
  let listed = 0
  /** Changes whenever another file is opened: stops the one coming. */
  let visit = 0
  let open: { name: string; path: string; size: number } | null = null
  let urls: string[] = []
  const place = actions.place

  const release = () => {
    visit += 1
    urls.forEach((url) => URL.revokeObjectURL(url))
    urls = []
  }

  const hint = (textContent: string) =>
    el("p", { className: "hint", textContent })

  const browse = (path: string) => {
    release()
    open = null
    place.path = path
    node.replaceChildren(hint("Loading…"))
    listed = actions.list(path)
    if (!listed) node.replaceChildren(hint("Not connected."))
  }

  const bar = (title: string, back: (() => void) | null, ...tools: Node[]) =>
    el(
      "header",
      { className: "files-bar" },
      back && iconButton("back", "Back", back),
      el("strong", { textContent: title }),
      ...tools
    )

  const listing = (root: string, entries: DirEntry[], truncated: boolean) => {
    const path = place.path
    const parent = path.split("/").slice(0, -1).join("/")
    const light = document.documentElement.style.colorScheme === "light"
    const rows = entries.map((entry) => {
      const full = path ? `${path}/${entry.name}` : entry.name
      const row = el(
        "button",
        { type: "button", className: "entry" },
        el("img", {
          className: "icon",
          alt: "",
          src: iconFor(entry.name, entry.dir, false, light)
        }),
        el("span", { textContent: entry.name }),
        el("small", { textContent: entry.dir ? "" : sizeLabel(entry.size) })
      )
      row.onclick = () =>
        entry.dir
          ? browse(full)
          : show({ name: entry.name, path: full, size: entry.size })
      return row
    })
    node.replaceChildren(
      bar(path ? `${root}/${path}` : root, path ? () => browse(parent) : null),
      ...rows,
      truncated ? hint("Only the first 2,000 entries are listed.") : "",
      entries.length ? "" : hint("This folder is empty.")
    )
    node.scrollTop = 0
  }

  /** Hands the bytes to the phone: its share sheet, else a download. */
  const save = async (name: string, data: Blob) => {
    const file = new File([data], name, { type: data.type })
    const touch = matchMedia("(pointer: coarse)").matches
    if (touch && navigator.canShare?.({ files: [file] })) {
      try {
        await navigator.share({ files: [file] })
        return
      } catch (error) {
        if ((error as Error).name === "AbortError") return
      }
    }
    const url = URL.createObjectURL(data)
    el("a", { href: url, download: name }).click()
    window.setTimeout(() => URL.revokeObjectURL(url), 60_000)
  }

  const show = (file: { name: string; path: string; size: number }) => {
    release()
    open = file
    const mine = visit
    const stopped = () => mine !== visit
    const status = el("p", { className: "hint", role: "status" })
    const body = el("div", { className: "viewer" })
    let bytes: Uint8Array<ArrayBuffer> | null = null
    const { shown, mime } = fileType(file.name)
    let hidden = holdsValues(file.name)

    const fetch = async () => {
      if (bytes) return bytes
      bytes = await transfers.fetch(
        file.path,
        (got, size) =>
          (status.textContent =
            got < size ? `${sizeLabel(got)} of ${sizeLabel(size)}` : ""),
        stopped
      )
      return bytes
    }
    const failed = (error: unknown) => {
      if (!stopped()) status.textContent = (error as Error).message
    }
    const download = iconButton("download", "Download", () => {
      download.disabled = true
      fetch()
        .then((data) => {
          // A second tap: the share sheet asks for a fresh one.
          if (!data || stopped()) return
          const blob = new Blob([data], { type: mime })
          body.prepend(
            button(
              `Save ${file.name}`,
              () => void save(file.name, blob),
              "button primary"
            )
          )
        })
        .catch(failed)
        .finally(() => (download.disabled = false))
    })

    const text = async (rendered: boolean) => {
      const data = await fetch()
      if (!data || stopped()) return
      if (data.subarray(0, 8000).includes(0)) {
        body.replaceChildren(hint("A binary file. Download it to open it."))
        return
      }
      const source = new TextDecoder().decode(data)
      if (rendered) {
        body.replaceChildren(
          el(
            "article",
            { className: "markdown" },
            ...blocks(source).map(markdown)
          )
        )
        return
      }
      const all = source.replace(/\n$/, "").split("\n")
      const lines = hidden ? hiddenLines(all) : all
      body.replaceChildren(
        el(
          "div",
          { className: "code" },
          el("pre", {
            className: "numbers",
            ariaHidden: "true",
            textContent: lines.map((_, i) => i + 1).join("\n")
          }),
          el("pre", { textContent: lines.join("\n") })
        )
      )
    }

    const preview = async () => {
      if (shown === "text" || shown === "markdown") {
        await text(shown === "markdown")
        return
      }
      const data = await fetch()
      if (!data || stopped()) return
      const url = URL.createObjectURL(new Blob([data], { type: mime }))
      urls.push(url)
      if (shown === "image")
        body.replaceChildren(el("img", { src: url, alt: file.name }))
      else if (shown === "video")
        body.replaceChildren(
          el("video", { src: url, controls: true, playsInline: true })
        )
      else if (shown === "audio")
        body.replaceChildren(el("audio", { src: url, controls: true }))
      else
        body.replaceChildren(
          el("a", {
            className: "button",
            href: url,
            target: "_blank",
            textContent: "Open the PDF"
          }),
          el("iframe", { src: url, title: file.name })
        )
    }
    const start = () => void preview().catch(failed)

    const tools: Node[] = []
    if (shown === "markdown") {
      let rendered = true
      const toggle = button("Source", () => {
        rendered = !rendered
        toggle.textContent = rendered ? "Source" : "Preview"
        void text(rendered).catch(failed)
      })
      tools.push(toggle)
    }
    if (hidden) {
      const eye = iconButton("eye", "Show values", () => {
        hidden = !hidden
        const label = hidden ? "Show values" : "Hide values"
        eye.title = eye.ariaLabel = label
        eye.replaceChildren(icon(hidden ? "eye" : "eyeOff"))
        void text(false).catch(failed)
      })
      tools.push(eye)
    }
    tools.push(download)
    node.replaceChildren(
      bar(file.name, () => browse(place.path), ...tools),
      status,
      body
    )
    node.scrollTop = 0

    const readable = shown === "text" || shown === "markdown"
    if (file.size > (readable ? TEXT_LIMIT : PREVIEW_LIMIT)) {
      body.replaceChildren(
        hint(`${sizeLabel(file.size)}: too big to show. Download it instead.`)
      )
    } else start()
  }

  browse(place.path)

  return {
    nodes: [node],
    message: (message) => {
      if (message.t === "dir" && message.seq === listed)
        listing(message.root, message.entries, message.truncated)
      else if (message.t === "error" && message.seq !== null) {
        transfers.refused(message.seq, message.message)
        if (message.seq !== listed) return
        // The folder left, or this terminal is in another project.
        if (place.path) browse("")
        else node.replaceChildren(hint(message.message))
      }
    },
    chunk: (seq, _offset, data) => {
      const size = Number(
        new DataView(data.buffer, data.byteOffset).getBigUint64(0)
      )
      transfers.chunk(seq, size, data.subarray(8))
    },
    refresh: () => {
      transfers.drop()
      if (open) toast("Reconnected.")
      else browse(place.path)
    },
    destroy: () => {
      release()
      transfers.drop()
    }
  }
}
