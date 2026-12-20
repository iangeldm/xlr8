/**
 * The part of Markdown a README uses, as data. The view builds DOM nodes from
 * it and sets text as text: a file can never add markup or run anything.
 */

export interface Span {
  kind: "text" | "code" | "strong" | "em" | "link"
  text: string
  href?: string
}

export type Block =
  | { kind: "heading"; level: number; spans: Span[] }
  | { kind: "paragraph" | "quote"; spans: Span[] }
  | { kind: "code"; text: string }
  | { kind: "list"; ordered: boolean; items: Span[][] }
  | { kind: "rule" }

const INLINE =
  /`([^`]+)`|\*\*([^*]+)\*\*|\*([^*\s][^*]*)\*|!?\[([^\]]*)\]\(([^)\s]+)[^)]*\)/g

export function spans(line: string): Span[] {
  const out: Span[] = []
  let at = 0
  for (const match of line.matchAll(INLINE)) {
    if (match.index > at)
      out.push({ kind: "text", text: line.slice(at, match.index) })
    const [whole, code, strong, em, label, href] = match
    if (code !== undefined) out.push({ kind: "code", text: code })
    else if (strong !== undefined) out.push({ kind: "strong", text: strong })
    else if (em !== undefined) out.push({ kind: "em", text: em })
    // Only web links open; anything else stays as its label.
    else if (/^https?:\/\//i.test(href) && !whole.startsWith("!"))
      out.push({ kind: "link", text: label || href, href })
    else out.push({ kind: "text", text: label })
    at = match.index + whole.length
  }
  if (at < line.length) out.push({ kind: "text", text: line.slice(at) })
  return out
}

const ITEM = /^\s*([-*+]|\d+[.)])\s+(.*)$/
const STARTS =
  /^(#{1,6}\s|```|~~~|>\s?|\s*([-*+]|\d+[.)])\s|(-{3,}|\*{3,})\s*$)/

export function blocks(source: string): Block[] {
  const lines = source.replace(/\r\n/g, "\n").split("\n")
  const out: Block[] = []
  let i = 0
  while (i < lines.length) {
    const line = lines[i]
    const fence = /^\s*(```|~~~)/.exec(line)
    const heading = /^(#{1,6})\s+(.*)$/.exec(line)
    const item = ITEM.exec(line)
    if (!line.trim()) i += 1
    else if (fence) {
      const body: string[] = []
      for (i += 1; i < lines.length; i++) {
        if (lines[i].trim().startsWith(fence[1])) break
        body.push(lines[i])
      }
      i += 1
      out.push({ kind: "code", text: body.join("\n") })
    } else if (heading) {
      out.push({
        kind: "heading",
        level: heading[1].length,
        spans: spans(heading[2])
      })
      i += 1
    } else if (/^(-{3,}|\*{3,})\s*$/.test(line)) {
      out.push({ kind: "rule" })
      i += 1
    } else if (item) {
      const ordered = /\d/.test(item[1])
      const items: Span[][] = []
      for (let next = item; next; next = ITEM.exec(lines[i] ?? "")!) {
        items.push(spans(next[2]))
        i += 1
      }
      out.push({ kind: "list", ordered, items })
    } else {
      const quote = line.startsWith(">")
      const text = [line]
      for (i += 1; i < lines.length; i++) {
        const next = lines[i]
        if (!next.trim()) break
        if (quote ? !next.startsWith(">") : STARTS.test(next)) break
        text.push(next)
      }
      const joined = text.map((t) => t.replace(/^>\s?/, "")).join(" ")
      out.push({ kind: quote ? "quote" : "paragraph", spans: spans(joined) })
    }
  }
  return out
}
