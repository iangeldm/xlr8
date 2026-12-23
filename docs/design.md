# Design system

xlr8's interface is drawn by its own GPU toolkit. Since v0.13.0 (SPEC 12) every
surface takes its measures from `src/ui/design.rs`, its motion from `src/ui/anim.rs`,
its colors from the theme's resolved `ui` tokens (`resolve_ui`, see [themes](themes.md))
and its parts from the shared components of `src/ui/widgets.rs`. A surface never picks
its own sizes or colors: a grep in the SPEC 12 spec checks it.

## Direction

The terminal content is the hero; the interface recedes around it. xlr8 Dark and
Light use pure neutral greys and one blue, `#61a4ff`. Since v1.10.0 the stage, the bars
and the panels are the same black (white), and a **single grey** (`#0e0e0e`, `#f0f0f0`)
marks whatever stands out of it: what is selected, fields, chips, menus and dialogs
(see the [palette](themes.md#xlr8-dark-and-light-palette)).
Nothing is a card by default, and things are told apart by space and fill, not by lines. No colored side stripes on list items, no shadows, no Unicode marks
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
| `BORDER_HAIRLINE` | 1 | the few lines left (never thinner than one physical pixel) |
| `FOCUS_RING` | 2 | keyboard focus ring, in `focus` |

### Where a grey line is allowed

`Painter` leaves out every border and separator in the `border` color unless the caller
asks for it with `with_lines`. Only these do:

- the frames of the mosaic's windows, and the line under their header;
- the frame around the whole Settings and Stats views (`Painter::view_frame`);
- the line between a terminal and its command field, and between an API request and its
  response;
- the guides of the trees (Files, API, Sessions);
- the tables and rules of a Markdown document;
- the resize handle while it is under the pointer.

A new surface gets none: give it the grey fill or space.

## States

Hover is a solid `fill` and pressed a solid `border` (`Painter::hover_fill`,
`Interaction::tint`); only colored buttons still tint with their text color, and
a fill on a popup of its same grey is drawn 7 % lighter. A hovered button or icon also turns `accent` (`widgets::state_color`,
`widgets::bar_button`), so the control in use reads at a glance. Everything selected uses `accent_soft`, focused or not: session, file, change, tab and
block. Disabled text is `foreground` at 38 %. Text fields are a `fill` well. A focus ring appears only when focus
came from the keyboard (`Ctrl+F` in settings), never on a click; the input editor has
none.

## Elevation

| Level | Surface | Border | Scrim | Used by |
| --- | --- | --- | --- | --- |
| 0 | grid background | — | — | the terminal and the command blocks |
| 1 | `surface` | — | — | title bar, sidebar, status bar, settings |
| 2 | `surface_elevated` | — | — | popups, menus, tooltips, toasts, block actions |
| 3 | `surface_overlay` | — | `scrim` at 50 % | palette, welcome |

Elevation is declared once, by a lighter surface: no borders and no shadows (on black
they do not read). The `shadow` theme token is kept for compatibility.

## Command blocks

Blocks span the view without a surface or radius. They are separated by 16 px of space,
and their content is inset 24 px. The selected
block is an `accent_soft` tint; the sticky header is the background. Status is an icon badge (check, or cross with the exit code), never a colored side
stripe.

## Layout

The top bar starts with `xlr8`, which opens the menu of the app, followed by what is in use
(`xlr8 / Claude Code`) or, when the Sessions panel is closed in `"both"`, by the tabs. Its
rows have an icon, a name and the configured shortcut, and mark the panels that are open; a
dot on `xlr8` tells that a device is connected to Remote. At its right only the update button
and those of the window are left. In every menu, what deletes is red text and icon, and a red
strip with white text while pointed at.
Sessions and the tools are side panels (`src/ui/dock.rs`): each docks at the left or the
right, or both merge in one. A header shows only its title or its tabs (icons, no text)
and the buttons that create something; moving, floating, merging and closing are in its
right-click menu. The inner edge resizes it. They run from the top bar to the
bottom of the window. The status line (shell logo and profile, folder and path, git)
sits under the terminal, between the panels, on `surface`. The mosaic's windows sit on
`surface` too, each with a hairline `border` (a lighter gray on the focused one). Stats is
a view in the terminal's place, like Settings: a navigation column and a scrolling
page whose every value has a tooltip.

## Sessions

Each session is a 52 px row: the official logo of what runs (the agent or tool of the
running command, else the shell) at 20 px in a 28 px slot, in its own colors, with no
disc or ring; the profile's icon when there is no logo. The activity dot sits on its
corner; the title (`LABEL`, `LABEL_STRONG` when active) over a sublegend (the git
branch with its icon, else the directory). `+` in
the header opens the menu of every profile. The active row is `accent_soft`. The files,
diffs and endpoints of a session hang from it with guides, in compact rows that fold
under its count. A row's buttons never move while the pointer is on the row.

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

Lucide with a 1.5 stroke (2 is its default), in three optical sizes: `ICON_SM` 14 (chips,
captions, tabs), `ICON_MD` 16 (buttons, rows), `ICON_LG` 32 (empty states, welcome).
`scripts/icons.py` builds the font from the names in `src/ui/icons.rs`. Every button that
is only an icon has a tooltip that says what it does, with its shortcut if it has one.
Files and folders use the Symbols theme (`scripts/file_icons.py`), 16 px. Tool logos (`src/ui/brands.rs`)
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
| `FAST` | 90 ms | hover, press, smooth scroll |
| `BASE` | 160 ms | popups and dialogs appearing, tabs reordering |
| `SLOW` | 240 ms | panels, the sliding tab indicator |
| `CURSOR` | 80 ms | smooth cursor |

Entrances ease out (`ease_out_cubic`), moves ease in and out. Overlays appear with a fade
and a 4 px rise and **close at once**: nothing of them is drawn on the next frame. `ui.animations`:

- `"on"`: everything above.
- `"reduced"`: only fades, at most 90 ms; no movement, no smooth scroll or cursor.
- `"off"`: everything instant.

Nothing animates at rest: there is no spinner and no looping animation; a copied check
mark goes back with one scheduled wakeup.

## Components

All in `src/ui/widgets.rs`:

- **Buttons**: primary (`accent`, text in `on_accent`), secondary (`fill`), ghost,
  danger (`DANGER`, `#c9312b`), and the square icon button.
- **Destructive menu item**: white text and icon on a red strip, in every menu
  (`MenuItem::danger`). One that can be undone from the system, like **Move to
  Trash**, is red text and icon with no fill (`MenuItem::caution`). An icon button that destroys turns red under the pointer.
- **Chip**: a pill on `chip_background` with an optional icon and a `CAPTION` label in
  `chip_text` (cwd, last command status) or `chip_branch` (branch).
- **Badge**: an icon and an optional label in its tone's color over a 14 % tint of it
  (check; cross and `2`).
- **Heatmap**: a year of daily values as weeks × weekdays, empty days in `border`, the
  rest in four steps of `accent` (Stats). A day grows from 10 to 16 px to fill its module.
- **Stats module** (`src/ui/stats/modules.rs`): a level 1 card with a title, a note, its
  content and a tooltip; the border turns `accent` under the pointer. They tile on a grid of
  12 columns, one per row under 720 px, and the modules of a row share its height.
- **Ring**: a share of a circle over a full one in `border`, rasterized into the glyph atlas
  in 200 steps: no shader of its own. **Meter**: a horizontal bar of the same idea.
- **Editor logo**: the official one, trimmed by `scripts/brands.py` to one optical box, with
  its variant for light or dark backgrounds. Without a logo we may ship, `Icon::FileCode`.
- **Keycap** / **keycaps**: one key, or a whole `Ctrl+Shift+P` shortcut.
- **Switch**, **text field** (with the edit caret and select-all) and **focus ring**.
- **List row**: `accent_soft` when selected, the hover/press overlay otherwise.
- **Tooltip**: level 2, `CAPTION`, fading in.
- **Empty state**: a 32 px icon, a title and a hint, centered in the area under the header;
  no images.
- **Scrollbar**: one for the grid, the blocks, the palette, the popups, the settings and
  the statistics (`src/ui/scrollbars.rs`): always 4 px, in a band of 8 px that takes the
  pointer; the thumb drags, a press on the track moves one page, and it hides 1 s after
  the last scroll.
- **Resize handle** (`widgets::resize_handle`): one for every edge that resizes (panels,
  terminals, browser, commit graph, problems, API). Invisible at rest; under the pointer, a
  thin `border` line with a 9 × 28 px grip of three lines in its middle.

## The web app

Remote (`website/src/features/remote/`) follows the same rules with the computer's theme:
black bars, one grey, no borders, Lucide at 1.5 and the same file icons. On a phone every
target is at least 40 px; what is used less waits behind **More** with its name.

Screenshots of every surface before and after SPEC 12, in both xlr8 themes and at
scales 1.0 and 1.5, are in [`docs/images/spec-12/`](images/spec-12/).
