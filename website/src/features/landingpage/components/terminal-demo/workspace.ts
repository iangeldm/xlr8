/*
 * The demo's repository: the file tree of the Files panel, the changes of
 * Source Control with their diffs, the files the editor opens and the
 * commit graph. Icons follow `src/ui/files/file_icons.rs`.
 */
import { release } from "@/libs/benchmarks"

export { iconFor } from "@/libs/file-icons"

export type GitBadge = "M" | "A" | "D" | "U"

export interface TreeNode {
  name: string
  path: string
  dir?: boolean
  children?: TreeNode[]
  git?: GitBadge
}

export interface DiffRow {
  kind: "ctx" | "add" | "del" | "fold"
  /** Line number on the new side (old side for deletions). */
  n?: number
  text: string
}

export interface Change {
  path: string
  badge: GitBadge
  added: number
  removed: number
  staged: boolean
  rows: DiffRow[]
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
          { name: "atlas.rs", path: "src/renderer/atlas.rs", git: "M" },
          { name: "mod.rs", path: "src/renderer/mod.rs" }
        ]
      },
      {
        name: "ui",
        path: "src/ui",
        dir: true,
        children: [
          { name: "design.rs", path: "src/ui/design.rs", git: "M" },
          { name: "mosaic.rs", path: "src/ui/mosaic.rs" },
          { name: "topbar.rs", path: "src/ui/topbar.rs" }
        ]
      },
      { name: "glyph_cache.rs", path: "src/glyph_cache.rs", git: "U" },
      { name: "main.rs", path: "src/main.rs" }
    ]
  },
  { name: ".gitignore", path: ".gitignore" },
  { name: "Cargo.lock", path: "Cargo.lock" },
  { name: "Cargo.toml", path: "Cargo.toml" },
  { name: "config.json", path: "config.json", git: "M" },
  { name: "README.md", path: "README.md" }
]

export const INITIAL_CHANGES: Change[] = [
  {
    path: "src/renderer/atlas.rs",
    badge: "M",
    added: 2,
    removed: 1,
    staged: true,
    rows: [
      { kind: "fold", text: "⋯ 80 unchanged lines" },
      { kind: "ctx", n: 81, text: "impl GlyphAtlas {" },
      {
        kind: "ctx",
        n: 82,
        text: "    /// Shapes one visible row, reusing the cache."
      },
      {
        kind: "ctx",
        n: 83,
        text: "    pub fn shape_visible_row(&mut self, row: usize) {"
      },
      {
        kind: "del",
        n: 84,
        text: "        let glyphs = self.shaper.shape_row(row, self.size);"
      },
      {
        kind: "add",
        n: 84,
        text: "        let key = self.row_hash(row, self.size);"
      },
      {
        kind: "add",
        n: 85,
        text: "        let glyphs = self.cache.get_or_insert(key, || self.shaper.shape_row(row));"
      },
      { kind: "ctx", n: 86, text: "        self.upload(glyphs);" },
      { kind: "ctx", n: 87, text: "    }" }
    ]
  },
  {
    path: "src/ui/design.rs",
    badge: "M",
    added: 3,
    removed: 1,
    staged: false,
    rows: [
      { kind: "fold", text: "⋯ 161 unchanged lines" },
      { kind: "ctx", n: 162, text: "/// Chrome heights." },
      { kind: "ctx", n: 163, text: "pub const TITLEBAR_H: f32 = 40.0;" },
      { kind: "ctx", n: 164, text: "pub const STATUSBAR_H: f32 = 28.0;" },
      { kind: "del", n: 165, text: "pub const ROW_H: f32 = 30.0;" },
      { kind: "add", n: 165, text: "pub const ROW_H: f32 = 32.0;" },
      { kind: "add", n: 166, text: "/// Window header of the mosaic." },
      { kind: "add", n: 167, text: "pub const PANE_HEADER_H: f32 = 30.0;" },
      { kind: "ctx", n: 168, text: "pub const ROW_COMPACT_H: f32 = 28.0;" }
    ]
  },
  {
    path: "config.json",
    badge: "M",
    added: 1,
    removed: 1,
    staged: false,
    rows: [
      { kind: "ctx", n: 1, text: "{" },
      { kind: "ctx", n: 2, text: '  "font": {' },
      { kind: "ctx", n: 3, text: '    "family": "Geist Mono",' },
      { kind: "del", n: 4, text: '    "size": 16' },
      { kind: "add", n: 4, text: '    "size": 17' },
      { kind: "ctx", n: 5, text: "  }," },
      { kind: "ctx", n: 6, text: '  "theme": "xlr8 Dark"' }
    ]
  },
  {
    path: "src/glyph_cache.rs",
    badge: "U",
    added: 6,
    removed: 0,
    staged: false,
    rows: [
      {
        kind: "add",
        n: 1,
        text: "//! Row shaping cache keyed by content hash."
      },
      { kind: "add", n: 2, text: "" },
      { kind: "add", n: 3, text: "pub struct GlyphCache {" },
      { kind: "add", n: 4, text: "    rows: HashMap<u64, ShapedRow>," },
      { kind: "add", n: 5, text: "    budget: usize," },
      { kind: "add", n: 6, text: "}" }
    ]
  }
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
export const FILE_CONTENTS: Record<string, string> = {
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

export function contentOf(path: string): string {
  return FILE_CONTENTS[path] ?? `// ${path}\n`
}
