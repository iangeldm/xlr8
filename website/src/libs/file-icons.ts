/** The colored icons of `public/file-icons/`, the ones xlr8 draws. */

const FOLDER_ICONS: Record<string, string> = {
  src: "folder_src",
  source: "folder_src",
  components: "folder_components",
  ui: "folder_ui",
  views: "folder_ui",
  pages: "folder_ui",
  styles: "folder_ui",
  tests: "folder_tests",
  test: "folder_tests",
  specs: "folder_tests",
  docs: "folder_docs",
  assets: "folder_assets",
  public: "folder_assets",
  icons: "folder_assets",
  config: "folder_config",
  ".github": "folder_config",
  ".vscode": "folder_config",
  ".git": "folder_git",
  node_modules: "folder_node",
  dist: "folder_dist",
  build: "folder_dist",
  target: "folder_dist",
  scripts: "folder_scripts",
  bin: "folder_scripts"
}

const EXT_ICONS: Record<string, string> = {
  rs: "rust",
  ts: "typescript",
  tsx: "react",
  jsx: "react",
  js: "javascript",
  mjs: "javascript",
  json: "json",
  toml: "toml",
  yml: "yaml",
  yaml: "yaml",
  md: "markdown",
  mdx: "markdown",
  sh: "shell",
  ps1: "shell",
  css: "css",
  html: "html",
  lock: "lock",
  png: "image",
  svg: "image",
  py: "python",
  go: "go",
  txt: "text"
}

/** The colored icon (a file in `public/file-icons/`) of a file or folder. */
export function iconFor(
  name: string,
  dir: boolean,
  open = false,
  light = false
): string {
  const lower = name.toLowerCase()
  let base: string
  if (dir) {
    base = (FOLDER_ICONS[lower] ?? "folder") + (open ? "_open" : "")
  } else if (lower === "cargo.toml" || lower === "cargo.lock") {
    base = "rust"
  } else if (lower === "package.json") {
    base = "package"
  } else if (lower.startsWith(".git")) {
    base = "git"
  } else if (lower.startsWith(".env")) {
    base = "env"
  } else if (lower === "dockerfile") {
    base = "docker"
  } else {
    const ext = lower.includes(".")
      ? lower.slice(lower.lastIndexOf(".") + 1)
      : ""
    base = EXT_ICONS[ext] ?? "text"
  }
  return `/file-icons/${base}${light && HAS_LIGHT.has(base) ? "-light" : ""}.svg`
}

/* Icons that ship a light variant (the generator writes `-light` only then). */
const HAS_LIGHT = new Set([
  "archive",
  "env",
  "go",
  "image",
  "javascript",
  "json",
  "lock",
  "markdown",
  "react",
  "rust",
  "shell",
  "sql",
  "text",
  "toml",
  "yaml",
  "folder",
  "folder_open",
  ...[
    "src",
    "components",
    "ui",
    "tests",
    "docs",
    "assets",
    "config",
    "git",
    "node",
    "dist",
    "scripts"
  ].flatMap((f) => [`folder_${f}`, `folder_${f}_open`])
])
