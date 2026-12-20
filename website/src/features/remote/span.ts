/** Selection arithmetic over a terminal's cells. */

export interface Cell {
  col: number
  /** Row of the buffer, history included. */
  row: number
}

/** The two cells in reading order. */
export function ordered(a: Cell, b: Cell): [Cell, Cell] {
  return a.row < b.row || (a.row === b.row && a.col <= b.col) ? [a, b] : [b, a]
}

/** Where the selection from `a` to `b`, both included, starts and its length. */
export function span(a: Cell, b: Cell, cols: number) {
  const [from, to] = ordered(a, b)
  return {
    col: from.col,
    row: from.row,
    length: (to.row - from.row) * cols + to.col - from.col + 1
  }
}

/** The first and last column of the word at `col`; one cell on a blank. */
export function wordAt(line: string, col: number): [number, number] {
  const part = (i: number) => i >= 0 && i < line.length && !/\s/.test(line[i])
  if (!part(col)) return [col, col]
  let from = col
  let to = col
  while (part(from - 1)) from -= 1
  while (part(to + 1)) to += 1
  return [from, to]
}
