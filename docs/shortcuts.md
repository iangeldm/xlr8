# Keyboard Shortcuts

All keyboard shortcuts in xlr8 have platform-specific defaults (designed to avoid
collisions with shell and TUI bindings) and can be customized or disabled (`null`)
in `config.json`.

## Default shortcuts

### Tabs & navigation

| Action (`config.json`) | Windows / Linux | macOS | Description |
| --- | --- | --- | --- |
| `new_tab` | `Ctrl+Shift+T` | `Cmd+T` | Open a new terminal with the default profile in the active terminal's `cwd`, in the active group (a new window of the mosaic) |
| `new_group` | `Ctrl+Shift+G` | `Cmd+Shift+G` | A new group with one terminal; the mosaic shows it |
| `new_tab_with_profile` | `Ctrl+Shift+N` | `Cmd+Shift+N` | Open the profile selector menu |
| `close_tab` | `Ctrl+Shift+W` | `Cmd+W` | Close the focused window; with the app focused (a click between the windows), the last opened one. Closes xlr8 with the last terminal |
| `reopen_closed_tab` | `Ctrl+Alt+T` | `Cmd+Shift+T` | Reopen the last closed terminal at its place, with its profile, folder, name and output (its program is not restarted) |
| `next_tab` | `Ctrl+Tab` | `Ctrl+Tab` | Switch to the next tab (wraps around) |
| `prev_tab` | `Ctrl+Shift+Tab` | `Ctrl+Shift+Tab` | Switch to the previous tab (wraps around) |
| `select_tab_1` .. `select_tab_8` | `Ctrl+1` .. `Ctrl+8` | `Cmd+1` .. `Cmd+8` | Jump directly to tab 1–8 |
| `select_tab_9` | `Ctrl+9` | `Cmd+9` | Jump to the last tab (when 9 or more tabs are open) |
| `rename_tab` | `F2` | `Cmd+Shift+R` | Rename the active tab inline (`Enter` saves, `Esc` cancels, empty restores automatic title). With the pointer over a file in Files, or while viewing the file you clicked there, `F2` renames that file |
| `toggle_sidebar` | `Ctrl+B` | `Cmd+B` | Show or hide the Sessions panel (in `"both"` and `"sidebar"` layout modes). Works wherever the keyboard is; only `tmux`, `byobu`, `vim`, `nvim`, `vi`, `less`, `man` and `more` in full screen keep the key |
| `toggle_panel` | `Ctrl+Alt+B` | `Cmd+Option+B` | Show or hide the tools panel (Files, Source Control, API and Browser) on its last tab |
| `zoom_in` | `Ctrl+=` | `Cmd+=` | Zoom the whole interface and the terminal font for this session (not saved; the browser page keeps its own zoom) |
| `zoom_out` | `Ctrl+-` | `Cmd+-` | Zoom out the interface and the terminal font |
| `zoom_reset` | `Ctrl+0` | `Cmd+0` | Back to `font.size` |
| `open_palette` | `Ctrl+Shift+P` | `Cmd+Shift+P` | Open the fuzzy command palette (actions, tabs, profiles, themes) |
| `quick_open` | `Ctrl+P` | `Cmd+P` | [Quick search](project-panel.md) in Files mode. Wins over the shells and full-screen programs; `null` gives the key back to them |
| `toggle_project_panel` | `Ctrl+Shift+J` | `Cmd+Shift+J` | Show the tools panel on its Project tab; closes it when it already shows it |
| `find_in_project` | `Ctrl+Alt+F` | `Cmd+Shift+F` | Open Files › [Search](search.md) with the field focused; a one line selection fills it. `Ctrl+Shift+F` still searches the terminal's output. With `null` the key reaches Emacs and other TUIs again |
| `split_right` | `Ctrl+Alt+D` | `Cmd+D` | Halve the focused window side by side with a new terminal (same profile and folder). `Ctrl+D` still reaches the shell |
| `split_down` | `Ctrl+Alt+S` | `Cmd+Shift+D` | Halve the focused window, one on top of the other |
| `reset_layout` | — | — | Back to the automatic tiling of the group, with equal sizes. No window closes |

`Ctrl+Alt` is `AltGr` on many keyboards: when the combination types a character (`AltGr+S` is `ś` in Polish), the character is written and the action does not run.

### Terminal & search

| Action (`config.json`) | Windows / Linux | macOS | Description |
| --- | --- | --- | --- |
| `copy` | `Ctrl+Shift+C` | `Cmd+C` | Copy selection to clipboard |
| `paste` | `Ctrl+Shift+V` | `Cmd+V` | Paste from clipboard |
| `copy_or_interrupt` | `Ctrl+C` | *(disabled)* | Copy if there is a selection, otherwise send `^C` to the shell |
| `paste_or_literal` | `Ctrl+V` | *(disabled)* | Paste the clipboard's text; with no text (an image) send `^V` to the program |
| `open_search` | `Ctrl+Shift+F` | `Cmd+F` | Open incremental search over the grid and scrollback |
| `scroll_page_up` | `Shift+PgUp` | `Shift+PgUp` | Scroll up one page (outside alternate screen) |
| `scroll_page_down` | `Shift+PgDn` | `Shift+PgDn` | Scroll down one page (outside alternate screen) |
| `scroll_top` | `Shift+Home` | `Shift+Home` | Jump to top of scrollback |
| `scroll_bottom` | `Shift+End` | `Shift+End` | Jump to bottom of scrollback |
| `prev_block` | `Ctrl+Up` | `Cmd+Up` | Select and scroll to the previous command block |
| `next_block` | `Ctrl+Down` | `Cmd+Down` | Select and scroll to the next command block |
| `select_word_left` / `select_word_right` | `Ctrl+Shift+←` / `Ctrl+Shift+→` | `Option+Shift+←` / `Option+Shift+→` | Select the output by words, from the cursor. In a shell, a running program or a full-screen TUI |
| `select_row_up` / `select_row_down` | `Ctrl+Shift+↑` / `Ctrl+Shift+↓` | `Option+Shift+↑` / `Option+Shift+↓` | The same, by rows |
| `select_row_start` / `select_row_end` | `Alt+Shift+←` / `Alt+Shift+→` | `Cmd+Shift+←` / `Cmd+Shift+→` | The same, to the edge of the row |
| `select_screen_top` / `select_screen_bottom` | `Alt+Shift+↑` / `Alt+Shift+↓` | `Cmd+Shift+↑` / `Cmd+Shift+↓` | The same, to the edge of the screen |

That selection is xlr8's, to copy with `Ctrl+Shift+C`; `Esc` or typing removes it.
A program that needs one of those keys gets it back with `null` in `keybindings`.

### Delete by word and by line

| Windows / Linux | macOS | What it does |
| --- | --- | --- |
| `Ctrl+Backspace` / `Ctrl+Del` | `Option+Backspace` / `Option+Del` | Delete a word |
| `Alt+Backspace` | `Cmd+Backspace` | Delete to the start of the line; at the start, join it with the one above |
| `Alt+Del` | `Cmd+Del` | Delete to the end of the line |

They work in the input, the code editor and xlr8's text fields. In a terminal the
line keys send what the program understands: `^U` and `^K`, or `Ctrl+Home` and
`Ctrl+End` in PowerShell and `cmd.exe` on Windows.

### Extensions

| Action (`config.json`) | Windows / Linux | macOS | Description |
| --- | --- | --- | --- |
| `open_extensions` | *(none)* | *(none)* | Open or close the [Extensions](extensions.md) view (also in the palette and the menu of `xlr8`) |

The shortcuts of an extension that is off do nothing: the key goes to the
terminal, and you can give it to another action.

### History & statistics

| Action (`config.json`) | Windows / Linux | macOS | Description |
| --- | --- | --- | --- |
| `history_search` | `Ctrl+R` | `Ctrl+R` | Fuzzy search of the command history. Only in the input editor: in classic mode, TUIs or while a command runs, `Ctrl+R` goes to the shell/app |
| `open_stats` | *(none)* | *(none)* | Open the usage statistics panel (also in the palette and the menu of `xlr8`) |
| `pause_history` | *(none)* | *(none)* | Pause / resume recording history and statistics for this session (palette) |
| `clear_history` | *(none)* | *(none)* | Empty the history (palette, asks for a second `Enter`) |
| `reset_stats` | *(none)* | *(none)* | Reset the usage statistics (palette, asks for a second `Enter`) |

### Source Control

These actions have no default combination; set one in `keybindings` (or in
Settings › Keybindings). They are also in the palette.

| Action (`config.json`) | Windows / Linux | macOS | Description |
| --- | --- | --- | --- |
| `git_commit` | — | — | Commit the message box (`Git: Commit`) |
| `git_checkout` | — | — | Open the branch picker (`Git: Checkout to…`) |
| `git_sync` | — | — | Pull, then push (`Git: Sync`); publishes a branch without upstream |
| `git_fetch` | — | — | Fetch the default remote (`Git: Fetch`) |
| `git_generate_message` | — | — | Write the commit message with the OpenRouter model (`Git: Generate Commit Message`) |
| `git_output` | — | — | Open the Git Output window (`Show Git Output`) |

Palette-only: `Git: Commit (Amend)`, `Git: Undo Last Commit`, `Git: Create
Branch…`, `Git: Pull`, `Git: Push`, `Git: Stash`, `Git: Pop Latest Stash`,
`Git: Initialize Repository`, `Git: Clone…`, `Git: Publish Repository`.

Inside the panel (fixed keys):

| Key (Windows / Linux) | macOS | Where | What it does |
| --- | --- | --- | --- |
| `Ctrl+Enter` | `Cmd+Enter` | Message box | Commit (only there) |
| `Ctrl+Z` | `Cmd+Z` | Message box | Undo (brings back the text an AI message replaced) |
| `Esc` / `Tab` | `Esc` / `Tab` | Message box | Back to the terminal |
| `↑` / `↓` (`Shift` extends) | same | File list | Move the selection |
| `Enter` | `Enter` | File list | Open the diff (a conflicted file opens with its markers) |
| `Space` | `Space` | File list | Stage or unstage the row (the selection when it is selected) |
| `Delete` | `Delete` | File list | Discard (asks first) |
| `Shift+F10` / menu key | same | File list | The row's menu |
| `Ctrl+click` / `Shift+click` | `Cmd+click` / `Shift+click` | File list | Toggle / extend the selection |

### Settings

| Action (`config.json`) | Windows / Linux | macOS | Description |
| --- | --- | --- | --- |
| `open_settings` | `Ctrl+,` | `Cmd+,` | Open the settings screen (also in the palette and the menu of `xlr8`) |
| `app_menu` | — | — | Open the menu of `xlr8`, at the top left |

### Files, code editor & diff

| Action (`config.json`) | Windows / Linux | macOS | Description |
| --- | --- | --- | --- |
| `toggle_files` | `Ctrl+Shift+E` | `Cmd+Shift+E` | Show the tools panel on its Files tab and focus the tree; closes it when it already shows Files |
| `open_changes` | `Ctrl+Shift+X` | `Cmd+Shift+X` | Show the tools panel on its Source Control tab; closes it when it already shows Source Control |
| `open_in_editor` | `Ctrl+Shift+O` | `Cmd+Shift+O` | With a file view open, open that file in the external editor at the top visible line (or the selection's); otherwise open the active tab's folder |
| `editor_save` | — | — | Save the active editor tab (also `Ctrl+S` / `Cmd+S` inside the editor) |
| `editor_save_all` | — | — | Save all modified editor tabs (also `Ctrl+Shift+S` / `Cmd+Shift+S` inside the editor) |
| `editor_close_tab` | — | — | Close the active editor tab (also `Ctrl+W` / `Cmd+W` inside the editor) |
| `editor_find_replace` | — | — | Open Find and Replace in the editor (also `Ctrl+H` / `Cmd+Option+F` inside the editor) |
| `editor_toggle_comment` | — | — | Toggle line/block comment (also `Ctrl+/` / `Cmd+/` inside the editor) |
| `files_new_file` | — | — | Start creating a new file in the Files panel (palette / configurable) |
| `files_new_folder` | — | — | Start creating a new folder in the Files panel (palette / configurable) |
| `editor_next_problem` | — | — | Jump to the next diagnostic in the active file (also `F8` inside the editor) |
| `editor_prev_problem` | — | — | Jump to the previous diagnostic in the active file (also `Shift+F8` inside the editor) |
| `editor_toggle_problems` | — | — | Open or close the Problems tray (also `Ctrl+Shift+M` / `Cmd+Shift+M` inside the editor) |
| `editor_format` | — | — | Format the active document via stdin/stdout (also `Shift+Alt+F` / `Shift+Option+F` inside the editor) |
| `editor_run_linter` | — | — | Run the detected CLI linter on the active file (palette / Problems tray Refresh button) |
| `editor_trigger_completion` | — | — | Open the local word-completion popup (also `Ctrl+Space` inside the editor) |
| `editor_edit_color` | — | — | Open the palette on the color at the cursor |
| `editor_fold` | `Ctrl+Shift+[` | `Cmd+Option+[` | Fold the innermost block around the cursor |
| `editor_unfold` | `Ctrl+Shift+]` | `Cmd+Option+]` | Unfold the folded block at the cursor |
| `editor_fold_all` | — | — | Fold every block (palette) |
| `editor_word_wrap` | — | — | Break long lines at the edge of the view, or not (also `Alt+Z` / `Option+Z` inside the editor) |
| `editor_unfold_all` | — | — | Unfold every block (palette) |
| `viewer_toggle_preview` | — | — | SVG, Markdown and HTML: toggle preview/code or open HTML Live Preview (also `Ctrl+Shift+V` / `Cmd+Shift+V` inside a file view; in a terminal those keys still paste) |
| `viewer_toggle_details` | — | — | Images and PDF: the details panel (also `Ctrl+Shift+I` / `Cmd+Shift+I` there) |
| `viewer_zoom_fit` | — | — | Images and PDF: fit (also `Ctrl+0` / `Cmd+0` there) |
| `viewer_zoom_actual` | — | — | Images and PDF: 100 % (also `Ctrl+1` / `Cmd+1` there) |

With an image or a PDF focused (in a diff, both sides move together; there is no
PDF search there):

| Key (Windows / Linux) | macOS | What it does |
| --- | --- | --- |
| `Ctrl+wheel`, `Ctrl+=` / `Ctrl+-` | `Cmd+wheel`, `Cmd+=` / `Cmd+-` | Zoom (the font size does not change) |
| `Ctrl+0` / `Ctrl+1` | `Cmd+0` / `Cmd+1` | Fit / 100 % |
| Arrows | same | Move the image or scroll the pages |
| `PageUp` / `PageDown`, `Home` / `End` | same | PDF: previous / next, first / last page |
| `Ctrl+C` | `Cmd+C` | Copy the selected PDF text, or the selected detail |
| `Ctrl+F` | `Cmd+F` | Search the PDF text |

Inside the code editor and diff view these keys work directly when focused:

| Key (Windows / Linux) | macOS | What it does |
| --- | --- | --- |
| `Ctrl+S` / `Ctrl+Shift+S` | `Cmd+S` / `Cmd+Shift+S` | Save active file / save all modified files |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | same | Next / previous internal editor tab |
| `Ctrl+W` | `Cmd+W` | Close active editor tab (asks if unsaved) |
| `F8` / `Shift+F8` | same | Next / previous diagnostic in the active file |
| `Ctrl+Shift+M` | `Cmd+Shift+M` | Toggle the collapsible Problems tray |
| `Shift+Alt+F` | `Shift+Option+F` | Format active document via stdin/stdout |
| `Ctrl+Space` | same | Trigger local word completion popup |
| `Ctrl+Shift+[` / `Ctrl+Shift+]` | `Cmd+Option+[` / `]` | Fold / unfold at the cursor (on layouts that type `[` with `AltGr`, rebind them or click the chevrons) |
| `Alt+Z` | `Option+Z` | Word wrap on or off |
| `Ctrl+V` / `Ctrl+Shift+V` | `Cmd+V` / `Cmd+Shift+V` | `.env` files: show the hidden values (`Ctrl+V` pastes once they show) / show or hide them |
| `Ctrl+F` | `Cmd+F` | Find in the file or diff |
| `Ctrl+H` | `Cmd+Option+F` | Find and Replace in an editable file (`Tab` switches fields, `Enter` replaces one, `Ctrl+Alt+Enter` / `Cmd+Option+Enter` replaces all) |
| `F3` / `Shift+F3`, `Enter` / `Shift+Enter` in Find | same | Next / previous match |
| `Ctrl+G` | `Cmd+L` | Go to line (`Cmd+G` is "find next" on macOS) |
| `Ctrl+Z`, `Ctrl+Y` / `Ctrl+Shift+Z` | `Cmd+Z`, `Cmd+Shift+Z` | Undo / redo |
| `Ctrl+C`, `Ctrl+X`, `Ctrl+V`, `Ctrl+A` | `Cmd+C`, `Cmd+X`, `Cmd+V`, `Cmd+A` | Copy, cut, paste, select all |
| `Ctrl+/` | `Cmd+/` | Toggle line or block comment |
| `Tab` / `Shift+Tab` | same | Indent / unindent line or selection |
| `Alt+↑` / `Alt+↓`, `Shift+Alt+↓` | `Option+↑` / `Option+↓`, `Shift+Option+↓` | Move line(s) up/down; duplicate line(s) |
| `Ctrl+←/→`, `Home`/`End`, `Ctrl+Home`/`Ctrl+End` | `Option+←/→`, `Home`/`End`, `Cmd+Home`/`Cmd+End` | Move by word, smart line start/end, document start/end (`Shift` selects) |
| `F7` / `Shift+F7`, `]` / `[` | same | Next / previous hunk (diff) |
| `Alt+V` | `Option+V` | Switch the diff between inline and side by side |
| `Esc` | `Esc` | Close Find/Replace or Go to line; clear selection in the editor; close read-only/diff view |

In the file tree: `↑`/`↓` move, `→` expands, `←` collapses or goes to the parent,
`Enter` opens, `Ctrl+Alt+F` (`Cmd+Shift+F`) searches in the project and `Esc` there comes back to the tree, `F2` renames inline (also right after clicking a file, or with the pointer over one), `Delete` moves to trash, `Shift+Delete` deletes
permanently (with confirmation), `Shift+F10` or the Menu key opens the context menu,
and dragging a row moves files or folders into another folder or the root.

The command palette also has `Open Folder in Editor`, `Reveal Current Folder`,
`Diff: Toggle Inline/Side by Side`, `Editor: …`, and `Files: New File` / `Files: New Folder`.

### API client

| Action | Windows / Linux | macOS | Notes |
| ------ | --------------- | ----- | ----- |
| `api_send` | `Ctrl+Enter` | `Cmd+Enter` | Only with the focus in an endpoint window; elsewhere the key is not taken. |
| `toggle_api_panel` | `Ctrl+Shift+A` | `Cmd+Shift+A` | The API tab of the tools panel. |

### SQL client

| Action | Windows / Linux | macOS | Notes |
| ------ | --------------- | ----- | ----- |
| `sql_run` | `Ctrl+Enter` | `Cmd+Enter` | Selection or statement at the cursor; only in a query window. |
| `sql_run_all` | `Ctrl+Shift+Enter` | `Cmd+Shift+Enter` | Only in a query window, where it replaces maximizing. |
| `toggle_sql_panel` | | | The SQL tab of the tools panel; no default shortcut. |

## Remote

| Action | Windows / Linux | macOS | Notes |
| ------ | --------------- | ----- | ----- |
| `remote_stop` | (none) | (none) | Turns [Remote](remote.md) off and cuts the phone's connection. |

In an endpoint window `Esc` cancels the request in flight, closes the history
or leaves the field. In the API tree: arrows, `Enter` opens, `F2` renames,
`Del` deletes.

### Session

| Action (`config.json`) | Windows / Linux | macOS | Description |
| --- | --- | --- | --- |
| `open_browser` | `Ctrl+Shift+B` | `Cmd+Shift+B` | Show the tools panel on its Browser tab (or close it when it already shows the browser); it opens on the active terminal's local server, or with the address field ready. Works inside the page too. With `browser.embedded: false`: opens the detected server in the system browser, or a menu with `Open port…`. Palette: `Open Port or URL in Browser…` goes to the address field |
| `clear_saved_session` | none | none | Delete the saved session (`session.json` and the saved output). The current tabs are saved again on the next change. Also in the palette (`Clear Saved Session`) |

In the browser's address field: type a port (`3000`), a URL, a host or a
search; `Enter` opens, `Esc` leaves, `←`/`→`/`Home`/`End` move,
`Backspace`/`Delete` erase, `Ctrl+A` (`Cmd+A`) selects all, the paste shortcut
pastes.

Inside the page (it has the keyboard): `Ctrl+L` (`Cmd+L`) goes to the address
field, `Ctrl+Shift+B` (`Cmd+Shift+B`) closes the panel, `F12` opens DevTools,
`F5` or `Ctrl+R` (`Cmd+R`) reloads, `Ctrl+=`/`Ctrl+-` zoom. A click anywhere
else in xlr8 gives the keyboard back to the terminal.

The palette has the `Browser: …` commands (Float / Dock, Reload, Open
DevTools, Next Viewport, Zoom In/Out/Reset, Copy URL, Open Page in System
Browser, Clear Data and Reload) and `Files: Float / Dock Files and Source Control`.

With `browser.embedded: false`, in the Browser menu: `↑`/`↓` move, `Enter`
opens the selected URL (or the typed port), digits go to `Open port…`,
`Backspace` deletes one, `Esc` closes.

## Modal & mouse interactions

- **Mosaic (v0.17.0):** the active group's terminals (and its file or diff
  window) show side by side. A click on a window focuses it (lighter border); a click
  between the windows gives the focus to the app: keys go to no terminal and
  `close_tab` closes the last opened window. Drag a window by its header to
  move it (it follows the pointer, faded, and the others slide); drag a gutter
  between windows to resize; the header's buttons maximize (restore) and close. `Ctrl+Shift+Enter` (`Cmd+Shift+Enter`, `toggle_maximize_pane`) does the same from the keyboard. Maximized is a mode of the session (see [sessions](sessions.md#maximized-windows)).
  Opening a file or a change opens its window (one for files, one for diffs
  per group; another file replaces it); its viewer bar has maximize and
  close, `Esc` closes it.
- **Side panels:** right click on a panel's header, or on a tab of the tools panel, to
  move it to the other side, float it, open it in a window, merge or split the panels,
  or close it. Drag a panel's edge, where a grip shows, to resize it.
- **Groups:** the Sessions panel lists each group under its header; a click
  on the header shows the group, `+` on hover adds a terminal, right click
  offers New terminal and Close group; the panel's group button (or
  `Ctrl+Shift+G`) creates a group.
- **Sessions:** right click on a session (Sessions row or top tab) for Rename,
  Duplicate, Restart, Move up / down, Copy path, Open folder, Close and Close
  others.
- **Status line:** a click on the folder opens its menu: **Open in file manager**
  (selected, so `Enter` opens it), **Copy path** and the installed editors.
- **Scroll to bottom:** the round button over the input of the focused terminal,
  shown while the view is scrolled up. `scroll_bottom` does the same.

- **Quick search:** `↑`/`↓` move, `Enter` runs, `Esc` or a click outside closes,
  the wheel scrolls. `Tab` moves to the buttons and back, `←`/`→` between them.
  `>` in an empty field switches to Actions, `!` to Run. `Ctrl+Enter`
  (`Cmd+Enter`) runs a command in a new terminal. See
  [Quick search and Project panel](project-panel.md).
- **Tab bar & sidebar:**
  - Left click activates a tab; middle click or `×` closes it immediately.
  - Double click on a tab renames it inline (`Enter` commits, `Esc` cancels).
  - Drag horizontally in the tab bar or vertically in the sidebar to reorder tabs: the dragged one follows the pointer, faded, and the others slide.
  - Scroll with the mouse wheel over an overflowing tab bar or sidebar list.
  - Click `+` to open a default-profile tab; click `▾` or right-click `+` to pick a profile.
  - Drag the right edge of the sidebar to resize (`160..=480` px logical, up to 45 % of window width).
- **Search bar:** `Enter` / `Shift+Enter` for older/newer match, `Alt+C` / `Option+C`
  for case sensitivity, `Alt+R` / `Option+R` for regex, `Esc` to close.
- **Built-in input editor (when at prompt in blocks mode):**
  - `Enter` executes, `Shift+Enter` inserts a newline (inverted when `editor.submit_on_enter: false`).
  - `Ctrl+←/→` (`Option+←/→` on macOS) moves by word; `Ctrl+Backspace`/`Ctrl+Delete` (`Option+Backspace` on macOS) deletes by word; `Home`/`End` jumps to line start/end.
  - `Shift+arrows`, `Ctrl+A` (`Cmd+A`), mouse click/drag, double-click (word) and triple-click (line) select text.
  - `Ctrl+C`/`X`/`V` (`Cmd+C`/`X`/`V`) copy, cut and paste (multiline supported); `Ctrl+Z` / `Ctrl+Y` or `Ctrl+Shift+Z` (`Cmd+Z` / `Cmd+Shift+Z`) undo/redo.
  - `"` and `'` insert the pair; the same quote again steps over the closing one; with text selected they wrap it; `Backspace` or `Delete` on an empty pair removes both. See `editor.auto_close_quotes`.
  - A line wider than the panel scrolls sideways with the cursor; the wheel scrolls an input taller than `editor.max_height_lines`.
  - `↑`/`↓` on the first/last line walks the history while preserving your current draft: first this tab's session commands (failed ones included), then the persistent history by most recent use.
  - **Ghost text:** typing the start of a command from the history shows the rest in muted text. `→` or `End` accept it all; `Ctrl+→` (`Option+→` on macOS) accepts the next word. Without ghost text these keys move the cursor as usual.
  - **`Tab` completion:** one candidate is inserted; with several, their common prefix is inserted and a popup opens. Candidates: history commands and `PATH` executables for the command, files and folders for arguments, git subcommands and branches, `npm`/`pnpm`/`yarn`/`bun` scripts, `make` targets and `cargo` subcommands and aliases. In the popup, `Tab`/`↓` and `Shift+Tab`/`↑` move, `Enter` accepts without running, `Esc` closes, a click accepts, typing refilters.
  - **`Ctrl+R`:** fuzzy history search, prefilled with the editor text. `↑`/`↓` (or `Ctrl+R` again) move, `Enter` puts the command in the editor without running it, `Esc` restores your draft.
- **Stats screen:** `Tab` / `Shift+Tab` change the section (Overview, Commands, AI), `←`/`→` the tab in AI (Usage, Models, Tasks); `Esc` or `×` closes it; mouse wheel, `↑`/`↓`, `PgUp`/`PgDn`, `Home`/`End` scroll.
- **Settings screen:** `Esc` or `×` closes it (after closing an open dropdown, edit or
  confirmation first); `Ctrl+Tab` / `Ctrl+Shift+Tab` change category; `Ctrl+F`
  (`Cmd+F`) focuses the search; the mouse wheel, `↑`/`↓`, `PgUp`/`PgDn` and
  `Home`/`End` scroll. Dropdowns take `↑`/`↓`, `Enter` and `Esc`. In the
  `config.json` page, `Ctrl+S` (`Cmd+S`) saves and the usual editor keys apply.
- **Command blocks:** click a block header to select it; hover or select to reveal quick actions (copy command, copy output, re-run, collapse/expand).
- **Code editor LSP & Snippets (v1.4.0):**
  - `Ctrl+Space` — trigger unified completion popup (snippets + LSP + local words); `Tab`/`Enter` accepts (expanding tabstops or applying atomic auto-import), `Esc` closes.
  - `Tab` / `Shift+Tab` / `Esc` (during snippet expansion) — jump to next/previous tabstop or end the tabstop session.
  - `F12` — Go to Definition (`Editor: Go to Definition` in palette).
  - `Alt+←` — Navigate back to the previous location on the definition jump stack.
  - `Ctrl+Shift+I` (`Cmd+Shift+I` on macOS) — Show LSP hover type and documentation card.
  - `Ctrl+.` (`Cmd+.` on macOS) — Request on-demand Quick Fixes (`Editor: Quick Fix` in palette).
  - Palette: `Editor: Restart Language Server`, `Editor: Stop All Language Servers`, `Editor: Manage Snippets`.

## Customizing shortcuts

The `Keybindings` page of the settings screen lists every action with its
combination on this OS. `Redefine` waits for the next combination you press
(`Esc` cancels, `Backspace` disables the action); keys without a modifier are
refused except `F1`–`F24`. A combination already in use shows `Used by …` with
`Reassign` (the other action is disabled) or `Cancel`. Changes go to the section
of your OS (`windows`, `linux` or `macos`), or to the general map with `Apply to
all platforms`; `↺` removes an override. You can also edit the file:

Edit `"keybindings"` in `config.json` (changes apply on save). Use `null` to disable
an action, and `windows`, `linux`, or `macos` sections for OS-specific overrides:

```json
{
  "$schema": "./config.schema.json",
  "version": 1,
  "keybindings": {
    "new_tab": "ctrl+t",
    "copy_or_interrupt": null,
    "macos": {
      "new_tab": "cmd+t"
    }
  }
}
```

If two actions are bound to the same combination, the higher-priority action keeps the
binding and xlr8 reports a warning toast and log entry.
