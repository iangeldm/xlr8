import type { ComponentChildren } from "preact"
import { useEffect, useMemo, useRef, useState } from "preact/hooks"
import type { Locale } from "@/libs/i18n"
import {
  type MenuRow,
  type Notice,
  NoticeView,
  PopupMenu
} from "./terminal-demo/AppMenu"
import ClaudeCodeSession from "./terminal-demo/ClaudeCodeSession"
import CodexSession from "./terminal-demo/CodexSession"
import DiffWindow from "./terminal-demo/DiffWindow"
import {
  EditorWindow,
  PaneFrame,
  TerminalHeader,
  tile
} from "./terminal-demo/Mosaic"
import type { PaletteAction, PaletteMode } from "./terminal-demo/Palette"
import type { Section } from "./terminal-demo/ProjectPanel"
import SessionsPanel, {
  type SessionGroup,
  type SessionWindow
} from "./terminal-demo/SessionsPanel"
import ShellSession, {
  type BrowserHit,
  type RunRequest
} from "./terminal-demo/ShellSession"
import ToolsPanel, { type ToolsTab } from "./terminal-demo/ToolsPanel"
import {
  BrowserPanel,
  SettingsView,
  StatsView,
  TabItem,
  TrafficLights
} from "./terminal-demo/chrome"
import {
  type CommandBlock,
  type GitState,
  type ShellAction,
  benchLines,
  newId
} from "./terminal-demo/commands"
import { BrandLogo, type BrandName, LucideIcon } from "./terminal-demo/icons"
import { useLazy } from "./terminal-demo/lazy"
import { BarButton } from "./terminal-demo/parts"
import {
  DARK_TOKENS,
  type DemoTokens,
  LIGHT_TOKENS
} from "./terminal-demo/tokens"
import {
  BRANCH,
  type Commit,
  type DiffMode,
  type FileState,
  INITIAL_COMMITS,
  type Repo,
  changesOf,
  envOf,
  fileOf,
  filesOf,
  initialRepo,
  missingEnv
} from "./terminal-demo/workspace"

/*
 * The hero demo: xlr8 v1.16.1 drawn with the app's own measures
 * (`src/ui/design.rs`), tokens (`xlr8-dark.json`, `xlr8-light.json`) and
 * layout: the top bar (`xlr8`, which opens the menu of the app, and what is
 * in use), the Sessions panel with its groups, the mosaic of the shown
 * group's windows (terminals, the code editor, the diff), the status line
 * under it and the tools panel (Files, Source Control, Project, Browser). The
 * quick search opens with its shortcuts or from the menu. Under 768 px
 * the panels are hidden: the menu opens each one in the place of the mosaic.
 */

type SessionKind = "shell" | "claude" | "codex"
type MainView = "mosaic" | "stats" | "settings"
/** `t:<tab id>`, `file` or `diff`. */
type PaneKey = string
type PanelId = "sessions" | "tools"

interface DemoTab {
  id: string
  group: string
  kind: SessionKind
  cwd: string
  branch: string
  dirty: boolean
  ahead: number
  added: number
  deleted: number
  bootServer?: boolean
  blocks?: CommandBlock[]
}

interface Group {
  id: string
  name: string
  /** Its windows besides the terminals: the code editor and the diff. */
  file: { files: string[]; active: string } | null
  diff: { path: string; mode: DiffMode } | null
  /** The terminal each one was opened from. */
  owner: Partial<Record<"file" | "diff", string>>
  focused: PaneKey
}

/** The folder of the project that the panels show. */
const PROJECT = "~/dev/xlr8"

/** What changed in the folder of the terminals on `main`. */
const OTHER_FOLDER_CHANGES: GitState["changes"] = [
  { path: "app/page.tsx", badge: "M", staged: false }
]

const PWSH_BLOCKS: CommandBlock[] = [
  {
    id: "blk-1",
    command: "xlr8 --bench",
    cwd: "~/dev/xlr8-app",
    branch: "main",
    time: "18:04",
    startedAt: 0,
    durationMs: 128_000,
    exitCode: 0,
    lines: benchLines()
  },
  {
    id: "blk-2",
    command: "git status -sb",
    cwd: "~/dev/xlr8-app",
    branch: "main",
    time: "18:05",
    startedAt: 0,
    durationMs: 11,
    exitCode: 0,
    lines: [
      [
        { text: "## " },
        { text: "main", tone: "green" },
        { text: "..." },
        { text: "origin/main", tone: "red" }
      ],
      [{ text: " M", tone: "red" }, { text: " app/page.tsx" }]
    ]
  }
]

const INITIAL_TABS: DemoTab[] = [
  {
    id: "tab-claude",
    group: "g-a",
    kind: "claude",
    cwd: "~/dev/xlr8",
    branch: BRANCH,
    dirty: true,
    ahead: 2,
    added: 12,
    deleted: 3
  },
  {
    id: "tab-pnpm",
    group: "g-b",
    kind: "shell",
    cwd: "~/dev/xlr8-app",
    branch: "main",
    dirty: false,
    ahead: 0,
    added: 0,
    deleted: 0,
    bootServer: true,
    blocks: []
  },
  {
    id: "tab-pwsh",
    group: "g-b",
    kind: "shell",
    cwd: "~/dev/xlr8-app",
    branch: "main",
    dirty: true,
    ahead: 0,
    added: 4,
    deleted: 1,
    blocks: PWSH_BLOCKS
  },
  {
    id: "tab-codex",
    group: "g-c",
    kind: "codex",
    cwd: "~/dev/xlr8",
    branch: "perf/atlas",
    dirty: true,
    ahead: 1,
    added: 8,
    deleted: 3
  }
]

const INITIAL_GROUPS: Group[] = [
  {
    id: "g-a",
    name: "Group A",
    file: null,
    diff: null,
    owner: {},
    focused: "t:tab-claude"
  },
  {
    id: "g-b",
    name: "Group B",
    file: null,
    diff: null,
    owner: {},
    focused: "t:tab-pnpm"
  },
  {
    id: "g-c",
    name: "Group C",
    file: null,
    diff: null,
    owner: {},
    focused: "t:tab-codex"
  }
]

const GROUP_LETTERS = "ABCDEFGH"

/* Both side panels start at the same width, so the mosaic sits centered. */
const PANEL_WIDTH = 280
const PANEL_MIN = 200
const PANEL_MAX = 440

/** Under this width the panels take the place of the mosaic. */
const isNarrow = () => window.matchMedia("(max-width: 767px)").matches

const gcd = (a: number, b: number): number => (b === 0 ? a : gcd(b, a % b))

export default function TerminalDemo({ locale = "en" }: { locale?: Locale }) {
  const es = locale === "es"

  /* Window */
  const [closed, setClosed] = useState(false)
  const [minimized, setMinimized] = useState(false)
  const [maximized, setMaximized] = useState(false)
  const [lightTheme, setLightTheme] = useState(false)
  const t: DemoTokens = lightTheme ? LIGHT_TOKENS : DARK_TOKENS

  /* Side panels */
  const [sessionsOpen, setSessionsOpen] = useState(true)
  const [sessionsRight, setSessionsRight] = useState(false)
  const [sessionsWidth, setSessionsWidth] = useState(PANEL_WIDTH)
  const [toolsOpen, setToolsOpen] = useState(true)
  const [toolsRight, setToolsRight] = useState(true)
  const [toolsWidth, setToolsWidth] = useState(PANEL_WIDTH)
  const [toolsTab, setToolsTab] = useState<ToolsTab>("scm")
  /** The panel shown in place of the mosaic on a narrow screen. */
  const [cover, setCover] = useState<PanelId | null>(null)
  const [resizing, setResizing] = useState<PanelId | null>(null)
  const drag = useRef({ x: 0, w: 0, right: false })
  const [mainView, setMainView] = useState<MainView>("mosaic")

  /* Menus and notices */
  const rootRef = useRef<HTMLDivElement>(null)
  const menuButton = useRef<HTMLButtonElement>(null)
  const [appMenu, setAppMenu] = useState(false)
  const [panelMenu, setPanelMenu] = useState<{
    panel: PanelId
    x: number
    y: number
  } | null>(null)
  const [notice, setNotice] = useState<Notice | null>(null)
  const [palette, setPalette] = useState<{
    mode: PaletteMode
    /** A new one each time it opens, so it starts empty. */
    id: string
  } | null>(null)
  const beforePalette = useRef<HTMLElement | null>(null)
  const Palette = useLazy(() => import("./terminal-demo/Palette"), !!palette)

  /* Sessions, groups and the mosaic */
  const [tabs, setTabs] = useState<DemoTab[]>(INITIAL_TABS)
  const [groups, setGroups] = useState<Group[]>(INITIAL_GROUPS)
  const [shownGroup, setShownGroup] = useState("g-a")
  const [paneMax, setPaneMax] = useState<PaneKey | null>(null)
  const [agentBusy, setAgentBusy] = useState<Record<string, boolean>>({})
  const [servers, setServers] = useState<Record<string, boolean>>({
    "tab-pnpm": true
  })
  const [counter, setCounter] = useState(0)
  /** What the Project tab runs, and in which terminal. */
  const [run, setRun] = useState<(RunRequest & { tab: string }) | null>(null)

  /* Repository */
  const [repo, setRepo] = useState<Repo>(initialRepo)
  const changes = useMemo(() => changesOf(repo), [repo])
  const [commits, setCommits] = useState<Commit[]>(INITIAL_COMMITS)
  const [ahead, setAhead] = useState(2)

  /* Project */
  const env = useMemo(() => envOf(repo), [repo])
  const [folded, setFolded] = useState<Partial<Record<Section, boolean>>>({})
  const ProjectPanel = useLazy(
    () => import("./terminal-demo/ProjectPanel"),
    toolsTab === "project"
  )

  /* Browser */
  const [browserPath, setBrowserPath] = useState("/")
  const [browserHit, setBrowserHit] = useState<BrowserHit | null>(null)
  const [browserMobile, setBrowserMobile] = useState(false)
  const [navStack, setNavStack] = useState<{ back: string[]; fwd: string[] }>({
    back: [],
    fwd: []
  })
  const [heat, setHeat] = useState<string | null>(null)

  const group = groups.find((g) => g.id === shownGroup) ?? groups[0] ?? null
  const groupTabs = tabs.filter((x) => x.group === group?.id)
  const focusedTab =
    tabs.find((x) => group && `t:${x.id}` === group.focused) ??
    groupTabs[0] ??
    null
  const serverTabId = Object.keys(servers).find((id) => servers[id]) ?? null

  const setFile = (path: string, file: FileState) =>
    setRepo((prev) => ({ ...prev, [path]: file }))

  /** The state of git in the folder of a terminal. */
  const gitOf = (tab: DemoTab) =>
    tab.branch === BRANCH
      ? {
          dirty: changes.length > 0,
          ahead,
          added: changes.reduce((sum, c) => sum + c.added, 0),
          deleted: changes.reduce((sum, c) => sum + c.removed, 0)
        }
      : tab

  /** The same for `git status`. Only the folder of the demo has real files. */
  const shellGit = (tab: DemoTab): GitState => ({
    branch: tab.branch,
    ahead: gitOf(tab).ahead,
    changes:
      tab.branch === BRANCH ? changes : tab.dirty ? OTHER_FOLDER_CHANGES : []
  })

  const tabLabel = (tab: DemoTab): { title: string; brand: BrandName } => {
    if (tab.kind === "claude") return { title: "Claude Code", brand: "claude" }
    if (tab.kind === "codex") return { title: "Codex CLI", brand: "codex" }
    if (servers[tab.id]) return { title: "pnpm dev", brand: "pnpm" }
    return { title: "PowerShell", brand: "powershell" }
  }

  const activity = (tab: DemoTab): string | null => {
    if (tab.id === focusedTab?.id) return null
    return agentBusy[tab.id] || servers[tab.id] ? t.accent : null
  }

  /* Drag-resize of the side panels */
  useEffect(() => {
    if (!resizing) return
    const move = (e: PointerEvent) => {
      const dx = e.clientX - drag.current.x
      const w = drag.current.w + (drag.current.right ? -dx : dx)
      if (resizing === "sessions")
        setSessionsWidth(Math.max(PANEL_MIN, Math.min(PANEL_MAX, w)))
      else setToolsWidth(Math.max(PANEL_MIN, Math.min(PANEL_MAX, w)))
    }
    const up = () => setResizing(null)
    window.addEventListener("pointermove", move)
    window.addEventListener("pointerup", up)
    return () => {
      window.removeEventListener("pointermove", move)
      window.removeEventListener("pointerup", up)
    }
  }, [resizing])

  const updateGroup = (id: string, fn: (g: Group) => Group) =>
    setGroups((prev) => prev.map((g) => (g.id === id ? fn(g) : g)))

  /** Back to the mosaic; on a narrow screen, with one window filling it. */
  const showPane = (key: PaneKey | null = null) => {
    setPaneMax(isNarrow() ? key : null)
    setMainView("mosaic")
    setCover(null)
  }

  const focusPane = (key: PaneKey) => {
    if (group && group.focused !== key)
      updateGroup(group.id, (g) => ({ ...g, focused: key }))
  }

  const showSession = (tabId: string) => {
    const tab = tabs.find((x) => x.id === tabId)
    if (!tab) return
    setShownGroup(tab.group)
    updateGroup(tab.group, (g) => ({ ...g, focused: `t:${tab.id}` }))
    showPane(`t:${tab.id}`)
  }

  const closeSession = (tabId: string) => {
    const tab = tabs.find((x) => x.id === tabId)
    if (!tab) return
    const rest = tabs.filter((x) => x.id !== tabId)
    setTabs(rest)
    setServers((s) => ({ ...s, [tabId]: false }))
    if (paneMax === `t:${tabId}`) setPaneMax(null)
    updateGroup(tab.group, (g) => {
      if (g.focused !== `t:${tabId}`) return g
      const next = rest.find((x) => x.group === g.id)
      return {
        ...g,
        focused: next ? `t:${next.id}` : g.file ? "file" : g.diff ? "diff" : ""
      }
    })
  }

  const newTerminal = (groupId?: string) => {
    const target = groupId ?? group?.id ?? "g-a"
    const id = `tab-new-${counter}`
    setCounter((c) => c + 1)
    setTabs((prev) => [
      ...prev,
      {
        id,
        group: target,
        kind: "shell",
        cwd: PROJECT,
        branch: BRANCH,
        dirty: true,
        ahead: 2,
        added: 12,
        deleted: 3,
        blocks: []
      }
    ])
    setShownGroup(target)
    updateGroup(target, (g) => ({ ...g, focused: `t:${id}` }))
    showPane(`t:${id}`)
    return id
  }

  /** Runs in the focused terminal if it can, or in another of the project. */
  const runInTerminal = (command: string) => {
    if (command === "pnpm dev" && serverTabId) return showSession(serverTabId)
    const free = (tab: DemoTab | null) =>
      tab?.kind === "shell" && tab.cwd === PROJECT && !servers[tab.id]
    const target = free(focusedTab) ? focusedTab : tabs.find(free)
    if (target) showSession(target.id)
    setRun({ id: newId("run"), tab: target?.id ?? newTerminal(), command })
  }

  const newGroup = () => {
    if (groups.length >= GROUP_LETTERS.length) return
    const id = `g-${Date.now()}`
    const name = `Group ${GROUP_LETTERS[groups.length]}`
    setGroups((prev) => [
      ...prev,
      { id, name, file: null, diff: null, owner: {}, focused: "" }
    ])
    newTerminal(id)
  }

  const openFile = (path: string) => {
    if (!group) return
    updateGroup(group.id, (g) => ({
      ...g,
      file: {
        files: g.file?.files.includes(path)
          ? g.file.files
          : [...(g.file?.files ?? []), path],
        active: path
      },
      owner: { ...g.owner, file: g.owner.file ?? focusedTab?.id },
      focused: "file"
    }))
    showPane("file")
  }

  const openDiff = (path: string, view?: DiffMode) => {
    if (!group) return
    const own = changes.filter((c) => c.path === path)
    const mode = view ?? (own.some((c) => !c.staged) ? "unstaged" : "staged")
    updateGroup(group.id, (g) => ({
      ...g,
      diff: { path, mode },
      owner: { ...g.owner, diff: focusedTab?.id },
      focused: "diff"
    }))
    showPane("diff")
  }

  const closePane = (key: "file" | "diff", groupId = group?.id) => {
    if (!groupId) return
    if (paneMax === key) setPaneMax(null)
    const first = tabs.find((x) => x.group === groupId)
    updateGroup(groupId, (g) => ({
      ...g,
      [key]: null,
      owner: { ...g.owner, [key]: undefined },
      focused: g.focused !== key ? g.focused : first ? `t:${first.id}` : ""
    }))
  }

  const closeFile = (path: string, groupId = group?.id) => {
    const g = groups.find((x) => x.id === groupId)
    const files = g?.file?.files.filter((f) => f !== path) ?? []
    if (!g?.file || files.length === 0) return closePane("file", groupId)
    const active =
      g.file.active === path ? files[files.length - 1] : g.file.active
    updateGroup(g.id, (prev) => ({ ...prev, file: { files, active } }))
  }

  const navigate = (path: string, push = true) => {
    if (push && path !== browserPath) {
      setNavStack((s) => ({ back: [...s.back, browserPath], fwd: [] }))
    }
    setBrowserPath(path)
    setBrowserHit({ id: Date.now(), path })
  }

  const openPanel = (id: PanelId) => {
    if (id === "sessions") setSessionsOpen(true)
    else setToolsOpen(true)
    if (isNarrow()) setCover(id)
  }

  const openTools = (tab: ToolsTab) => {
    openPanel("tools")
    setToolsTab(tab)
  }

  const isPanelOpen = (id: PanelId) =>
    isNarrow() ? cover === id : id === "sessions" ? sessionsOpen : toolsOpen

  const closePanel = (id: PanelId) => {
    if (isNarrow()) setCover(null)
    else if (id === "sessions") setSessionsOpen(false)
    else setToolsOpen(false)
  }

  const toggleView = (view: MainView) => {
    setMainView((v) => (v === view ? "mosaic" : view))
    setCover(null)
  }

  /** The demo takes the focus when what had it inside goes away. */
  const keepFocus = () => {
    const root = rootRef.current
    if (!root?.contains(document.activeElement)) return
    window.setTimeout(() => {
      if (document.activeElement === document.body)
        root.focus({ preventScroll: true })
    }, 0)
  }

  const openPalette = (mode: PaletteMode) => {
    if (!palette) beforePalette.current = document.activeElement as HTMLElement
    setPalette({ mode, id: newId("palette") })
  }

  const closePalette = () => {
    setPalette(null)
    const before = beforePalette.current
    const back = before?.isConnected ? before : rootRef.current
    back?.focus({ preventScroll: true })
  }

  /** Its shortcuts work with the focus in the demo: the page keeps its own. */
  const onShortcut = (e: KeyboardEvent) => {
    if (!(e.ctrlKey || e.metaKey) || e.altKey || e.key.toLowerCase() !== "p")
      return
    e.preventDefault()
    setAppMenu(false)
    openPalette(e.shiftKey ? "actions" : "files")
  }

  const appOnly = (name: string, doc: string) => () =>
    setNotice({ kind: "app-only", name, doc })

  /* The rows and the order of `src/app/app_menu.rs`. */
  const appRows = (): MenuRow[] => {
    const panelRow = (
      label: string,
      icon: MenuRow["icon"],
      shortcut: string,
      id: PanelId,
      group = false
    ): MenuRow => ({
      label,
      icon,
      shortcut,
      group,
      checked: isPanelOpen(id),
      run: () => (isPanelOpen(id) ? closePanel(id) : openPanel(id))
    })
    const tabRow = (
      label: string,
      icon: MenuRow["icon"],
      tab: ToolsTab,
      shortcut?: string
    ): MenuRow => {
      const checked = isPanelOpen("tools") && toolsTab === tab
      return {
        label,
        icon,
        shortcut,
        checked,
        run: () => (checked ? closePanel("tools") : openTools(tab))
      }
    }
    return [
      {
        label: "About xlr8",
        icon: "info",
        run: () => setNotice({ kind: "about" })
      },
      {
        label: "Settings",
        icon: "settings",
        shortcut: "Ctrl+,",
        checked: mainView === "settings",
        group: true,
        run: () => toggleView("settings")
      },
      {
        label: "Extensions",
        icon: "blocks",
        run: appOnly("Extensions", "extensions")
      },
      {
        label: "Command Palette",
        icon: "search",
        shortcut: "Ctrl+Shift+P",
        run: () => openPalette("actions")
      },
      {
        label: "New Terminal",
        icon: "square-terminal",
        shortcut: "Ctrl+Shift+T",
        group: true,
        run: () => newTerminal()
      },
      {
        label: "New Group",
        icon: "layers-plus",
        shortcut: "Ctrl+Shift+G",
        run: newGroup
      },
      panelRow("Sessions", "panel-left", "Ctrl+B", "sessions", true),
      panelRow("Tools Panel", "panel-right", "Ctrl+Alt+B", "tools"),
      tabRow("Files", "files", "files", "Ctrl+Shift+E"),
      tabRow("Source Control", "git-branch", "scm", "Ctrl+Shift+X"),
      tabRow("Project", "folder-cog", "project", "Ctrl+Shift+J"),
      tabRow("Browser", "globe", "browser"),
      {
        label: "Stats",
        icon: "chart-column",
        checked: mainView === "stats",
        group: true,
        run: () => toggleView("stats")
      },
      {
        label: "Remote",
        icon: "smartphone",
        run: appOnly("Remote", "remote")
      },
      {
        label: "Check for Updates",
        icon: "download",
        group: true,
        run: () => setNotice({ kind: "up-to-date" })
      },
      {
        label: "Documentation",
        icon: "external-link",
        run: () => window.location.assign(es ? "/es/docs" : "/docs")
      },
      {
        label: "Exit xlr8",
        icon: "power",
        group: true,
        run: () => setClosed(true)
      }
    ]
  }

  /** The actions of the palette, with the names the app gives them. */
  const paletteActions = (): PaletteAction[] => {
    const names: Record<string, string> = {
      Sessions: "Toggle Sessions",
      "Tools Panel": "Toggle Tools Panel",
      Project: "Project: Open Panel"
    }
    const outside = [
      "About xlr8",
      "Command Palette",
      "Check for Updates",
      "Documentation",
      "Exit xlr8"
    ]
    return [
      {
        label: "Quick Open",
        icon: "file",
        shortcut: "Ctrl+P",
        run: () => openPalette("files")
      },
      ...appRows()
        .filter((row) => !outside.includes(row.label))
        .map(({ label, icon, shortcut, run }) => ({
          label: names[label] ?? label,
          icon,
          shortcut,
          run
        })),
      {
        label: "API: Open Panel",
        icon: "send",
        run: appOnly("API", "api-client")
      },
      {
        label: "SQL: Open Panel",
        icon: "database",
        run: appOnly("SQL", "sql-client")
      },
      {
        label: "New Tab: SSH: demo-server",
        category: "Profile",
        icon: "server",
        run: appOnly("SSH", "ssh")
      },
      ...["xlr8 Dark", "xlr8 Light"].map((theme, i) => ({
        label: theme,
        category: "Theme",
        icon: "settings" as const,
        run: () => setLightTheme(i === 1)
      })),
      ...tabs.map((tab, i) => ({
        label: tabLabel(tab).title,
        category: `Tab ${i + 1}`,
        icon: "square-terminal" as const,
        run: () => showSession(tab.id)
      }))
    ]
  }

  const panelRows = (id: PanelId): MenuRow[] => {
    const right = id === "sessions" ? sessionsRight : toolsRight
    return [
      {
        label: right ? "Move to the left" : "Move to the right",
        icon: right ? "panel-left" : "panel-right",
        run: () =>
          (id === "sessions" ? setSessionsRight : setToolsRight)(!right)
      },
      {
        label: "Close panel",
        icon: "close",
        group: true,
        run: () => closePanel(id)
      }
    ]
  }

  const openPanelMenu = (panel: PanelId) => (e: MouseEvent) => {
    const root = rootRef.current?.getBoundingClientRect()
    if (!root) return
    e.preventDefault()
    setPanelMenu({
      panel,
      x: Math.min(e.clientX - root.left, root.width - 256),
      y: e.clientY - root.top
    })
  }

  const showWindow = (groupId: string, w: SessionWindow) => {
    setShownGroup(groupId)
    updateGroup(groupId, (g) => ({
      ...g,
      file:
        g.file && w.kind === "file" ? { ...g.file, active: w.path } : g.file,
      focused: w.kind
    }))
    showPane(w.kind)
  }

  const onShellAction = (action: ShellAction) => {
    switch (action.kind) {
      case "stats":
        setMainView("stats")
        break
      case "settings":
        setMainView("settings")
        break
      case "browser":
        openTools("browser")
        break
      case "diff":
        openTools("scm")
        if (changes[0]) openDiff(changes[0].path)
        break
      case "file":
        openTools("files")
        openFile(action.path)
        break
      case "session": {
        const target = tabs.find((x) => x.kind === action.mode)
        if (target) showSession(target.id)
        break
      }
      default:
        break
    }
  }

  const startResize = (which: PanelId, right: boolean, e: PointerEvent) => {
    e.preventDefault()
    drag.current = {
      x: e.clientX,
      w: which === "sessions" ? sessionsWidth : toolsWidth,
      right
    }
    setResizing(which)
  }

  /* Closed window: the session was saved on exit */
  if (closed) {
    return (
      <div
        class="flex h-[360px] flex-col items-center justify-center rounded-[10px] border p-6 text-center"
        style={{ background: t.background, borderColor: t.border, color: t.fg }}
      >
        <BrandLogo
          brand="xlr8"
          size={64}
        />
        <div class="mt-4 text-[16px] font-semibold">
          {es ? "Sesión guardada" : "Session saved"}
        </div>
        <p
          class="mt-1 text-[13px]"
          style={{ color: t.muted }}
        >
          {es
            ? `${groups.length} grupos y ${tabs.length} terminales, con su scrollback, quedan en disco.`
            : `${groups.length} groups and ${tabs.length} terminals, with their scrollback, are on disk.`}
        </p>
        <button
          type="button"
          onClick={() => {
            setClosed(false)
            setMinimized(false)
          }}
          class="mt-5 h-8 rounded-[6px] px-4 text-[13px] font-medium transition-opacity hover:opacity-90"
          style={{ background: t.accent, color: t.onAccent }}
        >
          {es ? "Reabrir xlr8" : "Reopen xlr8"}
        </button>
      </div>
    )
  }

  /* ---------- The shown group's windows, tiled ---------- */
  const inMosaic = mainView === "mosaic"
  const paneKeys: PaneKey[] = group
    ? [
        ...groupTabs.map((x) => `t:${x.id}`),
        ...(group.file ? ["file"] : []),
        ...(group.diff ? ["diff"] : [])
      ]
    : []
  const visibleKeys =
    paneMax && paneKeys.includes(paneMax) ? [paneMax] : paneKeys
  const multiple = paneKeys.length > 1
  const focusedKey = group?.focused ?? ""
  const columns = tile(visibleKeys)
  const rowUnits = columns.reduce(
    (acc, col) => (acc * col.length) / gcd(acc, col.length),
    1
  )
  const placement = new Map<PaneKey, string[]>()
  columns.forEach((col, ci) =>
    col.forEach((key, ri) => {
      const span = rowUnits / col.length
      placement.set(key, [`${ci + 1}`, `${ri * span + 1} / span ${span}`])
    })
  )

  const focusedGit = focusedTab && gitOf(focusedTab)
  const topTitle =
    focusedKey === "file" && group?.file
      ? group.file.active.slice(group.file.active.lastIndexOf("/") + 1)
      : focusedKey === "diff" && group?.diff
        ? group.diff.path.slice(group.diff.path.lastIndexOf("/") + 1)
        : focusedTab
          ? tabLabel(focusedTab).title
          : "xlr8"

  const toggleMax = (key: PaneKey) =>
    setPaneMax((m) => (m === key ? null : key))

  const sessionGroups: SessionGroup[] = groups.map((g) => {
    const own = tabs.filter((x) => x.group === g.id)
    const isShown = g.id === group?.id
    const windows: SessionWindow[] = [
      ...(g.file?.files ?? []).map((path) => ({
        kind: "file" as const,
        path,
        active: isShown && g.focused === "file" && g.file?.active === path
      })),
      ...(g.diff
        ? [
            {
              kind: "diff" as const,
              path: g.diff.path,
              active: isShown && g.focused === "diff"
            }
          ]
        : [])
    ]
    const ownerOf = (kind: "file" | "diff") =>
      own.find((x) => x.id === g.owner[kind])?.id ?? own[0]?.id
    return {
      id: g.id,
      name: g.name,
      shown: isShown,
      windows: own.length ? [] : windows,
      items: own.map((x) => ({
        id: x.id,
        ...tabLabel(x),
        branch: x.branch,
        dirty: gitOf(x).dirty,
        dot: activity(x),
        active: isShown && g.focused === `t:${x.id}`,
        windows: windows.filter((w) => ownerOf(w.kind) === x.id)
      }))
    }
  })

  const handle = (which: PanelId, right: boolean) => (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label={es ? "Redimensionar panel" : "Resize panel"}
      onPointerDown={(e) => startResize(which, right, e)}
      class="group/handle relative z-10 -mx-1 hidden w-2 shrink-0 cursor-col-resize md:block"
    >
      <span
        class={`absolute inset-y-0 left-1/2 w-px -translate-x-1/2 transition-opacity duration-[90ms] group-hover/handle:opacity-100 ${
          resizing === which ? "opacity-100" : "opacity-0"
        }`}
        style={{ background: t.border }}
      />
    </div>
  )

  const panel = (
    which: PanelId,
    right: boolean,
    width: number,
    children: ComponentChildren
  ) => (
    <>
      {right && handle(which, right)}
      <aside
        style={{ "--w": `${width}px` }}
        class={`@container min-h-0 shrink-0 flex-col md:flex md:w-[var(--w)] ${
          cover === which ? "flex w-full" : "hidden"
        }`}
      >
        <button
          type="button"
          onClick={() => setCover(null)}
          class="flex h-10 shrink-0 items-center gap-1.5 px-3 text-[13px] font-medium md:hidden"
          style={{ color: t.accent }}
        >
          <LucideIcon
            name="arrow-left"
            size={16}
          />
          {es ? "Volver a la terminal" : "Back to the terminal"}
        </button>
        <div class="min-h-0 flex-1">{children}</div>
      </aside>
      {!right && handle(which, right)}
    </>
  )

  const sessionsNode =
    sessionsOpen &&
    panel(
      "sessions",
      sessionsRight,
      sessionsWidth,
      <SessionsPanel
        t={t}
        es={es}
        groups={sessionGroups}
        onHeaderMenu={openPanelMenu("sessions")}
        onNewTerminal={newTerminal}
        onNewGroup={newGroup}
        onShowGroup={(id) => {
          setShownGroup(id)
          showPane()
        }}
        onSelect={showSession}
        onCloseSession={closeSession}
        onShowWindow={showWindow}
        onCloseWindow={(id, w) =>
          w.kind === "file" ? closeFile(w.path, id) : closePane("diff", id)
        }
      />
    )

  const activePath =
    focusedKey === "diff"
      ? (group?.diff?.path ?? null)
      : focusedKey === "file"
        ? (group?.file?.active ?? null)
        : null

  const toolsNode =
    toolsOpen &&
    panel(
      "tools",
      toolsRight,
      toolsWidth,
      <ToolsPanel
        t={t}
        es={es}
        tab={toolsTab}
        setTab={setToolsTab}
        onHeaderMenu={openPanelMenu("tools")}
        branch={BRANCH}
        repo={repo}
        setRepo={setRepo}
        changes={changes}
        commits={commits}
        setCommits={setCommits}
        ahead={ahead}
        setAhead={setAhead}
        openDiff={openDiff}
        openFile={openFile}
        activePath={activePath}
        activeMode={focusedKey === "diff" ? (group?.diff?.mode ?? null) : null}
        serversCount={serverTabId ? 1 : 0}
        alerts={missingEnv(env).length > 0 ? 1 : 0}
        project={
          ProjectPanel && (
            <ProjectPanel
              t={t}
              es={es}
              env={env}
              serving={Boolean(serverTabId)}
              folded={folded}
              onFold={(section) =>
                setFolded((f) => ({ ...f, [section]: !f[section] }))
              }
              onRun={runInTerminal}
              onOpenEnv={() => openFile(".env")}
              onOpenBrowser={() => openTools("browser")}
              onShowServer={() => serverTabId && showSession(serverTabId)}
              onKillServer={() =>
                serverTabId &&
                setRun({ id: newId("run"), tab: serverTabId, command: null })
              }
            />
          )
        }
        browser={
          <BrowserPanel
            t={t}
            path={browserPath}
            running={Boolean(serverTabId)}
            mobile={browserMobile}
            canBack={navStack.back.length > 0}
            canForward={navStack.fwd.length > 0}
            onBack={() => {
              const prev = navStack.back[navStack.back.length - 1]
              if (prev === undefined) return
              setNavStack((s) => ({
                back: s.back.slice(0, -1),
                fwd: [browserPath, ...s.fwd]
              }))
              navigate(prev, false)
            }}
            onForward={() => {
              const next = navStack.fwd[0]
              if (next === undefined) return
              setNavStack((s) => ({
                back: [...s.back, browserPath],
                fwd: s.fwd.slice(1)
              }))
              navigate(next, false)
            }}
            onReload={() => navigate(browserPath, false)}
            onNavigate={navigate}
            onToggleMobile={() => setBrowserMobile((m) => !m)}
            onOpenServer={() => serverTabId && showSession(serverTabId)}
            es={es}
          />
        }
      />
    )

  /* A file or diff window of the shown group */
  const viewerPane = (key: "file" | "diff") => {
    if (!group) return null
    const isMax = paneMax === key
    if (key === "file" && group.file) {
      const file = group.file
      return (
        <EditorWindow
          t={t}
          es={es}
          files={file.files}
          active={file.active}
          text={fileOf(repo, file.active).work ?? ""}
          onEdit={(work) =>
            setFile(file.active, { ...fileOf(repo, file.active), work })
          }
          hasDiff={changes.some((c) => c.path === file.active)}
          multiple={multiple}
          maximized={isMax}
          onSelect={(path) =>
            updateGroup(group.id, (g) => ({
              ...g,
              file: g.file && { ...g.file, active: path }
            }))
          }
          onCloseTab={(path) => closeFile(path)}
          onShowDiff={() => openDiff(file.active)}
          onMaximize={() => toggleMax(key)}
          onClose={() => closePane(key)}
        />
      )
    }
    if (key === "diff" && group.diff) {
      const { path, mode } = group.diff
      return (
        <DiffWindow
          key={path}
          t={t}
          es={es}
          path={path}
          file={fileOf(repo, path)}
          mode={mode}
          onMode={(next) =>
            updateGroup(group.id, (g) => ({ ...g, diff: { path, mode: next } }))
          }
          onChange={(file) => setFile(path, file)}
          multiple={multiple}
          maximized={isMax}
          onShowFile={() => openFile(path)}
          onMaximize={() => toggleMax(key)}
          onClose={() => closePane(key)}
        />
      )
    }
    return null
  }

  /* Every terminal of every group stays mounted as a direct child of the
     mosaic grid (so each keeps its state); those not shown are hidden. */
  const terminalPane = (tab: DemoTab) => {
    const key = `t:${tab.id}`
    const place = inMosaic ? placement.get(key) : undefined
    const label = tabLabel(tab)
    return (
      <div
        key={key}
        class={place ? "flex min-h-0 min-w-0" : "hidden"}
        style={place ? { gridColumn: place[0], gridRow: place[1] } : undefined}
      >
        <PaneFrame
          t={t}
          focused={key === focusedKey && multiple}
          onFocus={() => focusPane(key)}
        >
          <TerminalHeader
            t={t}
            brand={label.brand}
            title={label.title}
            focused={key === focusedKey}
            multiple={multiple}
            maximized={paneMax === key}
            onMaximize={() => toggleMax(key)}
            onClose={() => closeSession(tab.id)}
            es={es}
          />
          <div class="flex min-h-0 flex-1 flex-col">
            {tab.kind === "claude" && (
              <ClaudeCodeSession
                locale={locale}
                light={t.light}
                cwd={tab.cwd}
                onActivity={(busy) =>
                  setAgentBusy((b) => ({ ...b, [tab.id]: busy }))
                }
              />
            )}
            {tab.kind === "codex" && (
              <CodexSession
                locale={locale}
                t={t}
                cwd={tab.cwd}
                onActivity={(busy) =>
                  setAgentBusy((b) => ({ ...b, [tab.id]: busy }))
                }
              />
            )}
            {tab.kind === "shell" && (
              <ShellSession
                locale={locale}
                t={t}
                cwd={tab.cwd}
                git={shellGit(tab)}
                initialBlocks={tab.blocks ?? []}
                bootServer={tab.bootServer}
                browserHit={serverTabId === tab.id ? browserHit : null}
                request={run?.tab === tab.id ? run : null}
                onRequestTaken={() => setRun(null)}
                onAction={onShellAction}
                onServer={(on) => setServers((s) => ({ ...s, [tab.id]: on }))}
              />
            )}
          </div>
        </PaneFrame>
      </div>
    )
  }

  return (
    <div
      ref={rootRef}
      tabIndex={-1}
      onKeyDown={onShortcut}
      class={`relative overflow-hidden rounded-[10px] border outline-none ${
        resizing ? "cursor-col-resize select-none" : ""
      }`}
      style={{ background: t.background, borderColor: t.border, color: t.fg }}
    >
      {/* Top bar: 40 px; on macOS the traffic lights sit in its first 78 px
          (MACOS_TRAFFIC_LIGHT_INSET). Nothing is left at its right. */}
      <div class="flex h-10 items-center">
        <TrafficLights
          es={es}
          minimized={minimized}
          maximized={maximized}
          onClose={() => setClosed(true)}
          onMinimize={() => setMinimized((m) => !m)}
          onZoom={() => {
            setMinimized(false)
            setMaximized((m) => !m)
          }}
        />
        <div class="flex min-w-0 flex-1 items-center gap-1 pr-2">
          <button
            ref={menuButton}
            type="button"
            aria-haspopup="menu"
            aria-expanded={appMenu}
            aria-label={es ? "xlr8, menú de la aplicación" : "xlr8, app menu"}
            onClick={() => setAppMenu((o) => !o)}
            class="h-7 shrink-0 rounded-[6px] px-2 text-[14px] font-semibold hover:bg-[var(--hover)]"
            style={{
              "--hover": t.elevated,
              background: appMenu ? t.elevated : undefined
            }}
          >
            xlr8
          </button>
          {sessionsOpen ? (
            <>
              <span
                class="text-[14px]"
                style={{ color: t.muted }}
                aria-hidden="true"
              >
                /
              </span>
              <span class="truncate px-1 text-[14px]">{topTitle}</span>
            </>
          ) : (
            <div class="flex min-w-0 [scrollbar-width:none] items-center gap-0.5 overflow-x-auto">
              {tabs.map((tab) => {
                const label = tabLabel(tab)
                return (
                  <TabItem
                    key={tab.id}
                    t={t}
                    title={label.title}
                    brand={label.brand}
                    active={tab.id === focusedTab?.id}
                    dot={activity(tab)}
                    onSelect={() => showSession(tab.id)}
                    onClose={() => closeSession(tab.id)}
                    es={es}
                  />
                )
              })}
              <BarButton
                t={t}
                icon="plus"
                label={es ? "Nueva terminal" : "New Terminal"}
                onClick={() => newTerminal()}
              />
            </div>
          )}
        </div>
      </div>

      {!minimized && (
        <div
          class={`flex ${maximized ? "h-[760px] lg:h-[820px]" : "h-[600px] lg:h-[660px]"}`}
        >
          {!sessionsRight && sessionsNode}
          {!toolsRight && toolsNode}

          {/* Center: the mosaic (or Stats / Settings) and the status line */}
          <div
            class={`min-h-0 min-w-0 flex-1 flex-col md:flex ${cover ? "hidden" : "flex"}`}
          >
            {inMosaic && paneKeys.length === 0 && (
              <div
                class="flex flex-1 flex-col items-center justify-center gap-3 p-6 text-center"
                style={{ color: t.muted }}
              >
                <LucideIcon
                  name="square-terminal"
                  size={32}
                />
                <p class="text-[14px]">
                  {es
                    ? "Este grupo no tiene terminales"
                    : "This group has no terminals"}
                </p>
                <button
                  type="button"
                  onClick={() => newTerminal()}
                  class="h-7 rounded-[6px] px-3 text-[13px] font-medium"
                  style={{ background: t.accent, color: t.onAccent }}
                >
                  {es ? "Nueva terminal" : "New terminal"}
                </button>
              </div>
            )}

            <div
              class={
                inMosaic && paneKeys.length > 0
                  ? "grid min-h-0 flex-1 gap-1.5 p-1.5"
                  : "hidden"
              }
              style={{
                gridTemplateColumns: `repeat(${Math.max(1, columns.length)}, minmax(0, 1fr))`,
                gridTemplateRows: `repeat(${rowUnits}, minmax(0, 1fr))`
              }}
            >
              {tabs.map(terminalPane)}
              {(["file", "diff"] as const).map((key) => {
                const place = inMosaic ? placement.get(key) : undefined
                if (!place) return null
                return (
                  <div
                    key={`${group?.id}-${key}`}
                    class="flex min-h-0 min-w-0"
                    style={{ gridColumn: place[0], gridRow: place[1] }}
                  >
                    <PaneFrame
                      t={t}
                      focused={key === focusedKey && multiple}
                      onFocus={() => focusPane(key)}
                    >
                      {viewerPane(key)}
                    </PaneFrame>
                  </div>
                )
              })}
            </div>

            {mainView === "stats" && (
              <StatsView
                t={t}
                heat={heat}
                setHeat={setHeat}
                es={es}
              />
            )}
            {mainView === "settings" && (
              <SettingsView
                t={t}
                light={lightTheme}
                setLight={setLightTheme}
                es={es}
              />
            )}

            {/* Status line: shell, folder; git at the right */}
            {focusedTab && focusedGit && (
              <div
                class="flex h-7 shrink-0 items-center gap-4 px-3 text-[12px]"
                style={{ color: t.muted }}
              >
                <span class="flex shrink-0 items-center gap-1">
                  <BrandLogo
                    brand="powershell"
                    size={14}
                  />
                  <span
                    class="font-medium"
                    style={{ color: t.fg }}
                  >
                    PowerShell
                  </span>
                </span>
                <span class="hidden min-w-0 flex-1 items-center gap-1 sm:flex">
                  <LucideIcon
                    name="folder"
                    size={14}
                  />
                  <span class="truncate font-mono">{focusedTab.cwd}</span>
                  <LucideIcon
                    name="chevron-down"
                    size={14}
                  />
                </span>
                <span class="ml-auto flex shrink-0 items-center gap-1 font-mono tabular-nums">
                  <LucideIcon
                    name="git-branch"
                    size={14}
                  />
                  <span
                    class="font-sans font-medium"
                    style={{ color: t.fg }}
                  >
                    {focusedTab.branch}
                  </span>
                  {focusedGit.ahead > 0 && <span>↑{focusedGit.ahead}</span>}
                  {focusedGit.dirty && (
                    <span
                      class="mx-0.5 h-1.5 w-1.5 rounded-full"
                      style={{ background: t.warning }}
                    />
                  )}
                  {focusedGit.added > 0 && (
                    <span style={{ color: t.success }}>
                      +{focusedGit.added}
                    </span>
                  )}
                  {focusedGit.deleted > 0 && (
                    <span style={{ color: t.error }}>
                      −{focusedGit.deleted}
                    </span>
                  )}
                </span>
              </div>
            )}
          </div>

          {toolsRight && toolsNode}
          {sessionsRight && sessionsNode}
        </div>
      )}

      {appMenu && (
        <PopupMenu
          t={t}
          label={es ? "Menú de xlr8" : "xlr8 menu"}
          rows={appRows()}
          at={{ x: 78, y: 38 }}
          trigger={menuButton.current}
          onClose={() => {
            setAppMenu(false)
            menuButton.current?.focus({ preventScroll: true })
          }}
        />
      )}
      {panelMenu && (
        <PopupMenu
          t={t}
          label={es ? "Menú del panel" : "Panel menu"}
          rows={panelRows(panelMenu.panel)}
          at={panelMenu}
          onClose={() => {
            setPanelMenu(null)
            keepFocus()
          }}
        />
      )}
      {palette && Palette && (
        <Palette
          t={t}
          es={es}
          key={palette.id}
          mode={palette.mode}
          files={filesOf(repo)}
          actions={paletteActions()}
          onOpenFile={openFile}
          onClose={closePalette}
        />
      )}
      {notice && (
        <NoticeView
          t={t}
          es={es}
          notice={notice}
          onClose={() => {
            setNotice(null)
            keepFocus()
          }}
        />
      )}
    </div>
  )
}
