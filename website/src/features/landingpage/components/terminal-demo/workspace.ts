/*
 * The demo's repository: the file tree of the Files panel, the changes of
 * Source Control with their diffs, the files the editor opens and the
 * commit graph. Icons follow `src/ui/files/file_icons.rs`.
 */
import { release } from "@/libs/benchmarks"
import { countRows, diffRows } from "./diff"

export { iconFor } from "@/libs/file-icons"

export type GitBadge = "M" | "A" | "D" | "U"

export interface TreeNode {
  name: string
  path: string
  dir?: boolean
  children?: TreeNode[]
}

/** A file in the last commit, in the index and on disk; `null` if not there. */
export interface FileState {
  head: string | null
  index: string | null
  work: string | null
}

export type Repo = Record<string, FileState>

export type DiffMode = "all" | "unstaged" | "staged"

/** A row of Source Control. A file can be in both sections. */
export interface Change {
  path: string
  badge: GitBadge
  added: number
  removed: number
  staged: boolean
}

export interface Commit {
  hash: string
  subject: string
  author: string
  age: string
  refs?: string[]
  lane: 0 | 1
}

export function languageOf(path: string): string {
  const ext = path.slice(path.lastIndexOf(".") + 1).toLowerCase()
  return (
    {
      rs: "Rust",
      toml: "TOML",
      json: "JSON",
      md: "Markdown",
      ts: "TypeScript",
      tsx: "TSX"
    }[ext] ?? "Plain Text"
  )
}

export const REPO = "xlr8"
/** The branch of the repository. */
export const BRANCH = "feat/web"

export const FILE_TREE: TreeNode[] = [
  {
    name: ".github",
    path: ".github",
    dir: true,
    children: [
      { name: "workflows", path: ".github/workflows", dir: true, children: [] }
    ]
  },
  {
    name: "assets",
    path: "assets",
    dir: true,
    children: [
      { name: "brands", path: "assets/brands", dir: true, children: [] },
      { name: "themes", path: "assets/themes", dir: true, children: [] }
    ]
  },
  {
    name: "docs",
    path: "docs",
    dir: true,
    children: [
      { name: "design.md", path: "docs/design.md" },
      { name: "editor.md", path: "docs/editor.md" }
    ]
  },
  { name: "scripts", path: "scripts", dir: true, children: [] },
  {
    name: "src",
    path: "src",
    dir: true,
    children: [
      {
        name: "renderer",
        path: "src/renderer",
        dir: true,
        children: [
          { name: "atlas.rs", path: "src/renderer/atlas.rs" },
          { name: "mod.rs", path: "src/renderer/mod.rs" }
        ]
      },
      {
        name: "ui",
        path: "src/ui",
        dir: true,
        children: [
          { name: "design.rs", path: "src/ui/design.rs" },
          { name: "mosaic.rs", path: "src/ui/mosaic.rs" },
          { name: "topbar.rs", path: "src/ui/topbar.rs" }
        ]
      },
      { name: "glyph_cache.rs", path: "src/glyph_cache.rs" },
      { name: "main.rs", path: "src/main.rs" }
    ]
  },
  { name: ".env", path: ".env" },
  { name: ".gitignore", path: ".gitignore" },
  { name: "Cargo.lock", path: "Cargo.lock" },
  { name: "Cargo.toml", path: "Cargo.toml" },
  { name: "config.json", path: "config.json" },
  { name: "README.md", path: "README.md" }
]

export const INITIAL_COMMITS: Commit[] = [
  {
    hash: "9015a85",
    subject: "feat: lazy init for background workers",
    author: "Angel DM",
    age: "2h",
    refs: [BRANCH],
    lane: 0
  },
  {
    hash: "d4c6f46",
    subject: "feat(renderer): lock-free block snapshots",
    author: "Angel DM",
    age: "5h",
    lane: 0
  },
  {
    hash: "68398b8",
    subject: "feat(atlas): shrink GPU texture on clear",
    author: "Angel DM",
    age: "1d",
    refs: [`origin/${BRANCH}`],
    lane: 0
  },
  {
    hash: "54abab5",
    subject: "feat(text): LRU eviction in text cache",
    author: "Angel DM",
    age: "1d",
    refs: ["main", "origin/main"],
    lane: 1
  },
  {
    hash: "1e5b0be",
    subject: `chore(release): ${release.version}`,
    author: "Angel DM",
    age: "2d",
    refs: [`v${release.version}`],
    lane: 1
  }
]

/* Contents the editor shows. */
const FILE_CONTENTS: Record<string, string> = {
  ".env": `DATABASE_URL=postgres://demo:demo@localhost:5432/demo
API_KEY=sk-demo-0000
LOG_LEVEL=debug`,
  "Cargo.toml": `[package]
name = "xlr8"
version = "${release.version}"
edition = "2024"
description = "GPU-accelerated terminal for daily work and AI agents"
license = "MIT"

[dependencies]
wgpu = "25"
winit = "0.30"
alacritty_terminal = "0.26.0"
cosmic-text = "0.14"
portable-pty = "0.9.0"

[profile.release]
lto = true
codegen-units = 1
strip = true`,
  "config.json": `{
  "font": {
    "family": "Geist Mono",
    "size": 17
  },
  "theme": "xlr8 Dark",
  "ui": {
    "animations": "on",
    "smooth_cursor": true
  },
  "code_editor": {
    "tab_size": 4,
    "auto_close_brackets": true
  }
}`,
  "src/renderer/atlas.rs": `//! Glyph atlas: one texture, shelves packed by etagere.

use crate::text::Shaper;

pub struct GlyphAtlas {
    shaper: Shaper,
    cache: RowCache,
    size: f32,
}

impl GlyphAtlas {
    /// Shapes one visible row, reusing the cache.
    pub fn shape_visible_row(&mut self, row: usize) {
        let key = self.row_hash(row, self.size);
        let glyphs = self.cache.get_or_insert(key, || self.shaper.shape_row(row));
        self.upload(glyphs);
    }

    fn row_hash(&self, row: usize, size: f32) -> u64 {
        hash((row, size.to_bits()))
    }
}`,
  "src/ui/design.rs": `//! The design system (SPEC 12): spacing, radii and chrome heights.

/// Spacing in logical pixels (base 4).
pub const SPACE: [f32; 8] = [0.0, 2.0, 4.0, 8.0, 12.0, 16.0, 24.0, 32.0];

pub const RADIUS_SM: f32 = 4.0;
pub const RADIUS_MD: f32 = 6.0;
pub const RADIUS_LG: f32 = 10.0;

/// Type sizes.
pub const BODY: f32 = 14.0;
pub const LABEL: f32 = 13.0;
pub const CAPTION: f32 = 12.0;

/// Chrome heights.
pub const TITLEBAR_H: f32 = 40.0;
pub const STATUSBAR_H: f32 = 28.0;
pub const ROW_H: f32 = 32.0;
/// Window header of the mosaic.
pub const PANE_HEADER_H: f32 = 30.0;`,
  "src/glyph_cache.rs": `//! Row shaping cache keyed by content hash.

pub struct GlyphCache {
    rows: HashMap<u64, ShapedRow>,
    budget: usize,
}`,
  "src/main.rs": `//! xlr8: a GPU-accelerated terminal.

fn main() -> anyhow::Result<()> {
    let config = config::load()?;
    app::run(config)
}`,
  "README.md": `# xlr8

A terminal for daily work and AI agents, drawn by the GPU.

- Command blocks and a built-in input editor
- Source Control, Files and a browser in one panel
- Claude Code, Codex and Gemini with their logos and stats`
}

/** What the last commit has instead of the contents above. */
const COMMITTED: Record<string, Array<[now: string, then: string]>> = {
  "src/renderer/atlas.rs": [
    [
      `        let key = self.row_hash(row, self.size);
        let glyphs = self.cache.get_or_insert(key, || self.shaper.shape_row(row));`,
      "        let glyphs = self.shaper.shape_row(row, self.size);"
    ]
  ],
  "src/ui/design.rs": [
    ["RADIUS_LG: f32 = 10.0", "RADIUS_LG: f32 = 12.0"],
    [
      `ROW_H: f32 = 32.0;
/// Window header of the mosaic.
pub const PANE_HEADER_H: f32 = 30.0;`,
      "ROW_H: f32 = 30.0;"
    ]
  ],
  "config.json": [['"size": 17', '"size": 16']]
}

/** The repository as the demo starts: one file staged and three not. */
export function initialRepo(): Repo {
  const repo: Repo = {}
  for (const [path, work] of Object.entries(FILE_CONTENTS)) {
    const head = (COMMITTED[path] ?? []).reduce(
      (text, [now, then]) => text.replace(now, then),
      work
    )
    repo[path] = { head, index: head, work }
  }
  repo["src/renderer/atlas.rs"].index = FILE_CONTENTS["src/renderer/atlas.rs"]
  repo["src/glyph_cache.rs"].head = null
  repo["src/glyph_cache.rs"].index = null
  return repo
}

export function fileOf(repo: Repo, path: string): FileState {
  const text = `// ${path}`
  return repo[path] ?? { head: text, index: text, work: text }
}

/** The two sides that a view of the diff compares. */
export function sidesOf(
  { head, index, work }: FileState,
  mode: DiffMode
): [before: string | null, after: string | null] {
  if (mode === "staged") return [head, index]
  return [mode === "all" ? head : index, work]
}

export function changesOf(repo: Repo): Change[] {
  return Object.entries(repo).flatMap(([path, file]) =>
    // `.env` is in `.gitignore`.
    (path === ".env" ? [] : (["staged", "unstaged"] as const)).flatMap(
      (mode) => {
        const [before, after] = sidesOf(file, mode)
        if (before === after) return []
        const staged = mode === "staged"
        const badge: GitBadge =
          before === null ? (staged ? "A" : "U") : after === null ? "D" : "M"
        return [{ path, badge, staged, ...countRows(diffRows(before, after)) }]
      }
    )
  )
}

/** The variables that `.env.example` names. */
const ENV_NAMES = ["DATABASE_URL", "API_KEY", "LOG_LEVEL", "SENTRY_DSN"]

export interface EnvEntry {
  name: string
  /** `null` when `.env` does not have it. */
  value: string | null
}

export function envOf(repo: Repo): EnvEntry[] {
  const lines = (repo[".env"]?.work ?? "").split("\n")
  return ENV_NAMES.map((name) => ({
    name,
    value:
      lines
        .find((line) => line.startsWith(`${name}=`))
        ?.slice(name.length + 1) ?? null
  }))
}

export const missingEnv = (env: EnvEntry[]): string[] =>
  env.filter((entry) => entry.value === null).map((entry) => entry.name)

/** The files of the project, for the quick search. */
export function filesOf(repo: Repo, nodes = FILE_TREE): string[] {
  return nodes.flatMap((node) =>
    node.dir
      ? filesOf(repo, node.children ?? [])
      : repo[node.path]?.work === null
        ? []
        : [node.path]
  )
}

export const stageFile = (f: FileState): FileState => ({ ...f, index: f.work })
export const unstageFile = (f: FileState): FileState => ({
  ...f,
  index: f.head
})
export const discardFile = (f: FileState): FileState => ({
  ...f,
  work: f.index
})

/** What a commit leaves: the index, or everything when nothing is staged. */
export function commitRepo(repo: Repo): Repo {
  const anyStaged = Object.values(repo).some((f) => f.head !== f.index)
  return Object.fromEntries(
    Object.entries(repo).map(([path, f]) => {
      const head = anyStaged ? f.index : f.work
      return [path, { ...f, head, index: head }]
    })
  )
}
