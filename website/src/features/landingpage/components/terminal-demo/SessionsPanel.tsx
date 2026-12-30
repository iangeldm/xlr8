import { useState } from "preact/hooks"
import { CloseX } from "./chrome"
import { BrandLogo, type BrandName, FileIcon, LucideIcon } from "./icons"
import { BarButton, SearchField } from "./parts"
import { type DemoTokens, withAlpha } from "./tokens"
import { iconFor } from "./workspace"

/*
 * The Sessions panel: the terminals under their group's header (chevron, name
 * and count), each in a 52 px row with the logo of what runs, its activity
 * dot, the title and the branch. The files and diffs of a session hang from
 * it with a guide. What moves or closes the panel is in the right-click menu
 * of its header.
 */

/** A file or a diff open from a session. */
export interface SessionWindow {
  kind: "file" | "diff"
  path: string
  active: boolean
}

export interface SessionItem {
  id: string
  title: string
  brand: BrandName
  branch: string
  dirty: boolean
  dot: string | null
  active: boolean
  windows: SessionWindow[]
}

export interface SessionGroup {
  id: string
  name: string
  shown: boolean
  items: SessionItem[]
  /** The windows left when its terminals are closed. */
  windows: SessionWindow[]
}

interface WindowActions {
  onShowWindow: (groupId: string, window: SessionWindow) => void
  onCloseWindow: (groupId: string, window: SessionWindow) => void
}

export default function SessionsPanel({
  t,
  es,
  groups,
  onHeaderMenu,
  onNewTerminal,
  onNewGroup,
  onShowGroup,
  onSelect,
  onCloseSession,
  onShowWindow,
  onCloseWindow
}: {
  t: DemoTokens
  es: boolean
  groups: SessionGroup[]
  onHeaderMenu: (e: MouseEvent) => void
  onNewTerminal: (groupId?: string) => void
  onNewGroup: () => void
  onShowGroup: (groupId: string) => void
  onSelect: (id: string) => void
  onCloseSession: (id: string) => void
} & WindowActions) {
  const [filter, setFilter] = useState("")
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({})
  const q = filter.trim().toLowerCase()

  const windowList = (groupId: string, windows: SessionWindow[]) => (
    <div
      class="mb-1 ml-[21px] border-l pl-2"
      style={{ borderColor: t.border }}
    >
      {windows.map((w) => (
        <WindowRow
          key={`${w.kind}-${w.path}`}
          t={t}
          es={es}
          window={w}
          onShow={() => onShowWindow(groupId, w)}
          onClose={() => onCloseWindow(groupId, w)}
        />
      ))}
    </div>
  )

  return (
    <div class="flex h-full min-h-0 flex-col">
      <div
        class="box-content flex h-7 items-center gap-0.5 px-2 pt-2"
        onContextMenu={onHeaderMenu}
      >
        <span class="min-w-0 flex-1 truncate pl-1 text-[13px] font-semibold">
          Sessions
        </span>
        <BarButton
          t={t}
          icon="layers-plus"
          iconSize={16}
          label="New group (Ctrl+Shift+G)"
          onClick={onNewGroup}
        />
        <BarButton
          t={t}
          icon="plus"
          iconSize={16}
          label="New terminal in this group"
          onClick={() => onNewTerminal()}
        />
      </div>

      <div class="px-2 pt-2">
        <SearchField
          t={t}
          value={filter}
          onValue={setFilter}
          placeholder={es ? "Filtrar sesiones…" : "Filter sessions…"}
          label={es ? "Filtrar sesiones" : "Filter sessions"}
        />
      </div>

      <div class="min-h-0 flex-1 overflow-y-auto px-1 pt-2 pb-2">
        {groups.map((group) => {
          const items = group.items.filter(
            (s) => !q || `${s.title} ${s.branch}`.toLowerCase().includes(q)
          )
          if (q && items.length === 0) return null
          const isCollapsed = collapsed[group.id] && !q
          return (
            <div
              key={group.id}
              class="mb-1"
            >
              <GroupHead
                t={t}
                name={group.name}
                count={group.items.length}
                shown={group.shown}
                collapsed={Boolean(isCollapsed)}
                onShow={() => onShowGroup(group.id)}
                onToggle={() =>
                  setCollapsed((c) => ({ ...c, [group.id]: !c[group.id] }))
                }
                onAdd={() => onNewTerminal(group.id)}
              />
              {!isCollapsed &&
                items.map((item) => (
                  <div key={item.id}>
                    <SessionRow
                      t={t}
                      item={item}
                      folded={collapsed[item.id] ?? false}
                      onFold={() =>
                        setCollapsed((c) => ({ ...c, [item.id]: !c[item.id] }))
                      }
                      onSelect={() => onSelect(item.id)}
                      onClose={() => onCloseSession(item.id)}
                      es={es}
                    />
                    {item.windows.length > 0 &&
                      !collapsed[item.id] &&
                      windowList(group.id, item.windows)}
                  </div>
                ))}
              {!isCollapsed &&
                group.windows.length > 0 &&
                windowList(group.id, group.windows)}
            </div>
          )
        })}
      </div>
    </div>
  )
}

function GroupHead({
  t,
  name,
  count,
  shown,
  collapsed,
  onShow,
  onToggle,
  onAdd
}: {
  t: DemoTokens
  name: string
  count: number
  shown: boolean
  collapsed: boolean
  onShow: () => void
  onToggle: () => void
  onAdd: () => void
}) {
  const [hover, setHover] = useState(false)
  return (
    <div
      role="button"
      tabIndex={0}
      onClick={onShow}
      onKeyDown={(e) => {
        if (e.key === "Enter" && e.target === e.currentTarget) onShow()
      }}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      class="mb-0.5 flex h-[26px] cursor-pointer items-center gap-1.5 rounded-[6px] pr-1 pl-1"
      style={{
        background: hover ? t.elevated : "transparent",
        color: shown ? t.fg : t.muted
      }}
    >
      <button
        type="button"
        aria-label={collapsed ? "Expand" : "Collapse"}
        onClick={(e) => {
          e.stopPropagation()
          onToggle()
        }}
        style={{ color: t.muted }}
      >
        <LucideIcon
          name={collapsed ? "chevron-right" : "chevron-down"}
          size={14}
        />
      </button>
      <span class="truncate text-[13px] font-semibold">{name}</span>
      <span
        class="text-[12px] leading-4 tabular-nums"
        style={{ color: t.muted }}
      >
        {count}
      </span>
      <span class="flex-1" />
      {hover && (
        <BarButton
          t={t}
          icon="plus"
          iconSize={14}
          size={22}
          label={`New terminal in ${name}`}
          onClick={onAdd}
        />
      )}
    </div>
  )
}

function SessionRow({
  t,
  item,
  folded,
  onFold,
  onSelect,
  onClose,
  es
}: {
  t: DemoTokens
  item: SessionItem
  folded: boolean
  onFold: () => void
  onSelect: () => void
  onClose: () => void
  es: boolean
}) {
  const [hover, setHover] = useState(false)
  const filled = item.active || hover
  return (
    <div
      role="button"
      tabIndex={0}
      onClick={onSelect}
      onKeyDown={(e) => {
        if (e.target !== e.currentTarget) return
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault()
          onSelect()
        }
      }}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      class="mb-0.5 flex h-[52px] cursor-pointer items-center gap-2 rounded-[6px] px-2 transition-colors duration-[90ms]"
      style={{ background: filled ? t.elevated : "transparent" }}
    >
      <span class="relative flex h-7 w-7 shrink-0 items-center justify-center">
        <BrandLogo
          brand={item.brand}
          size={20}
          light={t.light}
          opacity={filled ? 1 : 0.85}
        />
        {item.dot && (
          <span
            class="absolute right-0 bottom-0 flex h-2.5 w-2.5 items-center justify-center rounded-full"
            style={{ background: filled ? t.elevated : t.background }}
          >
            <span
              class="h-1.5 w-1.5 rounded-full"
              style={{ background: item.dot }}
            />
          </span>
        )}
      </span>
      <span class="min-w-0 flex-1">
        <span
          class={`block truncate text-[13px] leading-5 ${item.active ? "font-semibold" : "font-medium"}`}
          style={{ color: item.active ? t.fg : withAlpha(t.fg, 0.86) }}
        >
          {item.title}
        </span>
        <span
          class="flex items-center gap-0.5 text-[12px] leading-4"
          style={{ color: item.dirty ? t.warning : t.muted }}
        >
          <LucideIcon
            name="git-branch"
            size={13}
          />
          <span class="truncate">
            {item.branch}
            {item.dirty ? "*" : ""}
          </span>
        </span>
      </span>
      {item.windows.length > 0 && (
        <button
          type="button"
          aria-expanded={!folded}
          aria-label={es ? "Ventanas de la sesión" : "Windows of the session"}
          onClick={(e) => {
            e.stopPropagation()
            onFold()
          }}
          class="flex h-6 shrink-0 items-center gap-0.5 rounded-[4px] px-1 text-[12px] tabular-nums"
          style={{ color: t.muted }}
        >
          <LucideIcon
            name={folded ? "chevron-right" : "chevron-down"}
            size={12}
          />
          {item.windows.length}
        </button>
      )}
      {filled && (
        <CloseX
          t={t}
          size={24}
          label={es ? `Cerrar ${item.title}` : `Close ${item.title}`}
          onClick={onClose}
        />
      )}
    </div>
  )
}

function WindowRow({
  t,
  es,
  window: { kind, path, active },
  onShow,
  onClose
}: {
  t: DemoTokens
  es: boolean
  window: SessionWindow
  onShow: () => void
  onClose: () => void
}) {
  const [hover, setHover] = useState(false)
  const name = path.slice(path.lastIndexOf("/") + 1)
  return (
    <div
      role="button"
      tabIndex={0}
      title={path}
      onClick={onShow}
      onKeyDown={(e) => {
        if (e.key === "Enter" && e.target === e.currentTarget) onShow()
      }}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      class="flex h-7 cursor-pointer items-center gap-1.5 rounded-[6px] pr-1 pl-1.5 text-[13px]"
      style={{
        background: active || hover ? t.elevated : "transparent",
        color: active ? t.fg : t.muted
      }}
    >
      {kind === "diff" ? (
        <LucideIcon
          name="git-compare"
          size={14}
        />
      ) : (
        <FileIcon
          src={iconFor(name, false, false, t.light)}
          size={14}
        />
      )}
      <span class="min-w-0 flex-1 truncate">{name}</span>
      {(active || hover) && (
        <CloseX
          t={t}
          size={20}
          label={es ? `Cerrar ${name}` : `Close ${name}`}
          onClick={onClose}
        />
      )}
    </div>
  )
}
