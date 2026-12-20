/**
 * The colored icons of `public/file-icons/`, the ones xlr8 draws, by the same
 * names (`src/ui/files/file_icons.rs`; the SVGs come from
 * `scripts/file_icons.py --web`).
 */

/** `icon: "name name…"` as a map from each name to its icon. */
function byName(table: Record<string, string>): Map<string, string> {
  return new Map(
    Object.entries(table).flatMap(([icon, names]) =>
      names.split(" ").map((name) => [name, icon] as const)
    )
  )
}

const FOLDERS = byName({
  folder_src: "src source",
  folder_components: "components component widgets",
  folder_ui: "ui views view layout layouts",
  folder_tests: "tests test __tests__ spec specs e2e",
  folder_docs: "docs doc documents documentation",
  folder_assets: "assets static media resources res",
  folder_images: "images image img icons photos screenshots",
  folder_config: "config configs .config settings",
  folder_github: ".github",
  folder_vscode: ".vscode",
  folder_git: ".git",
  folder_node: "node_modules",
  folder_dist: "dist out output release public",
  folder_build: "build .output packaging",
  folder_target: "target",
  folder_scripts: "scripts bin",
  folder_utils: "lib libs tools util utils utilities",
  folder_app: "app apps",
  folder_router: "router routers routes navigation",
  folder_services: "service services server",
  folder_hooks: "hooks hook .husky",
  folder_models: "model models schemas schema entities",
  folder_database: "db data database databases migrations",
  folder_docker: "docker .docker dockerfiles",
  folder_i18n: "i18n l10n locale locales lang langs translations",
  folder_fonts: "fonts font",
  folder_lock: "auth .venv venv secrets certs",
  folder_claude: ".claude claude",
  folder_cursor: ".cursor",
  folder_shared: "shared common",
  folder_context: "context contexts store stores",
  folder_middleware: "middleware middlewares",
  folder_core: "core kernel",
  folder_modules: "modules packages crates plugins",
  folder_helpers: "helpers helper",
  folder_styles: "css style styles sass scss themes",
  folder_types: "types typings interfaces",
  folder_pages: "pages screens content",
  folder_next: ".next",
  folder_prisma: "prisma",
  folder_supabase: "supabase",
  folder_android: "android",
  folder_ios: "ios",
  folder_mail: "mail mails emails",
  folder_api: "api apis",
  folder_tauri: "tauri src-tauri",
  folder_actions: "workflows actions"
})

const FILES = byName({
  rust: "cargo.toml cargo.lock rust-toolchain.toml rustfmt.toml clippy.toml",
  package: "package.json .nvmrc .node-version",
  lock: "package-lock.json poetry.lock composer.lock gemfile.lock flake.lock",
  pnpm: "pnpm-lock.yaml pnpm-workspace.yaml",
  yarn: "yarn.lock .yarnrc .yarnrc.yml",
  bun: "bun.lockb bun.lock bunfig.toml",
  npm: ".npmrc .npmignore",
  deno: "deno.json deno.jsonc deno.lock",
  go: "go.mod go.sum go.work",
  docker: "dockerfile containerfile .dockerignore",
  cmake: "cmakelists.txt",
  shell: "makefile gnumakefile justfile procfile",
  ruby: "rakefile gemfile",
  git: ".gitignore .gitattributes .gitmodules .gitkeep",
  ignore: ".ignore .prettierignore .eslintignore",
  editorconfig: ".editorconfig",
  json: ".babelrc .browserslistrc",
  vercel: "vercel.json .vercelignore",
  netlify: "netlify.toml",
  biome: "biome.json biome.jsonc",
  github: "codeowners",
  text: "notice authors",
  robot: "agents agents.md",
  book: "readme readme.md",
  shield: "security security.md",
  balance: "license license.md licence licence.md copying copying.md",
  history: "changelog changelog.md history history.md",
  people: "contributing contributing.md",
  heart: "code_of_conduct code_of_conduct.md",
  map: "roadmap roadmap.md",
  todo: "todo todo.md"
})

const EXTENSIONS = byName({
  rust: "rs ron",
  typescript: "ts mts cts",
  javascript: "js mjs cjs",
  react_ts: "tsx",
  react: "jsx",
  python: "py pyi pyw",
  go: "go",
  html: "html htm",
  css: "css",
  less: "less styl",
  scss: "scss sass",
  postcss: "pcss",
  json: "json jsonc json5 jsonl ndjson",
  notebook: "ipynb",
  toml: "toml ini cfg conf properties service desktop",
  yaml: "yml yaml",
  markdown: "md markdown",
  mdx: "mdx",
  astro: "astro",
  prisma: "prisma",
  graphql: "graphql gql",
  shell: "sh bash zsh fish nu ps1 psm1 psd1 bat cmd",
  sql: "sql db sqlite sqlite3",
  c: "c",
  h: "h",
  cpp: "cc cpp cxx hpp hh hxx",
  csharp: "cs csx",
  java: "java",
  kotlin: "kt kts",
  vue: "vue",
  svelte: "svelte",
  php: "php",
  ruby: "rb erb",
  swift: "swift",
  dart: "dart",
  lua: "lua luau",
  zig: "zig",
  haskell: "hs",
  elixir: "ex exs eex heex",
  scala: "scala sbt",
  r: "r rmd",
  julia: "jl",
  nix: "nix",
  terraform: "tf tfvars",
  xml: "xml plist xsd xsl",
  http: "http rest",
  proto: "proto",
  webgpu: "wgsl glsl vert frag",
  cmake: "cmake",
  env: "env",
  lock: "lock pem key crt cer p12 pfx pub gpg asc",
  patch: "diff patch",
  text: "txt log rst adoc org tex",
  csv: "csv tsv xls xlsx ods",
  pdf: "pdf",
  svg: "svg",
  image: "png jpg jpeg gif webp bmp ico tif tiff avif heic psd",
  video: "mp4 mov mkv webm avi",
  audio: "mp3 wav flac ogg m4a",
  font: "ttf otf woff woff2",
  exe: "exe msi dll wasm",
  archive: "zip tar gz tgz bz2 xz zst 7z rar jar war deb rpm crate whl nupkg"
})

/** Files a tool names in more than one way. */
const PATTERNS: [pattern: RegExp, icon: string][] = [
  [/^\.env/, "env"],
  [/^(dockerfile\.|docker-compose|compose\.y)/, "docker"],
  [/^(\.prettierrc|prettier\.config\.)/, "prettier"],
  [/^(\.eslintrc|eslint\.config\.)/, "eslint"],
  [/^tsconfig.*\.json$/, "tsconfig"],
  [/^vite\.config\./, "vite"],
  [/^(vitest|jest|playwright)\.config\./, "vitest"],
  [/^next\.config\./, "next"],
  [/^astro\.config\./, "astro"],
  [/^svelte\.config\./, "svelte"],
  [/^tailwind\.config\./, "tailwind"],
  [/^postcss\.config\./, "postcss"],
  [/\.stories\.\w+$/, "storybook"],
  [/\.(test|spec)\.[mc]?ts$/, "ts_test"],
  [/\.(test|spec)\.[mc]?js$/, "js_test"],
  [/\.(test|spec)\.[jt]sx$/, "react_test"],
  [/\.d\.[mc]?ts$/, "types"]
]

/** Icons drawn with other colors on a light background. */
const LIGHT = new Set(
  (
    "archive audio balance biome book bun c " +
    "cmake cpp csharp csv dart deno docker " +
    "document editorconfig env eslint exe folder folder_actions " +
    "folder_android folder_api folder_app folder_assets folder_build folder_claude folder_components " +
    "folder_config folder_context folder_core folder_cursor folder_database folder_dist folder_docker " +
    "folder_docs folder_fonts folder_git folder_github folder_helpers folder_hooks folder_i18n " +
    "folder_images folder_ios folder_lock folder_mail folder_middleware folder_models folder_modules " +
    "folder_next folder_node folder_open folder_pages folder_prisma folder_router folder_scripts " +
    "folder_services folder_shared folder_src folder_styles folder_supabase folder_target folder_tauri " +
    "folder_tests folder_types folder_ui folder_utils folder_vscode font git " +
    "go graphql h haskell heart history ignore " +
    "image java javascript json julia less lock " +
    "map markdown mdx netlify next nix notebook " +
    "npm package patch pdf people pnpm postcss " +
    "prettier prisma proto python react robot ruby " +
    "scala scss shell shield sql storybook svg " +
    "tailwind text todo toml tsconfig vercel video " +
    "vue webgpu xml yaml yarn zig"
  ).split(" ")
)

/** The colored icon (a file in `public/file-icons/`) of a file or folder. */
export function iconFor(
  name: string,
  dir: boolean,
  open = false,
  light = false
): string {
  const lower = name.toLowerCase()
  const icon = dir
    ? (FOLDERS.get(lower) ?? (open ? "folder_open" : "folder"))
    : (FILES.get(lower) ??
      PATTERNS.find(([pattern]) => pattern.test(lower))?.[1] ??
      EXTENSIONS.get(lower.slice(lower.lastIndexOf(".") + 1)) ??
      "document")
  return `/file-icons/${icon}${light && LIGHT.has(icon) ? "-light" : ""}.svg`
}
