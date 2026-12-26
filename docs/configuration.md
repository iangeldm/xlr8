# Configuration

xlr8 reads its preferences from `config.json` and its themes from `themes/*.json`.
Both are plain JSON files, applied as soon as you save them, and documented by a
JSON Schema so editors such as VS Code autocomplete and validate them.

## Settings screen

Everything in this page can also be changed from the settings screen: `Ctrl+,`
(`Cmd+,` on macOS), **Settings** in the menu of `xlr8` or `Settings` in the
command palette. Each option shows its label, its help, its JSON key and, when it
differs from the default, a `↺` button that resets it. A change writes only that
key to `config.json` (keeping your other keys and their order; a value set back to
its default removes the key) and applies at once through hot reload. If
`config.json` has a syntax error, the controls write nothing until you fix it.

- **Customize:** color overrides (Dark / Light, with color picker and reset),
  density, corner radius, text size, transparency, the size of each area, panel sides
  (`Reset positions`), status bar and mosaic.
- **Appearance, Terminal, Layout, History:** the keys of [Keys](#keys); the font
  picker lists the monospace fonts installed (`System default` is `null`).
- **Profiles:** detected and custom profiles; create, duplicate, hide, make
  default, delete, and a form for every profile key (see [Profiles](#profiles)).
  Editing a detected profile saves a profile with its name.
- **Files:** the **Code Editor** section (tab size, spaces vs tabs, auto-close
  brackets, optional auto-save, trim trailing whitespace, trash confirmation),
  **Files & Diff** (hidden files, `.gitignore`, diff view) and **External Editor**
  (`Auto`, each detected editor, or `Custom`, plus detected editor paths and
  `Rescan`). See [code editor](editor.md) and [external editor](#external-editor).
- **Session:** four sections (Restore, Closing, Browser, Notifications)
  with the `session`, `browser` and `notifications` keys, and `Clear saved session`
  (two clicks) under Restore. See [sessions](sessions.md).
- **Keybindings:** see [shortcuts](shortcuts.md#customizing-shortcuts).
- **Themes:** gallery and editor, see [themes](themes.md).
- **config.json:** the file itself, with highlighting, line numbers and validation
  as you type (errors and warnings marked on their line). `Ctrl+S` (`Cmd+S`) saves;
  a syntax error refuses to save, warnings do not. Leaving the page with unsaved
  changes asks `Save` / `Discard` / `Cancel`; if the file changes on disk while you
  have unsaved changes, `Reload` / `Keep mine`.
- **Advanced:** export and import (below), `Open config folder` and `Reset all
  settings` (keeps `config.json.bak`, writes `{ "version": 1 }`; themes, history and
  statistics stay).
- **Search:** the box at the top (`Ctrl+F` / `Cmd+F`) finds options by label, help
  or key, keybinding actions and themes, grouped by page and editable there.

## Where the files are

| OS      | Configuration (`config.json`, `themes/`, schemas) | Data (shell integration scripts, `history.json`, `stats.json`, `state.json`; session in a future version) |
| ------- | ------------------------------------------------- | ------------------------------------------------ |
| Windows | `%APPDATA%\xlr8`                                  | `%LOCALAPPDATA%\xlr8`                            |
| Linux   | `$XDG_CONFIG_HOME/xlr8`, or `~/.config/xlr8`      | `$XDG_DATA_HOME/xlr8`, or `~/.local/share/xlr8`  |
| macOS   | `$XDG_CONFIG_HOME/xlr8`, or `~/.config/xlr8`      | `~/Library/Application Support/xlr8`             |

On macOS the configuration lives in `~/.config/xlr8` (like Alacritty, WezTerm and
Ghostty) so it fits in your dotfiles; machine data follows Apple's convention.

`state.json` holds local state of this machine, not preferences. It is never exported. A
missing or invalid file is read as the defaults.

- `"welcome_seen"`: you dismissed the welcome screen of the first run (the palette's
  `Show welcome` shows it again).
- `"extensions_migrated"`: xlr8 already chose the [extensions](extensions.md) to start with.
- `"lsp_hint_dismissed"`: you dismissed the offer of Language Servers in the editor.

On first start xlr8 creates the configuration directory, `themes/`,
`code-themes/`, `config.schema.json`, `theme.schema.json`, `code-theme.schema.json` and
a minimal `config.json`:

```json
{
  "$schema": "./config.schema.json",
  "version": 1
}
```

Only the keys you add are stored, so every other value keeps the default of the
xlr8 version you run. The schemas are rewritten when a new version changes them.

## Example

```json
{
  "$schema": "./config.schema.json",
  "version": 1,
  "font": { "family": "JetBrains Mono", "size": 14, "line_height": 1.25 },
  "theme": "Catppuccin Mocha",
  "behavior": { "copy_on_select": true },
  "keybindings": {
    "open_search": "ctrl+f",
    "macos": { "open_search": "cmd+f" }
  }
}
```

## Keys

Every key is optional. Numbers outside their range are clamped to it.

| Key | Type | Default | Range / values | Effect |
| --- | --- | --- | --- | --- |
| `version` | integer | `1` | ≥ 1 | Format version of the file. |
| `font.family` | string or `null` | `null` | an installed family | `null`: Cascadia Mono or Consolas (Windows), Menlo (macOS), the system monospace font (Linux). A family that is not installed falls back to that list with a warning. |
| `font.size` | number | `17` | 6–72 | Font size in logical pixels (scaled with the display). |
| `font.line_height` | number | `1.3` | 1.0–2.0 | Row height as a multiple of the font size. |
| `font.weight` | integer | `400` | 100–900 | Weight of regular text. |
| `font.bold_weight` | integer | `700` | 100–900 | Weight of bold text. Fonts without that weight get synthetic bold. |
| `font.builtin_box_drawing` | boolean | `true` | | Draw box drawing (U+2500–257F), blocks (U+2580–259F), sextants, smooth mosaics and eighths (U+1FB00–1FB8B), octants (U+1CD00–1CDE5), Braille (U+2800–28FF) and Powerline (U+E0B0–E0BF) in code, sized to the cell, so TUI art has no gaps. `false` uses the font's glyphs. Bold does not thicken them. |
| `ui_scale` | number | `1.05` | 0.5–3.0 | Interface scale. Validated and stored; used from xlr8 0.7. |
| `padding` | number | `4` | 0–64 | Space between the window edge and the text, in logical pixels. |
| `cursor.shape` | string | `"block"` | `"block"`, `"beam"`, `"underline"` | Default cursor shape. Apps can still change it (DECSCUSR). |
| `cursor.blink` | boolean | `false` | | Default blinking. Blinking stops after 5 s without activity. |
| `ui.animations` | string | `"on"` | `"on"`, `"reduced"`, `"off"` | Interface animations. `"reduced"` keeps only short fades (90 ms at most) and turns off movement, smooth scrolling and the smooth cursor; `"off"` makes everything instant. |
| `ui.smooth_scroll` | boolean | `true` | | The wheel, `Shift+PgUp`/`Shift+PgDn` and jumping between blocks scroll in pixels with a short animation. Touchpad pixel deltas apply directly and new output never animates nor moves a view you scrolled up. |
| `ui.smooth_cursor` | boolean | `false` | | The cursor slides to its new cell (80 ms) in the input editor and in classic mode; never in direct mode or full-screen apps. |
| `window.decorations` | string | `"custom"` | `"custom"`, `"native"` | Windows and Linux: `"custom"` draws xlr8's own title bar, with the tabs and the window buttons in it; `"native"` uses the system's title bar with xlr8's top bar below it. Ignored on macOS (transparent title bar with the system buttons). |
| `scrollback_lines` | integer | `10000` | 0–100000 | Lines of history kept above the screen. Lowering it drops the oldest lines at once. |
| `theme` | string | `"xlr8 Dark"` | a theme `name` | Active theme, case-insensitive. An unknown name falls back to xlr8 Dark with a warning. See [themes](themes.md). |
| `default_profile` | string or `null` | `null` | a profile `name` | Shell profile launched at startup, case-insensitive; `null` uses the platform default. `--profile` overrides it. See [profiles](#profiles). |
| `profiles` | array of objects | `[]` | see below | Custom shell profiles, overrides for detected profiles, or hidden profiles. See [profiles](#profiles). |
| `behavior.copy_on_select` | boolean | `true` | | Copy the selection to the clipboard when you release the mouse button (every OS; on Linux PRIMARY is set as always). |
| `behavior.paste_warn_multiline` | boolean | `true` | | Ask before pasting several lines into an app without bracketed paste. |
| `behavior.option_as_meta` | string | `"none"` | `"none"`, `"both"`, `"left"`, `"right"` | Which Option keys act as Alt/Meta. macOS only; ignored elsewhere. |
| `behavior.word_separators` | string | see below | any characters | Characters that end a word on double-click selection. `" "` selects `a/b.c` whole. |
| `layout.mode` | string | `"both"` | `"both"`, `"tabs"`, `"sidebar"` | Session navigation layout: `"both"` hides horizontal tabs while the sidebar is open and shows them when closed; `"tabs"` always shows top tabs without a sidebar; `"sidebar"` never shows top tabs. |
| `layout.sidebar_width` | number | `240` | 160–480 | Initial width of the Sessions panel in logical pixels (capped at 45 % of window width). Every side panel (Sessions, Files, Source Control) is resized by its inner edge; widths and sides are saved with the session. |
| `layout.sidebar_open` | boolean | `true` | | Whether the Sessions panel starts open (used in `"both"` and `"sidebar"` modes). |
| `layout.tools_width` | number | `380` | 280–1200 | Width of the tools panel (Files, Source Control, Project, API, Browser) without a saved layout, logical pixels. |
| `layout.sessions_zoom` | number | `1.0` | 0.7–1.6 | Size of the Sessions panel's text, icons and rows. Multiplies `ui_scale`. |
| `layout.tools_zoom` | number | `1.0` | 0.7–1.6 | Size of the tools panel. Multiplies `ui_scale`. |
| `layout.content_zoom` | number | `1.0` | 0.7–1.6 | Size of the terminals, files and diffs. Multiplies their font size. |
| `layout.maximize_on_switch` | string | `"keep"` | `"keep"`, `"restore"` | What a maximized session does when another of its windows is focused or opened: `"keep"` shows it maximized, `"restore"` goes back to the mosaic. |
| `layout.panels.sessions` | string | `"left"` | `"left"`, `"right"` | Side of the Sessions panel without a saved layout, and after «Reset positions». |
| `layout.panels.files` | string | `"left"` | `"left"`, `"right"` | Side of the tools panel when it opens on Files. |
| `layout.panels.changes` | string | `"left"` | `"left"`, `"right"` | Side of the tools panel when it opens on Changes. Files and Changes are tabs of one panel. |
| `layout.status_bar.visible` | boolean | `true` | | Show the status bar; hidden, the windows take its height. |
| `layout.status_bar.items` | array | `["profile", "cwd", "branch", "activity"]` | those four | `profile` and `cwd` show at the left in list order; `branch` and `activity` at the right, the first one outermost. App usage is `ui.show_app_usage`. |
| `layout.mosaic.gap` | number | `6` | 0–16 | Space between windows and around them, logical pixels. |
| `layout.mosaic.pane_headers` | boolean | `true` | | Window headers. Without them, maximize with `toggle_maximize_pane` and close with `close_tab`. File and diff windows keep their viewer bar. |
| `layout.mosaic.focus_border` | boolean | `true` | | Border around the focused window. |
| `appearance.dark`, `appearance.light` | object | `{}` | see [appearance](#appearance) | Color overrides for every theme of that variant. |
| `appearance.density` | string | `"normal"` | `"normal"`, `"compact"` | Compact rows and bars (rows 28, compact rows 24, buttons 24, fields 28, title bar 36, status bar 24). |
| `appearance.corner_radius` | number | `1.0` | 0–2 | Multiplier of every corner radius; `0` is square. |
| `appearance.ui_font_size` | number or `null` | `null` (13) | 11–18 | Interface text size. Terminal and editor fonts are not affected. |
| `appearance.opacity` | number | `1.0` | 0.3–1.0 | Opacity of the window's background. Text, icons and menus stay opaque. Below `1` it needs a GPU driver that composes the window; without one it stays opaque. |
| `appearance.backdrop` | string | `"none"` | `"none"`, `"blur"`, `"mica"` | What shows behind a translucent background: the desktop as it is, blurred, or tinted with the wallpaper (Windows 11; `"blur"` elsewhere). |
| `blocks.enabled` | boolean | `true` | | Enable command blocks and the built-in multiline input editor for integrated shells (`false` restores classic mode and keeps the shell's original prompt). |
| `editor.submit_on_enter` | boolean | `true` | | When `true`, `Enter` submits and `Shift+Enter` inserts a newline; `false` inverts both. |
| `editor.max_height_lines` | integer | `8` | 2–32 | Maximum visible lines before the input editor scrolls internally. |
| `editor.auto_close_quotes` | boolean | `true` | | `"` and `'` close themselves in the input editor. Not after a letter, a number or an escape, nor inside an open string; pasting never adds quotes. |
| `history.enabled` | boolean | `true` | | Record successful commands in the history and usage statistics. `false` stops recording both (suggestions keep using what is already stored). |
| `history.max_entries` | integer | `10000` | 100–100000 | Maximum history entries. Lowering it while xlr8 runs trims the history (memory and `history.json`), dropping the lowest-ranked entries. |
| `external_editor.preferred` | string | `"auto"` | `"auto"`, an editor id, `"custom"` | Editor used by `Open in editor`. `"auto"` picks the first detected editor; an id (`"vscode"`, `"cursor"`, `"zed"`, `"sublime"`, `"jetbrains:idea"`, `"nvim"`, `"vim"`, `"helix"`…) picks that one; `"custom"` uses `external_editor.custom`. See [external editor](#external-editor). |
| `external_editor.custom` | object or `null` | `null` | see below | Your own editor: `program` and argument lists, run without a shell. |
| `files.show_hidden` | boolean | `true` | | Show files and folders whose name starts with a dot in the file tree. |
| `files.respect_gitignore` | boolean | `true` | | Hide what `.gitignore`, `.ignore`, `.git/info/exclude` and the global git excludes list. `.git/` is always hidden. |
| `code_editor.theme` | string | `"xlr8"` | `xlr8`, a bundled or a `code-themes/` name | [Code theme](themes.md#code-themes) of the editor and the diffs. |
| `code_editor.font_size` | number or null | `null` | 8–32 | Editor font size; `null` is the terminal's size minus 2, at least 9. |
| `code_editor.line_height` | number | `1.5` | 1.0–2.0 | Editor line height as a multiple of its font size. |
| `code_editor.indent_guides` | boolean | `true` | | Draw a vertical guide per indentation level. |
| `code_editor.bracket_matching` | boolean | `true` | | Mark the bracket next to the cursor and its partner. |
| `code_editor.folding` | boolean | `true` | | Offer folding of blocks, sections and indented lines. |
| `code_editor.word_wrap` | boolean | `false` | | Break long lines at the edge of the view, after a word and keeping their indentation. `Alt+Z` switches it. |
| `code_editor.tab_size` | integer | `4` | 1–8 | Tab stop width in spaces. |
| `code_editor.insert_spaces` | boolean | `true` | | Insert spaces when pressing Tab; `false` inserts a literal tab character. |
| `code_editor.auto_close_brackets` | boolean | `true` | | Automatically insert matching closing brackets and quotes while typing. |
| `code_editor.auto_close_tags` | boolean | `true` | | Add the closing tag while typing HTML, Astro, JSX and MDX. |
| `code_editor.color_swatches` | boolean | `true` | | Show a swatch before each color written in the code. |
| `code_editor.auto_save` | boolean | `false` | | Automatically save modified files after typing pauses. |
| `code_editor.auto_save_delay_ms` | integer | `1000` | 300–10000 | Milliseconds to wait after the last edit before auto-saving. |
| `code_editor.trim_trailing_whitespace` | boolean | `false` | | Remove trailing spaces and tabs from every line when saving. |
| `code_editor.confirm_trash` | boolean | `true` | | Ask for confirmation before moving files or folders to the system trash. |
| `code_editor.local_validation` | boolean | `true` | | Run in-process syntax validation (JSON/JSONC, TOML, YAML, unclosed brackets) while typing. |
| `code_editor.inline_diagnostics` | boolean | `true` | | Tint each line that has a problem and write its most severe message after the code. |
| `code_editor.lint_on_save` | boolean | `true` | | Run the detected external CLI linter automatically when saving a file. |
| `code_editor.format_on_save` | boolean | `false` | | Format the document automatically before writing it to disk on save. |
| `code_editor.word_completions` | boolean | `true` | | Suggest identifiers from the current file while typing. |
| `code_editor.linters` | object | `{}` | | Custom CLI linter overrides keyed by file extension or language name (`command`, `args` with `{file}`/`{root}`, `format`: `biome`/`eslint`/`ruff`/`cargo`/`tsc`/`regex`, optional `pattern`, `disabled`). |
| `code_editor.formatters` | object | `{}` | | Custom stdin/stdout formatter overrides keyed by file extension or language name (`command`, `args` with `{file}`/`{root}`, `disabled`). |
| `markdown.remote_images` | boolean | `true` | | Load remote `http(s)` images in Markdown preview when scrolled near view; `false` renders them as links with zero network requests. |
| `markdown.mermaid` | boolean | `true` | | Render ` ```mermaid ` blocks as diagrams in pure Rust; `false` shows them as highlighted code. |
| `project.alerts` | boolean | `true` | | Look for problems in the project of the focused terminal and count them on the Project tab. See [alerts](project-panel.md#alerts). |
| `project.hide_env_values` | boolean | `true` | | Open `.env` files with their values hidden. Examples and templates open as usual. |
| `project.env_quotes` | boolean | `true` | | Start **Wrap in quotes** turned on when adding a variable from the Project tab. |
| `gpu.power_preference` | string | `"low_power"` | `"low_power"`, `"high_performance"` | Preferred GPU adapter (restart required). `"low_power"` picks the integrated GPU to minimize driver RAM and power draw; `"high_performance"` prefers a discrete GPU. |
| `diff.default_view` | string | `"auto"` | `"auto"`, `"inline"`, `"side_by_side"` | Starting layout of the diff view. `"auto"`: side by side when the view is at least 160 columns wide, inline otherwise. `Alt+V` switches it for the rest of the session. |
| `session.restore` | boolean | `true` | | Reopen the saved tabs (profile, folder, title, open file or diff), their output and blocks, the window and the sidebar at startup. `false` starts with one new tab, but the session is still saved, so turning it on again restores the last one. |
| `session.max_lines_per_tab` | integer | `5000` | 0–50000 | Output lines saved per tab (the last ones of the main screen, with colors and links). `0` saves the tabs, folders and blocks without their output. |
| `session.max_save_delay_secs` | integer | `10` | 2–60 | The session is saved 2 s after the last change, and at most this many seconds apart while output keeps coming. It is also the most a crash can lose. |
| `session.confirm_close` | string | `"never"` | `"never"`, `"running"`, `"always"` | Ask before closing the window or a tab. `"running"` asks only when a command is running; `"always"` asks every time. Running commands are stopped with `Ctrl+C` either way. |
| `session.close_timeout_ms` | integer | `1500` | 500–10000 | On close, a running command gets `Ctrl+C`, a second one after 300 ms, and is killed after this many milliseconds. |
| `browser.embedded` | boolean | `true` | | Open pages in xlr8's browser panel, in the tools panel ([built-in browser](sessions.md#built-in-browser)). `false` uses the system browser (the Browser button then opens the detected server or a menu with `Open port…`). |
| `browser.detect_ports` | boolean | `true` | | Detect local server URLs (`localhost`, `127.0.0.1`, `0.0.0.0`, `[::1]`, `[::]`) in the output: the Browser button's badge, the panel's server chips and start page. Only while the Browser or the API Client [extension](extensions.md) is on. |
| `browser.open_on_detect` | boolean | `false` | | Open the browser panel by itself when a server of the active tab starts listening and the panel shows nothing. |
| `browser.reload_on_restart` | boolean | `true` | | Reload the page when its local server prints its URL again and answers (a restart under `nodemon`, `cargo watch`, `--watch`). |
| `browser.capture_console` | boolean | `true` | | Count the page's console errors and warnings (and uncaught errors) in the browser toolbar. |
| `browser.search_url` | string | `"https://duckduckgo.com/?q=%s"` | an `http(s)` URL with `%s` | Where the address field searches text that is not an address or a port. |
| `notifications.enabled` | boolean | `true` | | Desktop notifications, taskbar/Dock attention and the tab badge for events of tabs you are not looking at. `false` turns all of them off. |
| `notifications.osc` | boolean | `true` | | Accept notifications sent by programs with `OSC 9` and `OSC 777;notify`. `false` keeps only the long command notification. |
| `notifications.long_command_secs` | integer | `10` | 0–3600 | Notify when a command that ran at least this many seconds finishes. `0` turns it off. |
| `source_control.auto_fetch_minutes` | integer | `0` | 0–1440 | Minutes between automatic `git fetch` runs of the focused terminal's repo. Runs only while the window is focused and no other git operation is running. `0` turns it off. |
| `source_control.confirm_discard` | boolean | `true` | | Ask before discarding changes (files, selections, hunks, Discard All). The dialog's "Don't ask again" sets it to `false`. |
| `source_control.smart_commit` | string | `"ask"` | `"ask"`, `"always"`, `"never"` | Commit with nothing staged: ask to stage everything first, always stage everything, or show an error. |
| `source_control.graph_page_size` | integer | `200` | 50–2000 | Commits loaded per page in the Graph section. |
| `source_control.ai.model` | string | `""` | | OpenRouter model id for AI commit messages (for example `"openai/gpt-4o-mini"`). Empty disables the AI button, which also needs the AI Commit Messages [extension](extensions.md). The API key is not stored here: it lives in the OS keyring (Settings › Source Control) or in `OPENROUTER_API_KEY`. |
| `source_control.ai.max_diff_kb` | integer | `60` | 4–512 | Largest diff sent to the model, in KB. A longer diff is cut and the full list of changed files with their `+N −M` is added. |
| `source_control.ai.recent_commits` | integer | `10` | 0–50 | Subjects of recent commits sent as a style guide. |
| `source_control.ai.system_prompt` | string or `null` | `null` | | Replaces the bundled system prompt. `null` uses the bundled one (Conventional Commits in English). |
| `keybindings` | object | `{}` | see [shortcuts](shortcuts.md) | Shortcut overrides. |

The default `word_separators` is Alacritty's set: comma, `│`, backtick, pipe, colon,
double and single quote, space, tab and the brackets `()[]{}<>`. In JSON:
`` ",│`|:\"' ()[]{}<>\t" ``.

## Appearance

`appearance.dark` and `appearance.light` replace colors of whatever theme of that
variant is active, so they survive a theme change. Every key is optional; `null` or
absent keeps the theme's color, and a value that is not `"#rrggbb"` warns and is
ignored.

| Key | Replaces |
| --- | --- |
| `stage` | Background of the terminal, editor and viewers. |
| `surface` | Bars, panels, the mosaic's background, dialogs and popups. |
| `fill` | Hover, chips and selected rows. |
| `border` | Borders, dividers and the pressed state. |
| `switch_off` | Track of a switch that is off. |
| `text`, `text_muted` | Main and secondary text. |
| `accent`, `on_accent`, `focus` | Accent, text on it and focus ring (`focus` is separate: set both to recolor them together). |
| `selection` | Selection background. |
| `success`, `warning`, `error` | State colors. |

```json
{
  "appearance": {
    "dark": { "surface": "#141414", "accent": "#61A4FF" },
    "density": "compact",
    "corner_radius": 1.0,
    "ui_font_size": 14
  },
  "layout": {
    "panels": { "sessions": "left", "files": "right", "changes": "right" },
    "status_bar": { "items": ["profile", "cwd", "branch"] },
    "mosaic": { "gap": 4 }
  }
}
```

## External editor

`external_editor` is the editor that `Open in editor` launches (not `editor`, which is
the built-in input editor). With `"preferred": "custom"`, `custom` describes it:

```json
{
  "external_editor": {
    "preferred": "custom",
    "custom": {
      "program": "C:/Tools/MyEditor/editor.exe",
      "args_line": ["--goto", "{path}:{line}"]
    }
  }
}
```

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `program` | string | required | Executable: a full path or a name looked up in `PATH`. |
| `args_folder` | array of strings | `["{path}"]` | Arguments to open a folder. |
| `args_file` | array of strings | `["{path}"]` | Arguments to open a file. |
| `args_line` | array of strings | `["{path}"]` | Arguments to open a file at a line. |
| `terminal` | boolean | `false` | The editor runs in a terminal: xlr8 opens it in a new tab. |

Editors are detected once per session, in this order: VS Code, Cursor, Zed,
Sublime Text, JetBrains IDEs (`idea`, `rustrover`, `webstorm`, `pycharm`, `goland`,
`clion`, each its own entry `jetbrains:<name>`, also from the Toolbox `scripts`
folder), Neovim, Vim and Helix. xlr8 looks in `PATH` first (with `PATHEXT` on
Windows), then in each editor's usual install folder (for example
`%LOCALAPPDATA%\Programs\Microsoft VS Code\bin\code.cmd` or
`/Applications/Visual Studio Code.app`). `"auto"` uses the first one found.
Neovim, Vim and Helix open in a new xlr8 tab, in the file's folder. With no editor
found, the file or folder opens with the system's default app. Editors start
without a console window on Windows.

`{path}` and `{line}` are replaced in each argument. Arguments are passed as a list,
never through a shell, so paths with spaces or quotes need no escaping. `custom`
without a `program` is ignored with a warning, and `"custom"` then falls back to
`"auto"`; so does an editor id that is not installed (with a warning when used).

## Profiles

xlr8 detects installed shells automatically and merges them with the list in
`config.json` → `profiles`.

### Detected profiles

**Windows:**

| Name | Where xlr8 looks |
| --- | --- |
| `PowerShell` | `pwsh.exe` in `PATH`, or `%ProgramFiles%\PowerShell\7\pwsh.exe`. |
| `Windows PowerShell` | `%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe`. |
| `Command Prompt` | `%SystemRoot%\System32\cmd.exe`. |
| `Git Bash` | `%ProgramFiles%\Git\bin\bash.exe`, or `bin\bash.exe` next to `git.exe` in `PATH`. |
| `WSL: <distro>` | One per distribution from `wsl.exe -l -q` (excluding `docker-desktop*`), launched with `wsl.exe -d <distro>`. |

WSL distributions are detected on a background thread (with a 2 s timeout) so
startup never waits for `wsl.exe`.

**Linux and macOS:**

`bash`, `zsh`, `fish` and `nu` looked up in `$SHELL`, `/etc/shells` and `PATH`. If
`$SHELL` points to another shell (`tcsh`…), xlr8 adds a profile named after its
file name. On macOS, integrated shells launch as login shells.

### Custom profiles

Profiles are matched by `name` (case-insensitive). An entry with the same `name` as
a detected profile replaces it completely; `"hidden": true` hides it without
deleting it.

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `name` | string | required | Unique profile name (case-insensitive). |
| `command` | string or `null` | `null` | Executable name in `PATH` or full path. Required, except when hiding a detected profile (`"hidden": true`). |
| `args` | array of strings | `[]` | Arguments passed to the executable. Any non-empty `args` disables shell integration (classic mode). |
| `env` | object | `{}` | Environment variables to set; `null` removes an inherited variable. |
| `cwd` | string or `null` | `null` | Start directory; `null` uses your home directory. `~`, `~/…` and `~\…` expand to home. Falls back to home with a warning if the directory does not exist. |
| `icon` | string or `null` | `null` | Icon name (validated and stored; drawn from xlr8 0.8). |
| `integration` | string | `"auto"` | `"auto"` injects the [shell integration](shell-integration.md) script into `pwsh`, `powershell`, `bash`, `zsh` and `fish` (when `args` is empty); `"off"` launches the shell as is. |
| `hidden` | boolean | `false` | Hide the profile from `--list-profiles` and startup selection. |

```json
{
  "$schema": "./config.schema.json",
  "version": 1,
  "default_profile": "Git Bash",
  "profiles": [
    { "name": "Command Prompt", "hidden": true },
    {
      "name": "Dev pwsh",
      "command": "pwsh.exe",
      "cwd": "~/dev",
      "env": { "RUST_LOG": "debug" },
      "icon": "terminal"
    },
    {
      "name": "Ubuntu zsh",
      "command": "wsl.exe",
      "args": ["-d", "Ubuntu", "--", "zsh"],
      "integration": "off"
    }
  ]
}
```

### SSH profiles

A profile with an `ssh` object opens a host with the system's `ssh`; `command` and
`args` are ignored. See [SSH profiles](ssh.md) for every key. The root `ssh` object
holds `command` (path of `ssh`, `null` uses `PATH`) and `read_ssh_config` (`false`
stops importing `~/.ssh/config`).

### Startup resolution and CLI

At startup xlr8 resolves the profile to launch in this order:

1. `--profile <name>` on the command line.
2. `default_profile` in `config.json`.
3. Platform default: `PowerShell` → `Windows PowerShell` → `Command Prompt` on
   Windows; `$SHELL` → `/bin/sh` on Unix.

On Windows, asking for `WSL: <distro>` launches `wsl.exe -d <distro>` directly
without running `wsl.exe -l -q`. If a requested or default profile does not exist
(or is hidden), xlr8 logs a warning, shows a 5 s notice in the bottom row, and
opens the platform default.

```sh
xlr8 --list-profiles              # list visible profiles, integration and default
xlr8 --profile "Command Prompt"   # launch a specific profile
```

`--list-profiles` runs without a window and exits with code 0. It cannot be
combined with `--bench`, `--export-settings` or `--import-settings` (on Windows
release builds, pipe through `Out-Default` as shown in
[export and import](#export-and-import)). `--profile` can be combined with
`--bench` or `--list-profiles` (to see which profile would launch).

Editing `profiles` or `default_profile` in `config.json` does not restart the
running shell and triggers no redraw; changes take effect in new sessions.

## Extensions

Which of the optional features are on ([Extensions](extensions.md)). A missing
key is off, and a new installation starts with the nine off.

```json
{
  "extensions": {
    "api": true,
    "sql": false,
    "browser": true,
    "remote": false,
    "ssh": false,
    "language_servers": true,
    "linters": true,
    "ai_commit": false,
    "utilities": true
  }
}
```

A change applies without restarting. An extension that you turn off here with
something open stays on until you close it, or press **Turn off now** in the
Extensions view. The options of one that is off stay in the file and leave
Settings. **Reset all settings** and importing a file without this section keep
the ones you have on.

## API client

Limits of the [API client](api-client.md) (Settings › **API**). Each endpoint
can override the first four.

```json
{
  "api": {
    "timeout_secs": 60,
    "max_response_mb": 50,
    "follow_redirects": true,
    "max_redirects": 10,
    "history_per_endpoint": 20,
    "use_system_certs": true
  }
}
```

| Key | Type | Default | Values | Description |
| --- | ---- | ------- | ------ | ----------- |
| `api.timeout_secs` | number | `60` | `1`–`600` | Seconds before a request is given up. |
| `api.max_response_mb` | number | `50` | `1`–`1024` | Megabytes of a response body kept. |
| `api.follow_redirects` | boolean | `true` | | Follow redirects. |
| `api.max_redirects` | number | `10` | `0`–`50` | Redirects followed at most. |
| `api.history_per_endpoint` | number | `20` | `0`–`200` | Responses kept per endpoint; `0` turns the history off. |
| `api.use_system_certs` | boolean | `true` | | Trust the system's certificates too. |

## SQL client

Limits of the [SQL client](sql-client.md) (Settings › **SQL**). Connections are
not here: they live in `sql/connections.json`.

```json
{
  "sql": {
    "max_rows": 10000,
    "query_timeout_secs": 30,
    "max_cell_chars": 500,
    "history_limit": 1000
  }
}
```

| Key | Type | Default | Values | Description |
| --- | ---- | ------- | ------ | ----------- |
| `sql.max_rows` | number | `10000` | `100`–`1000000` | Rows loaded per result; export has no limit. |
| `sql.query_timeout_secs` | number | `30` | `0`–`86400` | Seconds before a query is cancelled; `0`: none. |
| `sql.max_cell_chars` | number | `500` | `50`–`100000` | Characters painted per cell. |
| `sql.history_limit` | number | `1000` | `0`–`100000` | Queries kept per connection; `0` turns the history off. |

## Remote

Access from the phone ([Remote](remote.md), Settings › **Remote**). Left out of
settings export and import. It also needs the Remote [extension](extensions.md);
turning that on never opens the access.

```json
{
  "remote": { "enabled": false, "local_port": 47710, "https_port": 8443, "share_ports": false }
}
```

| Key | Type | Default | Range | Description |
| --- | ---- | ------- | ----- | ----------- |
| `remote.enabled` | boolean | `false` | | Serve the terminals to approved devices. |
| `remote.local_port` | number | `47710` | `1024`–`65535` | Port on `127.0.0.1`. |
| `remote.https_port` | number | `8443` | `1`–`65535` | HTTPS port in the tailnet. |
| `remote.share_ports` | boolean | `false` | | Let the phone publish a terminal's local server to the tailnet. |

## Keyboard shortcuts

`keybindings` maps an action to a key combination. Only your changes are stored:
anything you leave out keeps its default. `null` disables a shortcut.

| Action | Windows / Linux default | macOS default |
| --- | --- | --- |
| `copy` | `ctrl+shift+c` | `cmd+c` |
| `paste` | `ctrl+shift+v` | `cmd+v` |
| `copy_or_interrupt` | `ctrl+c` (copies with a selection, else sends `^C`) | — |
| `paste_or_literal` | `ctrl+v` (pastes text, else sends `^V`) | — |
| `open_search` | `ctrl+shift+f` | `cmd+f` |
| `scroll_page_up` | `shift+pageup` | `shift+pageup` |
| `scroll_page_down` | `shift+pagedown` | `shift+pagedown` |
| `scroll_top` | `shift+home` | `shift+home` |
| `scroll_bottom` | `shift+end` | `shift+end` |
| `select_word_left`, `select_word_right` | `ctrl+shift+left`, `ctrl+shift+right` | `alt+shift+left`, `alt+shift+right` |
| `select_row_up`, `select_row_down` | `ctrl+shift+up`, `ctrl+shift+down` | `alt+shift+up`, `alt+shift+down` |
| `select_row_start`, `select_row_end` | `alt+shift+left`, `alt+shift+right` | `cmd+shift+left`, `cmd+shift+right` |
| `select_screen_top`, `select_screen_bottom` | `alt+shift+up`, `alt+shift+down` | `cmd+shift+up`, `cmd+shift+down` |
| `app_menu` | — | — |
| `editor_edit_color` | — | — |
| `new_tab` | `ctrl+shift+t` | `cmd+t` |
| `new_tab_with_profile` | `ctrl+shift+n` | `cmd+shift+n` |
| `close_tab` | `ctrl+shift+w` | `cmd+w` |
| `next_tab` | `ctrl+tab` | `ctrl+tab` |
| `prev_tab` | `ctrl+shift+tab` | `ctrl+shift+tab` |
| `select_tab_1` .. `select_tab_9` | `ctrl+1` .. `ctrl+9` | `cmd+1` .. `cmd+9` |
| `rename_tab` | `f2` | `cmd+shift+r` |
| `toggle_sidebar` | `ctrl+b` | `cmd+b` |
| `open_palette` | `ctrl+shift+p` | `cmd+shift+p` |
| `quick_open` | `ctrl+p` | `cmd+p` |
| `toggle_project_panel` | — | — |
| `find_in_project` | `ctrl+alt+f` | `cmd+shift+f` |
| `split_right` | `ctrl+alt+d` | `cmd+d` |
| `split_down` | `ctrl+alt+s` | `cmd+shift+d` |
| `reset_layout` | — | — |
| `prev_block` | `ctrl+up` | `cmd+up` |
| `next_block` | `ctrl+down` | `cmd+down` |
| `history_search` | `ctrl+r` (only in the input editor) | `ctrl+r` |
| `open_stats` | — | — |
| `pause_history` | — | — |
| `clear_history` | — | — |
| `reset_stats` | — | — |
| `toggle_files` | `ctrl+shift+e` | `cmd+shift+e` |
| `open_browser` | `ctrl+shift+b` | `cmd+shift+b` |
| `open_in_editor` | `ctrl+shift+o` | `cmd+shift+o` |
| `zoom_in` | `ctrl+=` | `cmd+=` |
| `zoom_out` | `ctrl+-` | `cmd+-` |
| `zoom_reset` | `ctrl+0` | `cmd+0` |
| `clear_screen` | `ctrl+l` (only in the blocks view; elsewhere it goes to the shell) | `ctrl+l` |
| `clear_blocks` | `ctrl+shift+k` | `cmd+k` |
| `open_changes` | `ctrl+shift+g` | `cmd+shift+g` |

See [`docs/shortcuts.md`](shortcuts.md) for the complete shortcuts reference.

Sections `windows`, `linux` and `macos` override the general map on their OS, so
one file works everywhere:

```json
"keybindings": {
  "open_search": "ctrl+f",
  "copy_or_interrupt": null,
  "macos": { "open_search": "cmd+f" }
}
```

**Combination syntax** (case-insensitive): modifiers joined with `+`, then one key.

- Modifiers: `ctrl`, `shift`, `alt` (alias `option`), `cmd` (alias `super`).
- Keys: `a`–`z`, `0`–`9`, `f1`–`f24`, `pageup`, `pagedown`, `home`, `end`, `insert`,
  `delete`, `up`, `down`, `left`, `right`, `enter`, `tab`, `escape`, `space`,
  `backspace`, `plus`, `minus`, and single punctuation characters (`,`, `.`, `/`…).

Rules:

- The modifiers must match exactly: `ctrl+c` does not fire with Ctrl+Alt+C, so AltGr
  (Ctrl+Alt) never triggers a Ctrl shortcut.
- The key is matched without modifiers, so shortcuts work on any keyboard layout. A
  character typed with Shift counts as its unshifted key: on a US layout `+` is
  Shift+`=`, so write `ctrl+shift+=` (not `ctrl+plus`) for Ctrl+Shift+=.
- An invalid combination or an unknown action is reported and the previous shortcut
  stays. If two actions get the same combination, the first in the table above keeps
  it and the other is reported.
- Scrolling shortcuts only act outside full-screen apps (`vim`, `less`), and Ctrl+C
  without a selection always reaches the shell.

## Hot reload

xlr8 watches the configuration directory, `themes/` and `code-themes/`. When you save:

- The file is read in the background and the result applies within ~100 ms, without
  restarting: font, padding, theme, cursor, scrollback, word separators, shortcuts,
  behavior, animations and the title bar (`window.decorations`).
- A field with the wrong type uses its default, a number out of range is clamped and
  an unknown key is ignored; the rest of the file still applies.

### `code_editor.lsp` & `code_editor.snippets` (v1.4.0)

```json
{
  "code_editor": {
    "lsp": {
      "enabled": true,
      "idle_timeout_secs": 60,
      "max_servers": 4,
      "max_file_size_kb": 1024,
      "hover": true,
      "signature_help": true,
      "suppress_redundant_cli_linters": true,
      "servers": {}
    },
    "snippets": {
      "enabled": true,
      "by_language": {}
    }
  }
}
```

- `code_editor.lsp.servers`: map of server IDs (`"typescript"`, `"astro"`, `"rust"`, `"python"`, `"go"`, `"html"`, `"css"`, `"json"`, or any custom ID) accepting `disabled`, `command`, `args`, `extensions`, `root_markers`, and `initialization_options`.
- `code_editor.snippets.by_language`: map of language IDs (`"html"`, `"typescript"`, `"astro"`, `"rust"`, `"*"`, …) to snippet objects `{ "prefix", "body", "description", "disabled" }`. Built-in snippets (such as `!` in `html`) are always active unless overridden or disabled.

- A syntax error (JSON does not allow comments or trailing commas) rejects the whole
  file and the previous settings stay.
- Errors and warnings appear for 5 s in the bottom row
  (`config.json: <first warning> (+N more)`) and in the log. If the search bar or a
  paste warning is open, they only go to the log.
- Saving without effective changes costs nothing (no redraw).

Fonts installed while xlr8 is running need a restart to be found. Changes to
`profiles` or `default_profile` do not restart the running shell (they apply to new
sessions).

## History and statistics

xlr8 keeps a command history and usage statistics in the data directory, as plain
JSON written atomically in the background (2 s after the last change, at most 30 s
under continuous changes, and on exit):

- `history.json`: commands that finished with exit code `0` in an integrated shell,
  deduplicated, with how many times and when they ran and in which git projects.
  Failed or interrupted commands, and commands that start with a space, never enter
  it. It feeds the editor's ghost text, `Tab` completion, `↑`/`↓` and `Ctrl+R`.
- `stats.json`: commands run, succeeded, failed and interrupted, total duration, the
  most used programs and directories, the 10 slowest commands (never private ones)
  and the focused time per local day (365 days kept).

```json
{
  "history": { "enabled": true, "max_entries": 10000 }
}
```

From the command palette: `Pause history` / `Resume history` (this session only),
`Clear history` and `Reset statistics` (both ask for a second `Enter`), and
`Stats` (also in the menu of `xlr8`) opens the Stats view, which takes the
terminal's place: **Overview**, **Commands** and **AI**, every value with its
details on hover. `Tab` changes the section, `←`/`→` the tab of AI (**Usage**,
**Models** and **Tasks**), and `Esc` closes it.

The **AI** section of Stats reads the logs the AI agents keep on this machine:
`~/.claude/projects/**/*.jsonl` (Claude Code), `~/.codex/sessions/**/*.jsonl`
(Codex CLI), `~/.gemini/tmp/*/chats/*.json` (Gemini CLI) and
`~/.local/share/opencode/storage/message/**/*.json` (OpenCode). Each file is read
once and then only its new part, on a background thread when Stats opens, and the
totals (tokens, estimated cost, active time per day, tool, model and hour) are kept in
`ai_usage.json` next to `stats.json`, so they survive the tools deleting old logs.
Costs are estimates from list prices per million tokens; models without a price count
tokens only, local models cost nothing, and OpenCode's own cost is used as is.
`ai_usage.json` is exported and imported with the statistics; xlr8 never edits it
otherwise. Nothing leaves your machine.

A file that cannot be read is renamed to `<name>.corrupt-<unix time>.json` and xlr8
starts with an empty one, showing a warning.

## Export and import

All settings (`config.json`, every theme in `themes/`, and the history and
statistics) can be moved as one `xlr8-settings.json`, from `Advanced` in the
settings screen or from the command line:

- **From the settings screen:** `Export settings…` opens a save dialog. History and
  statistics are included only if you tick `Include history` / `Include statistics`
  (unticked every time: the history can hold secrets). `Import settings…` shows what
  the file contains (config, themes and which of yours it replaces, history,
  statistics, warnings) and writes nothing until you press `Import`. On Linux the
  dialogs use the xdg desktop portal; without one, exports go to
  `<data dir>/exports/` and the toast says where.
- **From the command line** (always includes history and statistics):

```powershell
xlr8 --export-settings C:\tmp\xlr8-settings.json
xlr8 --import-settings C:\tmp\xlr8-settings.json
```

```json
{ "format": 2, "app_version": "1.0.0", "config": { … }, "themes": [ { … } ],
  "history": { … }, "stats": { … } }
```

- **Export** writes your `config.json` as is (or `{ "version": 1 }` if you have none),
  every valid theme, and `history.json` and `stats.json` when they exist (an unreadable
  one is skipped with a warning). A `config.json` with a syntax error stops the export.
- **Import** checks the whole file first (JSON syntax, `format`, the config, a `name`
  in every theme). If anything is wrong it changes nothing. Otherwise it keeps your
  `config.json` as `config.json.bak`, writes each theme to `themes/<name>.json` and
  keeps any file it replaces (same path or same theme `name`) as `.bak`. Field
  warnings are printed but do not stop the import.
- **History and statistics** (format 2): the imported history is **merged** with
  yours (counts added, latest use kept, trimmed to `history.max_entries`); the
  imported statistics **replace** yours, which are kept as `stats.json.bak`. Bundles
  in format 1 (from xlr8 0.9 and older) are still accepted.
- If xlr8 is open, the imported settings apply at once.
- Both commands run without a window, print the result (stdout) or the error (stderr)
  and exit with code 0 or 1. They cannot be combined with each other or with
  `--bench`, `--list-profiles` or `--profile`.

On Windows the release build is a GUI program: PowerShell does not wait for it, so
pipe it to see the output and the exit code in order:

```powershell
xlr8 --export-settings C:\tmp\s.json | Out-Default; $LASTEXITCODE
```

Launched without a console (from Explorer), the operation still runs and sets the
exit code, but there is nowhere to print.
