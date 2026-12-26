# Built-in Code Editor & Files Explorer

xlr8 includes a lightweight, GPU-rendered multi-tab code editor and a full-featured **Files** explorer (`Ctrl+Shift+E` / `Cmd+Shift+E`). All file reads, atomic writes, tree operations and OS trash deletions run off the UI thread on `fs-worker`, and incremental syntax highlighting runs on `highlight-worker`, keeping idle CPU at 0 %.

## Multi-tab editor

- Opening files from **Files** or **Source Control** adds tabs inside the group's editor window rather than spawning extra mosaic panes.
- Opening a file that is already open activates its existing tab instead of duplicating it.
- Duplicate filenames automatically include their immediate parent folder (for example, `auth/mod.rs` and `db/mod.rs`).
- Tabs display their language icon, filename, an unsaved indicator (`●` when dirty), and a close button (`×`).
- Switch tabs with `Ctrl+Tab` / `Ctrl+Shift+Tab`, reorder by dragging horizontally, scroll overflowing tab strips with the mouse wheel, and close tabs with `×`, middle-click, or `Ctrl+W` (`Cmd+W` on macOS).
- Open tabs and their scroll positions are persisted in `session.json` and restored on startup.

## Editing & local coding aids

- **Cursor & selection:** beam cursor, active-line highlight, mouse click/drag, `Shift+click` (dragging past an edge scrolls the view, in both directions), double-click word, triple-click line, `Ctrl+←/→` (`Option+←/→` on macOS) word navigation, smart `Home` (toggles between first non-whitespace character and column 0), `Ctrl+Home`/`Ctrl+End`, and `PgUp`/`PgDn`.
- **Undo & redo:** `Ctrl+Z`, `Ctrl+Y` / `Ctrl+Shift+Z` (`Cmd+Z` / `Cmd+Shift+Z` on macOS) with 400 ms typing coalescing, 500-entry line-delta history, and exact clean-state tracking (undoing back to the saved state clears `●`).
- **Auto-close pairs:** automatically closes `()`, `[]`, `{}`, `""`, `''`, and `` `` `` (configurable via `code_editor.auto_close_brackets`), skips over an existing closing delimiter, deletes empty pairs together on `Backspace`, and wraps the active selection when typing an opening delimiter.
- **Auto-indent & per-file indentation:** indentation is detected automatically from `.editorconfig` (walking up to `root = true`) or the file's content, falling back to `code_editor.tab_size` and `code_editor.insert_spaces` for empty or unindented files. `Enter` preserves line indentation (increasing after `{`, `(`, `[`, `:` and splitting `{|}` cleanly across lines); `Tab` / `Shift+Tab` indent and unindent single lines or multi-line selections. Clicking `Spaces: N` / `Tabs` in the footer cycles indentation (`Spaces: 2`, `4`, `8`, or `Tabs`) in memory for that tab without editing `config.json`.
- **Comments:** `Ctrl+/` (`Cmd+/`) toggles language-appropriate line (`//`, `#`, `--`, `REM`) or block (`<!-- -->`, `/* */`, `{/* */}` in MDX) comments. Astro takes the style of the zone: `//` in frontmatter, scripts and expressions, `/* */` in `<style>`, `<!-- -->` in the markup.
- **Line editing:** `Alt+↑` / `Alt+↓` move lines up or down; `Shift+Alt+↓` duplicates the active line or selected lines.
- **Delete to the edge of the line:** `Alt+Backspace` deletes from the cursor to the start of the line, and at the start joins it with the one above; `Alt+Del` deletes to its end. `Ctrl+Backspace` and `Ctrl+Del` still delete a word, and `Alt+Shift+←/→` selects to the edge. On macOS `Cmd` works with lines and `Option` with words.
- **Emoji:** an emoji, and a Chinese, Japanese or Korean character, takes two columns, as in the terminal. The arrows, `Backspace` and `Del` take one made of several, like `👩‍💻`, as a single character.
- **Matching brackets:** highlights matching `()`, `[]`, and `{}` pairs adjacent to the cursor.
- **Find & Replace:** `Ctrl+F` (`Cmd+F`) opens Find; `Ctrl+H` (`Cmd+Option+F`) or the chevron next to Find expands the Replace bar (`Enter` replaces the current match, `Ctrl+Alt+Enter` or `Replace All` replaces every match as a single undo step).
- **Status footer:** shows the clickable diagnostic counter (`✕ N  ⚠ M`, plus `"Linting…"` / `"Formatting…"` while `lint-worker` is active), `Ln / Col` (plus selection count), indentation (`Spaces: N` / `Tabs: N`), line ending (`LF` / `CRLF`), encoding (`UTF-8` / `UTF-8 BOM` / `UTF-16 LE` / `UTF-16 BE` / `Windows-1252`), and detected language.

## Look, folding and languages

- **Code themes (`code_editor.theme`, default `xlr8`):** colors of the editor and every diff. `xlr8` follows the app theme; `One`, `GitHub`, `Tokyo Night`, `Catppuccin` and your own have a dark and a light variant, picked by the app theme's mode. Choose one in **Settings › Themes › Code theme** ([format](themes.md#code-themes)).
- **Font and line height:** `code_editor.font_size` (by default the terminal's size minus 2, at least 9; app zoom scales it) and `code_editor.line_height` (1.5). Same font family as the terminal. Diffs keep the terminal's size.
- **Gutter and current line:** dimmed line numbers with the cursor's one highlighted, and a subtle background on the cursor's line when nothing is selected.
- **Indentation guides (`code_editor.indent_guides`):** one per level, with the block holding the cursor highlighted.
- **Matching brackets (`code_editor.bracket_matching`):** the pair by the cursor gets a box. A bracket in a string or comment does not pair with one in code (lines not yet highlighted count as code).
- **Folding (`code_editor.folding`):** chevrons in the gutter and a `⋯` pill on folded lines. Brace languages fold by brackets, Python, YAML, TOML and plain text by indentation, Markdown and MDX by headings. `Ctrl+Shift+[` / `Ctrl+Shift+]` (`Cmd+Option+[` / `]`) fold and unfold at the cursor; **Editor: Fold All** and **Unfold All** are in the palette. Moving or jumping into a folded block opens it. Folds are not saved between sessions.
- **Word wrap (`code_editor.word_wrap`, off by default):** long lines break after a word at the edge of the view and keep their indentation. `Alt+Z` (`Option+Z`) or **Editor: Toggle Word Wrap** switches it. Files and code views wrap; diffs do not.
- **Markdown colors:** headings, bold, italic, strikethrough, inline code, links, quotes, lists, tables and code fences each have their color in the editor.
- **More languages:** Astro, MDX and Prisma, plus `.mjs`, `.cjs`, `.mts`, `.cts`, `.jsonc`, `.json5`, `.code-workspace`, `.babelrc`, `.prettierrc`, `.eslintrc`, `.swcrc`, `bun.lock`, `tsconfig.*.json`, `jsconfig.json`, `.env*`, `.pcss`, `.postcss`, `.npmrc`, `.editorconfig`, `.gitattributes`, `Dockerfile.*` and `*.dockerfile`.

## HTML, Astro and JSX

In `.html`, `.htm`, `.astro`, `.tsx`, `.jsx` and `.mdx`, with no language server needed:

- **Tags close themselves (`code_editor.auto_close_tags`, default `true`):** typing the `>` of `<div>` adds `</div>`, `</` completes the nearest open tag, and `Enter` between both opens an indented line. `<>` becomes `<>|</>` in JSX and Astro. Elements without content (`img`, `br`, `input`…), `<Comp />` and generics such as `useState<string>()` stay as they are. One `Ctrl+Z` takes back the character and its closing tag. `.ts` and `.js` never close tags.
- **Tags by name:** `h1` and `Tab` leave `<h1>|</h1>`.
- **Attributes, events and values** in the dialect of the file: `class` and `onclick` in HTML and Astro, `className` and `onClick` in JSX, `class:list`, `client:*` and the like only in Astro. `<input type="` offers its values. With a language server its types win, and the props of a component come only from it.

## Lorem ipsum

`lorem` inserts 30 words and `loremN` exactly N, from 1 to 1,000, in any editable file. The popup shows the text first. A snippet of yours called `lorem` replaces the one of 30 words; `code_editor.snippets.enabled: false` turns it off.

## Colors

- **Swatches (`code_editor.color_swatches`, default `true`):** a square with the color before each value. In CSS: hexadecimal, `rgb()`, `hsl()`, `hwb()`, `lab()`, `lch()`, `oklab()`, `oklch()`, `color()`, names, and `var(--x)` when it is defined in the same file. In other languages, only inside strings and attributes, such as `bg-[#fff]`. Never in comments. A language server can add those that xlr8 does not know, such as the classes of Tailwind.
- **Palette:** rest the pointer on a color, click its swatch or run **Editor: Edit Color**. Saturation and brightness, hue, opacity, and the original beside the new one. The file changes as you move. A click on the text goes through HEX, RGB, HSL and, in CSS, OKLCH. `Tab` and the arrows work too. `Enter` or moving away keeps the change, as one undo step; `Esc` brings back the original.
- `var(--x)` has no palette: it shows its value and a link to its definition.

## Diagnostics, linters, formatting & word completion

All validation, external CLI linting, and formatting run off the UI thread on a lazily spawned `lint-worker` thread (0 % CPU at rest, `CREATE_NO_WINDOW` on Windows, automatic cancellation of superseded runs per document).

- **In-process syntax validation (`code_editor.local_validation`, default `true`):** runs with a ~200 ms debounce while typing and on file open without spawning external processes. Validates strict JSON, JSONC (comments and trailing commas in `.jsonc`, `tsconfig*.json`, `jsconfig*.json`, and `.vscode/*.json`), TOML, YAML, and unclosed/unmatched delimiters (`()`, `[]`, `{}`) in code files while ignoring strings, comments, and Rust lifetimes.
- **External CLI linters (`code_editor.lint_on_save`, default `true`):** automatically runs on save (`Ctrl+S`) or on demand (**Editor: Run Linter** / Refresh button in the Problems tray). Resolves local `node_modules/.bin/` and `.venv` executables before `PATH` and silently skips missing tools:
  - **Biome** (`biome.json` / `biome.jsonc`), **ESLint** (`eslint.config.*` / `.eslintrc*`), **TypeScript (`tsc`)** (`tsconfig.json`), **Ruff** (`.py` / `.pyi`), and **Rust (`cargo check`)** (`Cargo.toml`).
  - Custom overrides and `regex` output parsers (named groups `line`, `col`, `severity`, `message`, `code`) can be configured under `code_editor.linters`.
  - Hard 30 s timeout killing the process tree; previously reported CLI diagnostics stay muted (`[stale]`) after edits until the next save.
- **Underlines, gutter, tooltips & Problems tray:** colored wavy underlines (`ui.error`, `ui.warning`, `ui.accent`), per-line gutter severity markers, hover tooltips with severity, rule code, source tool, and message, `F8` / `Shift+F8` cyclic diagnostic navigation, and a collapsible, resizable **Problems** tray (`Ctrl+Shift+M` / `Cmd+Shift+M` or click `✕ N  ⚠ M`) with `All` / `Errors` / `Warnings` filters and click-to-jump rows.
- **Problems next to the code (`code_editor.inline_diagnostics`, default `true`):** a line with a problem is tinted and shows its most severe message after the code, from the linters and the language servers alike.
- **Document formatting (`Shift+Alt+F` / `Shift+Option+F`):** formats via `stdin` → `stdout` without touching disk behind the buffer (`rustfmt` with `Cargo.toml` edition detection, `biome format`, `prettier`, `ruff format`, `gofmt`, or `code_editor.formatters`), applied as a single undo step (`Ctrl+Z`). Discards stale results if edited while formatting (15 s timeout). Optional `code_editor.format_on_save` (default `false`) formats before saving.
- **Local word completion (`code_editor.word_completions`, default `true`):** 100 % in-memory identifier completion from the open file (auto-triggers after ≥ 2 identifier characters, or manually with `Ctrl+Space`), ranking by exact case, proximity, and frequency (< 1 ms on 10,000 lines). Floating 8-row popup: `↑`/`↓` navigates, `Tab`/`Enter`/click inserts in one undo step, `Esc` dismisses.

## Saving, external changes & read-only files

- **`Ctrl+S` (`Cmd+S`)** saves the active tab atomically (writes to a temporary file in the same directory and renames it) on `fs-worker`, preserving original `LF`/`CRLF` line endings, the UTF-8 BOM and UTF-16, and trimming trailing whitespace when `code_editor.trim_trailing_whitespace` is enabled.
- **Latin-1 and Windows-1252** files open with their accents and are saved as they were. If you type something they cannot hold, like an emoji, the file is saved in UTF-8 and a notice says so.
- **Symbolic links** stay links: what is saved is the file they point at.
- **`Ctrl+Shift+S` (`Cmd+Shift+S`)** saves all modified tabs across open editor windows.
- **Optional auto-save:** off by default (`code_editor.auto_save: false`) to avoid triggering unexpected hot-reloads while typing; configurable with `code_editor.auto_save_delay_ms` (`300..=10000` ms).
- **External changes:** if an unmodified file changes on disk, it reloads silently while preserving scroll position; if it has unsaved local edits, a non-blocking **Changed on disk** banner appears with `Reload` and `Keep Mine`. If deleted externally while dirty, a **Deleted on disk — Save to recreate** banner appears.
- **Unsaved confirmation:** closing a dirty tab, an editor pane with dirty tabs, or xlr8 itself asks `Save`, `Don't Save`, or `Cancel`.
- **Read-only mode:** files larger than 5 MB or 100,000 lines (opened without highlighting) and the **Git Output** window open read-only with a `Read-only` badge in the header.

## One file, one content

A file open in several windows, or in Files and in a diff, has the same text, unsaved changes and undo history in all of them. Each view keeps its cursor, selection, scroll and folds. Saving one saves them all, and closing one does not ask while another is open.

## `.env` files

Files with real values (`.env`, `.env.local`, `prod.env`, `.envrc`, `.dev.vars`…) open with each value replaced by eight dots, always the same number and color, so neither its length nor its type shows. `.env.example`, `.sample`, `.template` and similar open as usual.

- The eye in the header or `Ctrl+Shift+V` shows and hides the values. `Ctrl+V` shows them too; once they show, it pastes.
- While hidden, the file cannot be edited, copied or searched.
- Every **diff** of a `.env` hides them too, on both sides, also staged, in commits and in stashes. You see which lines change, not what changes in them.
- `project.hide_env_values: false` turns this off.

## Files panel CRUD, drag & drop, and colored icons

- **Header actions:** New File, New Folder, Collapse All, and Refresh.
- **Inline editing:** creating a file (supporting nested paths like `src/utils/date.ts`), creating a folder, or renaming (`F2`, with stem preselected) shows an inline field inside the tree with a live file/folder icon preview. Newly created files open automatically in the editor.
- **`F2`** renames the file under the pointer, or the one you clicked while you are viewing it. Anywhere else it renames the tab.
- **The name field** works like any other: click and drag to select, double click for a word and triple click for everything, `Shift` with the arrows, `Ctrl+←/→` by word, `Ctrl+A`, `Ctrl+C`, `Ctrl+X`, `Ctrl+V`, `Ctrl+Z` and `Ctrl+Y` (`Cmd` on macOS), and a right-click menu. `Enter` saves, `Esc` cancels.
- **Duplicate & delete:** context menu offers New File, New Folder, Rename (`F2`), Duplicate, Move to Trash (`Delete`), Delete Permanently (`Shift+Delete`), Copy Path, Copy Relative Path, Reveal, and Open in External Editor. Moving to trash uses the OS trash/Recycle Bin (falling back to permanent delete with confirmation if unavailable).
- **Drag & drop:** drag any file or folder onto another folder (or empty tree space for the root) to move it on disk. Hovering over a collapsed folder for ~500 ms expands it automatically; dropping a folder into itself or a descendant is blocked cleanly. Renaming or moving an open file updates its editor tab path without losing unsaved edits.
- **Colored file & folder icons:** 147 icons, from the [Symbols](https://github.com/miguelsolorio/vscode-symbols) theme (MIT), by file name, extension and folder name, for dark and light themes. Thin guides join each folder with what it holds.

### Dropping files on a terminal

Drag a file or folder from Files onto a terminal of the mosaic, or drop files
from the system on it: their path is pasted, quoted for the terminal's shell
(PowerShell, `cmd.exe`, bash, zsh, fish), followed by a space and never by
`Enter`. The path is relative when the file is inside the terminal's folder;
hold `Shift` when dropping for an absolute one. In WSL the path is the one the
distribution sees. A path with a line break is not pasted. Dropping on Files
still copies. On Linux with Wayland only dragging from the tree works.

`cmd.exe` expands `%VAR%` even between quotes: there is no reliable escape.

Files also has a [project search](search.md) (`Ctrl+Alt+F`).

## Images and PDF

Clicking an image, an SVG or a PDF in Files opens it as one more tab of the file window. Decoding, drawing and text extraction run on a separate thread.

- **Formats:** PNG, JPG, GIF, WebP, BMP, ICO, AVIF, SVG (and `.svgz`) and PDF. They are told apart by their content, then by their extension.
- **Images:** open filling the view, so tiny ones (icons) show enlarged. The bar under them gives dimensions, size on disk and zoom. `Ctrl+wheel` (`Cmd` on macOS) zooms around the pointer, `Ctrl+0` fits, `Ctrl+1` shows 100 %, dragging and the arrows move. Photos are turned upright from their EXIF orientation. Transparency shows over a checkerboard.
- **Animations:** GIF and WebP play while visible; **Pause / Play** is in the bar under the image. Animations over 256 MB decoded show their first frame only.
- **SVG:** `Ctrl+Shift+V` (`Cmd+Shift+V`), or the button in the header, switches between the image and its code, which is editable. The image shows unsaved edits. `.svgz` code is read only.
- **PDF:** pages scroll continuously, fitted to the width (`Ctrl+0`). `PageUp` / `PageDown`, `Home` / `End` and the **Page N of M** field move; **Thumbnails** opens a column of pages. Drag to select text and `Ctrl+C` to copy it; `Ctrl+F` searches, `Enter` / `Shift+Enter` step through the matches. Scanned PDFs have no text to search. Password-protected PDFs show their details only.
- **Details panel** (`Ctrl+Shift+I` or the ⓘ button, closed by default; once opened it stays open for the next files until closed): name, path, size, dates and format; dimensions, color type and frames of images; camera, exposure and GPS from EXIF; PDF metadata. Every value can be copied. **Open in map** opens the browser only when clicked; the viewer never uses the network otherwise.
- **Right click:** Copy image (the page under the pointer in a PDF), Copy path, Reveal in file manager, Open with system viewer.
- Files changed on disk reload by themselves, and open media tabs come back with the session.
- Image textures take at most 256 MB of video memory; those of hidden tabs are freed first.
- **In diffs:** the diff of an image, SVG or PDF shows its versions; see [Source Control](source-control.md#images).

## Markdown preview

In any `.md`, `.markdown` or `.mdx` tab, press `Ctrl+Shift+V` (`Cmd+Shift+V` on macOS) or click the **Preview / Code** button in the header to toggle between the editor and a GFM preview in the same tab. In a terminal tab `Ctrl+Shift+V` continues to paste.

- **Live in-memory preview:** opens in code by default and remembers the chosen mode per tab in memory. Edits appear in the preview without saving, and toggling preserves your reading position (±1 block).
- **GFM & typography:** headings (`h1`–`h6` with rules under `h1`/`h2`), paragraphs, bold, italic, strikethrough, inline code, nested lists, read-only task lists, aligned tables with horizontal scroll for wide tables, horizontal rules, footnotes with round-trip links, and collapsible `<details>`/`<summary>`. Prose uses the UI proportional font centered up to ~860 px with app-theme colors; fenced code blocks use your **code theme** (SPEC 22) highlighted on `highlight-worker` with a language label and a hover **Copy** button.
- **GitHub alerts:** `> [!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]`, and `[!CAUTION]` with icons and theme colors.
- **HTML as on GitHub:** headings, paragraphs, `div`, `center`, links, emphasis, `kbd`, `sub`, `sup`, `ins`, `del`, lists, quotes, tables, `pre`, `details` and `img`, mixed with Markdown, with `align` left, center and right. `<picture>` and `#gh-dark-mode-only` / `#gh-light-mode-only` follow the theme. `script`, `style`, `iframe` and comments are never drawn or run; an unknown tag shows its content. In `.mdx`, top-level `import`/`export` lines are left out and JSX tags show as code.
- **Badges and emoji:** images of a paragraph share the line with the text, and one inside a link opens it. `:rocket:` and the other names of GitHub show in color.
- **Links & selection:** `http(s)` links open via the built-in browser or system browser according to `browser`; `#anchors` scroll to headings and footnotes; relative paths open in a tab (directly in preview for Markdown). Drag to select text and press `Ctrl+C` to copy plain text.
- **Images:** local images (including SVG) decode on `media-worker` with scroll compensation when late images arrive. Addresses work as on GitHub: relative to the file, from the root of the repository with a leading `/`, `github.com/…/blob/…` and `data:`; sizes in pixels or percent. One that fails leaves its alternative text, with the reason in its tooltip. Remote `http(s)` images and SVG badges load lazily on `md-fetch` only when scrolled near view (up to 4 concurrent, 10 s timeout, 20 MB cap, 64 MB session LRU cache, no cookies). Set `markdown.remote_images: false` to show remote images as links and disable network requests completely.
- **Mermaid diagrams:** ` ```mermaid ` blocks (`flowchart`/`graph`, `sequenceDiagram`, `classDiagram`, `stateDiagram`, and more) render in pure Rust (`mermaid-svg` + `resvg`) on `mermaid-worker` with colors derived from your app theme, a 2 s timeout, and a **Code** toggle per diagram. Set `markdown.mermaid: false` to keep them as highlighted code.
- **In diffs:** the diff of a Markdown file has the same button; see [Source Control](source-control.md#markdown).
- **Zero idle cost:** when no Markdown preview is visible, editing triggers no parsing, layout, downloads, or diagram renders, and the `md-fetch` and `mermaid-worker` threads are never spawned.

## Configuration

All editor options live under `code_editor` and `markdown` in `config.json` (and in **Settings › Files › Code Editor** and **Markdown preview**). See [Configuration](configuration.md#keys) for the full key table.

### HTML Live Preview

Opening an `.html` or `.htm` file shows a **Live Preview** button in the editor header (also available via `Ctrl+Shift+V` / `Cmd+Shift+V` and the Files context menu). xlr8 starts a lightweight pure-Rust local HTTP server on `127.0.0.1:0` sandboxed to that file's parent folder and opens it in the built-in browser panel (or the system browser on Wayland / `browser.embedded: false`). Saving the HTML or any CSS/JS asset in that folder (or editing it on disk) reloads the preview automatically via SSE (`/__xlr8_reload`); closing the browser panel stops the server.

## Language Server Protocol (LSP) & Astro support (v1.4.0)

xlr8 includes a minimal, zero-async-runtime LSP client (`src/lsp/`) that starts lazily only when you open a file matching an installed and enabled language server. With no compatible code files open, zero LSP threads or child processes exist.

- **Built-in language profiles:** TypeScript/JavaScript (`typescript-language-server` / `vtsls`), **Astro** (`astro-ls`, with automatic `initializationOptions.typescript.tsdk` detection from `node_modules/typescript/lib`), Rust (`rust-analyzer`), Python (`basedpyright-langserver` / `pyright-langserver` / `pylsp`), Go (`gopls`), HTML (`vscode-html-language-server`), CSS (`vscode-css-language-server`), and JSON (`vscode-json-language-server`).
- **Optional ([Extensions](extensions.md)):** the servers need the **Language Servers** extension; the linters and formatters, **Linters & Formatters**. xlr8 does not bundle external runtimes or language servers in the binary: install or uninstall the servers (TypeScript/JS, Astro, HTML/CSS/JSON, Rust, Python, Go) and Biome from the details of those two, into xlr8's managed data folder (`<data_dir>/extensions/`).
- **Extensible:** add or override any LSP server under `code_editor.lsp.servers` in `config.json`.
- **Live diagnostics & linter deduplication:** LSP diagnostics update underlines, gutter markers, tooltips, and the Problems tray while typing (capped at 200 per document). When TypeScript or Rust LSP is `Ready`, redundant CLI `tsc` / `cargo check` runs on save are skipped automatically (`code_editor.lsp.suppress_redundant_cli_linters: true`), while complementary rule linters (`biome`, `eslint`, `ruff`) continue running with duplicate suppression.
- **Navigation & code intelligence:** semantic completion, hover card (`Ctrl+Shift+I`), Go to Definition (`F12`) with `Alt+←` back-navigation stack, signature help on `(` / `,`, and on-demand Quick Fixes (`Ctrl+.`), such as «Add import from…». Only fixes that touch the current file are offered. What you ask for while a server starts waits for it and says «Loading types…».
- **Auto-imports:** after two letters the popup includes what the project and its dependencies export, with the module at the right of the row. Accepting adds the `import`, or joins one that is there, in one undo step. `Ctrl+Space` anywhere in a word looks for the whole word and replaces it; on an undefined name it puts the ones that import it first.
- **Language Servers off:** a strip in the first file whose language has a server offers **Turn on**. **Dismiss** hides it for good.
- **Missing server:** a strip in the editor offers **Install**, once per language and session. Nothing is downloaded before you press it.
- **TypeScript:** the closest `node_modules` up to the root of the repository is used, then that of xlr8's extensions, then the global one. One without `tsserver.js`, such as TypeScript 7, is skipped; an extension left without it shows **Repair** in the details of Language Servers.
- **Resource bounds:** files > 1 MiB or > 20,000 lines bypass LSP sync; at most `max_servers` (default `4`) run simultaneously (LRU eviction); idle servers shut down after `idle_timeout_secs` (default `60 s`); child process trees are cleaned up via OS Job Objects (Windows) or process groups (Unix).

## Per-language Snippets & Tabstops (v1.4.0)

- **Built-in `!` HTML5 boilerplate:** in any `.html` or `.htm` file, typing `!` offers `!  HTML5 boilerplate  [Snip]`. Accepting with `Tab` or `Enter` expands the full HTML5 document with `$1` selecting `Document` inside `<title>` and `Tab` jumping to `$0` inside `<body>`, all reversible with a single `Ctrl+Z`.
- **Configurable & exportable:** define, override, or disable snippets per language under `code_editor.snippets.by_language` in `config.json` (hot-reloaded and included automatically in `--export-settings` / `--import-settings`), or manage/export/import JSON snippets (supporting both xlr8 and VS Code snippet formats) from **Settings › Files › Code Editor › Snippets** or the palette command **Editor: Manage Snippets**.

