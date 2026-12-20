# Themes

A theme is a JSON file in the `themes/` folder of the
[configuration directory](configuration.md#where-the-files-are). Select it with
`"theme"` in `config.json`; saving either file applies the change at once.

## Bundled themes

| Name | Variant | Notes |
| --- | --- | --- |
| xlr8 Dark | dark | Default. Uses the Vercel Docs Geist syntax palette in the code editor. |
| xlr8 Light | light | Uses the Vercel Docs Geist light syntax palette in the code editor. |
| xlr8 Mono | dark | Black, gray and white; color only in the 16 ANSI colors (slightly desaturated) and in success/error/warning/git. |
| xlr8 Mono Light | light | Light version of xlr8 Mono. |
| Catppuccin Mocha | dark | MIT, © Catppuccin. |
| Catppuccin Latte | light | MIT, © Catppuccin. |
| Dracula | dark | MIT, © Dracula Theme. |
| Nord | dark | MIT, © Sven Greb. |
| Gruvbox Dark | dark | MIT/X11, gruvbox by morhetz. |
| Tokyo Night | dark | Apache-2.0, tokyonight.nvim by folke. |

License notices: [`assets/themes/LICENSES.md`](../assets/themes/LICENSES.md).

## Format

```json
{
  "$schema": "../theme.schema.json",
  "version": 1,
  "name": "My Theme",
  "author": "me",
  "variant": "dark",
  "ansi": {
    "black": "#484f58", "red": "#ff7b72", "green": "#3fb950", "yellow": "#d29922",
    "blue": "#58a6ff", "magenta": "#bc8cff", "cyan": "#39c5cf", "white": "#b1bac4",
    "bright_black": "#6e7681", "bright_red": "#ffa198", "bright_green": "#56d364",
    "bright_yellow": "#e3b341", "bright_blue": "#79c0ff", "bright_magenta": "#d2a8ff",
    "bright_cyan": "#56d4dd", "bright_white": "#ffffff"
  },
  "foreground": "#c9d1d9",
  "background": "#0d1117",
  "cursor": "#c9d1d9",
  "cursor_text": "#0d1117",
  "selection_background": "#264f78",
  "selection_foreground": null,
  "search_match": "#9e6a03",
  "search_match_text": "#ffffff",
  "search_current": "#f0883e",
  "search_current_text": "#0d1117",
  "ui": {
    "surface": "#0d1117", "surface_elevated": "#161b22", "border": "#30363d",
    "accent": "#58a6ff", "text_muted": "#8b949e", "success": "#3fb950",
    "error": "#f85149", "warning": "#d29922", "git_added": "#3fb950",
    "git_deleted": "#f85149"
  }
}
```

Only `name` is required. Every missing field comes from the base theme of the
`variant` (`"dark"` → xlr8 Dark, `"light"` → xlr8 Light; `"dark"` when missing), so
this is a complete theme:

```json
{ "name": "Darker", "variant": "dark", "background": "#000000" }
```

Colors are `"#rrggbb"`. A malformed color or a field of the wrong type uses the base
color and shows a warning; JSON syntax errors make xlr8 skip the file.

## Tokens

| Token | Used for |
| --- | --- |
| `ansi.*` | The 16 ANSI colors (`black` … `bright_white`). Colors 16–255 (cube and grays) are computed. |
| `foreground`, `background` | Default text and background; the background also fills the window padding. |
| `terminal_foreground` | Optional. Default text of the terminals; `foreground` when missing. The interface keeps `foreground`. |
| `cursor` | Cursor color. |
| `cursor_text` | Text under a block cursor. |
| `selection_background` | Selected cells. |
| `selection_foreground` | Selected text; `null` keeps each cell's own color. |
| `search_match`, `search_match_text` | Search matches in view. |
| `search_current`, `search_current_text` | The selected search match. |
| `ui.surface`, `ui.surface_elevated`, `ui.border`, `ui.accent` | Interface surfaces. The bottom overlay row (search bar, notices) uses `surface_elevated`. |
| `ui.text_muted` | Secondary text; the scrollbar uses it at 50 % opacity. |
| `ui.success`, `ui.error`, `ui.warning` | States; error text in the overlay row uses `ui.error`. |
| `ui.git_added`, `ui.git_deleted` | Git changes (used from xlr8 0.7). |
| `ui.surface_overlay` | Optional. Surface of the palette and dialogs (level 3). |
| `ui.scrim` | Optional. Veil behind the palette and dialogs, drawn at 50 % opacity. |
| `ui.shadow` | Optional. Shadow color of floating surfaces. |
| `ui.focus` | Optional. Keyboard focus ring and border of selected items. |
| `ui.accent_soft` | Optional. Background of selected rows and blocks. |
| `ui.on_accent` | Optional. Text drawn on `ui.accent`. |
| `ui.chip_background` | Optional. Fill of the chips (cwd, branch, last status) of the input editor and blocks. |
| `ui.chip_text` | Optional. Text of the chips. |
| `ui.chip_branch` | Optional. The git branch chip and the branch under each sidebar session. |
| `ui.chrome` | Optional. Window chrome: title bar, side panels, status bar and the surface behind the mosaic's windows. |
| `ui.fill` | Optional. Hover, chips, selected rows and grouped controls. |
| `ui.switch_off` | Optional. Track of a switch that is off. |

### Optional interface tokens

These `ui` tokens (added in xlr8 0.13; `fill` and `switch_off` in 1.5) are optional and do not change the theme
`version`, so older themes load unchanged. When one is missing or `null`, it is derived
from the theme's own colors (never from the base theme), mixing linearly in sRGB:

| Token | Derived as |
| --- | --- |
| `ui.surface_overlay` | `ui.surface_elevated` with 4 % of `foreground` |
| `ui.scrim` | `background` in a dark theme, `#000000` in a light one |
| `ui.shadow` | `#000000` |
| `ui.focus` | `ui.accent` |
| `ui.accent_soft` | `ui.surface` with 18 % of `ui.accent` |
| `ui.on_accent` | `#ffffff` or `#000000`, whichever has more contrast with `ui.accent` |
| `ui.chip_background` | `ui.surface_elevated` |
| `ui.chip_text` | halfway between `ui.text_muted` and `foreground` |
| `ui.chip_branch` | `ui.chip_text` |
| `ui.chrome` | `ui.surface` |
| `ui.fill` | `ui.surface` with 8 % of `foreground` |
| `ui.switch_off` | `ui.surface` with 42 % of `foreground` |

A theme whose `ui.surface` equals `background` gets no visible separation between the
mosaic's windows: the gap and the focus border still mark them.

### xlr8 Dark and Light palette

| Role | Dark | Light |
| --- | --- | --- |
| Stage (terminal, editor) | `#000000` | `#ffffff` |
| Surface (bars, panels) | `#000000` | `#ffffff` |
| The one grey (selected, fields, chips, popups) | `#0e0e0e` | `#f0f0f0` |
| Border (window frames, pressed) | `#202020` | `#dbdbdb` |
| Switch off | `#6b6b6b` | `#949494` |
| Muted text | `#a3a3a3` | `#5c5c5c` |
| Text | `#f5f5f5` | `#0a0a0a` |
| Terminal text (`terminal_foreground`) | `#cccccc` | `#383838` |
| Accent and focus | `#61a4ff` | `#61a4ff` |
| Selection | `#1d314d` | `#d8e8ff` |

White on `#61a4ff` is below WCAG AA (about 2.5:1): a deliberate project choice.
`appearance.*.on_accent` changes it. ANSI, syntax and git colors did not change.

### Diff and syntax tokens

Added in xlr8 0.14 for the diff view and the code viewer (extended with `tag`,
`property` and `operator` in xlr8 0.20), also optional and without a `version`
change. The four `diff_*` tokens are plain `ui` colors; `syntax` is an object
inside `ui` whose twelve colors are each optional:

```json
{
  "name": "Darker diffs",
  "ui": {
    "diff_added_bg": "#1f3a2a",
    "syntax": { "keyword": "#c678dd", "type": "#56b6c2" }
  }
}
```

| Token | Derived as |
| --- | --- |
| `ui.diff_added_bg` | `background` with 15 % of `ui.git_added` (added lines) |
| `ui.diff_deleted_bg` | `background` with 15 % of `ui.git_deleted` (deleted lines) |
| `ui.diff_added_word` | `background` with 35 % of `ui.git_added` (changed words in an added line) |
| `ui.diff_deleted_word` | `background` with 35 % of `ui.git_deleted` (changed words in a deleted line) |
| `ui.syntax.comment` | `ui.text_muted` |
| `ui.syntax.string` | `ansi.green` (strings, character literals) |
| `ui.syntax.number` | `ansi.yellow` (numbers, `true`, `null`…) |
| `ui.syntax.keyword` | `ansi.magenta` (keywords, storage modifiers) |
| `ui.syntax.function` | `ansi.blue` (function names) |
| `ui.syntax.type` | `ansi.cyan` (types, classes) |
| `ui.syntax.parameter` | `ansi.bright_red` (parameters, attribute names) |
| `ui.syntax.tag` | `ui.syntax.string` (HTML/JSX/XML tag names) |
| `ui.syntax.property` | `ui.syntax.parameter` (object properties, JSON/TOML/YAML keys) |
| `ui.syntax.operator` | `ui.syntax.punctuation` (operators such as `+`, `=`, `=>`, `&&`) |
| `ui.syntax.punctuation` | `foreground` at 80 % over `background` (delimiters, brackets, commas) |
| `ui.syntax.heading` | `ansi.blue` (Markdown and markup headings, drawn bold) |

Code is drawn in `foreground` on the diff backgrounds; every bundled theme keeps it at
4.5:1 or more (Catppuccin Mocha and Catppuccin Latte set one `diff_*_word` token for
it). Highlighting colors are resolved when painting, so switching themes recolors open
files at once.

A malformed value is reported and derived as if missing. In the theme editor these
rows (sections `Diff` and `Syntax` for the tokens above) show `auto` and their derived color; `Set color` starts from that color and
`Set auto` goes back to deriving it.

Derived colors (no token of their own): the overlay row is `ui.surface_elevated` with
`foreground` text, the scrollbar is `ui.text_muted` at 50 %, and the visual bell
flashes `foreground` at 10 %.

Colors set by applications (OSC 4, 10, 11) still win over the theme.

## Transparency

`appearance.opacity` (0.3–1) makes the background of the window translucent and
`appearance.backdrop` chooses what shows behind: `"none"` (the desktop), `"blur"` or
`"mica"` (Windows 11). Both are in **Settings › Customize › Transparency** and work with
every theme. Text, icons, menus and dialogs stay opaque.

It needs a GPU driver that composes the window with transparency. Where there is none
xlr8 stays opaque. At `1`, the default, nothing changes in how the window is drawn.

## Code themes

A code theme colors the editor and the diffs, apart from the app theme. It is chosen
in **Settings › Themes › Code theme** (`code_editor.theme`). `xlr8`, the default,
follows the app theme. `One`, `GitHub`, `Tokyo Night` and `Catppuccin` are bundled
([licenses](../assets/themes/LICENSES.md)).

Your own go in `code-themes/*.json` of the configuration directory (**Open folder**
in that section). Saving a file applies it at once; a file with the name of a bundled
theme replaces it, and `xlr8` is reserved.

```json
{
  "$schema": "../code-theme.schema.json",
  "name": "Mine",
  "dark": {
    "background": "#1e1e2e",
    "foreground": "#cdd6f4",
    "syntax": { "keyword": "#cba6f7", "string": "#a6e3a1" }
  },
  "light": { "background": "#fafafa", "foreground": "#383a42" }
}
```

Each variant needs `background` and `foreground`. The rest is derived when missing:

| Key | Derived as |
| --- | --- |
| `gutter_foreground` | 45 % of `foreground` over `background` |
| `gutter_active_foreground` | `foreground` |
| `current_line` | 6 % |
| `selection` | 25 % |
| `indent_guide` / `indent_guide_active` | 12 % / 30 % |
| `bracket_match` | 20 % |
| `syntax.*` | as [`ui.syntax`](#diff-and-syntax-tokens), over xlr8 Dark or Light |

Rules: a `dark` background has a relative luminance of at most 0.2, a `light` one of
at least 0.6, and `foreground` contrasts 4.5:1 or more. A variant that breaks them is
reported and `xlr8` is used in that mode. Low contrast syntax colors only warn in the
log. Code themes are not part of settings export and import.

## Theme gallery and editor

The `Themes` page of the settings screen (`Ctrl+,` / `Cmd+,`, or `Theme gallery` in
the command palette) shows every bundled and user theme with a preview. A click
applies a theme. `Duplicate` copies any theme into `themes/<name>-copy.json` and opens
it in the editor; user themes also have `Edit`, `Rename` and `Delete` (two clicks; the
active theme falls back to xlr8 Dark). Bundled themes are read-only: duplicate them to
change them.

The editor has `name`, `author`, `variant` and every color: type `#rrggbb` (an invalid
value is marked and applies nothing) or open the swatch for hue, saturation and value
sliders. Changes show at once when the theme is active and are saved to its file.

`Export…` on a card saves the whole theme (every key) anywhere; `Import theme…` copies
a theme file into `themes/`, renaming it `"<name> (2)"` if the name is taken. An
invalid file is rejected and nothing is written.

## Create a theme

1. Create `themes/my-theme.json` (any file name; the theme is found by its `name`).
2. Add `"$schema": "../theme.schema.json"` for autocompletion, a `name`, a `variant`
   and the colors you want to change.
3. Set `"theme": "My Theme"` in `config.json`. Every save of either file applies at
   once.

## Override a bundled theme

A theme in `themes/` with the same `name` as a bundled one (case-insensitive)
replaces it. To tweak Dracula, for example, save `themes/dracula.json` with
`"name": "Dracula"` and only the colors you change.

## Share a theme

Send the JSON file; the other person copies it into their `themes/` folder.
`xlr8 --export-settings` also bundles every theme with your `config.json`, and
`--import-settings` installs them (see
[export and import](configuration.md#export-and-import)).
