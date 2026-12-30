import type { ComponentChildren } from "preact"
import { useEffect, useMemo, useRef, useState } from "preact/hooks"
import { FileIcon, type IconName, LucideIcon } from "./icons"
import { BarButton, SearchField } from "./parts"
import { type DemoTokens, withAlpha } from "./tokens"
import {
  type Change,
  type Commit,
  type DiffMode,
  FILE_TREE,
  type FileState,
  type GitBadge,
  REPO,
  type Repo,
  type TreeNode,
  commitRepo,
  discardFile,
  fileOf,
  iconFor,
  stageFile,
  unstageFile
} from "./workspace"

/*
 * The tools panel: Files, Source Control, Project and the built-in browser as
 * tabs of one side panel, docked at the right by default. What moves or closes
 * it is in the right-click menu of its header.
 */

export type ToolsTab = "files" | "scm" | "project" | "browser"

const TAB_META: Record<ToolsTab, { title: string; icon: IconName }> = {
  files: { title: "Files", icon: "files" },
  scm: { title: "Source Control", icon: "git-branch" },
  project: { title: "Project", icon: "folder-cog" },
  browser: { title: "Browser", icon: "globe" }
}

export function badgeColor(t: DemoTokens, badge: GitBadge): string {
  if (badge === "M") return t.warning
  if (badge === "A") return t.success
  if (badge === "D") return t.error
  return t.muted
}

export interface ToolsPanelProps {
  t: DemoTokens
  es: boolean
  tab: ToolsTab
  setTab: (tab: ToolsTab) => void
  onHeaderMenu: (e: MouseEvent) => void
  branch: string
  repo: Repo
  setRepo: (fn: (prev: Repo) => Repo) => void
  changes: Change[]
  commits: Commit[]
  setCommits: (fn: (prev: Commit[]) => Commit[]) => void
  ahead: number
  setAhead: (fn: (n: number) => number) => void
  openDiff: (path: string, mode: DiffMode) => void
  openFile: (path: string) => void
  activePath: string | null
  /** The view of the active diff. */
  activeMode: DiffMode | null
  serversCount: number
  /** The Project tab, with how many alerts it has. */
  project: ComponentChildren
  alerts: number
  browser: ComponentChildren
}

export default function ToolsPanel(props: ToolsPanelProps) {
  const { t, es, tab, setTab } = props
  const [filter, setFilter] = useState("")

  return (
    <div class="flex h-full min-h-0 flex-col">
      <div
        class="box-content flex h-7 items-center gap-0.5 px-2 pt-2"
        onContextMenu={props.onHeaderMenu}
      >
        <div
          class="flex min-w-0 flex-1 items-center gap-0.5"
          role="tablist"
        >
          {(Object.keys(TAB_META) as ToolsTab[]).map((key) => (
            <ToolsTabButton
              key={key}
              t={t}
              title={TAB_META[key].title}
              icon={TAB_META[key].icon}
              selected={tab === key}
              dot={
                (key === "scm" && props.changes.length > 0) ||
                (key === "browser" && props.serversCount > 0)
              }
              alerts={key === "project" ? props.alerts : 0}
              onClick={() => setTab(key)}
            />
          ))}
        </div>
      </div>

      {(tab === "files" || tab === "scm") && (
        <div class="px-2 pt-2">
          <SearchField
            t={t}
            value={filter}
            onValue={setFilter}
            placeholder={
              tab === "scm"
                ? es
                  ? "Filtrar cambios…"
                  : "Filter changes…"
                : es
                  ? "Filtrar archivos…"
                  : "Filter files…"
            }
            label={es ? "Filtrar" : "Filter"}
          />
        </div>
      )}

      <div class="flex min-h-0 flex-1 flex-col">
        {tab === "scm" && (
          <SourceControl
            {...props}
            filter={filter}
          />
        )}
        {tab === "files" && (
          <FilesTree
            {...props}
            filter={filter}
          />
        )}
        {tab === "project" && props.project}
        {tab === "browser" && props.browser}
      </div>
    </div>
  )
}

function ToolsTabButton({
  t,
  title,
  icon,
  selected,
  dot,
  alerts,
  onClick
}: {
  t: DemoTokens
  title: string
  icon: IconName
  selected: boolean
  dot: boolean
  alerts: number
  onClick: () => void
}) {
  const [hover, setHover] = useState(false)
  return (
    <button
      type="button"
      role="tab"
      aria-selected={selected}
      title={title}
      aria-label={title}
      onClick={onClick}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      class="relative flex h-7 w-7 shrink-0 items-center justify-center rounded-[6px] transition-colors duration-[90ms]"
      style={{
        background: selected || hover ? t.elevated : "transparent",
        color: hover ? t.accent : selected ? t.fg : t.muted
      }}
    >
      <LucideIcon
        name={icon}
        size={16}
      />
      {dot && (
        <span
          class="absolute top-0.5 right-0.5 h-1.5 w-1.5 rounded-full"
          style={{ background: t.accent }}
        />
      )}
      {alerts > 0 && (
        <span
          class="absolute top-0 right-0 text-[10px] leading-3 font-semibold tabular-nums"
          style={{ color: t.error }}
        >
          {alerts}
        </span>
      )}
    </button>
  )
}

/* ---------- Source Control ---------- */

const AI_MESSAGE = "perf(atlas): cache row shaping by content hash"

function SourceControl({
  t,
  es,
  branch,
  changes,
  setRepo,
  commits,
  setCommits,
  ahead,
  setAhead,
  openDiff,
  openFile,
  activePath,
  activeMode,
  filter
}: ToolsPanelProps & { filter: string }) {
  const [message, setMessage] = useState("")
  const [required, setRequired] = useState(false)
  const [generating, setGenerating] = useState(false)
  const [open, setOpen] = useState({ staged: true, changes: true, graph: true })
  const timer = useRef<number | null>(null)

  useEffect(
    () => () => {
      if (timer.current) clearInterval(timer.current)
    },
    []
  )

  const q = filter.trim().toLowerCase()
  const visible = changes.filter((c) => c.path.toLowerCase().includes(q))
  const staged = visible.filter((c) => c.staged)
  const unstaged = visible.filter((c) => !c.staged)
  const nothing = changes.length === 0

  const generate = () => {
    if (generating) return
    setGenerating(true)
    setMessage("")
    let i = 0
    timer.current = window.setInterval(() => {
      i += 2
      setMessage(AI_MESSAGE.slice(0, i))
      if (i >= AI_MESSAGE.length) {
        if (timer.current) clearInterval(timer.current)
        setGenerating(false)
      }
    }, 28)
  }

  const commit = () => {
    if (nothing) {
      // Sync Changes: the commits go to the remote.
      if (ahead === 0) return
      setAhead(() => 0)
      setCommits((prev) =>
        prev.map((c, i) => ({
          ...c,
          refs: [
            ...(c.refs ?? []).filter((r) => r !== `origin/${branch}`),
            ...(i === 0 ? [`origin/${branch}`] : [])
          ]
        }))
      )
      return
    }
    if (!message.trim()) {
      setRequired(true)
      return
    }
    setRepo(commitRepo)
    setCommits((prev) => [
      {
        hash: Math.random().toString(16).slice(2, 9),
        subject: message.trim().split("\n")[0],
        author: "Angel DM",
        age: es ? "ahora" : "now",
        refs: [branch],
        lane: 0
      },
      ...prev.map((c) => ({ ...c, refs: c.refs?.filter((r) => r !== branch) }))
    ])
    setAhead((n) => n + 1)
    setMessage("")
    setRequired(false)
  }

  const change = (list: Change[], fn: (file: FileState) => FileState) =>
    setRepo((prev) => ({
      ...prev,
      ...Object.fromEntries(
        list.map(({ path }) => [path, fn(fileOf(prev, path))])
      )
    }))
  const isActive = (c: Change) =>
    activePath === c.path &&
    (activeMode === "all" || activeMode === (c.staged ? "staged" : "unstaged"))

  const mainLabel = nothing
    ? ahead > 0
      ? `${es ? "Sincronizar cambios" : "Sync Changes"} 0↓ ${ahead}↑`
      : es
        ? "Sincronizar cambios"
        : "Sync Changes"
    : "Commit"

  return (
    <div class="flex min-h-0 flex-1 flex-col">
      {/* Repository header: folder, branch chip; ↓N ↑M, …, Refresh */}
      <div class="box-content flex h-7 items-center gap-1.5 px-2 pt-2">
        <span
          class="pl-1"
          style={{ color: t.muted }}
        >
          <LucideIcon
            name="folder"
            size={14}
          />
        </span>
        <span class="max-w-[40%] truncate text-[13px] font-semibold">
          {REPO}
        </span>
        <span
          class="inline-flex h-5 min-w-0 items-center gap-1 rounded-full px-1.5 text-[12px]"
          style={{ background: t.elevated, color: t.fg }}
          title={`On branch ${branch}`}
        >
          <LucideIcon
            name="git-branch"
            size={13}
          />
          <span class="truncate">{branch}</span>
        </span>
        <span class="flex-1" />
        <span
          class="font-mono text-[12px] tabular-nums"
          style={{ color: t.muted }}
          title={`Sync: 0 behind, ${ahead} ahead of origin/${branch}`}
        >
          ↓0 ↑{ahead}
        </span>
        <BarButton
          t={t}
          icon="ellipsis"
          iconSize={14}
          size={24}
          label="More actions"
        />
        <BarButton
          t={t}
          icon="rotate-cw"
          iconSize={14}
          size={24}
          label="Refresh"
        />
      </div>

      {/* Message box with the ✦ button, then the split Commit button */}
      <div class="px-2 pt-2">
        <div
          class="relative rounded-[6px]"
          style={{
            background: t.elevated,
            outline: required ? `1px solid ${t.error}` : "none"
          }}
        >
          <textarea
            rows={3}
            value={message}
            onInput={(e) => {
              setMessage((e.currentTarget as HTMLTextAreaElement).value)
              setRequired(false)
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" && e.ctrlKey) {
                e.preventDefault()
                commit()
              }
            }}
            placeholder={`Message (Ctrl+Enter to commit on “${branch}”)`}
            aria-label={es ? "Mensaje del commit" : "Commit message"}
            class="block w-full resize-none bg-transparent py-1.5 pr-9 pl-2 text-[13px] leading-5 outline-none"
            style={{ color: t.fg }}
          />
          <span class="absolute top-0.5 right-0.5">
            <BarButton
              t={t}
              icon="sparkles"
              iconSize={14}
              label={es ? "Generar mensaje con IA" : "Generate Commit Message"}
              active={generating}
              onClick={generate}
            />
          </span>
        </div>
        {required && (
          <div
            class="pt-1 text-[12px]"
            style={{ color: t.error }}
          >
            Message required
          </div>
        )}
        <div
          class="mt-2 flex h-7 overflow-hidden rounded-[6px] text-[13px] font-medium"
          style={{ background: t.accent, color: t.onAccent }}
        >
          <button
            type="button"
            onClick={commit}
            class="flex min-w-0 flex-1 items-center justify-center gap-1.5 transition-opacity hover:opacity-90"
            title={!nothing && !message.trim() ? "Message required" : undefined}
          >
            <LucideIcon
              name={nothing ? "rotate-cw" : "check"}
              size={14}
            />
            <span class="truncate">{mainLabel}</span>
          </button>
          <span
            class="my-1.5 w-px"
            style={{ background: withAlpha(t.onAccent, 0.3) }}
          />
          <button
            type="button"
            class="flex w-7 items-center justify-center transition-opacity hover:opacity-90"
            title="More commit actions"
            aria-label="More commit actions"
          >
            <LucideIcon
              name="chevron-down"
              size={14}
            />
          </button>
        </div>
      </div>

      <div class="mt-2 min-h-0 flex-1 overflow-y-auto px-1 pb-1">
        {nothing ? (
          <div
            class="flex flex-col items-center gap-1 px-4 py-8 text-center"
            style={{ color: t.muted }}
          >
            <span style={{ color: t.success }}>
              <LucideIcon
                name="check"
                size={32}
              />
            </span>
            <span
              class="text-[14px] font-medium"
              style={{ color: t.fg }}
            >
              Working tree clean
            </span>
            <span class="text-[12px]">
              Nothing changed since the last commit
            </span>
          </div>
        ) : (
          <>
            {staged.length > 0 && (
              <Section
                t={t}
                title="Staged Changes"
                count={staged.length}
                open={open.staged}
                onToggle={() => setOpen((o) => ({ ...o, staged: !o.staged }))}
                actions={[
                  ["minus", "Unstage All", () => change(staged, unstageFile)]
                ]}
              >
                {staged.map((c) => (
                  <ChangeRow
                    key={c.path}
                    t={t}
                    change={c}
                    active={isActive(c)}
                    onOpen={() => openDiff(c.path, "staged")}
                    actions={[
                      [
                        "minus",
                        "Unstage Changes",
                        () => change([c], unstageFile)
                      ]
                    ]}
                  />
                ))}
              </Section>
            )}
            {unstaged.length > 0 && (
              <Section
                t={t}
                title="Changes"
                count={unstaged.length}
                open={open.changes}
                onToggle={() => setOpen((o) => ({ ...o, changes: !o.changes }))}
                actions={[
                  [
                    "rotate-ccw",
                    "Discard All",
                    () => change(unstaged, discardFile)
                  ],
                  ["plus", "Stage All", () => change(unstaged, stageFile)]
                ]}
              >
                {unstaged.map((c) => (
                  <ChangeRow
                    key={c.path}
                    t={t}
                    change={c}
                    active={isActive(c)}
                    onOpen={() => openDiff(c.path, "unstaged")}
                    actions={[
                      ["file", "Open File", () => openFile(c.path)],
                      [
                        "rotate-ccw",
                        "Discard Changes",
                        () => change([c], discardFile)
                      ],
                      ["plus", "Stage Changes", () => change([c], stageFile)]
                    ]}
                  />
                ))}
              </Section>
            )}
          </>
        )}
      </div>

      {/* Graph, at the bottom */}
      <div class="shrink-0 px-1 pt-2 pb-1">
        <SectionHead
          t={t}
          title="Graph"
          open={open.graph}
          onToggle={() => setOpen((o) => ({ ...o, graph: !o.graph }))}
        />
        {open.graph && (
          <div class="max-h-[150px] overflow-y-auto">
            {commits.map((c, i) => (
              <GraphRow
                key={c.hash}
                t={t}
                commit={c}
                first={i === 0}
                last={i === commits.length - 1}
                branch={branch}
              />
            ))}
          </div>
        )}
      </div>
    </div>
  )
}

type RowAction = [IconName, string, () => void]

function SectionHead({
  t,
  title,
  count,
  open,
  onToggle,
  actions
}: {
  t: DemoTokens
  title: string
  count?: number
  open: boolean
  onToggle: () => void
  actions?: RowAction[]
}) {
  const [hover, setHover] = useState(false)
  return (
    <div
      role="button"
      tabIndex={0}
      onClick={onToggle}
      onKeyDown={(e) => {
        if (e.key === "Enter") onToggle()
      }}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      class="flex h-7 cursor-pointer items-center gap-1 rounded-[6px] px-1.5"
      style={{ background: hover ? t.elevated : "transparent" }}
    >
      <span style={{ color: t.muted }}>
        <LucideIcon
          name={open ? "chevron-down" : "chevron-right"}
          size={14}
        />
      </span>
      <span class="min-w-0 flex-1 truncate text-[13px] font-semibold">
        {title}
      </span>
      {hover &&
        actions?.map(([icon, label, fn]) => (
          <MiniButton
            key={label}
            t={t}
            icon={icon}
            label={label}
            onClick={fn}
          />
        ))}
      {count !== undefined && (
        <span
          class="ml-1 rounded-full px-1.5 text-[12px] leading-4 tabular-nums"
          style={{ background: t.elevated, color: t.fg }}
        >
          {count}
        </span>
      )}
    </div>
  )
}

function Section(props: {
  t: DemoTokens
  title: string
  count: number
  open: boolean
  onToggle: () => void
  actions: RowAction[]
  children: ComponentChildren
}) {
  return (
    <div class="mb-1">
      <SectionHead {...props} />
      {props.open && props.children}
    </div>
  )
}

function MiniButton({
  t,
  icon,
  label,
  onClick
}: {
  t: DemoTokens
  icon: IconName
  label: string
  onClick: () => void
}) {
  const [hover, setHover] = useState(false)
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      onClick={(e) => {
        e.stopPropagation()
        onClick()
      }}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      class="flex h-6 w-6 shrink-0 items-center justify-center rounded-[4px]"
      style={{
        color: hover ? t.accent : t.muted,
        background: hover ? t.border : "transparent"
      }}
    >
      <LucideIcon
        name={icon}
        size={14}
      />
    </button>
  )
}

function ChangeRow({
  t,
  change,
  active,
  onOpen,
  actions
}: {
  t: DemoTokens
  change: Change
  active: boolean
  onOpen: () => void
  actions: RowAction[]
}) {
  const [hover, setHover] = useState(false)
  const slash = change.path.lastIndexOf("/")
  const name = change.path.slice(slash + 1)
  const dir = slash > 0 ? change.path.slice(0, slash) : ""
  const color = badgeColor(t, change.badge)
  return (
    <div
      role="button"
      tabIndex={0}
      onClick={onOpen}
      onKeyDown={(e) => {
        if (e.key === "Enter") onOpen()
      }}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      title={change.path}
      class="flex h-7 cursor-pointer items-center gap-1.5 rounded-[6px] pr-1.5 pl-6"
      style={{
        background: active || hover ? t.elevated : "transparent"
      }}
    >
      <FileIcon
        src={iconFor(name, false, false, t.light)}
        size={16}
      />
      <span
        class="shrink-0 text-[13px]"
        style={{ color: change.badge === "D" ? t.error : t.fg }}
      >
        {name}
      </span>
      <span
        class="min-w-0 flex-1 truncate text-[12px]"
        style={{ color: t.muted }}
      >
        {dir}
      </span>
      {hover ? (
        actions.map(([icon, label, fn]) => (
          <MiniButton
            key={label}
            t={t}
            icon={icon}
            label={label}
            onClick={fn}
          />
        ))
      ) : (
        <span class="shrink-0 font-mono text-[12px] tabular-nums">
          {change.added > 0 && (
            <span style={{ color: t.success }}>+{change.added}</span>
          )}{" "}
          {change.removed > 0 && (
            <span style={{ color: t.error }}>−{change.removed}</span>
          )}
        </span>
      )}
      <span
        class="w-4 shrink-0 text-center text-[13px] font-semibold"
        style={{ color }}
      >
        {change.badge}
      </span>
    </div>
  )
}

function GraphRow({
  t,
  commit,
  first,
  last,
  branch
}: {
  t: DemoTokens
  commit: Commit
  first: boolean
  last: boolean
  branch: string
}) {
  const [hover, setHover] = useState(false)
  const laneColor = commit.lane === 0 ? t.accent : t.ansi.magenta
  const head = commit.refs?.includes(branch)
  return (
    <div
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      title={`${commit.hash} · ${commit.subject} · ${commit.author}, ${commit.age}`}
      class="flex h-7 items-center gap-2 rounded-[6px] pr-1.5 pl-1"
      style={{ background: hover ? t.elevated : "transparent" }}
    >
      {/* Lanes: the branch and main, joined where they meet */}
      <svg
        width="28"
        height="28"
        viewBox="0 0 28 28"
        class="shrink-0"
        aria-hidden="true"
      >
        <line
          x1="9"
          y1={first ? 14 : 0}
          x2="9"
          y2={last && commit.lane === 0 ? 14 : 28}
          stroke={t.accent}
          stroke-width="2"
        />
        {commit.lane === 1 && (
          <line
            x1="19"
            y1={first ? 14 : 0}
            x2="19"
            y2={last ? 14 : 28}
            stroke={t.ansi.magenta}
            stroke-width="2"
          />
        )}
        <circle
          cx={commit.lane === 0 ? 9 : 19}
          cy="14"
          r="4"
          fill={head ? laneColor : t.background}
          stroke={laneColor}
          stroke-width="2"
        />
      </svg>
      <span class="min-w-0 flex-1 truncate text-[13px]">{commit.subject}</span>
      {commit.refs?.slice(0, 2).map((ref) => (
        <span
          key={ref}
          class="hidden shrink-0 rounded-[4px] px-1 text-[11px] leading-4 @[320px]:inline"
          style={{
            background: withAlpha(
              ref === branch
                ? t.accent
                : ref.startsWith("origin")
                  ? t.ansi.magenta
                  : t.success,
              0.16
            ),
            color:
              ref === branch
                ? t.accent
                : ref.startsWith("origin")
                  ? t.ansi.magenta
                  : t.success
          }}
        >
          {ref}
        </span>
      ))}
      <span
        class="shrink-0 text-[12px] tabular-nums"
        style={{ color: t.muted }}
      >
        {commit.age}
      </span>
    </div>
  )
}

/* ---------- Files ---------- */

const SEVERITY: GitBadge[] = ["D", "M", "A", "U"]

function worstBadge(
  node: TreeNode,
  changed: Map<string, GitBadge>
): GitBadge | null {
  if (!node.dir) return changed.get(node.path) ?? null
  let worst: GitBadge | null = null
  for (const child of node.children ?? []) {
    const b = worstBadge(child, changed)
    if (b && (!worst || SEVERITY.indexOf(b) < SEVERITY.indexOf(worst)))
      worst = b
  }
  return worst
}

function FilesTree({
  t,
  es,
  repo,
  changes,
  openFile,
  activePath,
  filter
}: ToolsPanelProps & { filter: string }) {
  const [expanded, setExpanded] = useState<Set<string>>(
    () => new Set(["src", "src/renderer", "src/ui"])
  )
  const changed = useMemo(
    () => new Map(changes.map((c) => [c.path, c.badge])),
    [changes]
  )
  const q = filter.trim().toLowerCase()

  const rows: Array<{ node: TreeNode; depth: number }> = []
  const walk = (nodes: TreeNode[], depth: number) => {
    const sorted = [...nodes].sort((a, b) =>
      a.dir === b.dir ? a.name.localeCompare(b.name) : a.dir ? -1 : 1
    )
    for (const node of sorted) {
      // A new file that was discarded is not there any more.
      if (repo[node.path]?.work === null) continue
      const matches = !q || node.path.toLowerCase().includes(q)
      if (node.dir) {
        const open = q ? true : expanded.has(node.path)
        const before = rows.length
        rows.push({ node, depth })
        if (open) walk(node.children ?? [], depth + 1)
        if (q && rows.length === before + 1 && !matches) rows.pop()
      } else if (matches) {
        rows.push({ node, depth })
      }
    }
  }
  walk(FILE_TREE, 0)

  return (
    <div class="flex min-h-0 flex-1 flex-col">
      {/* Root folder and the CRUD buttons */}
      <div class="box-content flex h-7 items-center gap-0.5 px-2 pt-2">
        <span
          class="pl-1"
          style={{ color: t.muted }}
        >
          <LucideIcon
            name="folder"
            size={14}
          />
        </span>
        <span class="min-w-0 flex-1 truncate pl-1 text-[13px] font-semibold">
          {REPO}
        </span>
        {(
          [
            ["git-branch", "Go to repo root"],
            ["rotate-cw", "Refresh"],
            ["minus", "Collapse All"],
            ["folder", "New Folder"],
            ["file", "New File"]
          ] as Array<[IconName, string]>
        ).map(([icon, label]) => (
          <BarButton
            key={label}
            t={t}
            icon={icon}
            iconSize={14}
            size={24}
            label={label}
            onClick={
              label === "Collapse All"
                ? () => setExpanded(new Set())
                : undefined
            }
          />
        ))}
      </div>
      <div
        class="mt-1 min-h-0 flex-1 overflow-y-auto px-1 pb-2"
        role="tree"
        aria-label={es ? "Archivos" : "Files"}
      >
        {rows.map(({ node, depth }) => {
          const badge = worstBadge(node, changed)
          const open = expanded.has(node.path) || Boolean(q)
          return (
            <TreeRow
              key={node.path}
              t={t}
              node={node}
              depth={depth}
              open={open}
              badge={badge}
              active={activePath === node.path}
              onClick={() => {
                if (node.dir) {
                  setExpanded((prev) => {
                    const next = new Set(prev)
                    if (next.has(node.path)) next.delete(node.path)
                    else next.add(node.path)
                    return next
                  })
                } else openFile(node.path)
              }}
            />
          )
        })}
      </div>
    </div>
  )
}

function TreeRow({
  t,
  node,
  depth,
  open,
  badge,
  active,
  onClick
}: {
  t: DemoTokens
  node: TreeNode
  depth: number
  open: boolean
  badge: GitBadge | null
  active: boolean
  onClick: () => void
}) {
  const [hover, setHover] = useState(false)
  const color = badge ? badgeColor(t, badge) : null
  return (
    <div
      role="treeitem"
      aria-expanded={node.dir ? open : undefined}
      tabIndex={0}
      onClick={onClick}
      onKeyDown={(e) => {
        if (e.key === "Enter") onClick()
      }}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      class="flex h-7 cursor-pointer items-center gap-1 rounded-[6px] pr-2"
      style={{
        paddingLeft: `${4 + depth * 12}px`,
        background: active || hover ? t.elevated : "transparent"
      }}
    >
      <span
        class="flex w-3.5 shrink-0 justify-center"
        style={{ color: t.muted }}
      >
        {node.dir && (
          <LucideIcon
            name={open ? "chevron-down" : "chevron-right"}
            size={14}
          />
        )}
      </span>
      <FileIcon
        src={iconFor(node.name, Boolean(node.dir), open, t.light)}
        size={16}
      />
      <span
        class="min-w-0 flex-1 truncate pl-0.5 text-[13px]"
        style={{ color: color ?? t.fg }}
      >
        {node.name}
      </span>
      {badge &&
        (node.dir ? (
          <span
            class="h-1.5 w-1.5 shrink-0 rounded-full"
            style={{ background: color ?? t.muted }}
          />
        ) : (
          <span
            class="text-[13px] font-semibold"
            style={{ color: color ?? t.muted }}
          >
            {badge}
          </span>
        ))}
    </div>
  )
}
