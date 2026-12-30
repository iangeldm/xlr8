import type { ComponentChildren } from "preact"
import { useState } from "preact/hooks"
import {
  BrandLogo,
  type BrandName,
  FileIcon,
  type IconName,
  LucideIcon
} from "./icons"
import { HighlightedLine, SYNTAX_DARK, SYNTAX_LIGHT } from "./syntax"
import { type DemoTokens, withAlpha } from "./tokens"
import { type Change, contentOf, iconFor, languageOf } from "./workspace"

/*
 * The mosaic (v0.17.0): the group's windows tiled like a tiling window
 * manager. Each window has a rounded frame (RADIUS_LG), 6 px apart;
 * the one of the focused window is a lighter grey. Terminals
 * have a 30 px header (logo, title, detach, maximize, close); file and diff
 * windows use their viewer bar as the header.
 */

/** Columns of `n` windows (`⌈√n⌉`), the extra rows in the last columns. */
export function tile<T>(items: T[]): T[][] {
  const n = items.length
  if (n === 0) return []
  const cols = Math.ceil(Math.sqrt(n))
  const base = Math.floor(n / cols)
  const extra = n % cols
  const out: T[][] = []
  let i = 0
  for (let c = 0; c < cols; c++) {
    const rows = base + (c >= cols - extra ? 1 : 0)
    out.push(items.slice(i, i + rows))
    i += rows
  }
  return out
}

export function PaneFrame({
  t,
  focused,
  onFocus,
  children
}: {
  t: DemoTokens
  focused: boolean
  onFocus: () => void
  children: ComponentChildren
}) {
  return (
    <div
      onMouseDown={onFocus}
      class="@container flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-[10px] border"
      style={{
        borderColor: focused ? withAlpha(t.muted, 0.55) : t.border,
        background: t.background
      }}
    >
      {children}
    </div>
  )
}

export function HeaderButton({
  t,
  icon,
  label,
  onClick,
  active = false
}: {
  t: DemoTokens
  icon: IconName
  label: string
  onClick?: () => void
  active?: boolean
}) {
  const [hover, setHover] = useState(false)
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      onClick={(e) => {
        e.stopPropagation()
        onClick?.()
      }}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      class="flex h-[22px] w-[22px] shrink-0 items-center justify-center rounded-[6px] transition-colors duration-[90ms]"
      style={{
        color: hover ? t.accent : active ? t.fg : t.muted,
        background: hover || active ? t.elevated : "transparent"
      }}
    >
      <LucideIcon
        name={icon}
        size={13}
      />
    </button>
  )
}

/** Header of a terminal window: logo, title; detach, maximize, close. */
export function TerminalHeader({
  t,
  brand,
  title,
  focused,
  multiple,
  maximized,
  onMaximize,
  onClose,
  es
}: {
  t: DemoTokens
  brand: BrandName
  title: string
  focused: boolean
  multiple: boolean
  maximized: boolean
  onMaximize: () => void
  onClose: () => void
  es: boolean
}) {
  return (
    <div
      class="flex h-[30px] shrink-0 cursor-grab items-center gap-2 border-b pr-1 pl-2.5"
      style={{ borderColor: t.border }}
    >
      <BrandLogo
        brand={brand}
        size={14}
        light={t.light}
        opacity={focused ? 1 : 0.8}
      />
      <span
        class={`min-w-0 flex-1 truncate text-[13px] ${focused ? "font-semibold" : "font-medium"}`}
        style={{ color: focused ? t.fg : t.muted }}
      >
        {title}
      </span>
      <HeaderButton
        t={t}
        icon="pip"
        label="Open in a new window"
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
        label={es ? "Cerrar" : "Close"}
        onClick={onClose}
      />
    </div>
  )
}

/* ---------- File window: the multi-tab code editor (v0.20.0) ---------- */

export function EditorWindow({
  t,
  es,
  files,
  active,
  hasDiff,
  multiple,
  maximized,
  onSelect,
  onCloseTab,
  onShowDiff,
  onMaximize,
  onClose
}: {
  t: DemoTokens
  es: boolean
  files: string[]
  active: string
  hasDiff: boolean
  multiple: boolean
  maximized: boolean
  onSelect: (path: string) => void
  onCloseTab: (path: string) => void
  onShowDiff: () => void
  onMaximize: () => void
  onClose: () => void
}) {
  const [line, setLine] = useState(1)
  const palette = t.light ? SYNTAX_LIGHT : SYNTAX_DARK
  const lines = contentOf(active).split("\n")
  return (
    <>
      <div
        class="flex h-[30px] shrink-0 items-center gap-1 border-b pr-1"
        style={{ borderColor: t.border }}
      >
        <div class="flex min-w-0 flex-1 [scrollbar-width:none] items-center gap-0.5 overflow-x-auto pl-1">
          {files.map((path) => (
            <EditorTab
              key={path}
              t={t}
              path={path}
              active={path === active}
              onSelect={() => onSelect(path)}
              onClose={() => onCloseTab(path)}
            />
          ))}
        </div>
        <HeaderButton
          t={t}
          icon="search"
          label="Find (Ctrl+F)"
        />
        {hasDiff && (
          <HeaderButton
            t={t}
            icon="git-compare"
            label="Show diff"
            onClick={onShowDiff}
          />
        )}
        <HeaderButton
          t={t}
          icon="pencil"
          label="Open in Visual Studio Code"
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
      <div class="min-h-0 flex-1 overflow-auto py-1 font-mono text-[12.5px] leading-5">
        {lines.map((text, i) => (
          <div
            key={i}
            onClick={() => setLine(i + 1)}
            class="flex w-max min-w-full cursor-text whitespace-pre"
            style={{
              background: line === i + 1 ? t.elevated : "transparent"
            }}
          >
            <span
              class="w-10 shrink-0 pr-3 text-right tabular-nums select-none"
              style={{ color: line === i + 1 ? t.fg : t.ansi.brightBlack }}
            >
              {i + 1}
            </span>
            <span class="pr-4">
              <HighlightedLine
                path={active}
                text={text}
                palette={palette}
                fg={t.fg}
              />
            </span>
          </div>
        ))}
      </div>
      {/* Status footer */}
      <div
        class="flex h-6 shrink-0 items-center justify-end gap-3 px-3 font-mono text-[11px] whitespace-nowrap"
        style={{ color: t.muted }}
      >
        <span>Ln {line}, Col 1</span>
        <span class="hidden @[360px]:inline">Spaces: 4</span>
        <span class="hidden @[300px]:inline">LF</span>
        <span class="hidden @[420px]:inline">UTF-8</span>
        <span>{languageOf(active)}</span>
        <span class="sr-only">{es ? "Editor de código" : "Code editor"}</span>
      </div>
    </>
  )
}

function EditorTab({
  t,
  path,
  active,
  onSelect,
  onClose
}: {
  t: DemoTokens
  path: string
  active: boolean
  onSelect: () => void
  onClose: () => void
}) {
  const [hover, setHover] = useState(false)
  const name = path.slice(path.lastIndexOf("/") + 1)
  return (
    <div
      role="tab"
      aria-selected={active}
      tabIndex={0}
      onClick={onSelect}
      onKeyDown={(e) => {
        if (e.key === "Enter") onSelect()
      }}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      title={path}
      class="flex h-6 shrink-0 cursor-pointer items-center gap-1.5 rounded-[6px] pr-1 pl-2.5 text-[12.5px]"
      style={{
        color: active ? t.fg : t.muted,
        background: active || hover ? t.elevated : "transparent"
      }}
    >
      <FileIcon
        src={iconFor(name, false, false, t.light)}
        size={14}
      />
      <span class={active ? "font-medium" : ""}>{name}</span>
      <button
        type="button"
        aria-label={`Close ${name}`}
        onClick={(e) => {
          e.stopPropagation()
          onClose()
        }}
        class="flex h-4 w-4 items-center justify-center rounded-[4px]"
        style={{ color: t.muted, opacity: active || hover ? 1 : 0 }}
      >
        <LucideIcon
          name="close"
          size={11}
        />
      </button>
    </div>
  )
}

/* ---------- Diff window ---------- */

export function DiffWindow({
  t,
  change,
  multiple,
  maximized,
  onShowFile,
  onMaximize,
  onClose
}: {
  t: DemoTokens
  change: Change
  multiple: boolean
  maximized: boolean
  onShowFile: () => void
  onMaximize: () => void
  onClose: () => void
}) {
  const [sideBySide, setSideBySide] = useState(false)
  const [unfolded, setUnfolded] = useState(false)
  const palette = t.light ? SYNTAX_LIGHT : SYNTAX_DARK
  const slash = change.path.lastIndexOf("/")
  const name = change.path.slice(slash + 1)
  const mode = change.staged ? "Staged" : "Unstaged"
  const rows = change.rows.filter((r) => !(unfolded && r.kind === "fold"))
  const addBg = withAlpha(t.success, 0.14)
  const delBg = withAlpha(t.error, 0.14)

  const cell = (text: string, kind: string, n?: number) => (
    <div
      class="flex w-max min-w-full whitespace-pre"
      style={{
        background:
          kind === "add" ? addBg : kind === "del" ? delBg : "transparent"
      }}
    >
      <span
        class="w-9 shrink-0 pr-2 text-right tabular-nums select-none"
        style={{ color: t.ansi.brightBlack }}
      >
        {n ?? ""}
      </span>
      <span
        class="w-4 shrink-0 select-none"
        style={{
          color: kind === "add" ? t.success : kind === "del" ? t.error : t.muted
        }}
      >
        {kind === "add" ? "+" : kind === "del" ? "−" : " "}
      </span>
      <span class="pr-4">
        <HighlightedLine
          path={change.path}
          text={text}
          palette={palette}
          fg={t.fg}
        />
      </span>
    </div>
  )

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
        <span class="shrink-0 text-[13px] font-semibold">{name}</span>
        <span
          class="hidden min-w-0 truncate text-[12px] @[380px]:inline"
          style={{ color: t.muted }}
        >
          {change.path.slice(0, Math.max(0, slash))}
        </span>
        <span class="flex-1" />
        <span class="hidden items-center gap-2 text-[12px] @[460px]:flex">
          {["All", "Unstaged", "Staged"].map((m) => (
            <span
              key={m}
              style={{ color: m === mode ? t.fg : t.muted }}
            >
              {m}
            </span>
          ))}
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
        <HeaderButton
          t={t}
          icon="copy"
          label="Copy path"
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
      <div class="min-h-0 flex-1 overflow-auto py-1 font-mono text-[12.5px] leading-5">
        {rows.map((row, i) => {
          if (row.kind === "fold") {
            return (
              <button
                key={i}
                type="button"
                onClick={() => setUnfolded(true)}
                class="block w-full py-0.5 pl-[52px] text-left text-[12px] hover:underline"
                style={{ color: t.muted, background: t.elevated }}
              >
                {row.text}
              </button>
            )
          }
          if (!sideBySide)
            return <div key={i}>{cell(row.text, row.kind, row.n)}</div>
          return (
            <div
              key={i}
              class="grid grid-cols-2"
            >
              <div class="min-w-0 overflow-hidden">
                {row.kind === "add"
                  ? cell("", "empty")
                  : cell(row.text, row.kind === "del" ? "del" : "ctx", row.n)}
              </div>
              <div class="min-w-0 overflow-hidden">
                {row.kind === "del"
                  ? cell("", "empty")
                  : cell(row.text, row.kind === "add" ? "add" : "ctx", row.n)}
              </div>
            </div>
          )
        })}
      </div>
    </>
  )
}
