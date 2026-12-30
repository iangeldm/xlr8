/*
 * The line diff of the demo's Source Control. A missing file is `null`.
 */

export interface Row {
  kind: "ctx" | "add" | "del"
  /** Its line in the old side for `del`, in the new one for the others. */
  line: number
  text: string
}

/** Rows of a hunk that change, from `from` up to `to` (not included). */
export interface Hunk {
  from: number
  to: number
}

/** Lines around a change that go in its hunk, as in git. */
export const CONTEXT = 3

const linesOf = (text: string | null): string[] =>
  text === null ? [] : text.split("\n")

/** The rows that turn `before` into `after`, by longest common subsequence. */
export function diffRows(before: string | null, after: string | null): Row[] {
  const a = linesOf(before)
  const b = linesOf(after)
  const common = Array.from({ length: a.length + 1 }, () =>
    new Array<number>(b.length + 1).fill(0)
  )
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--)
      common[i][j] =
        a[i] === b[j]
          ? common[i + 1][j + 1] + 1
          : Math.max(common[i + 1][j], common[i][j + 1])

  const rows: Row[] = []
  let i = 0
  let j = 0
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && a[i] === b[j]) {
      rows.push({ kind: "ctx", line: j, text: b[j] })
      i++
      j++
    } else if (
      j === b.length ||
      (i < a.length && common[i + 1][j] >= common[i][j + 1])
    ) {
      rows.push({ kind: "del", line: i, text: a[i++] })
    } else {
      rows.push({ kind: "add", line: j, text: b[j++] })
    }
  }
  return rows
}

/** Changes whose context touches make one hunk. */
export function hunksOf(rows: Row[]): Hunk[] {
  const hunks: Hunk[] = []
  rows.forEach((row, i) => {
    if (row.kind === "ctx") return
    const last = hunks[hunks.length - 1]
    if (last && i - last.to <= CONTEXT * 2) last.to = i + 1
    else hunks.push({ from: i, to: i + 1 })
  })
  return hunks
}

/** The old side with only the hunks that `keep` accepts. */
export function applyHunks(
  rows: Row[],
  keep: (hunk: number) => boolean
): string | null {
  const hunks = hunksOf(rows)
  const lines = rows
    .filter((row, i) => {
      if (row.kind === "ctx") return true
      const hunk = hunks.findIndex((h) => i >= h.from && i < h.to)
      return keep(hunk) ? row.kind === "add" : row.kind === "del"
    })
    .map((row) => row.text)
  return lines.length ? lines.join("\n") : null
}

/** Lines that a change adds and removes. */
export function countRows(rows: Row[]): { added: number; removed: number } {
  return {
    added: rows.filter((r) => r.kind === "add").length,
    removed: rows.filter((r) => r.kind === "del").length
  }
}
