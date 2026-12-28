# Changelog

All notable changes to this project are documented here.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.16.1] - 2026-12-27

xlr8 takes half the memory at rest, draws only what changes, and Source Control answers at once ([SPEC 43](specs/43-optimizacion-de-consumo-y-source-control.md)). No new options, and it looks the same. Measured on Windows ([figures](docs/PERFORMANCE.md)); the [manual tests](docs/manual-tests.md) on Linux and macOS are still pending.

### Changed

- **Stage, unstage, discard and commit show in the list as you click**, and git does the work behind. If it fails, the list goes back and one notice says why. A failed commit gives its message back, and **Restore Message** recovers it if you had already written another.
- **Git confirms sooner.** Staging a file went from 2.0 s to 0.2 s and a commit from 2.3 s to 0.5 s, in a repository with 200 changed files.
- **You do not have to wait between actions.** Several hunks can be staged one after another, and a push or a fetch no longer holds the rest. If an action fails, the ones waiting behind it do not run.
- Commit & Push are two actions: if the push fails, the commit stays.
- The graph keeps its rows, scroll and open commits while it is read again.
- **Memory at rest: from 246 to 128 MB.** Closing the SQL windows, the SSH tabs, a large file or Settings gives memory back to the system, and so does hiding the browser on Windows, without loading its page again.
- **Less GPU and CPU.** Only the part of the window that changes is drawn: moving the mouse over the files takes a third of the CPU, and scrolling and dragging a divider about a third less.
- At rest, the usage meter of the status bar no longer counts its own work.

### Fixed

- Sync pushes only when something is left to push.
- The details of the browser extension count its processes with the panel hidden.

## [1.16.0] - 2026-12-26

Nine features are now optional ([SPEC 42](specs/42-extensiones.md)): turn on the ones you use. Built and tested on Windows; the [manual tests](docs/manual-tests.md) on Linux and macOS are still pending.

### Added

- **Extensions**, a view with an icon in the top bar, also in the menu of `xlr8`, the palette and the `open_extensions` action. It turns on and off the API client, the SQL client, the browser, Remote, SSH, the language servers, the linters and formatters, the AI commit messages and the text utilities. Everything comes in the program: nothing is downloaded, and it takes effect at once. [Guide](docs/extensions.md).
- One that is off leaves the menus, the palette, Settings and the shortcuts, and has no threads, processes or connections. With something open, xlr8 lists it and asks before turning it off.
- **Right now**, in the details of each one: its threads, processes, memory and connections.
- A SQLite file, code whose language has a server and an SSH tab offer to turn on the extension they need.
- `extensions` in `config.json`.

### Changed

- **A new installation starts with the nine off.** If you update, the ones you were using stay on and a notice points to the view, once.
- The language servers and Biome are installed from the details of their extension. Settings no longer has an Extensions page.
- Local servers are looked for in the output of the terminals only with the browser or the API client on.
- Turning off one that was used gives the memory it freed back to the system. At rest xlr8 takes the same as before, with them on or off ([figures](docs/PERFORMANCE.md)).

## [1.15.3] - 2026-12-25

### Fixed

- **Text after an emoji no longer covers what is next to it in the code editor and the diffs.** An emoji, and a Chinese, Japanese or Korean character, now takes two columns, as in the terminal. The cursor, the selection, the clicks and the word wrap follow.
- The arrows, `Backspace` and `Delete` of the code editor take an emoji made of several, like `👩‍💻`, as one character.

## [1.15.2] - 2026-12-24

### Fixed

- **Files in Latin-1 or Windows-1252 keep their characters.** They opened with `�` and lost them when saved. They now open with their accents and are saved in their encoding. If you type a character it does not have, the file is saved in UTF-8 and a notice says so. Replace in Files writes in their encoding too.
- The footer of the editor names the encoding of a UTF-16 file. It said UTF-8.
- Searching the project finds text in a UTF-16 file with unsaved changes.
- **AI commit messages no longer send the content of `prod.env`, `.dev.vars` and the like**, only their names.

## [1.15.1] - 2026-12-24

A review of the code ([SPEC 41](specs/41-revision-de-codigo.md)): it fixes what it found and removes what nothing used. No new features, and your files keep their format. Built and tested on Windows; the [manual tests](docs/manual-tests.md) on Linux and macOS are still pending.

### Changed

- **Icons keep the size of the design at every scale.** They were scaled twice, so at 125, 150 and 200 % they grew more than the text and covered it. At those scales they now look smaller. On a screen at 100 % the difference is about a pixel.

  ![The same window at 200 %, before and after](https://raw.githubusercontent.com/iangeldm/xlr8/v1.15.1/docs/images/spec-41/icons-before-after.png)

- **Emoji in color** in tabs, menus, panels and the code editor. They were silhouettes of one color. In the terminal they stay as they were.
- In a very narrow window, a header hides the buttons that do not fit instead of drawing them over the name.
- Importing a `curl` command names each option it ignores on its own: `-s`, `-S` instead of `-sS`.

### Fixed

**Your files**

- Saving a UTF-16 file keeps it in UTF-16. It was written as UTF-8.
- Saving through a symbolic link keeps the link. It was replaced by a copy.
- Moving a folder to another drive no longer loses the links it could not copy.
- A download or an export that fails or is cancelled leaves the file it was going to replace as it was.
- Importing snippets never empties a `config.json` that cannot be read, and keeps what was saved while the dialog was open.
- A history or a list of SQL connections that cannot be read at start is no longer overwritten.
- Staging a hunk of a file that is not UTF-8 stages its exact bytes.
- A settings change saved while xlr8 starts is no longer lost.

**Your secrets**

- Remote: the diff of a `.env` reaches the phone without its values. They are removed on the computer, also in commits and renamed files.
- AI commit messages leave out a `.env` that was renamed and key files with quotes in their name.
- The history of the API client no longer keeps part of a secret that contains another one, or a percent-encoded one.

**Crashes and freezes**

- YAML and Markdown nested thousands of levels deep, and OpenAPI schemas that include themselves, no longer close xlr8.
- Linux and macOS: a long paste into a program that does not read it no longer freezes the window.
- With a full disk, the history no longer keeps a processor core busy.
- Git hooks and SSH commands that leave something running no longer block xlr8.
- An update download that stalls gives up after 20 seconds.

**The rest**

- `.jsx` files have syntax highlighting, the same as `.tsx`.
- `Tab` in a snippet goes to the next stop after you type in the one before.
- A folder where you run `git init` is seen as a project without reopening the tab.
- Blocks stay on their lines after a program changes the column mode.
- Source Control works with `diff.noprefix`, with git in another language and with `[` or `*` in a file name. Publish Branch can be cancelled and offers the terminal when it needs credentials.
- API client: `{{env.NAME}}` works in the authentication and the proxy. The cURL importer understands joined options, `--json` and `--form-string`.
- SQL: PostgreSQL arrays no longer swallow the next statement, and login errors that are not UTF-8 are shown.
- Cancelling an AI commit message no longer cancels the next ones.
- The live preview serves pages that are not UTF-8.

### Internal

- `src/app.rs` went from 12,036 to 2,432 lines, in modules by area, and repeated or unused code is gone. Every finding is in the [log of the review](specs/41-hallazgos.md).

## [1.15.0] - 2026-12-23

Edit a file right in its diff, with an editor that knows your types, tags, imports and colors; Markdown as GitHub shows it; and one menu for the whole app ([SPEC 40](specs/40-editor-inteligente-y-edicion-en-los-diffs.md)). Built and tested on Windows; Linux and macOS are covered by CI only, and the [manual tests](docs/manual-tests.md) there are still pending.

### Added

- **Edit in the diff:** in All and Unstaged, click the new side (or press `Enter`) and type, inline or side by side, with everything the editor of Files has. The diff follows you and your line stays in place.
- **Auto-imports** as you type, with the module of each one. Accepting adds the `import` in the same undo step, and `Ctrl+Space` on a word offers to import it.
- **Tags** in HTML, Astro, JSX and MDX: they close themselves, and elements, attributes, events and values complete in the dialect of the file, without a language server. `code_editor.auto_close_tags: false` turns the closing off.
- **`lorem` and `loremN`:** 30 words, or exactly N up to 1,000.
- **Colors:** a swatch before each color and a palette to change it, in HEX, RGB, HSL and OKLCH. Also from the palette with **Editor: Edit Color**. `code_editor.color_swatches: false` turns them off.
- **Preview of Markdown in diffs:** both versions side by side, with the blocks that change marked.
- **The menu of `xlr8`,** at the top left, with every panel and view, its icon and its shortcut. The `app_menu` action opens it with the keyboard.
- **Select the output with the keyboard,** in a shell or in a full-screen program: `Ctrl+Shift` with the arrows by words and rows, `Alt+Shift` to the edge (`Option+Shift` and `Cmd+Shift` on macOS). Configurable as `select_*` in `keybindings`.
- **`Alt+Backspace` and `Alt+Del`** delete to the start and the end of the line, in the input, the editor, the text fields and the terminal (`Cmd` on macOS).
- A strip offers to install the language server that a file needs, and **Repair** fixes a TypeScript extension without `tsserver.js`.

### Changed

- **The icons of the top bar** (Sessions, Tools, Stats, Remote and Settings) moved to the menu of `xlr8`. The bar now says what is in use: `xlr8 / Claude Code`.
- **Markdown preview** as on GitHub: badges in one row, HTML mixed with Markdown, `<picture>` by theme, images from the repository's root or a `blob` address, and emoji by name.
- **A file open in several places** is one: the text, the unsaved changes and the undo history are shared.
- **Discard on a hunk** is an edit that `Ctrl+Z` brings back. **Stage** with unsaved changes saves first.
- **`.env` files are hidden in every diff** too, on both sides. The eye or `Ctrl+Shift+V` shows them.
- **Everything that deletes** in a menu is red, and a red strip with white text while pointed at. Move to Trash and Delete Permanently look the same.
- `Ctrl+Shift` and `Alt+Shift` with the arrows now select in the terminal instead of reaching the program. Set the action to `null` in `keybindings` to give a key back.

### Fixed

- `Ctrl+.` offers its fixes in TypeScript and Astro; it never did.
- Accepting an auto-import adds its `import`, and from the module you chose.
- `Ctrl+Space` inside a word no longer duplicates it.
- Hover, `F12`, signature and Quick Fixes asked while a server starts are answered when it is ready.
- The TypeScript at the root of a monorepo is found.
- A type exported from a new file is seen without restarting the server.
- A file open in two windows no longer goes out of step with the other, or with its server.

## [1.14.0] - 2026-12-22

A calmer terminal, an input that closes your quotes, Stats as an instrument panel and the official logo of every editor ([SPEC 39](specs/39-mejoras-de-interfaz-y-de-funciones.md)). Built and tested on Windows; Linux and macOS are covered by CI only, and the [manual tests](docs/manual-tests.md) there are still pending.

### Added

- **Quotes close themselves** in the terminal's input: `"` and `'` leave the cursor in the middle, typing the closing one steps over it, selected text gets wrapped and an empty pair is deleted at once. Suggestions keep working before the closing quote. `editor.auto_close_quotes: false` turns it off.
- **Scroll to bottom** button in the focused terminal while you are reading further up.
- **Close page** in the browser's toolbar and `Browser: Close Page` in the palette: the page and Live Preview stop and free their memory, and the panel goes back to its start page.
- **Official logos** of VS Code, Zed, Sublime Text, the JetBrains editors, Windsurf, Neovim, Vim and Helix, beside those of Cursor and Antigravity, in every «Open with» and in Settings › Files.
- **SQL panel:** the logo of each connection's engine and a dot with its state.

### Changed

- **Stats** has three sections, **Overview**, **Commands** and **AI**, in a mosaic of modules with rings, meters and small charts. AI joins the old AI usage, Models and Tasks pages as tabs (`←`/`→`). No figure was removed.
- **A click on the status bar's folder now opens a menu** instead of the file manager: **Open in file manager** is selected, so `Enter` opens it, followed by **Copy path** and your editors.
- **Files:** a button in the header opens the project search, and an arrow or `Esc` goes back to the tree. Both keep their state. `Ctrl+Alt+F` is the same.
- **Move to Trash** is red text without a fill, so only **Delete Permanently** is a red strip.
- **SQL panel:** rows like those of Files, an icon per kind of object and a database icon for the tab.
- **Images in diffs:** Source Control shows changed images, SVG and PDF as Files does, instead of «Binary file changed»: before and after, or only the added or deleted picture. It works in every diff, also of commits and stashes. Both sides zoom and move together, and an SVG switches to its lines with `Ctrl+Shift+V`.
- **Windows of their own** have xlr8's title bar, with minimize, maximize and close, instead of the system's gray one. The content reaches the edges, without a border: the only lines left are the one under the title and the one above the input.
- **Naming a file in Files** (rename, new file, new folder) is a full text field: select with the mouse or `Shift`, double click a word, copy, cut, paste, undo, move by word, and a right-click menu.
- The empty states of the side panels are centered under their header.
- The text of the commit message box has the size of its hint.

### Fixed

- `F2` renames the file you clicked in Files. A click opens the file and moves the keyboard to it, so `F2` renamed the tab instead. With the pointer over another file, it renames that one.
- Source Control: the graph no longer says «No commits yet» in a repository with commits until you refresh it. It also reads the right repository after changing folder.
- Dragging a window of its own to a monitor with another scale no longer makes it jump between two sizes: it takes its new size when you let go.
- A window of its own held still over the main one is no longer docked in the middle of the drag, only when you let go. Resizing it or moving it with a shortcut never docks it (Windows).
- The terminal no longer jumps back after scrolling up: the view stays on the same line while output arrives, also with a full history, in blocks and in classic mode.
- A line wider than the input scrolls sideways, so the cursor and what you type are always in view. The wheel scrolls an input taller than its limit.
- OpenRouter: the `:batch` models, which fail with a 404, are no longer offered. If one is configured, Settings and the commit button say so and offer the model that works.
- Antigravity IDE is detected where its installer puts it.

## [1.13.1] - 2026-12-21

Fixes ([SPEC 38](specs/38-fixes-pendientes.md)). The Linux and macOS changes are built and tested by CI only; the [manual tests](docs/manual-tests.md) on real machines are still pending.

### Fixed

- The status bar no longer loses the branch or the change counts when `git` takes more than 2 s: the last known state stays and the next refresh asks again.
- The input editor no longer reads the disk on the UI thread to highlight a command path such as `./run.sh`, so a slow or sleeping drive cannot freeze it.
- macOS: a line that is only a subshell, such as `(exit 7)`, now gets its block in the system's bash 3.2.
- macOS: `Cmd+Q`, Quit from the Dock, logging out and shutting down now close safely, like the window's close button (not yet tried on a Mac).
- Seven tests that failed at times on a loaded machine now wait for what they need instead of fixed delays.

### Added

- Screenshots of session restore, the closing strip, the browser and Settings › Session in [`docs/sessions.md`](docs/sessions.md).
- [`docs/manual-tests.md`](docs/manual-tests.md): what to check by hand on Linux and macOS.

## [1.13.0] - 2026-12-21

A SQL client for SQLite and PostgreSQL that costs nothing until opened ([SPEC 37](specs/37-cliente-sql-sqlite-y-postgresql.md), [SQL client](docs/sql-client.md)).

### Added

- **SQL tab** in the tools panel: saved connections and a schema tree read one level at a time.
- **Query windows** with SQL highlighting, **Run** (selection or statement), **Run all**, **Cancel** and a timeout.
- **Results** in a virtualized table with column resizing, cell selection and TSV copy.
- **Production** connections open read-only, enforced by the database, with **Unlock writes**.
- **Export** to CSV or JSON, streamed without the row limit, and a searchable **history** per connection.
- **Open in SQL** for `.db`, `.sqlite` and `.sqlite3` files in Files.
- **Settings › SQL**, `config.json` → `sql`, `sql_run`, `sql_run_all`, `toggle_sql_panel` and `xlr8 --bench sql`.
- The `sql` Cargo feature, on by default. PostgreSQL uses our own protocol; the only new dependency is SQLite.

### Fixed

- Settings and Stats stay open until their close button, `Esc` or their top bar button: a press on a panel, a session or the top bar, or a change of window, no longer closes them.
- The separators and headers of the windows no longer react to the pointer under Settings or Stats.
- Every text field of Settings takes `Ctrl+V`, `Ctrl+C`, `Ctrl+X` and a right-click menu; secrets can be pasted but not copied. `Enter` in the OpenRouter key field saves it.
- The commit message hint of Source Control is a small caption.

## [1.12.0] - 2026-12-20

SSH hosts as profiles, with blocks and the remote folder on the host and nothing changed in its dotfiles ([SPEC 36](specs/36-perfiles-ssh-e-integracion-remota.md), [SSH](docs/ssh.md)).

### Added

- **SSH profiles** (`profiles[].ssh`): host, user, port, key, starting folder and port forwardings, run with the system's `ssh`. In the profile menu, the palette, `--profile` and `--list-profiles`.
- **Hosts from `~/.ssh/config`** (with `Include`) as `SSH: <alias>`, read only when a list of hosts opens.
- **Shell integration on the host** for `bash`, `zsh` and `fish`: blocks, status, exit code and cwd. The scripts travel in the command and are deleted once loaded.
- Connection states: connecting dot, **Reconnect** bar, classic-mode fallback; restored SSH tabs come back disconnected.
- **Remember password** in the system keyring, typed only during authentication and once per connection.
- **Port forwarding** popover (`⇄ N`) with state, **Copy address** and **Open in Browser**.
- **Settings › SSH**: hosts, form, **Copy to xlr8** and **Test Connection**. `ssh.command` and `ssh.read_ssh_config`.
- `xlr8 --bench ssh`.

### Changed

- The profile menu scrolls when its profiles do not fit.
- Remote marks SSH terminals and offers no Files, changes or project for them.

## [1.11.0] - 2026-12-20

Work on a project without leaving xlr8: search and replace in its files, splits by hand, files dropped on a terminal and local utilities ([SPEC 35](specs/35-busqueda-splits-y-utilidades.md), [search](docs/search.md), [utilities](docs/utilities.md)).

### Added

- **Project search** in Files › Search (`find_in_project`, `Ctrl+Alt+F`, `Cmd+Shift+F`): match case, whole word, regex, include and exclude globs, results streamed in batches, folded by file, up to 10,000 matches, and a **Stop** button. It searches unsaved editor text and skips binary files and files over 5 MB.
- **Replace** with a preview of each match (`$1` and `${name}` with regex), replace one match, one file or all (it asks first), `×` to leave a match out, **Undo Replace**, atomic writes that keep line endings, BOM and encoding, and a check that the file did not change. Open files with unsaved changes are replaced in their tab as one `Ctrl+Z` step.
- **Splits by hand**: `split_right` (`Ctrl+Alt+D`, `Cmd+D`), `split_down` (`Ctrl+Alt+S`, `Cmd+Shift+D`) and `reset_layout`, in the palette and the menu of a window's header. Each split has a divider (double click equalizes), a header drag swaps windows, and the arrangement of every group is saved in `session.json`.
- **Drop files on a terminal**, from the Files tree or from the system, to paste their path quoted for PowerShell, `cmd.exe`, bash, zsh or fish (relative inside the terminal's folder, `Shift` for absolute, WSL paths translated).
- **Utilities** in the palette: Decode JWT, Base64 Encode/Decode, URL Encode/Decode, Convert Timestamp, Generate UUID, Hash Text, Format JSON and Test Regex. Local, nothing saved or logged; **Replace Selection** puts the result in the editor.
- `xlr8 --bench workspace`.

### Changed

- **`Ctrl+Alt+F`, `Ctrl+Alt+D` and `Ctrl+Alt+S` no longer reach the terminal's programs** (Emacs and other TUIs). Set `find_in_project`, `split_right` or `split_down` to `null` to give them back. A `Ctrl+Alt` combination that types a character (`AltGr`) is text, not a shortcut.
- Each group keeps its own column and row sizes; they are saved with the session.

### Fixed

- Settings and Stats: in a short window the category column is cut off and can now be scrolled with the wheel.
- Settings and Stats no longer close when you drag the window by its title bar or resize it from its borders.

## [1.10.0] - 2026-12-20

A cleaner interface with one language of icons, colors and menus, and a safer Project panel ([SPEC 34](specs/34-correcciones-y-mejoras-de-interfaz.md)).

### Added

- **Project › Alerts**, with a red count on the tab: `.env` or private keys in git, conflicts, code errors, possible tokens and missing variables (`project.alerts`).
- **Project › Environment**: add a missing or empty variable from a dialog with a hidden value and **Wrap in quotes** (`project.env_quotes`).
- `.env` files open with their values hidden, also in the Remote web app (`project.hide_env_values`).
- Editor: word wrap (`code_editor.word_wrap`, `Alt+Z`), each line's problem next to the code (`code_editor.inline_diagnostics`) and colors for every Markdown format.
- Translucent background with blur or Mica behind it (`appearance.opacity`, `appearance.backdrop`).
- A size for each area: `layout.sessions_zoom`, `layout.tools_zoom`, `layout.content_zoom` and `layout.tools_width`.
- Header menus of the side panels, and **Merge panels** / **Split panels** to have everything in one.
- Shortcuts for the Project (`Ctrl+Shift+J`) and API (`Ctrl+Shift+A`) tabs; `Cmd` on macOS.
- Themes: `terminal_foreground`, the default text color of the terminals.
- Remote web app: **More** menu, Shift+Tab in the key bar, arrows that repeat while held, and sheets that close with a tap outside.

### Changed

- **`Ctrl+Shift+J` and `Ctrl+Shift+A` no longer reach the terminal's programs.** Set `toggle_project_panel` or `toggle_api_panel` to `null` to give them back.
- xlr8 Dark is black with a single dark grey for what is selected, fields and menus; xlr8 Light has the light equivalents. Grey borders stay only on the windows' frames.
- Sessions lists only terminals: files, diffs and endpoints fold under the one they belong to.
- With the Sessions panel closed, the top tabs show the terminals of every group.
- New file and folder icons (Symbols), thinner interface icons, and a tooltip with its shortcut on every icon button.
- Destructive actions are white on red in every menu.
- Resize handles are a thin grey line with a grip; scrollbars keep their width under the pointer.
- The Remote web app follows the new look, with buttons at a finger's size.

### Fixed

- Terminal text took the interface's white instead of each program's own colors.
- `Ctrl+B` and the panels' shortcuts failed with the focus in a field, a file, Settings or a web page.
- A selection in the editor stopped at the edge of the view.
- Menus and dialogs left a fading copy when they closed.
- The button that folds a terminal's files flickered under the pointer.
- Problems of the language servers were not underlined.

## [1.9.0] - 2026-12-19

Remote, from the phone to the whole computer ([SPEC 30](specs/30-remote-ii-comandos-bloques-y-escritorio.md), [SPEC 33](specs/33-remote-iii-archivos-cambios-proyecto-y-web.md), [guide](docs/remote.md)).

### Added

- Remote web app: xlr8's history ordered as `Ctrl+R`, with favorites kept on the phone.
- Remote web app: **Blocks** view of a terminal with each command's status, exit code, duration and output, to copy or run again.
- Remote web app: **Files** view of the terminal's project, with code, Markdown, images, video, audio and PDF, and downloads up to 200 MB.
- Remote web app: **Changes** view with the changed files, their diffs and the commit graph. Read only.
- Remote web app: **Project** view with saved commands, tasks, missing `.env` keys and the history.
- Remote web app: **Web** view with the terminals' listening ports, sharing them to the tailnet and **Kill process**.
- Remote web app: swipe on the terminal's title to change sessions and `Alt+↑`/`Alt+↓` on a computer.
- `remote.share_ports` in `config.json` and Settings (off by default).

### Changed

- Remote protocol 3; apps on protocols 1 and 2 are still accepted, and the app works with xlr8 1.7 and 1.8 without the new views.
- Remote web app: tabs for each view; sessions and settings open from the terminal's title.
- Remote web app: a long press selects in the live terminal instead of opening a text page.

### Fixed

- Remote web app: tools such as npm, cargo, opencode or agy showed no logo.
- Remote web app: the history of a terminal could not be scrolled with a finger.
- Remote: a device that asked without reading could make the queued answers grow; they are now limited in bytes.

## [1.8.0] - 2026-12-19

Quick search and the Project panel ([SPEC 32](specs/32-panel-de-proyecto-y-buscador-rapido.md), [guide](docs/project-panel.md)).

### Added

- Quick search modal with Files, Actions, Run and Create modes, direct buttons and recent files, commands, terminals and actions.
- `quick_open` (`Ctrl+P` / `Cmd+P`) and `toggle_project_panel` actions.
- **Project** tab in the tools panel: saved commands (global, project or repository) with `{{variables}}`, tasks from `package.json`, Cargo, `make` and `just`, listening ports with **Kill process**, and `.env` compared with its example.
- `{{env.NAME}}` in saved commands, the Run mode and API endpoints, without writing the value in the terminal or in history.
- `schemas/commands.schema.json` and `--bench project`.

### Changed

- **`Ctrl+P` no longer reaches the shell or full-screen programs** such as vim. Set `"quick_open": null` to give it back to them.
- The command palette is now the quick search's Actions mode, with one entry per Settings page.

### Fixed

- Opening the palette no longer reads the themes folder on the interface thread.

## [1.7.1] - 2026-12-18

Updates from inside the app and fixes to Remote and the interface ([SPEC 31](specs/31-actualizador-y-correcciones-de-interfaz.md)).

### Added

- **New update** button in the title bar when there is a newer release. It downloads the file, checks its SHA-256, installs it and restarts xlr8 (Windows MSI and zip, Linux AppImage; elsewhere it opens the release page).
- `updates.check` in `config.json` and Settings (on by default).
- Files: files and folders dragged from the system onto the tree are copied into the folder under the pointer, never overwriting.
- Remote web app: **Stop** and **Restart** of what runs in a terminal, and text selection with a long press.

### Changed

- A terminal sized by the phone is shown as a framed column in the middle of its window.
- Every right-click menu has the app's menu width.

### Fixed

- Remote web app: after the phone slept it could stay on a dead connection; it now reconnects when it comes back or the network changes.
- Red buttons had black text.
- The window buttons of the title bar were drawn thicker and larger than Windows' own.

## [1.7.0] - 2026-12-18

Remote: your terminals on your phone ([SPEC 29](specs/29-remote-terminal-desde-el-telefono.md), [guide](docs/remote.md)).

### Added

- **Settings › Remote**: turn on a WebSocket server on `127.0.0.1` published to your tailnet with Tailscale Serve, pair devices with a QR or a single-use code, approve them (full control or read only), rename, restrict and revoke them.
- Web app at `/remote`, installable on the phone: sessions and groups, live terminal, key bar, command field, copy and paste, fit to the phone's screen, theme sync and an optional Face ID, fingerprint or PIN lock.
- A **Remote** button in the title bar that opens Settings › Remote and turns blue while a device is connected; **Stop Remote** and the `remote_stop` action.
- `remote` block in `config.json` (never exported or imported).
- `xlr8 --bench remote`.
- Dependencies: `qrcodegen` and, directly, `ring`.

## [1.6.0] - 2026-12-17

A built-in API client ([SPEC 28](specs/28-cliente-de-apis.md), [guide](docs/api-client.md)).

### Added

- **API** tab in the tools panel: projects, nested folders, endpoints and environments, one JSON file per project, local or in `<repo>/.xlr8/api/`.
- Right-click menus to copy, paste and select in every field, the body and the response; endpoint windows can be detached like any other.
- Request and response side by side in wide windows, stacked in narrow ones, with a draggable divider.
- Endpoint windows in the mosaic: params, headers, bodies (JSON, text, urlencoded, form-data, binary), Bearer/Basic/API key auth with inheritance, per-endpoint options.
- `{{variables}}` with environments, `{{$port}}`, `{{$timestamp}}`, `{{$uuid}}` and completion; secrets in the system keyring.
- Response viewer with highlighting, folding and search, captures, history and response diff.
- Redirect chain, proxies, system certificates and an opt-in per endpoint for unverified certificates.
- Copy and paste cURL; import Postman v2.1 and OpenAPI 3.0/3.1.
- `api` block in `config.json`, Settings › **API**, `api_send` (`Ctrl+Enter`) and `toggle_api_panel`.
- `xlr8 --bench api` and `schemas/api-project.schema.json`.
- Dependency: `rustls-native-certs`.

### Changed

- Side panel tabs are ordered Files, Source Control, API, Browser.
- The side panels share one empty state: a plain icon, centered text and full-width actions.

### Fixed

- The close button of an API endpoint window did nothing.
- A header button of a window without focus acted on the focused window instead.

## [1.5.0] - 2026-12-16

Total customization, a neutral redesign of xlr8 Dark and Light, and a maximized mode that belongs to the session ([SPEC 27](specs/27-personalizacion-rediseno-oscuro-claro-y-maximizado-por-sesion.md)).

### Added

- `appearance.dark` / `appearance.light`: color overrides on top of any theme of that variant.
- `appearance.density`, `appearance.corner_radius` and `appearance.ui_font_size`.
- `layout.panels`, `layout.status_bar` (visibility and items), `layout.mosaic` (gap, window headers, focus border) and `layout.maximize_on_switch`.
- Settings › **Customize** page for all of the above, with color pickers and «Reset positions».
- `toggle_maximize_pane` shortcut (`Ctrl+Shift+Enter`, `Cmd+Shift+Enter` on macOS).
- Theme tokens `ui.fill` and `ui.switch_off` (optional, derived when missing).

### Changed

- xlr8 Dark and xlr8 Light use neutral grays and the `#61A4FF` accent. ANSI, syntax and git colors are unchanged.
- Hover is a solid `fill` and pressed a solid `border`; the mosaic sits on the `surface` color; the status bar has a surface and a divider; panel section titles are uppercase.
- Code editor: active line, indent guides, tabs and popups follow the new tokens.
- Darker xlr8 Dark grays. The active session is a deep blue fill, every window has a hairline (lighter gray on the focused one) and text fields sit on `fill`.

### Fixed

- Maximizing a window no longer hides the other windows you select: each session keeps its own maximized mode.
- The Source Control, Files and Browser panel can be resized while the browser is open.

## [1.4.0] - 2026-12-14

Multi-language LSP code intelligence (TypeScript/JS, Astro, Rust, Python, Go, HTML/CSS/JSON + custom servers), unified live diagnostics with CLI linter deduplication, and per-language snippets with tabstops ([SPEC 26](specs/26-autocompletado-con-servidor-de-lenguaje.md)).

### Added

- **Minimal multi-language LSP client (`src/lsp/`):** pure-Rust JSON-RPC 2.0 over stdio (`Content-Length` framing, zero async runtime, zero new crates) with lazy single-threaded `lsp-manager`, `TextDocumentSyncKind::Incremental` deltas from `CodeBuffer` (45 ms coalescing + immediate flush before interactive requests), `workspace/didChangeWatchedFiles` connected to `DirWatcher`, `$/cancelRequest`, LRU cap (`max_servers: 4`), idle shutdown (`idle_timeout_secs: 60`), single crash retry with 30 s cooldown, and guaranteed OS process-tree cleanup (Windows Job Object `KILL_ON_JOB_CLOSE`, Unix `setsid`/`killpg`).
- **Built-in language profiles + first-class Astro support:** auto-detects project-local (`node_modules/.bin`, `.venv`), xlr8-managed (`<data_dir>/extensions/`), then `PATH` binaries for TypeScript/JS (`typescript-language-server` / `vtsls`, with automatic `tsserver.path` injection from TypeScript 6), Astro (`astro-ls`, with automatic `initializationOptions.typescript.tsdk` resolution), Rust (`rust-analyzer`), Python (`basedpyright`/`pyright`/`pylsp`), Go (`gopls`), HTML, CSS, and JSON, plus extensible custom servers via `code_editor.lsp.servers`.
- **Settings › Extensions:** dedicated Extensions & Language Tools page where users can manually install or uninstall optional LSP type servers (TypeScript/JS, Astro, HTML/CSS/JSON, Rust, Python, Go) and Biome linter/formatter into xlr8's managed data folder without bloating the binary.
- **Unified completion popup, `tsconfig` path aliases & atomic auto-import:** merges per-language snippets (`[Snip]`), LSP semantic items (`Var`, `Prop`, `Field`, `Fn`, `Iface`, `Type`, `Class`, `Mod`, `Kw`, `File`), and local words using the same `Floating` surface as all other dropdowns, displaying clean symbol-only rows with syntax-colored kind badges grouped in **Variables → Functions → Types → Keywords** order (always starting at the top item), instant `./`/`../` and `tsconfig.json` `paths` alias (`@/*`) completion, < 0.2 ms local filtering/ranking (`isIncomplete: false`), and atomic multi-edit `additionalTextEdits` auto-imports (single `Ctrl+Z` undo).
- **Live LSP diagnostics & CLI linter cooperation:** `DiagnosticSource::Lsp(String)` updates underlines, gutter markers, tooltips, and the Problems tray while typing (capped at 200 per document). Automatically suppresses redundant CLI type-checkers (`tsc`, `cargo check`) when their LSP is `Ready` (`code_editor.lsp.suppress_redundant_cli_linters: true`), deduplicates overlapping diagnostics from `biome`/`eslint`/`ruff`, and extends Biome/ESLint detection to `.astro` files.
- **Syntax-colored Hover popover, Go to Definition, Signature Help & Quick Fixes:** spacious monospace (`MONO`) floating hover card (300 ms pointer hover or `Ctrl+Shift+I`) showing full multi-line types, `interface`/`type`/`const`/`function` signatures, and `(alias)` annotations colored with the active code theme's syntax tokens; Go to Definition (`F12` / `Ctrl+Click` / palette) with `Alt+←` navigation stack; compact signature help bar on `(` / `,`; and on-demand Quick Fixes (`Ctrl+.`) applied as a single atomic Undo step.
- **Per-language Snippets & Tabstops (`src/files/snippets.rs`):** in-memory index (< 0.05 ms lookup) supporting VS Code-style tabstops (`$1`, `${1:default}`, `$0`) with `Tab`/`Shift+Tab`/`Esc`, indentation-aware atomic Undo expansion, built-in `!` HTML5 boilerplate snippet for `.html`/`.htm`, `code_editor.snippets` in `config.json` (hot-reloaded & included in `--export-settings`/`--import-settings`), Settings UI (**Settings › Files › Code Editor › Snippets** with Export/Import supporting xlr8 and VS Code JSON formats), and palette commands (`Editor: Manage Snippets`, `Editor: Restart Language Server`, `Editor: Stop All Language Servers`, `Editor: Go to Definition`, `Editor: Quick Fix`).

### Performance

- **Zero idle overhead:** when no compatible code file is open, no LSP threads or child processes are spawned.
- **Instant syntax coloring on open/reopen:** `HighlightRequest::Open` now pre-highlights the initial viewport (`0..120` lines) immediately in the same worker turn, eliminating the brief uncolored white flash when opening or reopening code files.
- **Lower open-path allocations & zero-I/O alias completions:** file loading reuses a single `Arc<str>` across highlighting, indentation detection, local linting, Markdown preview, and LSP `didOpen` (avoiding 3–4 redundant full-file copies on the UI thread), and `tsconfig.json`/`jsconfig.json` path aliases are cached in memory with `mtime` validation so typing inside imports does zero repeated disk I/O.
- **Strict budgets:** files > 1 MiB or > 20,000 lines bypass LSP sync; snippet lookup < 0.1 ms; local LSP filtering < 0.2 ms with SIMD `memchr2` rejection; popup capped at 50 items and diagnostics at 200 per document.

## [1.3.0] - 2026-12-14

Visual polish, GPU/RAM/VRAM/binary optimization, commit box interactions, and HTML/CSS/JS Live Preview ([SPEC 25](specs/25-pulido-visual-optimizacion-y-live-preview-html.md)).

### Added

- **HTML/CSS/JS Live Preview (`Ctrl+Shift+V` / `Cmd+Shift+V`, header button, Files context menu):** pure-Rust local HTTP server on `127.0.0.1:0` sandboxed to the previewed HTML file's parent folder (`canonicalize()` + `starts_with`), serving static assets with `Cache-Control: no-store` and automatic SSE (`/__xlr8_reload`) reload on save (`Ctrl+S`) or on-disk changes. Opens in the integrated browser panel (preserving DevTools, console badge and Responsive/Mobile/Tablet viewports) or falls back to the system browser on Wayland / `browser.embedded: false` / `--no-default-features`.
- **Commit message box interactions (Source Control):** drag selection with vertical auto-scroll, double-click word selection, triple-click line selection, and right-click / `ContextMenu` / `Shift+F10` menu (**Cut**, **Copy**, **Paste**, **Select All**, **Undo**, **Redo**) preserving selection and restoring focus (docked and detached Tools window).
- **Disabled context menu items (`MenuItem::enabled`):** muted rendering and keyboard-navigation skipping for unavailable actions.
- **GPU power preference (`gpu.power_preference`):** configurable in `config.json` and **Settings › Appearance** (`"low_power"` default, `"high_performance"` option; restart required).
- **VRAM budget probe in `xlr8 --bench perf`:** measures `image_vram_peak_bytes` under the 256 MiB `VRAM_BUDGET` cap and verifies zero residual bytes after free.

### Fixed

- **Markdown preview scrollbar & mouse interaction:** removed the duplicate static scrollbar, wired `ScrollTarget::Viewer` to `MarkdownPreview.scroll_y`/`total_height` (hiding it when `showing_image()` is true), registered `push_text_hit` so clicks, drags, links, `<details>`, code Copy and right-click work, added glyph-accurate proportional selection (`Shift+click`, double/triple click, full-document `Ctrl+A`/`Ctrl+C`), link activation on mouse-up without drag, and a dedicated read-only Markdown context menu.
- **GPU spikes on sidebar close and idle:** short-circuited phantom `0.0 → 0.0` animations in `AnimationMap::set_target`, fixed `SmoothCursor` row-0 snap across both axes, deferred `resize_session` during sidebar/dock animations, separated non-visual timers from `window.request_redraw()`, skipped native cursor blink when `suppress_native_grid` is true, and re-primed Windows `PdhGpu` after idle.
- **Mosaic pane resize & group switching:** stopped `resize_panes` from resizing hidden/other-group tabs, removed stale-insets resize in `on_active_tab_changed`, coalesced `Term::resize` + PTY resize during gutter drags (70 ms + exact flush on release), synchronized `lines_to_history` immediately inside `TermSession::resize`, fixed negative line clamping in unfocused classic panes, and subtracted block `CARD_PAD_X` from block-mode `TermSize`.
- **Markdown GPU texture leaks & VRAM eviction:** freed GPU textures on tab close, `set_doc`, and Preview → Code toggle, and detected `VRAM_BUDGET` evictions via `renderer.has_image` to reload seamlessly.

### Performance

- **Smaller binary & lower RAM/VRAM:** removed unused runtime `two-face` dependency, compressed `syntaxes.bin` with `flate2`, released `SyntaxSet` after 60 s idle on `highlight-worker`, migrated `ShapedText::glyphs` to `Arc<[PositionedGlyph]>`, and capped `GlyphAtlas::MAX_SIZE` at `4096` (16 MiB max).
- **Media, PDF & Markdown efficiency:** cached `OnceLock<Arc<fontdb::Database>>` globally for SVG/Mermaid/badges, reused `ureq::Agent` + bounded 4-worker pool in `md-fetch`, reused a persistent render worker with 32 MB LRU cache in `mermaid-worker`, decoded only frame 0 for Markdown images and file copy, resized before premultiplying alpha, compacted PDF `TextRun` by word, cached page-height prefix sums in `PdfView`/`Strip`, and switched `on_pdf_text` to O(page) incremental search.

## [1.2.0] - 2026-12-14

A code editor made for writing by hand ([SPEC 22](specs/22-editor-fluido-temas-de-codigo-y-lenguajes.md)), images and PDF in the file window ([SPEC 23](specs/23-visor-de-imagenes-y-pdf.md)), and live Markdown preview with `Ctrl+Shift+V` ([SPEC 24](specs/24-vista-previa-de-markdown.md)).

### Added

- **Markdown preview (`Ctrl+Shift+V` / `Cmd+Shift+V`):** toggle any `.md`, `.markdown` or `.mdx` tab between code and a virtualized GFM preview (headings, lists, read-only tasks, quotes, aligned tables with horizontal scroll, footnotes, collapsible `<details>`, GitHub alerts, syntax-highlighted code blocks with hover **Copy**, text selection, external/anchor/relative links, local & remote images with 64 MB LRU cache, and pure-Rust Mermaid diagrams via `mermaid-svg` + `resvg`). Configured via `markdown.remote_images` and `markdown.mermaid` in **Settings › Files › Markdown preview**.
- **Per-file indentation:** auto-detected from `.editorconfig` and file content with config fallback, respected by `Tab`, `Enter` and indent guides, and clickable in the editor footer (`Spaces: N` / `Tabs`) per tab in memory.

- **Image viewer:** PNG, JPG, GIF, WebP, BMP, ICO and AVIF open as tabs of the file window instead of «Binary file», with zoom, drag, EXIF orientation, a transparency checkerboard and animated GIF/WebP.
- **SVG** shown as an image at any zoom, with `viewer_toggle_preview` (`Ctrl+Shift+V`) to edit its code.
- **PDF viewer:** continuous pages, thumbnails, page navigation, text selection, copy and search.
- **Details panel** (`Ctrl+Shift+I`, closed by default) with file, image, EXIF, SVG and PDF data, each value copyable. Under each image: dimensions, size on disk and zoom. Small images open enlarged to fill the view.
- **Copy image**, Copy path, Reveal and Open with system viewer from the right click; media tabs reload when their file changes.
- Actions `viewer_toggle_preview`, `viewer_toggle_details`, `viewer_zoom_fit` and `viewer_zoom_actual`.
- **Code themes:** `One`, `GitHub`, `Tokyo Night` and `Catppuccin`, each with a dark and a light variant, for the editor and every diff; `xlr8` (default) keeps the app theme's colors. Your own in `code-themes/*.json`, hot reloaded, with `code-theme.schema.json`. Chosen in **Settings › Themes › Code theme**.
- **Editor font size and line height** (`code_editor.font_size`, `code_editor.line_height`).
- **Indentation guides, matching bracket boxes and code folding** (`code_editor.indent_guides`, `bracket_matching`, `folding`), with the `editor_fold`, `editor_unfold`, `editor_fold_all` and `editor_unfold_all` actions.
- **Astro, MDX and Prisma highlighting**, and grammars for `.mjs`, `.cjs`, `.mts`, `.cts`, `.jsonc`, `.json5`, `.env*`, `.pcss`, `.editorconfig`, `Dockerfile.*` and other web project files.
- **File icons** for Astro, MDX and Prisma, symbols for README, LICENSE, CHANGELOG, AGENTS and other project files, and tool logos for CLAUDE.md, GEMINI.md, Copilot and Cursor instructions.

### Changed

- **The minimum Rust version is 1.92** (was 1.85, which no longer built).
- Building from source needs `meson`, `ninja`, `nasm` and `pkg-config` for AVIF, unless the `avif` feature is off.
- A panic on the thread that reads media files no longer ends the process; any other still does. Release builds unwind instead of aborting.
- The editor uses a font 2 px smaller than the terminal's with 1.5 line height, more room around line numbers and a subtler current line.
- `Ctrl+/` uses `{/* */}` in MDX and the style of the zone in Astro.

### Fixed

- **Context menus, tooltips, toasts and spinners** no longer wait for the next event: animation deadlines were recomputed on every wakeup and never fired.
- **The word completion popup** is opaque.
- **Settings › Themes:** previews scrolled out of the list no longer paint over the header.
- **Code highlighting while typing:** edited lines keep their shifted previous syntax colors until `highlight-worker` responds, eliminating uncolored flicker.
- **PDF viewer:** error title now reads `"Cannot open file"` (fits with Details open) and the Find field stays readable in narrow windows.

### Performance

- Media is decoded off the UI thread; its thread, pipeline and textures do not exist until the first file is opened. The release binary grows from 16.8 MB to 33.6 MB on Windows.
- xlr8's grammars are linked and dumped by `build.rs`, so the first highlighted file loads them in about 40 ms.

## [1.1.0] - 2026-12-10

### Added

- **Vertical scrolling in the Source Control commit message box (`src/ui/scm/message.rs`, `src/app.rs`):** mouse wheel scrolling, `PageUp`/`PageDown` navigation, and a vertical scrollbar indicator when the wrapped commit message exceeds the visible box height.
- **xterm `modifyOtherKeys` tracking (`src/session.rs`, `src/input/mod.rs`):** zero-allocation PTY output scanner for `CSI > 4 ; N m` sequences so applications requesting `modifyOtherKeys` receive `CSI 27;<mod>;13~` for modified Enter keys.

### Changed

- **Source Control Commit & Push feedback (`src/app/scm_ui.rs`, `src/app/files_ui.rs`, `src/app.rs`, `src/ui/scm/view.rs`, `src/ui/sidebar.rs`):** prioritize refreshing the visible SCM panel ahead of background tabs, display the active action label (`Committing & pushing…`, `Committing & syncing…`, `Pushing…`) on the main split button while busy, and keep the spinner active until the post-operation git status arrives so the button never snaps back to stale push/commit state.
- **White text on blue primary buttons (`assets/themes/xlr8-dark.json`, `assets/themes/xlr8-light.json`):** set explicit `"on_accent": "#ffffff"` (and `"accent": "#1d6ff2"` in `xlr8 Dark` to maintain WCAG AA ≥ 4.5:1 contrast) so all blue primary buttons (`Commit`, `Commit & Push`, `Sync`, `Push`, `Initialize Repository`, and dialogs) render crisp white text and icons.

### Fixed

- **`Shift+Enter` line breaks in terminal and AI TUI sessions (`src/input/mod.rs`, `src/input/keyboard.rs`, `src/session.rs`):** prioritize Kitty keyboard protocol (`\x1b[13;2u`) and `modifyOtherKeys` over `win32-input-mode`; send `ESC CR` (`\x1b\r`) for `Shift+Enter` in xterm mode and for VT-input TUIs (`ALT_SCREEN` / `BRACKETED_PASTE`, such as Claude Code, OpenCode, and Antigravity) under Windows ConPTY so `Shift+Enter` inserts a newline instead of submitting.
- **Multi-monitor window dragging flicker on Windows (`src/ui/chrome/win.rs`, `src/renderer/mod.rs`, `src/app.rs`):** defer `WM_DPICHANGED` resizing during `WM_ENTERSIZEMOVE`..`WM_EXITSIZEMOVE` and apply the new DPI once when the drag finishes, skip redundant `wgpu` surface reconfigurations when window dimensions are unchanged, and ignore no-op `ScaleFactorChanged` events.

## [1.0.0] - 2026-12-10

First stable multi-platform release of `xlr8` ([SPEC 21](specs/21-release-1-0-multiplataforma.md)), culminating twenty-one specs from `v0.1.0` to `v1.0.0`.

### Highlights (`0.1.0` → `1.0.0`)

- **High-performance GPU terminal:** custom `wgpu` cell renderer with instanced glyph atlas, SDF UI toolkit, damaged-line redraws, gap-free procedural box/block/mosaic/Braille/Powerline drawing, kitty keyboard protocol, `win32-input-mode`, truecolor, SGR 58 underlines, CJK/wide characters, and zero-CPU idle.
- **Command blocks, input editor & instant completion:** non-invasive shell integration (`pwsh`, Windows PowerShell 5.1, `bash`/Git Bash, `zsh`, `fish`), navigable command blocks, multiline input editor with syntax highlighting, frecency history, ghost text, single-press `Tab` completion, and fuzzy `Ctrl+R` search.
- **Workspaces, sessions & detachable windows:** mosaic terminal tiling, groups, pop-out OS windows for terminals/editor/diffs/tools panel, background session persistence (`session.json`) with safe `Ctrl+C` close, and desktop notifications.
- **Built-in developer tools:** `.gitignore`-aware Files explorer with full CRUD and 53 colored icons, multi-tab code editor with ~200 grammars, local validation (JSON/JSONC/TOML/YAML), external CLI linters, Problems tray, stdin/stdout formatting, local word completion, full Git Source Control panel (with hunk staging, commit graph, and optional OpenRouter AI commit messages), docked/floating localhost browser preview, and local command/AI usage Stats.
- **Customization & themes:** hot-reloaded `config.json` with JSON Schema, 10 bundled themes (`theme.json`), visual Settings center, theme editor, keybinding editor, and single-file settings export/import.

### Added

- **10-tab idle memory measurement in `xlr8 --bench perf` (`src/bench.rs`, `src/app/bench_perf.rs`, `src/app.rs`):** after the 1-tab idle window, opens 9 additional default-profile tabs, waits for stabilization (2 s), and reports `idle_10_tabs_rss_bytes` and `idle_10_tabs_private_bytes`.
- **Terminal comparison script (`scripts/bench-compare.ps1`) & `v1.0.0` audit (`docs/PERFORMANCE.md`):** reproducible Windows comparison against Windows Terminal, Alacritty, and WezTerm (marking uninstalled terminals `N/A`), plus full `v1.0.0` no-regression benchmark tables.
- **Multi-platform release workflow & native packaging (`.github/workflows/release.yml`, `packaging/`, `build.rs`):** automated tag-triggered (`v*.*.*`) and dry-run (`workflow_dispatch`) builds producing:
  - Windows (`x86_64`): portable `.zip` and WiX `.msi` installer (`packaging/windows/main.wxs`) with Start Menu shortcut, optional `PATH` registration, clean uninstall, and complete PE metadata/icon in `build.rs`.
  - macOS (universal `aarch64` + `x86_64` via `lipo`): `xlr8.app` (`packaging/macos/Info.plist`, `xlr8.icns`) packaged in `.dmg`.
  - Linux (`x86_64`, `browser` feature enabled): `.tar.gz`, `.deb` (`Depends: libwebkit2gtk-4.1-0, libgtk-3-0`, `.desktop`, AppStream metainfo, icon), and `.AppImage`.
  - `SHA256SUMS.txt` and automatic release notes extracted from `CHANGELOG.md`.
- **Third-party license inventory (`scripts/gen_third_party_licenses.py`, `THIRD_PARTY_LICENSES.md`):** reproducible audit consolidating all bundled asset notices and all 656 resolved crates from `cargo metadata`.
- **Community & documentation (`CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, `docs/FAQ.md`, `.github/ISSUE_TEMPLATE/`, `.github/PULL_REQUEST_TEMPLATE.md`):** Contributor Covenant v2.1, GitHub Security Advisories policy, spec-driven contribution guide, issue/PR templates, FAQ (including macOS Gatekeeper and Linux WebKitGTK), and updated `v1.0.0` `README.md`.

### Changed

- **Pre-1.0 code & logging cleanup (`src/`):** eliminated remaining fallible `.unwrap()`/`.expect()` calls on production paths and demoted routine startup/lifecycle `info!` logs to `debug!` so `RUST_LOG=info` stays quiet during normal runs.
- **Dependencies (`Cargo.lock`):** updated 40 crates to their latest Rust `1.85` (MSRV) compatible versions while preserving all documented version pins in `Cargo.toml`.

### Performance

- Full `release` audit (`--bench`, `typing`, `files`, `session`, `perf`) confirmed zero regressions against `v0.21.0`/`v0.22.0`: `first_frame_ms` `1,269–1,526 ms`, `frame_p99_ms` `1.77 ms` on 100 MB dump, `startup_pty_resizes = 1`, `idle_10_tabs_rss` `+3.2–4.0 MiB` over 1 tab (~2.2 MiB private per extra tab), and faster startup than Windows Terminal (`1,394.8 ms` vs `1,524.4 ms`).

## [0.22.0] - 2026-12-10

Built-in editor diagnostics, external CLI linters, collapsible Problems tray, stdin/stdout document formatting, and local word completion ([SPEC 19](specs/19-linter-diagnosticos-y-apoyo-editor.md)).

### Added

- **In-process local syntax validation (`src/lint/local.rs`):** runs on a lazily spawned `lint-worker` thread with a ~200 ms edit debounce and on file open without spawning subprocesses. Validates strict JSON, JSONC (comments and trailing commas in `.jsonc`, `tsconfig*.json`, `jsconfig*.json`, and `.vscode/*.json`), TOML (`toml`), YAML (`yaml-rust2`), and unclosed/unmatched delimiters (`()`, `[]`, `{}`) while ignoring strings, comments, and Rust lifetimes.
- **External CLI linters (`src/lint/cli.rs`, `src/lint/worker.rs`):** auto-detected on save (`code_editor.lint_on_save`, default `true`) and on demand (**Editor: Run Linter** / Problems tray Refresh button), checking local `node_modules/.bin/` and `.venv` before `PATH` and silently skipping missing binaries: Biome, ESLint, TypeScript (`tsc`), Ruff, and Rust (`cargo check`). Supports custom overrides and `regex` parsers under `code_editor.linters`, null stdin, `CREATE_NO_WINDOW` on Windows, 30 s process-tree timeout, automatic cancellation of superseded runs per document, and `[stale]` muting on subsequent edits.
- **Diagnostic rendering & collapsible Problems tray (`src/ui/viewer/code.rs`, `src/ui/viewer/problems.rs`):** wavy colored underlines (`ui.error`, `ui.warning`, `ui.accent`), gutter severity markers, hover tooltips with severity, rule code, source tool, and message, clickable `✕ N  ⚠ M` status bar counter with `"Linting…"` / `"Formatting…"` activity indicator, `F8` / `Shift+F8` cyclic navigation, and a resizable bottom **Problems** tray (`Ctrl+Shift+M` / `Cmd+Shift+M`) with `All` / `Errors` / `Warnings` filters and click-to-jump rows.
- **Stdin/stdout document formatting (`src/lint/format.rs`):** **Editor: Format Document** (`Shift+Alt+F` / `Shift+Option+F`) and optional `code_editor.format_on_save` (default `false`) supporting `rustfmt` (reading `Cargo.toml` edition), `biome format`, `prettier`, `ruff format`, `gofmt`, and `code_editor.formatters`. Applies formatted text as a single undoable step (`Ctrl+Z`), preserves approximate cursor line, discards stale results if edited during formatting, and enforces a 15 s timeout.
- **Local in-memory word completion (`src/files/complete.rs`, `src/ui/viewer/complete.rs`):** zero-allocation identifier scanner ranking up to 12 candidates by exact case, line proximity, and frequency (< 1 ms on 10,000 lines). Floating 8-row popup anchored to the cursor, auto-triggered after ≥ 2 identifier characters (`code_editor.word_completions`, default `true`) or manually with `Ctrl+Space`; `↑`/`↓` navigates, `Tab`/`Enter`/click inserts in one undo step, `Esc` dismisses.
- **Configuration, Settings & actions:** new `code_editor` keys (`local_validation`, `lint_on_save`, `format_on_save`, `word_completions`, `linters`, `formatters`) with hot-reload support, toggles in **Settings › Files › Code Editor**, six new configurable/palette actions (`editor_next_problem`, `editor_prev_problem`, `editor_toggle_problems`, `editor_format`, `editor_run_linter`, `editor_trigger_completion`), and updated `schemas/config.schema.json`.

## [0.21.0] - 2026-12-10

Performance, resource efficiency and instant `Tab` directory completion ([SPEC 20](specs/20-optimizacion-rendimiento-y-consumo.md)).

### Added

- **Reproducible performance benchmark (`xlr8 --bench perf`):** cross-platform submode (Windows, Linux, macOS) that measures executable size, `first_frame_ms`, `startup_pty_resizes`, idle RSS/private memory, active threads, 5 s idle CPU and redraws, and uncached/cached `Tab` completion latency on a synthetic 500-entry directory, writing `xlr8-bench-<unix_secs>.json`. Full before/after tables documented in [`docs/PERFORMANCE.md`](docs/PERFORMANCE.md).

### Fixed

- **Single-press `cd <Tab>` on uncached directories:** added `PendingTab` in `App` so a `Tab` press that misses `SuggestCache` resolves automatically when `UserEvent::SuggestCacheUpdated` arrives (inserting the common prefix, single match or opening `CompletionPopup`) without requiring a second `Tab` press; cancelled on any other key, tab switch, focus loss or 2 s timeout.
- **Directory-only suggestions for navigation commands:** `cd`, `pushd`, `rmdir` and `Set-Location` (case-insensitive on Windows/PowerShell) now suggest only directories, while general commands (`cat`, `code`, …) keep suggesting both files and directories.

### Performance

- **Faster `Tab` completion & live path prefetch:** typing `/`, `\` or a space in argument position prefetches the target directory in the background; `suggest-worker` prioritizes interactive `ListDir` jobs over background `Preload`/`ProjectFiles`, drops superseded `ListDir` jobs and removes the redundant `entry.file_type()` call (`tab_uncached_ms`: `3.8 ms` → `~1.1 ms`, `tab_cached_us`: `342 µs` → `~66 µs`).
- **Zero-allocation `TextCache` & faster per-frame UI/editor:** borrowed-key lookup eliminates `String` cloning on every hit, capacity raised from `512` to `2048` with partial 25 % LRU eviction; removed the `O(N²)` char-count loop and per-line `String` allocations in `src/ui/viewer/code.rs` (`scroll_frame_p99_ms`: `4.64 ms` → `2.34 ms`); recycled `Vec<HitRegion>` scratch buffers and cached top-bar navigation tooltips; reused Windows PDH GPU buffers in `UsageMonitor` and skipped redundant `AppUsageUpdated` redraws and idle PDH queries.
- **Lower RAM & VRAM footprint:** `GlyphAtlas::clear()` shrinks oversized textures back to `1024×1024`, clears icon layer caches on scale/font change and syncs atlas events after icon uploads; `overlay_glyphs` buffer shrunk from `rows × cols` to `cols`; consecutive `set_pipeline`/`set_bind_group` calls deduplicated; editable `FileView`s drop their duplicate `Document` once loaded into `CodeBuffer` and evict `HighlightCache` on inactive tabs (> 2 tabs); `FileTree` compacts orphan nodes; `fs-worker` caches compiled `DirRules` per `(dir, mtime)` and uses `DirEntry::metadata()`; `document::find_all` adds a zero-allocation ASCII case-insensitive fast path.
- **Faster startup, lazy workers & shorter locks:** `clipboard`, `scm-worker` and `settings-worker` spawn lazily on first use; `path-index`, `suggest-worker` and `detect_editors` defer past the first frame; `config-watch` moves directory creation and watcher setup off the main thread; initial pane insets and pre-first-frame resize coalescing reduce startup PTY resizes; `last_win32_request` uses SIMD `memchr_iter`; `render_blocks` snapshots visible rows under a brief `term.lock()` and runs shaping/GPU uploads lock-free.
- **Smaller binary & compact disk I/O:** moved `schemars` to `[dev-dependencies]` (embedding `schemas/*.json` via `include_str!` while keeping `schemas_up_to_date` in tests), switched `history.json`, `stats.json` and `ai_usage.json` to compact JSON, and compressed `assets/logo/xlr8-mark.bin` from `XLR8` (`131 KiB`) to RLE `XLB1` (`14.9 KiB`) — release binary reduced by `269.5 KiB` (`16,502,784` → `16,226,816` B).

## [0.20.0] - 2026-12-09

Built-in multi-tab code editor, full Files explorer CRUD with drag & drop, Vercel Docs Geist syntax palette and colored file/folder icons ([SPEC 18](specs/18-editor-de-codigo-explorador-e-iconos.md)).

### Added

- **Multi-tab built-in code editor:** opening files creates internal tabs inside the group's editor window instead of replacing the previous file (reopening an already-open file activates its tab; duplicate names disambiguate with their parent folder). Tabs show language icons, a dirty dot `●`, close `×`, middle-click close, drag-to-reorder, horizontal scroll, `Ctrl+Tab` / `Ctrl+Shift+Tab`, and `Ctrl+W` (`Cmd+W`). Open tabs and scroll positions are saved and restored in `session.json` (backward-compatible with v1 sessions). See [`docs/editor.md`](docs/editor.md).
- **Line-based editable `CodeBuffer` and local coding aids:** beam cursor, active-line highlight, mouse click/drag/double-click word/triple-click line selection, word navigation (`Ctrl+←/→`), smart `Home`, `Ctrl+Home`/`Ctrl+End`, line-delta undo/redo (`Ctrl+Z`, `Ctrl+Y` / `Ctrl+Shift+Z`, 500 states, 400 ms coalescing, exact clean tracking), auto-close pairs (`()`, `[]`, `{}`, `""`, `''`, `` `` `` with skip-over, paired backspace and selection wrap), auto-indent on `Enter`, `Tab`/`Shift+Tab` indent/unindent, language-aware `Ctrl+/` comment toggling, matching `()`/`[]`/`{}` bracket highlighting, `Alt+↑`/`Alt+↓` move lines, `Shift+Alt+↓` duplicate lines, and an expandable **Find & Replace** bar (`Ctrl+H` / `Cmd+Option+F`, single replace with `Enter`, single-undo `Replace All` with `Ctrl+Alt+Enter`).
- **Incremental highlighting & atomic save:** `HighlightRequest::Update` preserves checkpoints before the edited line with a ~30 ms debounce and version-based staleness rejection; `Ctrl+S` / `Ctrl+Shift+S` (`Cmd+S` / `Cmd+Shift+S`) save atomically via temp file + rename on `fs-worker`, preserving `LF`/`CRLF` line endings and UTF-8 BOM and suppressing self-triggered watcher reloads. External changes reload clean files silently and show a non-blocking **Changed on disk** (`Reload` / `Keep Mine`) or **Deleted on disk — Save to recreate** banner for dirty files. Closing a dirty tab, pane, or xlr8 asks `Save`, `Don't Save`, or `Cancel`. Files over 5 MB / 100,000 lines and Git Output open with a `Read-only` badge.
- **Editor status footer:** displays `Ln/Col` (and selection count), indentation (`Spaces: N` / `Tabs: N`), line ending (`LF`/`CRLF`), encoding (`UTF-8` / `UTF-8 BOM`), and language.
- **Files panel CRUD & drag & drop:** header action buttons (**New File**, **New Folder**, **Collapse All**, **Refresh**), inline tree input with live icon preview (nested paths like `a/b.rs` create parents and auto-open the new file; `F2` rename preselects the stem), **Duplicate**, **Move to Trash** (`Delete`, via the OS trash crate with permanent-delete fallback if unavailable), **Delete Permanently** (`Shift+Delete`), and drag & drop moving within the tree (ghost pill, destination/root highlight, ~500 ms auto-expand on closed folders, cycle and collision guards). Renaming or moving an open file updates its editor tab path without losing unsaved edits.
- **Colored file & semantic-folder icons (`XLB1`):** 53 multi-layer icons (`assets/file-icons/`, generated by `scripts/file_icons.py`, dark and light variants, ~108 KB total) drawn through the glyph atlas in the Files tree, editor tabs/headers, and Source Control lists, with Lucide monochrome fallback.
- **Extended syntax tokens & Vercel Docs palette:** three optional `ui.syntax` tokens (`tag`, `property`, `operator`) derived automatically for older themes without warnings; `xlr8 Dark` and `xlr8 Light` adopt the Vercel Docs Geist syntax palette (all other bundled themes stay unchanged).
- **Configuration, Settings & actions:** new `code_editor` section in `config.json` (`tab_size`, `insert_spaces`, `auto_close_brackets`, `auto_save`, `auto_save_delay_ms`, `trim_trailing_whitespace`, `confirm_trash`), **Settings › Files › Code Editor**, and seven configurable/palette actions (`editor_save`, `editor_save_all`, `editor_close_tab`, `editor_find_replace`, `editor_toggle_comment`, `files_new_file`, `files_new_folder`).

### Changed

- **Settings › Files** is organized into three sections: **Code Editor**, **Files & Diff**, and **External Editor**.
- `schemas/config.schema.json` and `schemas/theme.schema.json` updated for `code_editor` and `ui.syntax.{tag,property,operator}`.

## [0.19.0] - 2026-12-09

Windows of their own, a bigger default zoom, Settings in the terminals' place and a round of fixes, released without a spec (see [`specs/registro-sin-spec.md`](specs/registro-sin-spec.md)).

### Added

- **Windows of their own:** a terminal, a file or diff window, or the tools panel (Source Control and Files) moves to a separate system window with the new button in its header (picture-in-picture icon, «Open in a new window»). It can go anywhere, another monitor too, and keeps working as in the main window. It comes back with the same button («Return to the main window»), its own close button, or by dragging it onto the main window: while it moves, a «Drop here to dock» zone shows there. The last window of the main window stays in it; the browser stays in the main window (its tab brings the tools panel back). Detached windows are not saved with the session: they come back docked.

### Changed

- **Default zoom one step closer:** `font.size` is now 17 (was 16) and `ui_scale` 1.05 (was 1.0), what `Ctrl+=` gave before; that is the new zoom 0 (`Ctrl+0`). A `config.json` that sets either keeps its value.
- **Settings take the terminals' place,** as the Stats view does: the top bar, the side panels and the status line stay visible and usable (a click there closes Settings and goes on). The page content is centered at any width. The top bar's Settings button opens and closes them.
- The AI commit message button (`✦`) in Source Control is a full-size control with a larger glyph.
- «Open in editor» in file and diff windows uses a pencil icon (the pop-out arrow read as «new window»).
- Tooltips of list rows (Source Control and Files) hang from the pointer instead of being centered under the whole row.

### Fixed

- Closing Settings with its X closed xlr8: with custom window decorations the window's close button reached below the title bar, over the Settings close button.
- Hover highlights stayed on the widget that used to be under a still pointer when a list scrolled, reordered or grew (often lighting the row below the one clicked); the hover now follows the new layout on the next frame.
- The built-in browser reloaded whenever a terminal opened, the layout changed or a window was resized: the console repainting a server's URL after a resize was taken as the server restarting. URLs printed within 2 s of a resize no longer count as a restart.
- Side panels sometimes could not be resized and their edge showed no accent: a scrollbar along the same edge (the list's or the terminal's, even a hidden one) took the pointer. Resize handles (panel edges, the docked browser's, the gutters between terminals, the commit graph's) now come first.

## [0.18.0] - 2026-12-09

Integrated source control ([SPEC 17](specs/17-control-de-versiones-integrado.md)).

### Added

- **Source Control panel:** the tools panel's Changes tab becomes **Source Control** (`Ctrl+Shift+X`): the focused terminal's repository with a header (folder, branch chip, `↓N ↑M` or Publish, `…` menu, Refresh), a merge/rebase banner, a commit message box, a split Commit button and foldable sections (Merge Changes, Staged Changes, Changes, Stashes, Graph). Writes run on a new `scm-worker` thread, one at a time; nothing runs on the UI thread and no git process runs at rest. See [`docs/source-control.md`](docs/source-control.md).
- **Stage, unstage and discard** by file, by selection (`Ctrl`/`Shift`+click), per section (Stage All, Unstage All, Discard All) and per hunk from the diff window (Unstaged: Stage and Discard; Staged: Unstage). Keyboard on the list: arrows, `Enter`, `Space`, `Delete`, `Shift+F10`. Row menu with Open Changes, Open File, Open in editor, Copy path, Reveal and Add to .gitignore. Discards always ask (untracked files are deleted for good, and the dialog says so) unless «Don't ask again».
- **Commit:** message box on the input editor in the interface font, wrapping long lines at its width, three to ten lines high (`Ctrl+Enter` / `Cmd+Enter`, undo, `↑`/`↓` by visual row), «Message required», Commit (Amend) keeping the last message, Commit & Push, Commit & Sync; with an empty message and nothing changed the button becomes **Sync Changes N↓ M↑** (or Publish Branch / Publish Repository), smart commit (`source_control.smart_commit`: ask, always, never), Undo Last Commit (the message comes back; asks when the commit is already pushed). Hooks and signing work as in the terminal.
- **Branches:** a branch picker with fuzzy search (create, create from, local branches with `↓N ↑M` and age, remote branches tracked on checkout, tags detached), Stash & Checkout and Migrate Changes when local changes would be overwritten, rename, delete (asks to force an unmerged branch), publish.
- **Sync and remotes:** Pull, Pull (Rebase), Push, Push (Force with Lease), Fetch, Fetch (Prune), Fetch All Remotes, Sync; add, remove and rename remotes; a remote picker for branches without upstream; Cancel in the status line; «Run in Terminal» when credentials are missing or a network operation times out (300 s). Optional automatic fetch (`source_control.auto_fetch_minutes`, off by default).
- **Merges, rebases and conflicts:** Merge into current, Rebase current onto, Merge Changes with Accept Ours, Accept Theirs and Mark Resolved, and Continue / Abort.
- **Stashes:** Stash (optionally with untracked files and a message), Apply, Pop, Drop, Apply / Pop Latest, and each stash's files with their diff.
- **Tags:** create (annotated with a message), delete, push.
- **Commit graph:** lanes with rounded orthogonal connectors, merge rings, HEAD / branch / remote / tag badges, author and age, a tooltip with the full commit, Current or All scope, Fetch / Pull / Push, pages loaded while scrolling (`source_control.graph_page_size`), and each commit's files with their diff against the first parent.
- **Repositories:** Initialize Repository, Clone Repository (a new terminal opens in the clone) and Publish Repository to GitHub with `gh repo create` (private by default), with guidance when `gh` is missing or signed out.
- **AI commit messages through OpenRouter:** the `✦` button streams a Conventional Commits message from the staged diff (or the unstaged one with untracked names), cut to `source_control.ai.max_diff_kb`, with recent subjects as a style guide; secret-looking files are sent by name only; `Ctrl+Z` restores the previous text. Settings › Source Control stores the API key in the OS keyring (`OPENROUTER_API_KEY` as fallback), lists OpenRouter's models with prices (cached 24 h) and has a Test button.
- **Git Output:** every git and gh command xlr8 runs (reads included) in a read-only window, with credentials redacted; error toasts link to it.
- **Settings › Source Control** page and `source_control` in `config.json` (`auto_fetch_minutes`, `confirm_discard`, `smart_commit`, `graph_page_size`, `ai.model`, `ai.max_diff_kb`, `ai.recent_commits`, `ai.system_prompt`).
- **Palette and shortcuts:** `git_commit`, `git_checkout`, `git_sync`, `git_fetch`, `git_generate_message` and `git_output` (no default combination), plus `Git: …` palette commands.

### Changed

- The tools panel's Changes tab is now **Source Control**; its file list keeps the panel's filter and drops the «N files · +A −D» line (each section shows its count).
- Every git command (the status bar's and the file tree's too) runs through one runner with no prompts, a time limit that kills the whole process tree, and Git Output logging.
- Toasts can carry a link (Show Output, Run in Terminal).
- The tools panel (Source Control, Files, Browser) has no width limit of its own: it can be dragged until the terminals keep 200 px (was 960 px and 45 % of the window); the side panels together leave the terminals 200 px (was 80 % of the window).

## [0.17.0] - 2026-12-08

Terminals side by side, a tools panel and session management ([SPEC 16](specs/16-mosaico-grupos-y-panel-de-herramientas.md)).

### Added

- **Mosaic:** the active group's terminals show at once, tiled like a tiling window manager (one fills the area, two sit side by side, three are one tall and two stacked, four a 2×2 grid, then `⌈√n⌉` columns). Each window is a rounded card with a hairline border, a gap to the next one and a header with the tool's logo, its title, maximize and close; the focused one has a lighter grey border, the same grey that marks where a dragged window lands. Windows not focused show their blocks and their input editor. A click on a window focuses it; a click between the windows gives the focus to the app (the keyboard goes to no terminal and `close_tab` closes the last opened window). Drag a window by its header to move it: it follows the pointer faded while the others slide to show where it lands. Drag the gutters between windows to resize columns and rows. Every theme draws it with its own tokens.
- **Groups:** terminals live in groups («Group A», «Group B»…); the mosaic shows the active group. `Ctrl+Shift+T` opens a terminal in the active group, `Ctrl+Shift+G` (`new_group`) a new group with one terminal. The Sessions panel lists each group under its header (a chevron, its name and its count in a pill, the shown group on a soft tint; `+` on hover adds a terminal to it; a click shows it; right click: New terminal, Close group) and has a «New group» button. Groups are saved with the session.
- **Files and diffs in their own window:** opening a file or a change opens a window next to the terminal instead of covering it: one file window and one diff window per group, so opening another file (or diff) replaces what it shows. Its viewer bar is its header (drag it to move the window): as compact as a terminal window's (small icons, the diff modes as plain text, parts hidden when the window is narrow), with maximize and close; `Esc` closes it. Inside a window the diff shows one line number column. It runs no process.
- **Tools panel:** Changes, Files and the built-in browser are tabs of one side panel (like a code editor's views), moved together to the left or the right and resized together (up to 960 px, a page needs room). `Ctrl+Shift+X` Changes, `Ctrl+Shift+E` Files, `Ctrl+Shift+B` Browser (each closes the panel when it already shows that tab), `Ctrl+Alt+B` (`toggle_panel`) shows or hides the panel; `Ctrl+B` still shows or hides Sessions. The top bar keeps Sessions, the tools panel, Stats and Settings.
- **`reopen_closed_tab`** (`Ctrl+Alt+T`, `Cmd+Shift+T` on macOS): the last closed terminal comes back at its place with its profile, folder, name and output (up to 2,000 lines, the last 10 closed terminals); its program is not restarted.
- **Session context menu:** right click on a session (Sessions row or top tab): Rename, Duplicate, Restart, Move up / down, Copy path, Open folder, Close, Close others.
- **Status line:** a click on the folder opens it in the file manager; the chevron next to it opens «Open with»: the file manager, copy path and every installed editor that opens folders. File menus (Files, Changes, the viewer) list every installed editor too.
- **More editors detected:** Windsurf, Antigravity, Notepad++, Kate, GNOME Text Editor / gedit and Notepad.
- **Antigravity logo:** `agy` and `antigravity` show Google Antigravity's logo and name.

### Changed

- `Ctrl+=` / `Ctrl+-` / `Ctrl+0` zoom the whole interface with the terminal font (the browser page keeps its own zoom).
- `behavior.copy_on_select` is on by default.
- Settings › Profiles shows each shell's logo, as the sessions do.
- The top tabs are more compact (24 px high, 84–164 px wide).
- Dragging a session (Sessions panel or top tabs) moves it under the pointer, faded, and the others slide; the slot follows the dragged row's center.
- The side panels together may take up to 80 % of the window (was 70 %).
- `open_changes` moves to `Ctrl+Shift+X` (`Cmd+Shift+X`) and toggles the Changes tab; `new_tab` / `close_tab` are «New Terminal» / «Close Terminal» in the palette.

### Removed

- Floating Files/Changes and the floating or right-docked browser: they live in the tools panel (a saved floating layout opens docked).

### Fixed

- Icons sit in the exact center of their button backgrounds (bars, headers, close buttons, tabs, toasts, menus): an icon is centered by its drawn pixels, not by the icon font's box.

## [0.16.0] - 2026-12-06

Visual redesign ([SPEC 15](specs/15-rediseno-visual-paneles-laterales-y-stats.md), written after the release).

### Added

- **Side panels:** Sessions, Files and Changes are each a panel docked at the left or the right of the window, opened from the top bar, several at once and side by side (a second one opens next to the first). Each panel's header has its title, a button to move it to the other side, a float button (Files and Changes), a close button and its search field; each keeps its width, resized by its inner edge. The panels together take at most 70 % of the window. Their sides, widths and open state are saved with the session (`session.json` gains `layout.dock`; older files keep their sidebar).
- **Top bar navigation:** Sessions, Files, Changes (with the number of changed files), Stats, Browser (with the number of local servers) and, set apart, Settings, each drawn selected while its panel or view is open and with its shortcut in the tooltip. The old sidebar toggle and the section switcher are gone.
- **Stats view:** Stats is no longer a dialog: it takes the terminal's place between the side panels, on the terminal's background, like the settings screen, with a navigation column and five pages: **Overview** (commands, success rate, durations, focused time, a year of activity and the last 14 days), **Commands** (most used programs with their logos, directories, slowest commands), **AI usage** (tokens, estimated cost, active time and tasks; per agent with its logo, per hour and the last 14 days), **Models** (every model with its provider's logo, tokens and cost) and **Tasks**. Every tile, heatmap day, bar and row shows its details on hover (dates, breakdowns of tokens by kind, messages, cost, success rate, averages). `Tab` / `Shift+Tab` change the page, `Esc` or its close button closes it; a press outside it closes it and goes on.
- **AI tasks:** a task is a prompt a person sent to an agent (Claude Code user prompts that are text, not tool results or command output; Codex `user_message` events; Gemini CLI `user` messages; OpenCode `user` messages). Counted per agent and day, with tokens, cost and time per task. `ai_usage.json` moves to version 2: a version 1 file is read again from the logs and keeps the days and models whose logs are gone.
- **Official tool logos:** the logos are the tools' own artwork in their own colors (from the [svgl](https://github.com/pheralb/svgl) library, `assets/brands/svg/`), packed by `scripts/brands.py` into 128 px color layers with a variant for dark and for light backgrounds, and drawn through the glyph atlas like the xlr8 logo. New logos: Codex, Cursor, Amp and Qwen (`codex`, `cursor-agent`, `amp`, `qwen` are detected). The profile menu and the status line show the shell's logo (PowerShell, Bash, Command Prompt).
- **`paste_or_literal`** (`Ctrl+V` on Windows and Linux): pastes the clipboard's text in the terminal, the input editor and every text field; when the clipboard holds no text (an image), the key goes to the program as `^V`, so an agent can read the image.
- **New logo:** the pixel `>_` prompt (blue chevron, light underscore) on a black rounded tile, drawn from its cell grid by `scripts/logo.py`: `xlr8.svg` and `xlr8-mark.svg`, PNG 16 to 1024 px, `.ico`, `.icns`, the window icon and the interface mark, plus web assets (`assets/logo/web/`: favicons, Apple touch icon, 192/512 px and maskable icons) and social assets (`assets/logo/social/`: Open Graph 1200 × 630, GitHub preview 1280 × 640, X header 1500 × 500, avatars 400 and 1024 px).

### Changed

- **xlr8 Dark** is pure black with neutral greys (no blue or warm tint): background, top bar, panels and surfaces `#000000`, popups `#121212`, borders `#262626`, white text (`#ffffff`, the input editor too), descriptions and secondary text `#ababab`, selection `#3d3d3d`, and the accent the logo's blue `#519afd`. **xlr8 Light** is its counterpart: white surfaces, black text, `#545454` secondary text and `#e0e0e0` borders.
- The Sessions panel runs the full height of the window; the status line (shell, folder, branch) moves under the terminal, between the panels, without a surface or a border, with a folder icon for the path and the shell's logo.
- `+` (Sessions panel and top tabs) always opens the menu of every terminal profile; the split `▾` button is gone. `Ctrl+Shift+T` still opens the default profile.
- Session rows show the logo alone (no disc or ring), at 20 px; the active session and tab are on `accent_soft`.
- Hover is easier to see: buttons and icons turn `accent` blue over a stronger tint (hover 10 %, pressed 16 %).
- `toggle_sidebar` (`Ctrl+B`) shows and hides the Sessions panel; `toggle_files` and `open_changes` open their own panels.

### Fixed

- `Ctrl+V` did nothing in the terminal on Windows and Linux (only `Ctrl+Shift+V` pasted); a copy or paste while another program held the Windows clipboard was lost (now tried again for up to 100 ms).

### Removed

- The Simple Icons glyphs (`assets/brands/*.path`) and the `zeno` dependency.
- The Stats entry at the foot of the sidebar (Stats is in the top bar).

## [0.15.0] - 2026-12-06

### Added

- SPEC 14 — saved sessions, safe close, built-in browser, floating panels and desktop notifications ([`docs/sessions.md`](docs/sessions.md)):
  - **Saved session:** reopening xlr8 restores the window (position, size, monitor, maximized, full screen; centered on the main monitor if its monitor is gone), the sidebar (open, width, section, and the tree's expanded folders per root) and every tab in its order with the active one: profile, folder, titles, the open file or diff at its line, and its output with colors, attributes and links. The output is dimmed (60 %) above a `Session restored · <date>` band and its command blocks come back with their original time. Shells are started again in their folder (the profile's when it is gone, as the band says; the default profile, with a notice, when the profile is gone).
  - The session is saved by a `session-store` thread to `session.json` and one `session/<key>.ansi` file per tab (the last `session.max_lines_per_tab` lines of the main screen as text with SGR and OSC 8), atomically, 2 s after the last change and at most every `session.max_save_delay_secs` (10 s), and once more on close. Only the tabs whose output changed are written, and only their new lines are converted: the scrollback is cached per absolute line and read in chunks under the `Term` lock. The UI thread only sends small metadata.
  - Restored output is fed to the new `Term` by its reader thread before the shell's first byte and pushed into the scrollback, so ConPTY's first repaint or a `clear`/`cls` keeps it (`CSI 3 J` is ignored until the first live command ends). Restored commands are not counted again in the history or the statistics.
  - A command that was running when the session was saved comes back as `^C · interrupted when xlr8 closed` or `interrupted · xlr8 did not close cleanly` (crash, kill, power off), with `Rerun`, which puts the command in the input editor without running it.
  - One instance owns the session (`session.lock`); others start clean and never touch it. An unreadable `session.json` is renamed to `session.corrupt.json` with a notice; one from a newer xlr8 is left alone. `--profile` restores the session and adds that tab.
  - **Clear Saved Session** (palette, `clear_saved_session` without a default shortcut, and Settings → Session with two clicks) deletes the saved session.
  - **Safe close:** closing the window sends `Ctrl+C` to each busy tab (a running command or a full-screen program; on Linux and macOS also a tab without integration whose foreground process is not the shell), a second one 300 ms later (Claude Code needs two) and kills what is left at `session.close_timeout_ms` (1.5 s), without blocking the UI. The window shows `Stopping N processes…` meanwhile; closing it again ends at once. Then the session is saved with `clean_shutdown` and xlr8 exits. Closing a busy tab does the same in the background and the tab disappears at once. `session.confirm_close` (`"never"`, `"running"`, `"always"`) asks first in a dialog with `Don't ask again`.
  - **Local server detection:** the reader thread finds local server URLs in the output (`localhost`, `127.0.0.1`, `0.0.0.0`, `[::1]`, `[::]`, with or without scheme, even with the port colored as Vite does) with its own escape filter and `memmem`; a `port-probe` thread checks that the port listens (300 ms, three retries every 500 ms), again when a command ends. The top bar's Browser button shows how many the active tab has. `browser.detect_ports` turns the detection off.
  - **Built-in browser:** a browser panel inside xlr8 (`wry`: WebView2 on Windows, WKWebView on macOS, WebKitGTK on Linux under X11), docked on the right of the terminal (resizable by its left edge, the terminal keeps at least 320 px) or floating over it. xlr8 draws its toolbar: back, forward, reload/stop, an address field that takes a port (`3000`, `:5173`, `8080/api`), a local host, a URL, a host or a search (`browser.search_url`), the viewport (Responsive, Mobile 390 × 844, Tablet 820 × 1180), a console badge, DevTools, open in the system browser, float/dock and close; a strip of the listening local servers of every tab (the active tab's first) and a start page listing them. The Browser button and `open_browser` (`Ctrl+Shift+B` / `Cmd+Shift+B`) show and hide it, opening on the active tab's server or with the address field ready.
  - **Development helpers:** the page reloads when its server prints its URL again and answers (`browser.reload_on_restart`), the panel can open by itself on a new server (`browser.open_on_detect`), console errors, warnings, uncaught errors and rejected promises are counted in the toolbar (`browser.capture_console`; the tooltip shows the last one, a click opens DevTools), `Ctrl+click` on a local URL in the terminal opens it in the panel, `target="_blank"` links open in the panel and other schemes go to the system. Inside the page `Ctrl+L` goes to the address field, `Ctrl+Shift+B` closes the panel, `F12` opens DevTools and `F5`/`Ctrl+R` reload. The palette has `Open Port or URL in Browser…` and `Browser: …` commands (Float / Dock, Reload, DevTools, Next Viewport, Zoom In/Out/Reset, Copy URL, Open Page in System Browser, Clear Data and Reload). Browser data lives in `webview/` in the data folder.
  - **Floating panels:** Files and Changes can leave the sidebar into a floating panel (the float button next to their search field, or `Files: Float / Dock Files and Changes`) with its own switcher and search; the sidebar keeps Sessions. The browser and the explorer move by their header, resize by their edges and corners, stay inside the window, come to the front on click and dock back from their header.
  - Without the panel (`browser.embedded: false`, no WebView2 runtime, Wayland on Linux, or a build without the `browser` feature) the Browser button opens the system browser as before: with one server it opens it, with none or several a menu lists them with `Open port…`.
  - The browser (open, docked width or floating rectangle, viewport, zoom, page) and the floating explorer are saved with the session.
  - **Desktop notifications** (`notify-rust`, on a `notify-worker` thread): `OSC 9 ; <message>` (ConEmu's numbered subcommands, such as the `9;4` progress bar, ignored), `OSC 777 ; notify ; <title> ; <body>`, and commands that ran at least `notifications.long_command_secs` (10 s: `✓ <command>` or `✗ <command> · exit N` with the duration). Only for a tab you are not looking at (another tab or an unfocused window): the notification (one per tab every 2 s), a taskbar/Dock attention request and an `accent` dot on the tab and its sidebar row until you look at it. `notifications.enabled` and `notifications.osc` turn them off.
  - `config.json`: `session` (`restore`, `max_lines_per_tab`, `max_save_delay_secs`, `confirm_close`, `close_timeout_ms`), `browser` (`embedded`, `detect_ports`, `open_on_detect`, `reload_on_restart`, `capture_console`, `search_url`) and `notifications` (`enabled`, `osc`, `long_command_secs`), in the JSON Schema and in a new Settings page, **Session**, with Restore, Closing, Browser and Notifications sections; applied at once.
  - Lucide icons `bell`, `history`, `arrow-left`, `arrow-right`, `rotate-cw`, `smartphone`, `tablet`, `monitor`, `bug`, `panel-right`, `picture-in-picture-2` and `house`.
  - Cargo feature `browser` (default) for the built-in browser; Linux builds need `libwebkit2gtk-4.1-dev` (CI installs it).
  - `xlr8 --bench session`: restores a synthetic 10 × 5,000-line session while dumping the bench file and saving every second, then measures the snapshots, the longest `Term` lock and the reader's throughput with and without the port scanner (results in `docs/PERFORMANCE.md`).

### Changed

- Closing the window or a tab no longer kills the shells at once (see the safe close above).
- `open_browser` (`Ctrl+Shift+B` / `Cmd+Shift+B`, now «Toggle Browser») and the Browser button are no longer «coming soon»: they show the built-in browser.
- The terminal gets narrower while the browser is docked on its right; toasts stay out of the page.

### Performance

- The restored tabs other than the active one start right after the first frame: restoring 10 tabs does not delay it (−26 ms mean against no session, within noise).
- A snapshot holds the `Term` lock for at most 64,000 cells (1.81 ms at 160 columns), and the incremental one takes 2.5 ms; UI frames stay at 2.55 ms p99 while saving every second.
- The port scanner skips reads without a local host after a few SIMD searches: its cost is below the run-to-run noise of the reader's parsing.
- Release binary 13,850,624 bytes (+760 KiB: `notify-rust` and `wry`; the web engine is the system's). The built-in browser costs nothing until its first page: the webview is created then, and closing the panel only hides it.

## [0.14.0] - 2026-12-05

### Added

- SPEC 13 — file explorer, code viewer, git diff and «Open in editor»:
  - The sidebar has three sections, **Sessions**, **Files** and **Changes**, with a switcher in its header; the search field filters the active one. The top bar's Files button and `toggle_files` (`Ctrl+Shift+E` / `Cmd+Shift+E`) open and close it on Files, also with `layout.mode: "tabs"`.
  - **Files:** a lazy tree of the active tab's folder (it follows `cd` and the active tab), listed on the `fs-worker` thread with the `ignore` crate (`.gitignore`, `.ignore`, `.git/info/exclude` and the global excludes; `.git/` hidden). Folders first, colored Lucide icons by file type, git badges (`M`, `A`, `D`, `U`, `?`, `R`) and a dot on folders with the most severe badge below them. Folders over 5,000 entries show the first 5,000 and «N more — filter to find». Full keyboard (`↑`/`↓`, `→`, `←`, `Enter`, `Shift+F10`/Menu), «Go to repo root», and an empty state when the shell did not report its folder.
  - Filter by name: a fuzzy search over an index of up to 50,000 paths built in the background the first time you type (cancelled when the root changes or the sidebar closes), with «Indexing… N files» meanwhile.
  - A bounded folder watcher (`notify`, not recursive, at most 256 folders, 200 ms debounce) updates the tree, the changes and the open file within a second.
  - **Changes:** the files changed against `HEAD` in Staged and Unstaged groups with `+N −M` per file and «N files · +A −D» in all, a count on the switcher, and «Not a git repository» / «Working tree clean». Read with `git status --porcelain=v2` and `git diff --numstat` in the git worker (5 s timeout). `open_changes` (`Ctrl+Shift+G` / `Cmd+Shift+G`) opens the section and the first file's diff.
  - A context menu on Files and Changes rows (right click, `Shift+F10`, Menu key): Open, Open diff, Copy path, Copy relative path, Reveal in file manager (Explorer, Finder, or the D-Bus file manager with a fallback on Linux) and Open in your editor.
  - **Code viewer:** a file opens in place of the tab's terminal (the session keeps running; the PTY keeps its size) with a header (path, git badge, find, open in editor, copy path, close), line numbers, the current line, selection and copy, `Ctrl+G` / `Cmd+L` to go to a line, vertical and horizontal scrolling, a menu on each line (Copy, Copy path:line, Open in <editor> at line) and reloading when the file changes. UTF-8 and UTF-16 with a byte order mark; binary files, files over 5 MB or 100,000 lines (opened in plain text on request) and files over 64 MB get their own empty states. `Esc` goes back to the terminal.
  - Syntax highlighting with `syntect` and the `two-face` grammars, on a `highlight-worker` thread: grammars loaded on first use, detection by extension, file name and shebang, checkpoints every 256 lines so only the visible lines are highlighted, a 50 ms budget per 256 lines, and colors from the theme (ANSI colors and the new `ui.syntax_*` tokens), so changing the theme recolors without highlighting again.
  - Find in the viewer and the diff (`Ctrl+F` / `Cmd+F`): literal text, `Aa` for case, «i / N», `Enter`/`F3` and `Shift+Enter`/`Shift+F3`, up to 10,000 matches found on `fs-worker`.
  - **Diff view:** All (working tree against `HEAD`), Unstaged and Staged, inline or side by side (`Alt+V` / `Option+V`, the header's button or the palette; `diff.default_view`, side by side from 160 columns in `auto`), computed on a `diff-worker` thread with `similar` (Patience, 3 lines of context). Changed words are marked inside paired lines, syntax colors go on top, unchanged stretches fold into «⋯ N unchanged lines» rows that open with a click, renames show «old → new», and untracked, deleted, binary and large files are handled. `F7`/`Shift+F7` and `]`/`[` jump between hunks («Hunk i / N»), with marks on the scrollbar. A button switches between the file and its diff at the same line.
  - **Open in editor:** VS Code, Cursor, Zed, Sublime Text, JetBrains IDEs, Neovim, Vim and Helix detected on `PATH` and in their usual install folders (`editor-detect` thread). `open_in_editor` (`Ctrl+Shift+O` / `Cmd+Shift+O`) opens the open file at its line, or the tab's folder. Terminal editors open in a new xlr8 tab; GUI editors start without a console window. With none found, the system default app opens it.
  - `config.json`: `external_editor` (`preferred`: `"auto"`, an editor id or `"custom"` with `program` and argument lists, no shell), `files` (`show_hidden`, `respect_gitignore`) and `diff.default_view`, in the JSON Schema and in a new Settings page, **Files**, with the detected editors and «Rescan».
  - Optional theme tokens `ui.diff_added_bg`, `ui.diff_deleted_bg`, `ui.diff_added_word`, `ui.diff_deleted_word` and `ui.syntax` (comment, string, number, keyword, function, type, parameter, punctuation, heading), derived when missing and in the contrast test, the theme editor and [themes](docs/themes.md).
  - Palette entries «Show Changes», «Open Folder in Editor», «Reveal Current Folder» and «Diff: Toggle Inline/Side by Side».
  - Lucide icons `file-text`, `file-json`, `file-image`, `file-archive`, `file-lock`, `file-cog`, `git-compare`, `list-tree`, `external-link`, `folder-search` and `eye`.
  - `xlr8 --bench files`: a synthetic repository of 50,000 files and the tree, index, viewer, scroll and diff timings (see [performance](docs/PERFORMANCE.md)).

### Changed

- The top bar's Files button is enabled.
- The release binary grows by 2.1 MiB (the grammars and the regex engine).

### Fixed

- Theme editor: the color fields' widget ids collided with the export/import buttons (`COLOR_BASE` moved).

## [0.13.1] - 2026-12-02

Completes SPEC 12 (design system and visual polish): work left out of the v0.13.0 tag.

### Added

- The xlr8 logo: window and taskbar icon, Windows executable icon and version info (`build.rs` with `winresource`) and on the welcome screen (the top bar stays clean). Assets in `assets/logo/` (PNG 16 to 1024 px, `.ico`, `.icns`), built from the source image by `scripts/logo.py`; the interface draws the full-color logo as color layers in the glyph atlas.
- **Stats** (was Statistics) has two tabs. **General** keeps the command statistics and adds a year of daily activity as a contribution-style heatmap. **AI** shows the tokens, estimated cost and active time of Claude Code, Codex CLI, Gemini CLI and OpenCode, read from the logs they keep on this machine: per tool (with its logo), per model and provider (Anthropic, OpenAI, Google, local), per hour of the day, the last 7 days and its own heatmap. The logs are read incrementally on an `ai-usage` thread when Stats opens and the totals are kept in `ai_usage.json` (data directory), so they survive the tools deleting old logs. Costs are estimates from list prices (OpenCode's own cost is used as is). Read-only; exported and imported with the statistics.
- Session avatars: each sidebar session shows the logo of what runs in it (Claude, Gemini, Codex/OpenAI, OpenCode, Copilot, Ollama, pnpm, npm, Node, Yarn, Bun, Deno, Python, Docker, Git, Rust, Go, Vite) or of its shell (Bash, PowerShell, Command Prompt) in a circle, in the brand's own color on a disc tinted with it; the active session adds a ring of that color around the disc; the activity dot sits on its edge, and the git branch (or the directory) goes under the title. Tabs show the same logo in its color. Logos from Simple Icons (CC0), rasterized once per size into the glyph atlas.
- A search field at the top of the sidebar filters sessions by title, directory or branch (`Enter` opens the first match, `Esc` clears it).
- Actions `zoom_in` (`Ctrl+=`), `zoom_out` (`Ctrl+-`) and `zoom_reset` (`Ctrl+0`; `Cmd` on macOS): the terminal font of the session, not saved.
- `clear`, `cls`, `Clear-Host` and `reset` in the blocks view, and `Ctrl+L` (action `clear_screen`), leave the view blank with the earlier blocks just above it, reachable by scrolling; the `clear` block itself is not shown. The action `clear_blocks` (`Ctrl+Shift+K`, `Cmd+K`, and in the palette as `Clear Blocks`) removes them from the view.
- Optional theme tokens `ui.chip_background`, `ui.chip_text` and `ui.chip_branch` for the editor and block chips (grey by default), and `ui.chrome` for the top bar, sidebar and status bar (derived from `ui.surface`); all in the contrast test and the theme editor.

### Changed

- **Default look (design review):** xlr8 Dark is mostly black: `#000000` window chrome (top bar with the window buttons, sidebar, status bar), `#000000` terminal background, and dark blue-tinted greys only for borders, chips, the active session and dialogs (`surface` `#0b0e13`, `surface_elevated` `#121722`, `border` `#1c2330`, text `#e6e9ef`/`#8a94a6`), with blue (`#2f6feb`) only for the accent and focus. The default font is 16 px at 1.3 line height (was 15 at 1.2) and the interface type scale is one step larger (`BODY` 14, `LABEL` 13, `CAPTION` 12, `TITLE` 16, `HEADING` 22; icons 14 and 18 px; status bar 28 px).
- `toggle_sidebar` is `Ctrl+B` (`Cmd+B`; was `Ctrl+Shift+S`). In a full-screen app (tmux, vim) the key goes to the app.
- Tab and session titles say what runs: the running command (`Claude Code`, `Gemini CLI`, `pnpm dev`), else the program's title unless it is only a path, else the shell (`Bash`, `PowerShell`). A path or executable title such as `C:/Program Files/Git/bin/bash.exe` is never shown; the directory moved under the title in the sidebar.
- The sidebar header is the search field, `+` and `▾` (the `SESSIONS` accordion and its title are gone); the active session no longer has a side bar of color.
- Elevation is declared once: a hairline border on a lighter surface, without shadows.
- Tabs and sidebar sessions follow the design system: the active one sits on `surface_elevated`, the active tab has a 2 px `accent` underline that slides to the new active tab (240 ms), inactive ones are `text_muted`, reordering or closing slides the other tabs into place (160 ms), the background activity dot is `accent` (and `error` when a command failed), and the close button shows on hover or on the active tab.
- Command blocks follow the design system and are not cards: they span the view, without a surface or radius, set apart by space and a hairline; the header is one row with the abbreviated cwd, a branch chip, the start time, the duration and a status badge (a check icon, or a cross icon and the exit code) over the command; the selected block is a neutral `accent_soft` tint; the sticky header is the background with a hairline under it; a collapsed block shows `N lines hidden`; copy command, copy output, re-run and collapse float in a capsule at the top right while the block is hovered or selected.
- The input editor is docked to the bottom across the full width, on the terminal background, set apart from the blocks by a hairline on top. Its prompt row shows bordered chips for the cwd (with the profile icon), the git branch and the last command's status and duration (a check or cross icon, the exit code and the duration); it has no focus ring. While a command runs without the alternate screen it becomes a 24 px strip, `Direct input · Ctrl+C interrupts`, with the elapsed time and a stop button.

### Fixed

- `Ctrl+C` interrupts on Windows: the key sent `c` instead of 0x03 when the keyboard layout reported text for it, so `pnpm dev`, Claude Code, Gemini CLI or OpenCode did not stop.
- Bold and italic text of a font with a single face (a variable font such as Cascadia Code or Cascadia Mono) fell back to a proportional font, leaving gaps between letters (`Pl antillas`); the style is now synthesized in the terminal font.
- The status glyphs of AI agents (`⏺ ● ⎿ ✻ ✳ ✶ ✢ ✽`) came from fallback fonts at other sizes and baselines; they are drawn in code, centered in the cell.
- Git Bash on Windows lost the first letter of the first command after the window or the editor resized the terminal about half the time (`cd` ran as `d`, `echo` as `cho`). xlr8 now sends a NUL before the first input after a resize at a Git Bash prompt; readline ignores it (`set-mark`) and the command arrives whole.

## [0.13.0] - 2026-12-02

### Added

- SPEC 12 — design system and visual polish:
  - `xlr8 --bench typing`: key-to-present latency of 2,000 printable keys and 200 Backspaces, in the input editor and then in classic mode (`key_to_present_editor_ms_*`, `key_to_present_classic_ms_*`). Every bench report also has `first_frame_ms` (process start to the first `present`).
  - `config.json` keys `ui.animations` (`"on"`, `"reduced"`, `"off"`), `ui.smooth_scroll`, `ui.smooth_cursor` and `window.decorations` (`"custom"`, `"native"`), in the JSON Schema and in Settings → Appearance (the title bar row is hidden on macOS).
  - Optional theme tokens `ui.surface_overlay`, `ui.scrim`, `ui.shadow`, `ui.focus`, `ui.accent_soft` and `ui.on_accent`, derived from the theme's own colors when missing (see [themes](docs/themes.md)); the theme `version` does not change. The theme editor lists them as optional (`auto`).
  - WCAG 2.x contrast helpers (`relative_luminance`, `contrast_ratio`).
  - Design system tokens in `src/ui/design.rs` (spacing, radii, borders, state opacities, elevation levels, type scale, icon sizes, chrome heights) and motion tokens in `src/ui/anim.rs` (`FAST` 90 ms, `BASE` 160 ms, `SLOW` 240 ms, cubic easings). `ui.animations` applies to every animation of the interface map: `"off"` settles them at once, `"reduced"` keeps only fades of at most 90 ms.
  - Shared components in `src/ui/widgets.rs`: buttons (primary, secondary, ghost, danger, icon), chip, status badge, keycap, switch, text field, selectable list row, tooltip, empty state and scrollbar. The settings controls are drawn with them.
  - Welcome screen on the first run: a dialog over the scrim with six shortcuts (palette, new tab, settings, search, sidebar, history search) shown as keycaps from your real keybindings; `Esc`, `Enter` or `Get started` close it and record `"welcome_seen": true` in the new `state.json` (data directory, written atomically off the UI thread, never exported). The palette's `Show welcome` shows it again.
  - Custom window decorations on Windows and Linux (`window.decorations: "custom"`, the default): the top bar is the title bar, with minimize, maximize/restore and close at its right, a drag zone (always at least 48 px right of `+`), double click to maximize/restore and 6 px resize borders on every side and corner. On Windows the system shadow and rounded corners stay, and hovering maximize shows the snap layouts menu. If the desktop refuses to move or resize the window, xlr8 logs it, switches to the system title bar for the session and shows a toast once. `"native"` switches back live. The settings screen opens below the custom title bar.

### Changed

- The top bar is 40 px high (was 34).
- Tabs and sidebar sessions follow the design system: the active one sits on `surface_elevated` with a 2 px `accent` indicator that slides to the new active tab (240 ms), inactive ones are `text_muted`, reordering or closing slides the other tabs into place (160 ms), the background activity dot is `accent` (and `error` when a command failed), and the close button shows on hover or on the active tab.
- Command blocks follow the design system: blocks are set apart by 12 px of space and their surface (no separator lines); the header is one row with the abbreviated cwd, a branch chip, the start time, the duration and a status badge (`✓`, or `✗ <code>`) over the command; a failed block has a 2 px `error` accent on its left; the selected block is `accent_soft` with a `focus` border; a collapsed block shows `N lines hidden`; copy command, copy output, re-run and collapse float in a capsule at the top right while the block is hovered or selected.
- The input editor is a floating card (level 2, 10 px radius) 8 px from the window sides, the blocks and the status bar. Its prompt row shows chips for the cwd (with the profile icon), the git branch and the last command's status and duration (`✓ 1.2s`, `✗ 2 · 340ms`); it has a focus ring while it has the keyboard. While a command runs without the alternate screen it becomes a 24 px strip, `Direct input · Ctrl+C interrupts`, with the elapsed time and a stop button.
- Palette, profile menu, `Tab` completion, `Ctrl+R` history, tooltips and toasts follow the design system: the palette and the statistics are level 3 dialogs over a scrim, menus, popups, tooltips and toasts are level 2; they appear with a fade and a 4 px rise (160 ms) and leave with a fade (90 ms); selected rows are `accent_soft` with a 6 px radius; palette shortcuts are keycaps; the palette and `Ctrl+R` show an empty state (icon and hint) when nothing matches. Toasts honor `ui.animations` too.
- Status bar, statistics and settings follow the design system: the status bar is 24 px (was 26) with `CAPTION` text and small icons; statistics use the type scale and grid, with an empty state (icon and hint) before there is data; the settings screen has a 56 px header with the shared search field and close button, category rows with the selected one on `accent_soft`, `HEADING` page titles and an empty state when a search matches nothing.
- One scrollbar for the grid, the blocks, the palette, the `Tab` and `Ctrl+R` popups, the settings and the statistics (it replaces the grid's 3 px indicator and the ones of the blocks and the popup): 4 px at rest, 8 px on hover, its thumb drags, a press on its track moves one page, and it hides 1 s after the last scroll with a single redraw.
- Smooth scrolling (`ui.smooth_scroll`, on by default): the wheel, `Shift+PgUp`/`Shift+PgDn` and jumping between blocks scroll in pixels over 90 ms, in the grid too (the grid passes move by the fraction of a line and the line coming in is drawn on top), retargeting when another notch arrives. Touchpad pixel deltas apply directly and new output never animates (it ends a smooth scroll where it is).
- Smooth cursor (`ui.smooth_cursor`, off by default): the input editor caret and the classic-mode cursor slide to their new cell in 80 ms; never on the alternate screen, and they jump while the view scrolls.
- Hover and press feedback take 90 ms everywhere; the check mark after copying a block shows for 1.2 s and goes back with a single wakeup; the settings search shows a focus ring only when focused from the keyboard (`Ctrl+F`).

- Bundled themes: the xlr8 themes get a surface scale over the grid background (Dark: `surface` `#161b22`, `surface_elevated` `#1c2128`; Light: `#f6f8fa`, `#ffffff`; Mono: `#181818`, `#202020`; Mono Light: `#f2f2f2`, `#ffffff`), and every bundled theme reaches WCAG AA (4.5:1) for interface text: `ui.text_muted` of xlr8 Mono, xlr8 Mono Light, Catppuccin Mocha and Latte, Dracula, Nord, Gruvbox Dark and Tokyo Night moves toward the theme's foreground. ANSI colors, `foreground` and `background` are unchanged. A test checks the pairs of every bundled theme.

### Fixed

- The start time in block headers is local time (it was UTC).

### Removed

- The grid's 3 px scrollbar indicator of the renderer overlay, and the separate scroll indicators of the blocks view and the `Tab` popup (replaced by the shared scrollbar).

### Performance

- Nothing animates at rest: overlay, toast, tab and scroll animations last at most 240 ms and stop; the copy check mark and the scrollbar hide with one scheduled wakeup each. A smooth scroll redraws the grid only while it moves (90 ms); with `scroll_dy` at 0 the grid passes are unchanged.

## [0.12.0] - 2026-12-02

### Added

- SPEC 11 — built-in drawing characters and render quality:
  - Built-in drawing characters (`src/renderer/drawing/`): box drawing U+2500–257F (light, heavy, double and mixed lines, dashes, rounded corners, diagonals, half lines), block elements U+2580–259F (halves, eighths, quadrants, shades as uniform 25/50/75 % coverage), sextants U+1FB00–1FB3B, smooth mosaics U+1FB3C–1FB6F, eighths U+1FB70–1FB8B, octants U+1CD00–1CDE5 (Unicode 16), Braille U+2800–28FF and Powerline U+E0B0–E0BF are drawn in code, sized exactly to the cell (line height included), so the logos and mascots of Claude Code, Gemini CLI and Codex CLI, btop graphs, tmux and lazygit borders and Powerline prompts have no gaps between cells. Straight parts are whole pixels; curves, diagonals and Powerline shapes use 4×4 supersampling. Lines are as thick as the font's underline (heavy = 2×) and every arm of a given weight sits at the same position in every cell, so neighbours meet pixel for pixel. Bold and italic draw the same glyph.
  - `font.builtin_box_drawing` (default `true`) and its `Built-in box drawing` switch in Settings → Appearance; `false` takes those characters from the font again. Applied live.
  - `xlr8 --bench drawing`: the 100 MB bench made of every built-in range in 256-color and truecolor. Every bench report now also has `kind`, `builtin_box_drawing`, `raster_builtin_us` and `raster_font_us` (mean first-use time of a built-in and a font glyph).
  - `scripts/drawing-sample.ps1` and `scripts/drawing-sample.sh`: every range in tables, a box drawing joins table, a shade gradient, a Braille wave, a Powerline prompt and a synthetic logo drawn with half blocks, sextants and octants.

### Changed

- Text coverage is corrected by the text color's luminance, DirectWrite grayscale style (enhanced contrast 0.5, gamma 1.8), in the grid and UI glyph shaders, so light-on-dark and dark-on-light text keep a similar weight. Built-in drawing characters are not corrected (`BUILTIN_FLAG`, bit 15 of the glyph instance height; an atlas `y` offset in the UI glyph pass).
- UI rects are snapped to whole physical pixels (`snap_rect` in `UiDrawList::push_rect`): straight edges and 1 px borders draw fully opaque at 1.0, 1.25, 1.5 and 2.0 scale; only rounded corners are antialiased. UI text origins, glyph positions, baselines and icon boxes are whole pixels too.
- The `Globals` uniform grows from 64 to 80 bytes (text correction constants).

### Performance

- A built-in glyph is drawn once per cell size and cached in the existing glyph atlas; glyph instances do not grow. Cache hits never read the clock.

## [0.11.2] - 2026-12-01

### Fixed

- Shells started without `TERM` in their environment (xlr8 opened from the Finder or a desktop launcher, CI runners) fell back to a dumb terminal: zsh drew no prompt and macOS's bash 3.2 showed `<`, so the integration never saw its marks. Every profile now gets `TERM=xterm-256color` and `COLORTERM=truecolor` (a profile's `env` can still override them).
- fish >= 4 emits its own `OSC 133` marks, and its `133;C` arrives before xlr8's `633;E`: commands were recorded without their text. The command text now fills the running record when it arrives late.
- A profile `command` written with `\` separators (a Windows path in a `config.json` from another machine) is recognised on Linux and macOS too.
- Tests: the fish blocks-mode check used POSIX syntax.
- CI: zsh on the Ubuntu runner stopped at compinit's "insecure directories" question; the workflow fixes the runner's directory permissions.

### Known issues

- macOS's bash 3.2: a line that is only a subshell (`(exit 7)`) creates no block.

## [0.11.1] - 2026-12-01

### Fixed

- CI on Linux and macOS: Windows-only code (`days_from_civil`, `SettingsJob::AwaitDialog`, the `PATHEXT` lookup in `src/editor/highlight.rs`) is now gated with `cfg`, so `cargo clippy -D warnings` no longer fails with dead-code and `needless_bool` errors there.

## [0.11.0] - 2026-12-01

### Added

- SPEC 10 — settings center:
  - Settings screen (`src/ui/settings/mod.rs`): full-window opaque overlay with a category column (`Appearance`, `Themes`, `Terminal`, `Profiles`, `Layout`, `Keybindings`, `History`, `config.json`, `Advanced`), a search box and `×`. Opened with the new `open_settings` action (`Ctrl+,` / `Cmd+,`), the `Settings` palette entry, the new `Theme gallery` palette entry and the top bar `Settings` button (no longer "coming soon"). While open, no key or click reaches the PTY or the input editor and PTY output does not redraw the hidden terminal; closed, it holds no state. The open time is logged at `debug` (`settings opened in N ms`).
  - Option registry (`src/ui/settings/fields.rs`): one `FieldDesc` per leaf key of `config.json`; a test checks it against `config_schema()` (keys, doc-comment help, choices), so a new key cannot ship without its control.
  - Toolkit controls (`src/ui/settings/controls.rs`): switch, number field with `−`/`+` and range, slider (written on release), dropdown, one-line text field, editable text list, key/value list, buttons and the `↺` reset button shown when a value differs from its default.
  - Minimal `config.json` edits (`src/config/patch.rs`): `ConfigPatch` sets or removes one key on the JSON tree, keeps the user's key order (`serde_json` `preserve_order`), removes keys set back to their default and objects left empty, and creates `config.json` when missing. A file with a syntax error is never written (`"config.json has a syntax error — fix it in the config.json page"`).
  - `settings-worker` thread (`src/ui/settings/worker.rs`): every read and write of `config.json`, themes and bundles; patches coalesced by path and written at most every 50 ms, theme writes debounced 300 ms per file, validation with the reload rules. Changes apply through the SPEC 04 watcher (one application path).
  - Font picker (`src/renderer/fonts.rs`, `src/ui/settings/font_picker.rs`): installed monospace families (listed once per run from the loaded font database), text filter, `System default`, and a sample line drawn in the highlighted family only.
  - Profiles page (`src/ui/settings/profiles.rs`): detected and custom profiles; create, duplicate, hide/show, make default, delete (custom, two steps) and reset an edited detected profile; a form for `name`, `command`, `args`, `env` (empty value = `null`), `cwd`, `icon`, `integration` and `hidden`.
  - Keybinding editor (`src/ui/settings/keybindings.rs`): every action with its combination on this OS and a filter; `Redefine` captures the next combination (`Esc` cancels, `Backspace` disables, keys without a modifier are refused except `F1`–`F24`); conflicts show `Used by …` with `Reassign` / `Cancel`; writes to `keybindings.<os>` or, with `Apply to all platforms`, to the general map; `↺` removes an override.
  - Theme gallery (`src/ui/settings/themes.rs`): a card per bundled and user theme with a preview drawn from its colors; a click applies it; `Duplicate`, `Edit`, `Rename`, `Delete` (two steps; the active theme falls back to `xlr8 Dark` first), `Export…` and `Import theme…` (a taken name becomes `"<name> (2)"`).
  - Theme editor (`src/ui/settings/theme_editor.rs`, `src/ui/settings/color_picker.rs`): name, author, variant and every color with a `#rrggbb` field (invalid input is marked and applies nothing), a swatch and H/S/V sliders; changes show at once on the active theme and are written to `themes/<slug>.json` within ~300 ms.
  - `config.json` page (`src/editor/json.rs`, `src/editor/render.rs`, `src/ui/settings/json_page.rs`): the file in the input editor's document mode (line-number gutter, scroll on both axes, JSON highlighting), validation 150 ms after the last key with errors and warnings marked on their line and listed in a panel, `Ctrl+S` / `Cmd+S` to save (refused on a syntax error), and bars for unsaved changes (`Save` / `Discard` / `Cancel`) and for a file changed on disk (`Reload` / `Keep mine`).
  - Export and import (`src/config/transfer.rs`, `src/ui/settings/transfer.rs`): native dialogs with `rfd`; `Export settings…` with `Include history` / `Include statistics` (unchecked each time); `Import settings…` shows a summary (config, themes, themes it replaces, history, statistics, warnings) before writing; `Open config folder`; `Reset all settings` (two steps, keeps `config.json.bak`). On Linux without a desktop portal, exports go to `data_dir/exports/`.
  - Settings search: filters options by label, help and key, keybinding actions and themes; results grouped by page and editable in place; `Ctrl+F` / `Cmd+F` focuses the box.
  - Updated `README.md`, `docs/configuration.md`, `docs/themes.md`, `docs/shortcuts.md` and `docs/ROADMAP.md`.

### Changed

- Profiles are merged with the current config when used, so profiles created or edited in the settings screen appear in the profile menu at once (SPEC 05 applied edits on the next start).
- `transfer::export` takes `ExportOptions`; `--export-settings` still includes history and statistics.
- The JSON Schemas list properties in field order (`serde_json` `preserve_order`); their content is unchanged.
- Lucide icon subset regenerated with `rotate-ccw`, `minus`, `chevron-up`, `download`, `upload`, `trash-2` and `pencil` (32 icons, 9.6 KiB); existing glyphs unchanged.

### Performance

- Opening the settings screen does no disk I/O on the UI thread; themes and `config.json` arrive from `settings-worker`, and the font list is built only when the picker first opens.
- Closed, the settings screen holds no state and costs no frames.

## [0.10.0] - 2026-12-01

### Added

- SPEC 09 — smart history, autocompletion and usage statistics:
  - Configuration (`src/config/mod.rs`, `schemas/config.schema.json`): new `"history"` section (`enabled: true`, `max_entries: 10000`, clamped to `100..=100000`) with hot reload; lowering `max_entries` trims the history in memory and on disk.
  - Local time without new dependencies (`src/localtime.rs`): UTC offset from the OS (`localtime_r` on Unix, `GetTimeZoneInformation` + `SystemTimeToTzSpecificLocalTime` on Windows) with UTC fallback, used to group statistics by local day.
  - Persistent history (`src/history/mod.rs`): only commands with text, `Succeeded` and exit code `0` from integrated tabs (`Editor` or `Classic`); commands starting with a space or tab never enter (the editor marks its own submissions private even if the shell strips the space). Exact-text deduplication, up to 4 git projects per entry, frecency ranking (`count × age weight × 2 in the active project`), batch eviction of the lowest-ranked 1 %, merge for imports, and `history.json` with `/` paths on every platform.
  - Usage statistics (`src/history/stats.rs`): totals (run, succeeded, failed, interrupted, duration), most used programs (first token, without path, `PATHEXT` extension and case on Windows) and directories, the 10 slowest commands (never private ones), and focused time per local day accumulated without timers (input and focus events, 5-minute idle cutoff, 365 days kept).
  - Background store (`src/history/store.rs`, `src/persist.rs`): `history-store` thread with a mirror copy of the history and statistics; loads both files at startup (`UserEvent::HistoryLoaded`, startup never waits), serializes only when a write is due, merges or adopts files changed outside xlr8 (`--import-settings` while running), quarantines corrupt files as `<name>.corrupt-<ts>.json` with a toast, and flushes on exit (waiting at most 1 s). `JsonWriter` (debounce 2 s, at most 30 s, atomic writes) is reusable by SPEC 12.
  - Ghost text from the history (`src/suggest/mod.rs`): exact, case-sensitive prefix, single line, cursor at the end, no selection, no popup; `→`/`End` accept it all and `Ctrl+→` (`Option+→` on macOS) the next word. `↑`/`↓` walk the tab's session commands (failed ones included) and then the persistent history.
  - `Tab` completion (`src/suggest/context.rs`, `src/suggest/providers.rs`, `src/ui/completion_popup.rs`): zsh style (one candidate inserted, several insert the common prefix and open a popup anchored above the cursor, 10 visible rows, 50 candidates, source tags). Providers: history commands and `PATH` executables + shell builtins for the command; files and folders (hidden only after `.`, folders with a trailing separator, paths with spaces quoted per shell) for arguments; git subcommands and branches; `npm run`/`pnpm run`/`yarn`/`bun run` scripts; Makefile targets; `cargo` subcommands and `.cargo/config.toml` aliases.
  - `suggest-worker` thread (`src/suggest/worker.rs`): directory listings (at most 2,000 entries), `package.json`, `Makefile`, `.cargo/config.toml` and project roots, cached by `mtime` and preloaded when a tab changes `cwd` (`OSC 7`). Branches come from `git for-each-ref` on the `GitWorker` thread, cached per repo and refreshed with the git status. `CommandIndex` publishes a sorted name list for prefix search.
  - `Ctrl+R` history search (`src/ui/history_search.rs`, new `history_search` action): only in the input editor (in classic mode and TUIs `Ctrl+R` reaches the PTY); fuzzy search over the whole history ordered by score then frecency, incremental refiltering, rows with `count` and relative age, `Enter` inserts without running and `Esc` restores the draft.
  - Statistics panel (`src/ui/stats_panel.rs`): centered scrollable modal with summary, top 10 programs and directories, focused time of the last 14 days and the 10 slowest commands; opened with `open_stats` from the palette or the new `Statistics` entry at the foot of the sidebar (`Icon::Chart`).
  - Palette actions `open_stats`, `pause_history` (`Pause history` / `Resume history`, this session only), `clear_history` and `reset_stats`, the last two with a two-step confirmation (`"Confirm: clear N entries?"`, `"Confirm: reset statistics?"`).
  - Settings bundle `format: 2` (`src/config/transfer.rs`): optional `history` and `stats`; `--import-settings` accepts formats 1 and 2, merges the history and replaces the statistics keeping `stats.json.bak`, validating everything before writing.
  - Updated `docs/configuration.md`, `docs/shortcuts.md`, `docs/ROADMAP.md` and `README.md`.

### Changed

- `Tab` in the input editor completes instead of inserting two spaces.
- The editor lexer is a pure `lex()` shared by syntax highlighting and completion (`src/editor/highlight.rs`).
- `CompletionItem` gains `kind` and `replace`; `EditorSnapshot` gains `project` and `has_selection`.
- Lucide icon subset regenerated with `chart-column` (25 icons, 8.1 KiB); existing codepoints unchanged.

### Performance

- Ghost text: `best_prefix` over 50,000 entries with a 1-character prefix matching all of them takes ~0.3 ms (release), thanks to ranking keys stored contiguously in prefix order.
- `Tab` popup over 50,000 entries: ~1.2 ms (top-50 selection in O(n)).
- `Ctrl+R` over 50,000 entries: ~18 ms to open or refilter in the worst case, with an allocation-free `FuzzyQuery` (same scores as `fuzzy_score`).
- No new runtime dependencies.

## [0.9.0] - 2026-12-01

### Added

- SPEC 08 — command blocks and built-in multiline input editor:
  - Configuration (`src/config/mod.rs`, `schemas/config.schema.json`): new `"blocks"` (`enabled: true`) and `"editor"` (`submit_on_enter: true`, `max_height_lines: 8`, clamped to `2..=32`) sections with hot reload, JSON Schema updates and unit tests.
  - Minimal single-line prompt in shell integration (`src/shell/integration.rs`, `assets/shell-integration/`): when `blocks.enabled` is `true`, xlr8 injects `XLR8_BLOCKS=1` (unset for child processes) so `xlr8.ps1`, `xlr8.bash`, `zsh/.zshrc` and `xlr8.fish` emit only `OSC 133;A`, `OSC 133;B` and `OSC 7` without multiline/redraw artifacts; setting `blocks.enabled: false` preserves the user's original prompt.
  - Zero-copy command blocks & virtual scroll (`src/blocks/mod.rs`, `src/blocks/render.rs`, `src/renderer/grid.rs`): `BlockViewport` with O(log N) binary-search visibility and `ProjectedRow` rendering directly from `alacritty_terminal`'s grid/scrollback (smooth O(visible rows) scrolling even on 100,000-line blocks without duplicating cells), pre-command banner block, per-block `git_branch` snapshot, sticky header on tall outputs, scrollback eviction banner (`"Output truncated (evicted from scrollback)"`), block selection (`prev_block` / `next_block`: `Ctrl+↑/↓` on Win/Linux, `Cmd+↑/↓` on macOS), and hover/selection header actions (copy command, copy output directly from `Term`, re-run, collapse/expand).
  - Built-in multiline input editor (`src/editor/mod.rs`, `src/editor/highlight.rs`, `src/editor/render.rs`): fixed bottom panel with xlr8's own compact prompt (profile icon, abbreviated `cwd`, git branch), multiline editing (`Enter` / `Shift+Enter`, auto-grow up to `max_height_lines` with internal scroll), word movement/deletion, `Home`/`End`, keyboard & mouse selection (drag, double/triple click), clipboard, undo/redo, session history navigation (`↑`/`↓` preserving draft), non-blocking lexical highlighting backed by a background `PATH` `CommandIndex` (`path-index` thread + per-shell builtins), bracketed-paste multiline submission, and the SPEC 09 `CompletionProvider` extension point (`NullCompletionProvider`, ghost text in `ui.text_muted`, `cursor_pixel_rect()`).
  - Per-tab `InputMode` state machine (`Editor`, `DirectCommand`, `DirectTui`, `Classic`) in `src/tabs.rs` and `src/app.rs`: dims the editor to `"Running · Ctrl+C"` with a quick Stop button while a command runs on the main screen, and hides the editor completely (100 % native grid + direct keyboard/mouse to PTY) in alt-screen, mouse mode or kitty keyboard protocol (`vim`, `htop`, Claude Code, Codex CLI).
  - Updated `docs/configuration.md`, `docs/shortcuts.md`, `docs/shell-integration.md`, `docs/ROADMAP.md` and `README.md`.

### Changed

- `ViewportInsets.bottom` dynamically includes the built-in input editor height in `Editor` and `DirectCommand` modes and drops back to statusbar-only height in `DirectTui` and `Classic` modes.
- Mouse selection (`pixel_to_block_cell`) and incremental search (`SearchState::update_visible_range`) now map seamlessly onto projected rows in blocks view.

## [0.8.0] - 2026-12-01

### Added

- SPEC 07 — multi-session tabs, resizable sidebar, configurable shortcuts and fuzzy command palette:
  - Multi-session management (`src/tabs.rs`, `src/event.rs`, `src/session.rs`): `TabId`-tagged session events, `Tab` and `TabManager` (per-tab `TermSession`, search state, scrollbar, bell, OSC/custom titles, `cwd`, `git_status`, background activity indicator and `Profile`), and non-blocking `TermSession::spawn_async` on a dedicated `tab-spawn` thread. New tabs inherit the active tab's `cwd` (via `OSC 7`) unless the profile specifies an explicit `cwd`. Closing a tab kills its child process immediately; closing the last tab exits the window cleanly.
  - Unified top bar with horizontal tab strip (`src/ui/topbar.rs`): sidebar toggle button (`Icon::PanelLeft`), horizontal tabs with profile icon, title (`custom_title → osc_title → cwd → profile`), background activity/finished dot (`Running`, `Finished { ok }`), close `×` button, middle-click close, double-click / `F2` inline rename, horizontal drag-and-drop reorder, overflow wheel scrolling, and split `+` / `▾` new-tab button.
  - Resizable and collapsible left sidebar (`src/ui/sidebar.rs`): extensible `SidebarSection` contract (`Sessions` in SPEC 07), two-line vertical session rows (icon, title, abbreviated `cwd`, git branch + dirty marker, activity dot, `×`, middle-click, double-click rename, vertical drag-and-drop, scroll, split `+` / `▾`), right-edge resize handle (`160..=480` px logical, capped at 45 % of window width), and 150 ms animated collapse/expand (`AnimKey::SidebarWidth`) with deferred PTY resize once settled.
  - Layout modes in `config.json` (`layout: { mode, sidebar_width, sidebar_open }` with `"both"` default, `"tabs"`, and `"sidebar"`), JSON Schema updated (`schemas/config.schema.json`), hot-reloaded on save, with interactive toggles/resizes kept in memory.
  - Profile dropdown menu (`src/ui/profile_menu.rs`): lists visible SPEC 05 profiles with icon and name, anchored to `▾` / right-click on `+` or `new_tab_with_profile`, navigable with keyboard and mouse.
  - Expanded configurable shortcuts (`src/bindings.rs`): 28 actions with Windows/Linux and macOS defaults (`new_tab`, `new_tab_with_profile`, `close_tab`, `next_tab`, `prev_tab`, `select_tab_1`–`select_tab_9`, `rename_tab`, `toggle_sidebar`, `open_palette`, and reserved `toggle_files`, `open_browser`, `open_in_editor`), `Keymap::combo_label` formatting, conflict detection and unit tests.
  - Command palette (`src/ui/palette.rs`, `Ctrl+Shift+P` / `Cmd+Shift+P`): centered modal with `fuzzy_score` matching across actions (with current shortcut badge), open tabs, visible profiles, and themes (bundled + user `themes/*.json`, applied live in memory without modifying `config.json`).
  - Per-`cwd` caching and deduplication in `GitWorker` (`src/git.rs`), refreshing git branches for both active and background tabs on `cwd` change, command end (`OSC 133;D`) and window focus with zero polling.
  - `docs/shortcuts.md` and updated `docs/configuration.md`.

### Changed

- `ViewportInsets` now includes `left` for the sidebar, subtracted in `TermSize::from_pixels`, `GridLayout`, `Globals.origin[0]`, overlay bar, bell flash, scrollbar and `pixel_to_cell`.
- Background tabs keep reading PTY bytes and `OSC 133`/`7` marks on their own threads without triggering grid rebuilds or redraws on `PtyOutput`.

### Performance

- `xlr8 --bench` (with sidebar, unified top bar and status bar active, `115×37` grid, NVIDIA RTX 4050 Vulkan/Mailbox): `0.884 MB/s`, `frame_mean_ms = 1.22 ms`, `frame_p99_ms = 1.82 ms` — no regression against v0.7.0 and well within SPEC 02's 8 ms budget.
- No new runtime dependencies added.

## [0.7.0] - 2026-12-01

### Added

- SPEC 06 — custom `wgpu` UI toolkit, window chrome and background git status:
  - Instanced UI primitives (`src/ui/primitives.rs`, `ui_rect.wgsl`, `ui_glyph.wgsl`) rendered in the same `wgpu` render pass: SDF rounded rectangles with per-corner radii, border, soft drop shadow and clip rect, plus free-positioned UI glyphs sharing the `GlyphAtlas`.
  - Cached single-line UI text shaping (`src/ui/text.rs`) on `cosmic-text` + `swash` (`Family::SansSerif`, user monospace, and icon font) with ellipsis truncation and scale invalidation.
  - Embedded Lucide icon font subset (`assets/icons/lucide-subset.ttf`, 7.6 KiB, 24 icons, ISC license documented in `assets/icons/LICENSE.md`).
  - Immediate-mode layout helpers (`Row`, `Column`, `Padding`, `Align`), hit-testing (`HitRegion`, `Hovered`/`Pressed`/`Disabled`), automatic cursor icon switching, 400 ms tooltips clamped to the viewport, and demand-driven animations (`next_frame_at() == None` at rest).
  - Top bar (`src/ui/topbar.rs`): displays `OSC 0/2 title → abbreviated cwd → active profile`, plus disabled placeholder buttons (Files, Browser, Settings) with tooltips; on macOS integrates with a transparent titlebar (`titlebar_transparent` + `fullsize_content_view`), reserving space for traffic lights and supporting window dragging.
  - Status bar (`src/ui/statusbar.rs`): active shell profile with icon, abbreviated cwd (`~` + middle-segment shortening + full-path tooltip), and right-aligned git status block (branch or `@short-oid` detached HEAD, ahead/behind `↑N ↓M`, dirty dot, and `+N −M` diff lines vs HEAD) hidden outside git repos.
  - Background `git-worker` thread (`src/git.rs`) running the `git` CLI (`git status --porcelain=v2 --branch` + `git diff --numstat HEAD`, fallback `--cached` on initial repos) with `GIT_OPTIONAL_LOCKS=0`, `CREATE_NO_WINDOW` on Windows, 150 ms debounce, generation-based cancellation, and 2 s timeout. Triggered on startup, command end (`OSC 133;D`), cwd change (`OSC 7`) and window focus — zero polling.
  - Stackable toast notifications (`src/ui/toast.rs`, up to 4 in the bottom-right corner above the status bar) with `Info`/`Warning`/`Error` styles, 5 s auto-dismiss paused on hover, manual `×` close and entrance fade.

### Changed

- Terminal viewport now subtracts `ViewportInsets { top, bottom }` for the top bar and status bar in `TermSize::from_pixels`, `GridLayout`, `Globals` (64-byte aligned), cursor, scrollbar, bell flash and pointer hit-testing.
- Hot-reloading `ui_scale` or `theme` in `config.json` now updates chrome heights, UI fonts, icons, colors, terminal grid size and PTY in place.
- Configuration, theme and unknown `--profile` warnings/errors are now shown as toast notifications instead of `Prompt::Notice` in the overlay row (the overlay row is now dedicated to search and multi-line paste confirmation).

### Performance

- `xlr8 --bench` (with full top bar + status bar chrome active, `112×31` grid): `frame_mean_ms = 2.04 ms`, `frame_p99_ms = 4.47 ms` — well within SPEC 02's 8 ms budget and a single 165 Hz refresh interval (6.06 ms). Details in `docs/PERFORMANCE.md`.
- No new runtime dependencies added (reuses `wgpu`, `cosmic-text`, `swash`, `etagere`, and the system `git` CLI).

## [0.6.0] - 2026-11-30

### Added

- SPEC 05 — shell integration and profiles:
  - Embedded integration scripts (`assets/shell-integration/`) for PowerShell 7 / Windows PowerShell 5.1 (`xlr8.ps1`), bash ≥ 3.2 and Git Bash (`xlr8.bash`), zsh (`zsh/.zshenv`, `.zprofile`, `.zshrc`, `.zlogin`) and fish (`xlr8.fish`), written atomically on demand to `<data_dir>/shell-integration/` without modifying user dotfiles.
  - Non-invasive injection per shell: `-NoLogo -NoExit -Command` for pwsh/powershell (`-Login` on Unix), `--rcfile … -i` with emulated login files (`XLR8_BASH_LOGIN=1`) on macOS/Git Bash and `pwd -W` on Git Bash, `ZDOTDIR` shim restoring the user's `ZDOTDIR` for zsh (`-l` on macOS), and `--init-command` for fish (`-l` on macOS). Wraps existing prompts (Starship, oh-my-posh, custom prompts) instead of replacing them.
  - `OSC 133` (prompt/input/output/end + exit code), `OSC 633;E` (VS Code-escaped command text verified by a per-session 128-bit hex `XLR8_NONCE` removed from child environments) and `OSC 7` (current working directory, filtered to local hostnames).
  - Zero-copy `MarkScanner` (`memchr`) and `LineTracker` on the `pty-reader` thread, feeding an in-memory `CommandLog` ring (up to 10,000 `CommandRecord`s per session) with state tracking (`Running`, `Succeeded`, `Failed`, `Interrupted`), deduplication and eviction detection, plus coalesced `UserEvent::CommandLogChanged` notifications and `TermSession::command_log()` / `cwd()`.
  - Classic mode for `cmd.exe`, WSL, `nu`, unknown shells, `"integration": "off"` and profiles with custom `args`, while keeping the mark parser active for shells that emit `OSC 133`/`7` natively.
  - Automatic profile detection per OS: `PowerShell`, `Windows PowerShell`, `Command Prompt`, `Git Bash` and `WSL: <distro>` (`wsl.exe -l -q`, UTF-16LE, 2 s timeout, excluding `docker-desktop*`, run asynchronously on a `profile-detect` thread) on Windows; `bash`, `zsh`, `fish`, `nu` and `$SHELL` on Linux and macOS.
  - Custom profiles in `config.json` → `profiles` (`name`, `command`, `args`, `env`, `cwd` with `~` expansion, `icon`, `integration`, `hidden`), merged case-insensitively with detected profiles, and active `default_profile` support with JSON Schema updated (`schemas/config.schema.json`).
  - CLI flags: `xlr8 --profile <name>` (with 5 s overlay notice on unknown profiles) and `xlr8 --list-profiles` (no window, `AttachConsole` on Windows).
  - Windowless `SessionNotifier` trait and live integration / PTY behavior tests (real shells, dotfile immutability, resize, Ctrl+C, exit, no orphan processes) across Windows, Linux and macOS CI (`XLR8_REQUIRE_SHELLS`).
  - `docs/shell-integration.md` and the profiles section in `docs/configuration.md`.

### Changed

- `src/shell.rs` is now the `src/shell/` module (`detect`, `integration`, `marks`, `profiles`, `record`, `tracker`).
- Default working directory for profiles without an explicit `cwd` is now the user's home directory instead of inheriting xlr8's process working directory.
- Dependencies: `memchr`, and `libc` on Unix (already in the dependency tree via `portable-pty`).

### Performance

- `xlr8 --bench` shows no regression against v0.5.0: mean 0.808 MB/s vs 0.804 MB/s (100.5 %) and mean frame p99 1.72 ms vs 1.70 ms (101.6 %).
- Shell integration overhead is well within the < 5 ms per prompt budget on Windows: +1.8–2.2 ms on PowerShell 7.7, +1.2–2.7 ms on Windows PowerShell 5.1, and +1.9–2.0 ms on Git Bash (zero forks on the bash prompt path). Details in `docs/PERFORMANCE.md`.
- Startup resolves only the launched profile via `PATH`/`stat` without waiting for `wsl.exe`.

## [0.5.0] - 2026-11-30

### Added

- SPEC 04 — JSON configuration and themes:
  - `config.json` in `%APPDATA%\xlr8` (Windows) or `$XDG_CONFIG_HOME/xlr8` / `~/.config/xlr8` (Linux and macOS): font family, size, line height and weights, padding, cursor shape and blink, scrollback lines, theme, copy on select, multi-line paste warning, Option as Meta (macOS), word separators and keyboard shortcuts. `ui_scale` and `default_profile` are validated and stored for later versions.
  - Tolerant parsing: strict JSON syntax, but a field with the wrong type uses its default, numbers out of range are clamped and unknown keys are ignored, each with a warning. Versioned format (`"version": 1`) with a migration chain; files from a newer xlr8 still load.
  - Themes in `themes/*.json`, found by `name` (case-insensitive); a user theme replaces a bundled one with the same name. Missing colors come from xlr8 Dark or xlr8 Light, depending on `variant`. Tokens for the 16 ANSI colors, foreground, background, cursor, selection, search matches and interface colors.
  - Ten bundled themes: xlr8 Dark (default, the previous palette), xlr8 Light, xlr8 Mono, xlr8 Mono Light, Catppuccin Mocha, Catppuccin Latte, Dracula, Nord, Gruvbox Dark and Tokyo Night. Third-party licenses are in `assets/themes/LICENSES.md`.
  - JSON Schemas (`config.schema.json`, `theme.schema.json`) written to the config directory, so editors autocomplete and validate the files offline; repo copies in `schemas/` are checked by a test.
  - First run, on a background thread: creates the config directory, `themes/`, the schemas and a minimal `config.json` (`$schema` and `version` only).
  - Hot reload: a watcher thread re-reads `config.json` and the themes after each save (25 ms debounce) and the window applies only what changed: font and padding (new metrics, terminal and PTY resize), theme, cursor, scrollback, word separators, shortcuts and behavior. A syntax error keeps the previous settings.
  - Configuration warnings and errors show for 5 s in the overlay row (`config.json: <warning> (+N more)`) and in the log.
  - Configurable shortcuts: `keybindings` overrides the defaults per action (`"open_search": "ctrl+f"`), with `windows`, `linux` and `macos` sections and `null` to disable one. Exact modifier matching on the unmodified key, so AltGr never triggers a Ctrl shortcut.
  - `xlr8 --export-settings <path>` and `xlr8 --import-settings <path>`: all settings in one `xlr8-settings.json`. Import validates the whole file before writing, keeps replaced files as `.bak` and writes atomically. Both run without a window and exit with 0 or 1 (on Windows they attach to the parent console).
  - `docs/configuration.md` and `docs/themes.md`.

### Changed

- The palette is built from the active theme. The overlay row, scrollbar and bell are derived from theme tokens; the bell now flashes the foreground color (`#c9d1d9` in xlr8 Dark) at 10 % instead of white.
- Colors set by applications with OSC 4, 10 and 11 now apply over the theme.
- Font, padding, cursor style, scrollback size and word separators come from `config.json` instead of constants.
- Window shortcuts go through a `Keymap` (one hash lookup per key press) instead of a fixed table.
- Dependencies: `schemars`, `notify` and `dirs`; `Win32_Foundation` and `Win32_System_Console` features of `windows-sys`.

### Performance

- Loading the configuration at startup takes about 0.5 ms without a config directory (budget 5 ms); on Windows the home directory is only looked up when `%APPDATA%` or `%LOCALAPPDATA%` is missing, which saves ~4 ms.
- Hot reload applies 31–43 ms after the file is saved (budget 100 ms). Files are read and parsed on the watcher thread; a save without effective changes costs no frame.
- `xlr8 --bench`: 0.81 MB/s and 1.74 ms frame p99, no regression against v0.4.0. Details in `docs/PERFORMANCE.md`.

## [0.4.0] - 2026-11-30

### Added

- SPEC 03 — complete terminal interaction:
  - Scrollback of 10,000 lines: mouse wheel (3 lines per notch, up to ×4 for fast bursts; touchpads scroll by pixels), Shift+PgUp/PgDn/Home/End, and a thin scrollbar indicator that hides 1 s after the last scroll. Typing returns to the bottom. In full-screen apps without mouse mode the wheel sends arrow keys (`less` scrolls).
  - Selection: drag, double click (word), triple click (line), Alt+drag (block) and Shift+click (extend), highlighted in `#264f78`. Any key sent to the shell clears it.
  - Clipboard on its own thread (`arboard`): Ctrl+Shift+C / Ctrl+Shift+V (Cmd+C / Cmd+V on macOS); Ctrl+C copies when there is a selection and interrupts otherwise; right click copies a selection or pastes. Linux: selecting copies to PRIMARY and middle click pastes it.
  - Paste: line breaks become `\r`; bracketed paste wraps the text and strips `ESC` and `^C` from it; without bracketed paste, a multi-line paste asks first (`Paste N lines? Enter: paste · Esc: cancel`). Pastes over 64 KiB are written from a background thread.
  - OSC 52 copy (write-only; clipboard reads are ignored).
  - Mouse reporting for TUIs: modes 1000/1002/1003 with the normal, UTF-8 (1005) and SGR (1006) encodings, wheel (vertical and horizontal) and modifiers. Shift forces local selection and scrolling.
  - Full keyboard: xterm modifiers on arrows, Home/End, Insert/Delete, PgUp/PgDn and F1–F12; Shift+Tab, Ctrl+Space, Ctrl+Backspace, Alt+Backspace, Ctrl+symbols, Alt as Meta (Option composes text on macOS), application keypad.
  - kitty keyboard protocol with all five flags when an app enables it (Shift+Enter → `CSI 13;2u`).
  - win32-input-mode on Windows when ConPTY asks for it (`CSI ?9001h`): every key and modifier goes as a Windows key event, like Windows Terminal.
  - Focus reporting (mode 1004).
  - Links: URLs and OSC 8 hyperlinks are underlined while Ctrl (Cmd) is held over them and open with Ctrl+click (Cmd+click). Only `http`, `https`, `mailto` and `file` open.
  - Search in the output with Ctrl+Shift+F (Cmd+F): incremental, newest to oldest over the scrollback, Enter / Shift+Enter to move with wrap-around, Alt+C for case and Alt+R for regex, matches highlighted, invalid regex in red, `No matches`.
  - Window title from OSC 0/2 (`xlr8` when empty or reset).
  - Visual bell: a 100 ms flash.
  - Text pointer over the grid, hand pointer over an active link.
  - Overlay row over the last line of the window, used by the search bar and the paste warning.

### Changed

- `src/input.rs` is now `src/input/` with separate xterm, kitty, win32 and mouse encoders that do not depend on platform event types.
- Window shortcuts are defined in `src/bindings.rs`.
- Dependencies: `arboard` (without image support), `open`, and `windows-sys` on Windows.

### Performance

- Scrollback, selection, links and search add no idle cost: links are only detected with Ctrl/Cmd held, search highlights are only computed while the search bar is open, and the scrollbar and bell end with a single redraw.
- Changing the selection, the hovered link or the search highlights rebuilds only the affected rows.
- Search finds a match at the top of a full 10,000-line scrollback in about 17 ms on the reference machine. The 100 MB bench shows no regression against v0.3.0 (see `docs/PERFORMANCE.md`).

## [0.3.0] - 2026-11-30

### Added

- SPEC 02 — high-performance GPU render engine:
  - Own cell renderer in `src/renderer/`: a glyph atlas plus three instanced passes (backgrounds, glyphs, decorations) over fixed per-cell slots.
  - Fonts with `cosmic-text` (fontdb + per-character fallback) rasterized with `swash`: Cascadia Mono → Consolas on Windows, Menlo on macOS, fontconfig `monospace` on Linux, at 15 px with whole-pixel cell metrics.
  - Bold, italic and bold-italic with the real face, or synthetic embolden/skew when the font lacks it.
  - Full color: ANSI 16 (GitHub Dark), the 256-color table and truecolor, for foreground and background.
  - Attributes: dim, inverse, hidden, strikethrough and five underline styles (single, double, curly, dotted, dashed) with their own color (SGR 58).
  - Wide characters span two cells; combining marks are drawn with their base character; emoji draw as monochrome glyphs in the text color.
  - Cursor shapes from DECSCUSR (block, beam, underline), a hollow block when the window loses focus, and blinking only when the app asks for it (530 ms, stops after 5 s idle).
  - Moving the window between monitors with different scaling updates the font size, metrics, grid and PTY.
  - 4 px inner padding.
  - `XLR8_PRESENT_MODE=mailbox|fifo|immediate` forces a present mode.
  - `xlr8 --bench`: dumps a deterministic 100 MB file through the real PTY and writes `xlr8-bench-<unix_secs>.json` (throughput, frame mean/p99/max).
  - `docs/PERFORMANCE.md`: methodology, reference machine and results against Windows Terminal.
  - CI runs on macOS too.

### Changed

- Text is drawn in a non-sRGB surface, so it blends in gamma space like native rasterizers.
- Present mode is Mailbox when available, else Fifo, with a frame latency of 1.
- The terminal shell command is passed to `TermSession::spawn` instead of being fixed inside it.

### Removed

- `glyphon` dependency and the per-row text buffers.

### Performance

- Only the lines the terminal reports as damaged are rebuilt and uploaded; PTY output that changes nothing visible draws no frame, and an idle prompt draws none at all.
- At most one frame per monitor refresh interval.
- Glyph atlas grows by copying (1024² up to 8192²) instead of rasterizing again.
- On the reference machine, frame p99 is under 4.2 ms during a 100 MB dump, and throughput is within 1.1× of Windows Terminal on average (ConPTY is the bottleneck).

## [0.2.0] - 2026-11-29

### Added

- SPEC 01 — single-tab MVP terminal:
  - `wgpu` renderer with `#0d1117` background and `glyphon` monospace text at 15 px.
  - Default shell in a PTY via `portable-pty`: `pwsh.exe` > `powershell.exe` > `cmd.exe` on Windows, `$SHELL` > `/bin/sh` on Unix.
  - VT emulation with `alacritty_terminal`; visible grid with ANSI 16 foreground colors and a block cursor.
  - Keyboard input: printable text, Enter, Backspace, Tab, Esc, arrows, Home/End, Ctrl+letter.
  - Window resize updates the terminal grid and the PTY.
  - Closing the window kills the shell; exiting the shell closes the window.

## [0.1.0] - 2026-11-29

### Added

- Project bootstrap: Cargo package, MIT license, README, CI (Windows + Linux).
- Empty `winit` window titled `xlr8`.
- Spec-driven workflow: `/spec` and `/spec-impl` skills in `.claude/skills/`, `specs/` folder.
- `specs/01-mvp-terminal-una-pestana.md` (Borrador) and `docs/ROADMAP.md`.

[Unreleased]: https://github.com/iangeldm/xlr8/compare/v1.16.1...HEAD
[1.16.1]: https://github.com/iangeldm/xlr8/compare/v1.16.0...v1.16.1
[1.16.0]: https://github.com/iangeldm/xlr8/compare/v1.15.3...v1.16.0
[1.15.3]: https://github.com/iangeldm/xlr8/compare/v1.15.2...v1.15.3
[1.15.2]: https://github.com/iangeldm/xlr8/compare/v1.15.1...v1.15.2
[1.15.1]: https://github.com/iangeldm/xlr8/compare/v1.15.0...v1.15.1
[1.15.0]: https://github.com/iangeldm/xlr8/compare/v1.14.0...v1.15.0
[1.14.0]: https://github.com/iangeldm/xlr8/compare/v1.13.1...v1.14.0
[1.13.1]: https://github.com/iangeldm/xlr8/compare/v1.13.0...v1.13.1
[1.13.0]: https://github.com/iangeldm/xlr8/compare/v1.12.0...v1.13.0
[1.12.0]: https://github.com/iangeldm/xlr8/compare/v1.11.0...v1.12.0
[1.11.0]: https://github.com/iangeldm/xlr8/compare/v1.10.0...v1.11.0
[1.10.0]: https://github.com/iangeldm/xlr8/compare/v1.9.0...v1.10.0
[1.9.0]: https://github.com/iangeldm/xlr8/compare/v1.8.0...v1.9.0
[1.8.0]: https://github.com/iangeldm/xlr8/compare/v1.7.1...v1.8.0
[1.7.1]: https://github.com/iangeldm/xlr8/compare/v1.7.0...v1.7.1
[1.7.0]: https://github.com/iangeldm/xlr8/compare/v1.6.0...v1.7.0
[1.6.0]: https://github.com/iangeldm/xlr8/compare/v1.5.0...v1.6.0
[1.5.0]: https://github.com/iangeldm/xlr8/compare/v1.4.0...v1.5.0
[1.4.0]: https://github.com/iangeldm/xlr8/compare/v1.3.0...v1.4.0
[1.3.0]: https://github.com/iangeldm/xlr8/compare/v1.2.0...v1.3.0
[1.2.0]: https://github.com/iangeldm/xlr8/compare/v1.1.0...v1.2.0
[1.1.0]: https://github.com/iangeldm/xlr8/compare/v1.0.0...v1.1.0
[1.0.0]: https://github.com/iangeldm/xlr8/compare/v0.22.0...v1.0.0
[0.22.0]: https://github.com/iangeldm/xlr8/compare/v0.21.0...v0.22.0
[0.21.0]: https://github.com/iangeldm/xlr8/compare/v0.20.0...v0.21.0
[0.20.0]: https://github.com/iangeldm/xlr8/compare/v0.19.0...v0.20.0
[0.19.0]: https://github.com/iangeldm/xlr8/compare/v0.18.0...v0.19.0
[0.18.0]: https://github.com/iangeldm/xlr8/compare/v0.17.0...v0.18.0
[0.17.0]: https://github.com/iangeldm/xlr8/compare/v0.16.0...v0.17.0
[0.16.0]: https://github.com/iangeldm/xlr8/compare/v0.15.0...v0.16.0
[0.15.0]: https://github.com/iangeldm/xlr8/compare/v0.14.0...v0.15.0
[0.14.0]: https://github.com/iangeldm/xlr8/compare/v0.13.1...v0.14.0
[0.13.1]: https://github.com/iangeldm/xlr8/compare/v0.13.0...v0.13.1
[0.13.0]: https://github.com/iangeldm/xlr8/compare/v0.12.0...v0.13.0
[0.12.0]: https://github.com/iangeldm/xlr8/compare/v0.11.2...v0.12.0
[0.11.2]: https://github.com/iangeldm/xlr8/compare/v0.11.1...v0.11.2
[0.11.1]: https://github.com/iangeldm/xlr8/compare/v0.11.0...v0.11.1
[0.11.0]: https://github.com/iangeldm/xlr8/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/iangeldm/xlr8/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/iangeldm/xlr8/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/iangeldm/xlr8/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/iangeldm/xlr8/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/iangeldm/xlr8/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/iangeldm/xlr8/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/iangeldm/xlr8/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/iangeldm/xlr8/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/iangeldm/xlr8/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/iangeldm/xlr8/releases/tag/v0.1.0
