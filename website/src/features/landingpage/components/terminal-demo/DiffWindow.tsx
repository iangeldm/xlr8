import type { ComponentChildren } from "preact"
import { useLayoutEffect, useRef, useState } from "preact/hooks"
import { $$ } from "@/libs/dom"
import CodeArea, { type Caret, caretAt, offsetOf } from "./CodeArea"
import { HeaderButton } from "./Mosaic"
import { CONTEXT, type Row, applyHunks, diffRows, hunksOf } from "./diff"
import { FileIcon } from "./icons"
import { HighlightedLine, SYNTAX_DARK, SYNTAX_LIGHT } from "./syntax"
import { type DemoTokens, withAlpha } from "./tokens"
import { type DiffMode, type FileState, iconFor, sidesOf } from "./workspace"

/*
 * The diff window: what changes in All, Unstaged or Staged, with the buttons
 * of each hunk. In All and Unstaged the new side is the file, and it is
 * edited there.
 */

const MODES: ReadonlyArray<[DiffMode, string]> = [
  ["all", "All"],
  ["unstaged", "Unstaged"],
  ["staged", "Staged"]
]

/** Pixels of the number and the sign, at the left of the code. */
const GUTTER = 52

export default function DiffWindow({
  t,
  es,
  path,
  file,
  mode,
  onMode,
  onChange,
  multiple,
  maximized,
  onShowFile,
  onMaximize,
  onClose
}: {
  t: DemoTokens
  es: boolean
  path: string
  file: FileState
  mode: DiffMode
  onMode: (mode: DiffMode) => void
  onChange: (file: FileState) => void
  multiple: boolean
  maximized: boolean
  onShowFile: () => void
  onMaximize: () => void
  onClose: () => void
}) {
  const [sideBySide, setSideBySide] = useState(false)
  const [unfolded, setUnfolded] = useState(false)
  /** The hunk just pressed, dimmed until it leaves. */
  const [leaving, setLeaving] = useState<number | null>(null)
  const box = useRef<HTMLDivElement>(null)
  const caret = useRef<Caret | null>(null)

  const palette = t.light ? SYNTAX_LIGHT : SYNTAX_DARK
  const name = path.slice(path.lastIndexOf("/") + 1)
  const editable = mode !== "staged" && file.work !== null
  const rows = diffRows(...sidesOf(file, mode))
  const hunks = hunksOf(rows)

  /** Puts the caret in the piece of the file that has its line. */
  const placeCaret = (at: Caret): boolean => {
    if (!box.current) return false
    for (const area of $$<HTMLTextAreaElement>("textarea", box.current)) {
      const line = at.line - Number(area.dataset.start)
      if (line < 0 || line >= area.value.split("\n").length) continue
      const offset = offsetOf(area.value, { line, column: at.column })
      area.focus({ preventScroll: true })
      area.setSelectionRange(offset, offset)
      return true
    }
    return false
  }

  /* An edit cuts the file in other pieces: the caret goes back to its line. */
  useLayoutEffect(() => {
    if (caret.current) placeCaret(caret.current)
    caret.current = null
  }, [file.work])

  const write = (lines: string[], at: Caret) => {
    caret.current = at
    setUnfolded(true)
    onChange({ ...file, work: lines.join("\n") })
  }

  /** `next` once the dimmed hunk has been seen. */
  const press = (hunk: number, next: FileState) => {
    if (leaving !== null) return
    setLeaving(hunk)
    window.setTimeout(() => {
      setLeaving(null)
      onChange(next)
    }, 160)
  }

  const hunkActions = (hunk: number): Array<[string, () => void]> => {
    const only = (h: number) => h === hunk
    const others = (h: number) => h !== hunk
    if (mode === "staged")
      return [
        [
          "Unstage",
          () => press(hunk, { ...file, index: applyHunks(rows, others) })
        ]
      ]
    if (mode === "all") return []
    return [
      ["Stage", () => press(hunk, { ...file, index: applyHunks(rows, only) })],
      [
        "Discard",
        () => press(hunk, { ...file, work: applyHunks(rows, others) })
      ]
    ]
  }

  const line = (row: Row | null, key?: number) => {
    const kind = row?.kind ?? "ctx"
    const color =
      kind === "add" ? t.success : kind === "del" ? t.error : t.muted
    return (
      <div
        key={key}
        class="flex h-5 w-max min-w-full whitespace-pre"
        style={{
          background: kind === "ctx" ? "transparent" : withAlpha(color, 0.14)
        }}
      >
        <span
          class="w-9 shrink-0 pr-2 text-right tabular-nums select-none"
          style={{ color: t.ansi.brightBlack }}
        >
          {row ? row.line + 1 : ""}
        </span>
        <span
          class="w-4 shrink-0 select-none"
          style={{ color }}
        >
          {kind === "add" ? "+" : kind === "del" ? "−" : " "}
        </span>
        <span class="pr-4">
          {row && (
            <HighlightedLine
              path={path}
              text={row.text}
              palette={palette}
              fg={t.fg}
            />
          )}
        </span>
      </div>
    )
  }

  /** Lines that follow each other in the new side, as one text to edit. */
  const newPiece = (piece: Row[]) => {
    const lines = piece.map((row, i) => line(row, i))
    if (!editable) return lines
    const start = piece[0].line
    const all = (file.work ?? "").split("\n")
    const before = all.slice(0, start)
    const after = all.slice(start + piece.length)
    return (
      <CodeArea
        t={t}
        label={es ? `Editar ${name}` : `Edit ${name}`}
        text={piece.map((row) => row.text).join("\n")}
        start={start}
        gutter={GUTTER}
        onEdit={(text, at) =>
          write([...before, ...text.split("\n"), ...after], {
            line: start + at.line,
            column: at.column
          })
        }
        onKeyDown={(e, area) => {
          const at = caretAt(area.value, area.selectionStart)
          const go = (to: Caret) => {
            if (placeCaret(to)) e.preventDefault()
          }
          if (e.key === "ArrowUp" && at.line === 0)
            go({ line: start - 1, column: at.column })
          else if (e.key === "ArrowDown" && at.line === piece.length - 1)
            go({ line: start + piece.length, column: at.column })
          else if (
            e.key === "Backspace" &&
            area.selectionEnd === 0 &&
            before.length > 0
          ) {
            // Joins the line with the last one of the piece above.
            e.preventDefault()
            const previous = before[before.length - 1]
            const [first, ...rest] = all.slice(start)
            write([...before.slice(0, -1), previous + first, ...rest], {
              line: start - 1,
              column: previous.length
            })
          }
        }}
      >
        {lines}
      </CodeArea>
    )
  }

  const pair = (left: ComponentChildren, right: ComponentChildren) => (
    <div class="grid grid-cols-2">
      <div class="min-w-0 overflow-hidden">{left}</div>
      <div class="min-w-0 overflow-hidden">{right}</div>
    </div>
  )

  const renderPiece = (piece: Row[]) => {
    const blank = piece.map((_, i) => line(null, i))
    if (piece[0].kind === "del") {
      const lines = piece.map((row, i) => line(row, i))
      return sideBySide ? pair(lines, blank) : lines
    }
    if (!sideBySide) return newPiece(piece)
    return pair(
      piece.map((row, i) => line(row.kind === "add" ? null : row, i)),
      newPiece(piece)
    )
  }

  /* The file in pieces: folded lines, the head of each hunk and its rows */
  const parts: ComponentChildren[] = []
  const pushRows = (from: number, to: number, dimmed = false) => {
    let at = from
    while (at < to) {
      const deleted = rows[at].kind === "del"
      let end = at + 1
      while (end < to && (rows[end].kind === "del") === deleted) end++
      parts.push(
        <div
          key={`${deleted ? "del" : "new"}-${rows[at].line}`}
          class="transition-opacity duration-150"
          style={{ opacity: dimmed ? 0.35 : 1 }}
        >
          {renderPiece(rows.slice(at, end))}
        </div>
      )
      at = end
    }
  }
  const pushFold = (from: number, to: number) => {
    if (from >= to) return
    if (unfolded) return pushRows(from, to)
    parts.push(
      <button
        key={`fold-${from}`}
        type="button"
        onClick={() => setUnfolded(true)}
        class="block w-full py-0.5 pl-[52px] text-left text-[12px] hover:underline"
        style={{ color: t.muted, background: t.elevated }}
      >
        ⋯ {to - from} unchanged {to - from === 1 ? "line" : "lines"}
      </button>
    )
  }

  let done = 0
  hunks.forEach((hunk, i) => {
    const from = Math.max(done, hunk.from - CONTEXT)
    const to = Math.min(rows.length, hunk.to + CONTEXT)
    pushFold(done, from)
    const actions = hunkActions(i)
    if (actions.length > 0)
      parts.push(
        <div
          key={`hunk-${i}`}
          class="sticky left-0 flex h-7 items-center gap-1.5 pr-2 pl-[52px] font-sans text-[12px]"
          style={{ color: t.muted }}
        >
          <span class="flex-1 truncate">
            Hunk {i + 1} of {hunks.length}
          </span>
          {actions.map(([label, run]) => (
            <button
              key={label}
              type="button"
              disabled={leaving !== null}
              onClick={run}
              class="h-[22px] rounded-[6px] px-2 font-medium hover:bg-[var(--hover)]"
              style={{
                "--hover": t.border,
                backgroundColor: leaving === null ? undefined : t.elevated,
                boxShadow: `inset 0 0 0 1px ${t.border}`,
                color: t.fg
              }}
            >
              {label}
            </button>
          ))}
        </div>
      )
    pushRows(from, to, leaving === i)
    done = to
  })
  if (hunks.length > 0 || unfolded) pushFold(done, rows.length)

  return (
    <>
      <div
        class="flex h-[30px] shrink-0 items-center gap-2 border-b pr-1 pl-2.5"
        style={{ borderColor: t.border }}
      >
        <FileIcon
          src={iconFor(name, false, false, t.light)}
          size={14}
        />
        <span class="min-w-0 flex-1 truncate text-[13px] font-semibold">
          {name}
        </span>
        <button
          type="button"
          onClick={() => setSideBySide((s) => !s)}
          class="hidden shrink-0 text-[12px] hover:underline @[320px]:inline"
          style={{ color: t.muted }}
          title={`Show ${sideBySide ? "inline" : "side by side"} (Alt+V)`}
        >
          {sideBySide ? "Inline" : "Side by side"}
        </button>
        <HeaderButton
          t={t}
          icon="file-code"
          label="Show file"
          onClick={onShowFile}
        />
        {(multiple || maximized) && (
          <HeaderButton
            t={t}
            icon="monitor"
            label={maximized ? "Restore" : "Maximize"}
            active={maximized}
            onClick={onMaximize}
          />
        )}
        <HeaderButton
          t={t}
          icon="close"
          label="Close (Esc)"
          onClick={onClose}
        />
      </div>
      <div
        class="flex shrink-0 items-center gap-0.5 px-1.5 pt-1.5"
        role="tablist"
      >
        {MODES.map(([id, label]) => (
          <button
            key={id}
            type="button"
            role="tab"
            aria-selected={mode === id}
            onClick={() => {
              setUnfolded(false)
              onMode(id)
            }}
            class="h-6 rounded-[6px] px-2 text-[12px] font-medium"
            style={{
              background: mode === id ? t.elevated : "transparent",
              color: mode === id ? t.fg : t.muted
            }}
          >
            {label}
          </button>
        ))}
      </div>
      {parts.length > 0 ? (
        <div
          ref={box}
          class="min-h-0 flex-1 overflow-auto py-1 font-mono text-[12.5px] leading-5"
        >
          {parts}
        </div>
      ) : (
        <div
          class="flex flex-1 items-center justify-center p-4 text-center text-[13px]"
          style={{ color: t.muted }}
        >
          {es ? "Sin cambios en esta vista" : "No changes in this view"}
        </div>
      )}
    </>
  )
}
