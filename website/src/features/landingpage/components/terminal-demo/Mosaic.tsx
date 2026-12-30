import type { ComponentChildren } from "preact"
import { useState } from "preact/hooks"
import CodeArea, { type Caret } from "./CodeArea"
import {
  BrandLogo,
  type BrandName,
  FileIcon,
  type IconName,
  LucideIcon
} from "./icons"
import { HighlightedLine, SYNTAX_DARK, SYNTAX_LIGHT } from "./syntax"
import { type DemoTokens, withAlpha } from "./tokens"
import { iconFor, languageOf } from "./workspace"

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
  text,
  onEdit,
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
  /** The active file. */
  text: string
  onEdit: (text: string) => void
  hasDiff: boolean
  multiple: boolean
  maximized: boolean
  onSelect: (path: string) => void
  onCloseTab: (path: string) => void
  onShowDiff: () => void
  onMaximize: () => void
  onClose: () => void
}) {
  const [caret, setCaret] = useState<Caret>({ line: 0, column: 0 })
  const palette = t.light ? SYNTAX_LIGHT : SYNTAX_DARK
  const lines = text.split("\n")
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
        <CodeArea
          key={active}
          t={t}
          label={es ? `Editar ${active}` : `Edit ${active}`}
          text={text}
          start={0}
          gutter={40}
          onEdit={(next, at) => {
            setCaret(at)
            onEdit(next)
          }}
          onCaret={setCaret}
        >
          {lines.map((content, i) => (
            <div
              key={i}
              class="flex h-5 w-max min-w-full whitespace-pre"
              style={{
                background: caret.line === i ? t.elevated : "transparent"
              }}
            >
              <span
                class="w-10 shrink-0 pr-3 text-right tabular-nums select-none"
                style={{ color: caret.line === i ? t.fg : t.ansi.brightBlack }}
              >
                {i + 1}
              </span>
              <span class="pr-4">
                <HighlightedLine
                  path={active}
                  text={content}
                  palette={palette}
                  fg={t.fg}
                />
              </span>
            </div>
          ))}
        </CodeArea>
      </div>
      {/* Status footer */}
      <div
        class="flex h-6 shrink-0 items-center justify-end gap-3 px-3 font-mono text-[11px] whitespace-nowrap"
        style={{ color: t.muted }}
      >
        <span>
          Ln {caret.line + 1}, Col {caret.column + 1}
        </span>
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
        if (e.key === "Enter" && e.target === e.currentTarget) onSelect()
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
