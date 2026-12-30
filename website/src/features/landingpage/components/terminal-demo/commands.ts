import { getReleaseFigure, release } from "@/libs/benchmarks"
import type { Locale } from "@/libs/i18n"
import type { Change } from "./workspace"

/* Command blocks of a shell session and the demo's fake command runner. */

export type Tone =
  "fg" | "dim" | "red" | "green" | "yellow" | "blue" | "magenta" | "cyan"

export interface Seg {
  text: string
  tone?: Tone
  bold?: boolean
  /** Opens the built-in browser (a `localhost` URL). */
  link?: boolean
}

export type Line = Seg[]

export interface CommandBlock {
  id: string
  command: string
  cwd: string
  branch: string
  time: string
  /** Start, for a running block's live duration. */
  startedAt: number
  durationMs: number
  /** `null` while it runs. */
  exitCode: number | null
  lines: Line[]
  /** A dev server that keeps running (`pnpm dev`). */
  server?: boolean
}

export type ShellAction =
  | { kind: "clear" }
  | { kind: "stats" }
  | { kind: "browser" }
  | { kind: "settings" }
  | { kind: "file"; path: string }
  | { kind: "diff" }
  | { kind: "session"; mode: "claude" | "codex" }
  | { kind: "server" }
  | { kind: "block"; lines: Line[]; exitCode: number; durationMs: number }

export const L = (text: string, tone?: Tone, bold?: boolean): Line => [
  { text, tone, bold }
]

/** A figure measured in the release, like "1.26 ms". */
export const formatMeasured = (key: string) =>
  `${getReleaseFigure(key).median.toFixed(2)} ms`

/** The output of `xlr8 --bench`. */
export function benchLines(): Line[] {
  return [
    [{ text: "adapter  ", tone: "dim" }, { text: "wgpu · Vulkan · Mailbox" }],
    [
      { text: "frame    ", tone: "dim" },
      { text: "p99 " },
      { text: formatMeasured("throughput.frame_p99_ms"), tone: "green" }
    ],
    [
      { text: "idle     ", tone: "dim" },
      {
        text: `${getReleaseFigure("perf.idle_cpu_pct").median.toFixed(2)} % CPU`,
        tone: "green"
      }
    ]
  ]
}

let seq = 0
export const newId = (prefix: string) => `${prefix}-${Date.now()}-${seq++}`

/** Commands the editor colors as valid and completes as ghost text. */
export const DEMO_COMMANDS = [
  "help",
  "xlr8 --bench",
  "xlr8 --bench typing",
  "git status",
  "git diff",
  "ls",
  "cat config.json",
  "cat Cargo.toml",
  "claude",
  "codex",
  "cargo build",
  "cargo check",
  "cargo test",
  "cargo clippy",
  "pnpm dev",
  "pnpm build",
  "pnpm lint",
  "stats",
  "browser",
  "settings",
  "about",
  "clear"
]

export const KNOWN_PROGRAMS = new Set([
  "help",
  "xlr8",
  "git",
  "ls",
  "dir",
  "cat",
  "claude",
  "codex",
  "pnpm",
  "npm",
  "stats",
  "browser",
  "settings",
  "about",
  "clear",
  "cls",
  "cargo",
  "echo"
])

/** The output `pnpm dev` prints up to `Ready`, for a Next.js app. */
export function serverBootLines(cwd: string): Line[] {
  return [
    L(`> xlr8-app@0.1.0 dev ${cwd}`, "dim"),
    L("> next dev --turbopack", "dim"),
    [],
    [
      { text: "   ▲ Next.js 15.3.2", tone: "magenta", bold: true },
      { text: " (Turbopack)", tone: "dim" }
    ],
    [
      { text: "   - Local:        " },
      { text: "http://localhost:3000", tone: "cyan", link: true }
    ],
    L("   - Network:      http://192.168.1.42:3000"),
    L("   - Environments: .env.local"),
    [],
    [{ text: " ✓", tone: "green" }, { text: " Starting..." }],
    [{ text: " ✓", tone: "green" }, { text: " Ready in 1189ms" }]
  ]
}

export function requestLines(path: string, firstVisit: boolean): Line[] {
  const ms = firstVisit
    ? 380 + Math.round(Math.random() * 900)
    : 18 + Math.round(Math.random() * 60)
  const lines: Line[] = []
  if (firstVisit) {
    lines.push([
      { text: " ○", tone: "dim" },
      { text: ` Compiling ${path} ...` }
    ])
    lines.push([
      { text: " ✓", tone: "green" },
      { text: ` Compiled ${path} in ${Math.round(ms * 0.8)}ms` }
    ])
  }
  lines.push([
    { text: ` GET ${path} ` },
    { text: "200", tone: "green" },
    { text: ` in ${ms}ms` }
  ])
  return lines
}

/** What the tasks of the project print, and how long they take. */
const TASK_OUTPUT: Record<string, [ms: number, lines: Line[]]> = {
  "cargo build": cargo("Compiling", "dev", 6_240),
  "cargo build --release": cargo("Compiling", "release", 94_300),
  "cargo check": cargo("Checking", "dev", 2_310),
  "cargo clippy": cargo("Checking", "dev", 3_080),
  "cargo test": cargo("Compiling", "test", 8_450, [
    [],
    [
      { text: "test result: " },
      { text: "ok", tone: "green" },
      { text: ". 148 passed; 0 failed; finished in 1.41s" }
    ]
  ]),
  "pnpm build": [
    12_600,
    [
      L("> next build", "dim"),
      [{ text: " ✓", tone: "green" }, { text: " Compiled successfully" }]
    ]
  ],
  "pnpm lint": [
    2_900,
    [L("> next lint", "dim"), L("✔ No ESLint warnings or errors", "green")]
  ]
}

function cargo(
  verb: string,
  profile: string,
  ms: number,
  more: Line[] = []
): [number, Line[]] {
  return [
    ms,
    [
      [
        { text: verb.padStart(12), tone: "green", bold: true },
        { text: ` xlr8 v${release.version}` }
      ],
      [
        { text: "    Finished", tone: "green", bold: true },
        { text: ` \`${profile}\` profile in ${(ms / 1000).toFixed(2)}s` }
      ],
      ...more
    ]
  ]
}

/** What `git status` reads in the folder of a terminal. */
export interface GitState {
  branch: string
  ahead: number
  changes: Pick<Change, "path" | "badge" | "staged">[]
}

/** The output of `git status -sb`. */
function statusLines({ branch, ahead, changes }: GitState): Line[] {
  const files = new Map<string, { index: string; work: string }>()
  for (const { path, badge, staged } of changes) {
    const file = files.get(path) ?? { index: " ", work: " " }
    if (staged) file.index = badge
    else if (badge === "U") Object.assign(file, { index: "?", work: "?" })
    else file.work = badge
    files.set(path, file)
  }
  return [
    [
      { text: "## " },
      { text: branch, tone: "green" },
      { text: "..." },
      { text: `origin/${branch}`, tone: "red" },
      ...(ahead > 0
        ? ([
            { text: " [ahead " },
            { text: String(ahead), tone: "green" },
            { text: "]" }
          ] satisfies Line)
        : [])
    ],
    ...[...files].map(([path, { index, work }]): Line => [
      { text: index, tone: index === "?" ? "red" : "green" },
      { text: work, tone: "red" },
      { text: ` ${path}` }
    ])
  ]
}

export function runCommand(
  raw: string,
  locale: Locale,
  git: GitState
): ShellAction {
  const es = locale === "es"
  const lower = raw.trim().toLowerCase()

  if (lower === "clear" || lower === "cls") return { kind: "clear" }
  if (lower === "stats") return { kind: "stats" }
  if (lower === "browser") return { kind: "browser" }
  if (lower === "settings") return { kind: "settings" }
  if (lower === "git diff") return { kind: "diff" }
  if (lower === "cat config.json") return { kind: "file", path: "config.json" }
  if (lower === "cat cargo.toml") return { kind: "file", path: "Cargo.toml" }
  if (lower === "claude") return { kind: "session", mode: "claude" }
  if (lower === "codex") return { kind: "session", mode: "codex" }
  if (lower === "pnpm dev" || lower === "npm run dev") return { kind: "server" }

  const task = TASK_OUTPUT[lower]
  if (task) {
    const [durationMs, lines] = task
    return { kind: "block", exitCode: 0, durationMs, lines }
  }

  if (lower === "help") {
    const row = (cmd: string, desc: string): Line => [
      { text: cmd.padEnd(22), tone: "cyan" },
      { text: desc, tone: "dim" }
    ]
    return {
      kind: "block",
      exitCode: 0,
      durationMs: 1,
      lines: [
        row(
          "xlr8 --bench",
          es
            ? "Renderizado GPU, p99 y CPU en reposo"
            : "GPU rendering, p99 and idle CPU"
        ),
        row(
          "xlr8 --bench typing",
          es ? "Latencia tecla-a-píxel" : "Key-to-pixel latency"
        ),
        row(
          "git status / git diff",
          es ? "Estado git y visor de diffs" : "Git status and diff viewer"
        ),
        row(
          "ls / cat config.json",
          es ? "Archivos y visor con resaltado" : "Files and highlighted viewer"
        ),
        row(
          "pnpm dev",
          es
            ? "Servidor de desarrollo + navegador"
            : "Dev server + built-in browser"
        ),
        row(
          "claude / codex",
          es ? "Abre la sesión del agente" : "Open the agent session"
        ),
        row(
          "stats / settings",
          es ? "Vistas de Stats y Settings" : "Stats and Settings views"
        )
      ]
    }
  }

  if (lower === "xlr8 --bench") {
    return {
      kind: "block",
      exitCode: 0,
      durationMs: 128_000,
      lines: benchLines()
    }
  }

  if (lower === "xlr8 --bench typing") {
    return {
      kind: "block",
      exitCode: 0,
      durationMs: 4_870,
      lines: [
        [
          {
            text: es ? "editor integrado  " : "built-in editor   ",
            tone: "dim"
          },
          {
            text: `mean ${formatMeasured("typing.key_to_present_editor_ms_mean")} · p99 ${formatMeasured("typing.key_to_present_editor_ms_p99")}`,
            tone: "green"
          }
        ]
      ]
    }
  }

  if (lower === "git status" || lower === "git status -sb") {
    return {
      kind: "block",
      exitCode: 0,
      durationMs: 11,
      lines: statusLines(git)
    }
  }

  if (lower === "ls" || lower === "dir") {
    return {
      kind: "block",
      exitCode: 0,
      durationMs: 3,
      lines: [
        [
          { text: "assets/  ", tone: "blue", bold: true },
          { text: "docs/  ", tone: "blue", bold: true },
          { text: "src/  ", tone: "blue", bold: true },
          { text: "Cargo.toml  config.json  README.md" }
        ]
      ]
    }
  }

  if (lower === "about" || lower === "xlr8 --version") {
    return {
      kind: "block",
      exitCode: 0,
      durationMs: 2,
      lines: [
        [
          { text: `xlr8 ${release.version}`, bold: true },
          { text: " · Rust 2024 · wgpu · alacritty_terminal", tone: "dim" }
        ]
      ]
    }
  }

  const name = raw.trim().split(/\s+/)[0]
  return {
    kind: "block",
    exitCode: 1,
    durationMs: 24,
    lines: [
      L(
        es
          ? `${name}: el término no se reconoce como nombre de un cmdlet o programa.`
          : `${name}: The term '${name}' is not recognized as a name of a cmdlet or program.`,
        "red"
      ),
      L(
        es
          ? "Demo: prueba help, xlr8 --bench, git status o pnpm dev"
          : "Demo: try help, xlr8 --bench, git status or pnpm dev",
        "dim"
      )
    ]
  }
}
