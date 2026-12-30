import { useEffect, useRef, useState } from "preact/hooks"
import { FileIcon, type IconName, LucideIcon } from "./icons"
import { type DemoTokens, withAlpha } from "./tokens"
import { iconFor } from "./workspace"

/*
 * The quick search modal (`src/ui/palette.rs`) in two of its modes: files of
 * the project, and actions.
 */

export type PaletteMode = "files" | "actions"

export interface PaletteAction {
  label: string
  category?: string
  icon: IconName
  shortcut?: string
  run: () => void
}

interface Item extends Omit<PaletteAction, "icon"> {
  key: string
  icon?: IconName
  /** A file, with its own icon. */
  file?: string
}

const MAX_ROWS = 50

/** How well `query` matches: lower is better, `null` when it does not. */
function score(text: string, query: string): number | null {
  const at = text.indexOf(query)
  if (at >= 0) return at
  let from = 0
  let gaps = 0
  for (const letter of query) {
    const next = text.indexOf(letter, from)
    if (next < 0) return null
    gaps += next - from
    from = next + 1
  }
  return 100 + gaps
}

export default function Palette({
  t,
  es,
  mode: opened,
  files,
  actions,
  onOpenFile,
  onClose
}: {
  t: DemoTokens
  es: boolean
  mode: PaletteMode
  files: string[]
  actions: PaletteAction[]
  onOpenFile: (path: string) => void
  onClose: () => void
}) {
  const [mode, setMode] = useState(opened)
  const [query, setQuery] = useState("")
  const [selected, setSelected] = useState(0)
  const field = useRef<HTMLInputElement>(null)
  const list = useRef<HTMLDivElement>(null)

  useEffect(() => {
    setMode(opened)
    field.current?.focus({ preventScroll: true })
  }, [opened])

  const all: Item[] =
    mode === "files"
      ? files.map((path) => ({
          key: path,
          label: path.slice(path.lastIndexOf("/") + 1),
          category: path.slice(0, Math.max(0, path.lastIndexOf("/"))),
          file: path,
          run: () => onOpenFile(path)
        }))
      : actions.map((action) => ({ ...action, key: action.label }))
  const q = query.trim().toLowerCase()
  const items = all
    .map((item) => ({
      item,
      rank:
        score(item.label.toLowerCase(), q) ??
        score(`${item.category ?? ""}/${item.label}`.toLowerCase(), q)
    }))
    .filter((x) => x.rank !== null)
    .sort((a, b) => (q ? (a.rank ?? 0) - (b.rank ?? 0) : 0))
    .slice(0, MAX_ROWS)
    .map((x) => x.item)
  const at = Math.min(selected, items.length - 1)

  useEffect(() => {
    const row = list.current?.children[at] as HTMLElement | undefined
    const box = list.current
    if (!row || !box) return
    // Not `scrollIntoView`, which would also move the page.
    const top = row.offsetTop - box.offsetTop
    if (top < box.scrollTop) box.scrollTop = top
    else if (top + row.offsetHeight > box.scrollTop + box.clientHeight)
      box.scrollTop = top + row.offsetHeight - box.clientHeight
  }, [at, mode])

  const change = (next: PaletteMode) => {
    setMode(next)
    setQuery("")
    setSelected(0)
  }

  const pick = (item: Item | undefined) => {
    if (!item) return
    onClose()
    item.run()
  }

  const onKeyDown = (e: KeyboardEvent) => {
    const step = items.length || 1
    if (e.key === "Escape" || e.key === "Tab") onClose()
    else if (e.key === "ArrowDown") setSelected((at + 1) % step)
    else if (e.key === "ArrowUp") setSelected((at - 1 + step) % step)
    else if (e.key === "Enter") pick(items[at])
    else if (e.key === "Backspace" && !query && mode !== opened) change(opened)
    else return
    e.preventDefault()
    e.stopPropagation()
  }

  const placeholder =
    mode === "files"
      ? "Search files by name..."
      : "Type a command, tab, profile, or theme..."

  return (
    <div
      class="absolute inset-0 z-30 flex justify-center bg-black/50 px-3 pt-14"
      onClick={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={es ? "Búsqueda rápida" : "Quick search"}
        onClick={(e) => e.stopPropagation()}
        class="flex h-fit max-h-[min(420px,calc(100%-16px))] w-full max-w-[560px] flex-col overflow-hidden rounded-[10px]"
        style={{ background: t.elevated }}
      >
        <label
          class="flex h-11 shrink-0 items-center gap-2.5 px-3.5"
          style={{ color: t.muted }}
        >
          <LucideIcon
            name="search"
            size={16}
          />
          <input
            ref={field}
            type="text"
            role="combobox"
            aria-expanded="true"
            aria-controls="demo-palette-list"
            aria-activedescendant={at >= 0 ? `demo-palette-${at}` : undefined}
            aria-label={placeholder}
            placeholder={placeholder}
            spellcheck={false}
            autocomplete="off"
            value={query}
            onInput={(e) => {
              const { value } = e.currentTarget
              if (mode === "files" && value === ">") {
                e.currentTarget.value = ""
                change("actions")
                return
              }
              setQuery(value)
              setSelected(0)
            }}
            onKeyDown={onKeyDown}
            class="w-full min-w-0 bg-transparent text-[14px] outline-none"
            style={{ color: t.fg }}
          />
          <span class="shrink-0 text-[12px]">
            {mode === "files" ? "Files" : "Actions"}
          </span>
        </label>
        <div
          ref={list}
          id="demo-palette-list"
          role="listbox"
          aria-label={mode === "files" ? "Files" : "Actions"}
          class="min-h-0 overflow-y-auto px-1 pb-1"
        >
          {items.map((item, i) => (
            <div
              key={item.key}
              id={`demo-palette-${i}`}
              role="option"
              aria-selected={i === at}
              onMouseMove={() => setSelected(i)}
              onClick={() => pick(item)}
              class="flex h-8 cursor-pointer items-center gap-2 rounded-[6px] px-2.5 text-[13px]"
              style={{
                background: i === at ? withAlpha(t.fg, 0.07) : "transparent"
              }}
            >
              {item.file ? (
                <FileIcon
                  src={iconFor(item.label, false, false, t.light)}
                  size={16}
                />
              ) : (
                item.icon && (
                  <span
                    class="shrink-0"
                    style={{ color: t.muted }}
                  >
                    <LucideIcon
                      name={item.icon}
                      size={16}
                    />
                  </span>
                )
              )}
              <span class="shrink-0">{item.label}</span>
              <span
                class="min-w-0 flex-1 truncate text-[12px]"
                style={{ color: t.muted }}
              >
                {item.category}
              </span>
              {item.shortcut && (
                <span
                  class="shrink-0 text-[12px]"
                  style={{ color: t.muted }}
                >
                  {item.shortcut}
                </span>
              )}
            </div>
          ))}
        </div>
        {items.length === 0 && (
          <p
            class="px-3.5 pt-1 pb-4 text-[13px]"
            style={{ color: t.muted }}
          >
            No matches
          </p>
        )}
      </div>
    </div>
  )
}
