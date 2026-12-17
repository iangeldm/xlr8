# Design system

xlr8's interface is drawn by its own GPU toolkit. Since v0.13.0 (SPEC 12) every
surface takes its measures from `src/ui/design.rs`, its motion from `src/ui/anim.rs`,
its colors from the theme's resolved `ui` tokens (`resolve_ui`, see [themes](themes.md))
and its parts from the shared components of `src/ui/widgets.rs`. A surface never picks
its own sizes or colors: a grep in the SPEC 12 spec checks it.

## Direction

The terminal content is the hero; the interface recedes around it. xlr8 Dark and
Light (v1.5.0) use pure neutral greys and one blue, `#61a4ff`: a black (white) stage
for content, one surface grey for bars, panels and popups, one fill and one border
(see the [palette](themes.md#xlr8-dark-and-light-palette)).
Nothing is a card by default: blocks are separated by space and a hairline, panels by
a hairline border. No colored side stripes on list items, no shadows, no Unicode marks
as icons.

`appearance.density`, `corner_radius` and `ui_font_size` (v1.5.0) are resolved when
the configuration loads (`design::Shape`); read heights through `metric_*()`, radii
through `radius_*()` and type through `Painter::styled`.

All measures are in logical pixels; `Design::px` (and `Painter::s`, which rounds)
multiplies them by `ui_scale` × the window's scale factor.

## Spacing

Base 4: `SPACE = [0, 2, 4, 8, 12, 16, 24, 32]`. Gaps, paddings and margins are steps of
it: 8 between a chip and the next, 12 around a block, 16 inside a toast, 24 in a dialog.

## Radii and borders

| Token | Value | Use |
| --- | --- | --- |
| `RADIUS_SM` | 4 | keycaps, badges, small hover pills |
| `RADIUS_MD` | 6 | buttons, fields, list rows, tabs |
| `RADIUS_LG` | 10 | popups, menus, dialogs |
| `radius_pill(h)` | `h / 2` | chips, switches, the direct-mode strip |
| `BORDER_HAIRLINE` | 1 | borders and separators (never thinner than one physical pixel) |
| `FOCUS_RING` | 2 | keyboard focus ring, in `focus` |

## States

Hover is a solid `fill` and pressed a solid `border` (`Painter::hover_fill`,
`Interaction::tint`); only colored buttons still tint with their text color, and
toggled or unfocused-selected rows with `foreground` at 14 %. A hovered button or icon also turns `accent` (`widgets::state_color`,
`widgets::bar_button`), so the control in use reads at a glance. Selected list rows and blocks use `accent_soft` (a neutral grey in
xlr8 Dark); disabled text is `foreground` at 38 %. Text fields are a `fill` well with a hairline. A focus ring appears only when focus
came from the keyboard (`Ctrl+F` in settings), never on a click; the input editor has
none.

## Elevation

| Level | Surface | Border | Scrim | Used by |
| --- | --- | --- | --- | --- |
| 0 | grid background | — | — | the terminal and the command blocks |
| 1 | `surface` | hairline, as a separator | — | title bar, sidebar, status bar, settings |
| 2 | `surface_elevated` | hairline | — | popups, menus, tooltips, toasts, block actions |
| 3 | `surface_overlay` | hairline | `scrim` at 50 % | palette, welcome |

Elevation is declared once, by the border on a lighter surface: no shadows (on the
near-black default they do not read, and a border under a soft shadow looks like a
card). The `shadow` theme token is kept for compatibility.

## Command blocks

Blocks span the view without a surface or radius. They are separated by 16 px of space
with a hairline in the middle of the gap, and their content is inset 24 px. The selected
block is an `accent_soft` tint; the sticky header is the background with a hairline under
it. Status is an icon badge (check, or cross with the exit code), never a colored side
stripe.

## Layout

The top bar holds the tabs (when the Sessions panel is closed in `"both"`) and, at its
right, the navigation: Sessions, Files, Source Control, Stats, Browser and, after a divider,
Settings, each a square icon button drawn selected while its panel or view is open.
Sessions, Files and Source Control are side panels (`src/ui/dock.rs`): each docks at the left
or the right, several open side by side from the window edge inward, each with a
header (icon, title, the move-to-other-side, float and close buttons), a search field
and a hairline on its inner edge, which resizes it. They run from the top bar to the
bottom of the window. The status line (shell logo and profile, folder and path, git)
sits under the terminal, between the panels, on `surface` under a hairline. The
mosaic's windows sit on `surface` too, each with a hairline `border` (a lighter
gray on the focused one); panel
section titles are uppercase, semibold, `text_muted`. Stats is
a view in the terminal's place, like Settings: a navigation column and a scrolling
page whose every value has a tooltip.

## Sessions

Each session is a 52 px row: the official logo of what runs (the agent or tool of the
running command, else the shell) at 20 px in a 28 px slot, in its own colors, with no
disc or ring; the profile's icon when there is no logo. The activity dot sits on its
corner; the title (`LABEL`, `LABEL_STRONG` when active) over a sublegend (the git
branch with its icon, else the directory). `+` in
the header opens the menu of every profile. The active row is
`selection_background` (deep blue), with no border.

## Type

The system sans font (`UiFont::Sans`), weights from `fontdb` (the closest available when
the system font lacks one). Line heights are multiples of 4.

| Style | Size | Weight | Line | Use |
| --- | --- | --- | --- | --- |
| `HEADING` | 22 | Semibold | 28 | page titles of full-window screens |
| `TITLE` | 16 | Semibold | 24 | titles of panels and dialogs |
| `BODY` | 14 | Regular | 20 | rows, options, content (`BODY_MEDIUM`, `BODY_STRONG`) |
| `LABEL` | 13 | Medium | 20 | tabs, buttons, block headers (`LABEL_STRONG`) |
| `CAPTION` | 12 | Regular | 16 | metadata, shortcuts, status bar (`CAPTION_MONO`) |
| `MONO` | 14 | Regular | 20 | commands, paths, values (`UiFont::Mono`) |

The terminal font defaults to 16 px at 1.3 line height. A style a font family lacks
(bold or italic of a variable font) is synthesized in that family, never taken from a
proportional fallback.

## Icons

Lucide, in three optical sizes: `ICON_SM` 14 (chips, captions, tabs), `ICON_MD` 18
(buttons, rows), `ICON_LG` 32 (empty states, welcome). Tool logos (`src/ui/brands.rs`)
are the tools' official artwork, packed as up to 24 color layers with a dark and a
light variant (`scripts/brands.py`), drawn at the same sizes in their own colors.

## Logo

The xlr8 logo is a pixel `>_` prompt (a blue chevron of 6 × 9 cells and a light
underscore) on a black rounded tile (`assets/logo/`, drawn from its cell grid by
`scripts/logo.py`; `xlr8-source.png` is the original artwork). Web and social assets
are in `assets/logo/web/` and `assets/logo/social/`. It appears as the
window and taskbar icon (64 px RGBA), the Windows executable icon (`xlr8.ico`, embedded
by `build.rs`) and 64 px (`LOGO_HERO`) on the welcome screen; the top bar has no
logo. The atlas is one
channel, so the interface draws it as up to 64 color layers (`src/ui/logo.rs`),
rasterized once per size. Do not recolor, outline or redraw it; the interface accent
stays blue.

## Chrome heights

Title bar 40, status line 28, list row 32, compact row (popups, menus) 28, button 28,
text field 32. Other component measures (tab widths, dialog widths, the resize border,
the scrollbar…) are named constants at the end of `design.rs`.

## Motion

| Token | Duration | Use |
| --- | --- | --- |
| `FAST` | 90 ms | hover, press, overlay exits, smooth scroll |
| `BASE` | 160 ms | popups and dialogs appearing, tabs reordering |
| `SLOW` | 240 ms | panels, the sliding tab indicator |
| `CURSOR` | 80 ms | smooth cursor |

Entrances ease out (`ease_out_cubic`), exits ease in, moves ease in and out. Overlays
appear with a fade and a 4 px rise and leave with a fade. `ui.animations`:

- `"on"`: everything above.
- `"reduced"`: only fades, at most 90 ms; no movement, no smooth scroll or cursor.
- `"off"`: everything instant.

Nothing animates at rest: there is no spinner and no looping animation; a copied check
mark goes back with one scheduled wakeup.

## Components

All in `src/ui/widgets.rs`:

- **Buttons**: primary (`accent`, text in `on_accent`), secondary (raised with a
  hairline), ghost, danger (`error`), and the square icon button.
- **Chip**: a pill on `chip_background` with an optional icon and a `CAPTION` label in
  `chip_text` (cwd, last command status) or `chip_branch` (branch).
- **Badge**: an icon and an optional label in its tone's color over a 14 % tint of it
  (check; cross and `2`).
- **Heatmap**: a year of daily values as weeks × weekdays, empty days in `border`, the
  rest in four steps of `accent` (Stats).
- **Keycap** / **keycaps**: one key, or a whole `Ctrl+Shift+P` shortcut.
- **Switch**, **text field** (with the edit caret and select-all) and **focus ring**.
- **List row**: `accent_soft` when selected, the hover/press overlay otherwise.
- **Tooltip**: level 2, `CAPTION`, fading in.
- **Empty state**: a 32 px icon, a title and a hint; no images.
- **Scrollbar**: one for the grid, the blocks, the palette, the popups, the settings and
  the statistics (`src/ui/scrollbars.rs`): 4 px at rest, 8 px hovered, the thumb drags,
  a press on the track moves one page, and it hides 1 s after the last scroll.

Screenshots of every surface before and after SPEC 12, in both xlr8 themes and at
scales 1.0 and 1.5, are in [`docs/images/spec-12/`](images/spec-12/).
