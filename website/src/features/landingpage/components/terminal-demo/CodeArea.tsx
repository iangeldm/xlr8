import type { ComponentChildren } from "preact"
import type { DemoTokens } from "./tokens"

/*
 * Editable code: a transparent textarea over the colored lines, with the same
 * font and line height. It shows its caret and selection, and the lines under
 * it the text.
 */

/** A place in the text, by line and column from 0. */
export interface Caret {
  line: number
  column: number
}

/** The caret at `offset` of `text`. */
export function caretAt(text: string, offset: number): Caret {
  const before = text.slice(0, offset).split("\n")
  return {
    line: before.length - 1,
    column: before[before.length - 1].length
  }
}

/** The offset of a caret in `text`. */
export function offsetOf(text: string, { line, column }: Caret): number {
  const lines = text.split("\n")
  const start = lines
    .slice(0, line)
    .reduce((sum, item) => sum + item.length + 1, 0)
  return start + Math.min(column, lines[line]?.length ?? 0)
}

export default function CodeArea({
  t,
  label,
  text,
  start,
  gutter,
  onEdit,
  onCaret,
  onKeyDown,
  children
}: {
  t: DemoTokens
  label: string
  text: string
  /** The line of the file where the text starts. */
  start: number
  /** Pixels at the left of the code. */
  gutter: number
  onEdit: (text: string, caret: Caret) => void
  onCaret?: (caret: Caret) => void
  onKeyDown?: (e: KeyboardEvent, area: HTMLTextAreaElement) => void
  /** The colored lines. */
  children: ComponentChildren
}) {
  const report = (area: HTMLTextAreaElement) =>
    onCaret?.(caretAt(area.value, area.selectionStart))
  return (
    <div class="relative w-max min-w-full">
      {children}
      <textarea
        data-start={start}
        value={text}
        aria-label={label}
        wrap="off"
        spellcheck={false}
        autocomplete="off"
        autocapitalize="off"
        onInput={(e) => {
          const area = e.currentTarget
          onEdit(area.value, caretAt(area.value, area.selectionStart))
        }}
        onSelect={(e) => report(e.currentTarget)}
        onClick={(e) => report(e.currentTarget)}
        onKeyUp={(e) => report(e.currentTarget)}
        onKeyDown={(e) => {
          if (e.key === "Escape") e.currentTarget.blur()
          else onKeyDown?.(e, e.currentTarget)
        }}
        // The lines give the width: the text never scrolls on its own.
        onScroll={(e) => {
          e.currentTarget.scrollLeft = 0
          e.currentTarget.scrollTop = 0
        }}
        class="absolute inset-y-0 right-0 block resize-none overflow-hidden bg-transparent p-0 whitespace-pre text-transparent outline-none"
        style={{
          left: `${gutter}px`,
          width: `calc(100% - ${gutter}px)`,
          caretColor: t.fg
        }}
      />
    </div>
  )
}
