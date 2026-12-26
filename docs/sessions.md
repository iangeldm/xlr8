# Sessions, safe close, built-in browser and notifications

Since v0.15.0 xlr8 remembers your tabs, stops what runs with `Ctrl+C` when it
closes, shows the local servers it sees in its own browser panel, and tells you
when something happens in a tab you are not looking at.

## Saved session

When you reopen xlr8, it comes back as you left it:

- **Window:** position, size, monitor, maximized and full screen. If that
  monitor is gone, the window opens centered on the main one.
- **Side panels:** Sessions, Files and Source Control, each open or closed, at the
  left or the right, with its width, and the folders expanded in the file
  tree, remembered per folder.
- **Browser:** open or closed, viewport, zoom and its page.
- **Tabs:** their order, the active one, each tab's profile, folder, custom
  title, open file or diff (at the same line) and its output, with colors and
  links. The output appears dimmed above a `Session restored · <date>` band;
  what you run after it is new. Search, selection, copy and scrolling work on
  it as on any output.
- **Blocks:** the commands of the restored output keep their blocks, with
  their original time. A command that was running when the session was saved
  shows why it stopped:
  - `^C · interrupted when xlr8 closed`: xlr8 closed normally and stopped it;
  - `interrupted · xlr8 did not close cleanly`: xlr8 crashed, was killed or
    the computer shut down.

  `Rerun` on such a block puts its command in the input editor, without
  running it.

What is **not** restored: the programs themselves. Each tab starts a new
shell in its folder; a server, an editor or an AI agent that was running has
to be started again. The full-screen view of a TUI (the alternate screen) is
not saved either. A folder that no longer exists makes the tab start in its
profile's folder (the band says so), and a profile that no longer exists is
replaced by the default one (a notice says so).

Restored commands are not added to the history or the statistics again.

SSH tabs come back **disconnected**, with their output and their last folder on the
host; nothing connects until you press **Reconnect** (see [SSH](ssh.md)).

### When it is saved

2 seconds after the last change (new output, a tab opened, closed or moved, a
new folder or title, a command started or finished, a file opened, the
sidebar, the window moved), and at least every
`session.max_save_delay_secs` (10 by default) while output keeps coming;
also when xlr8 closes. A crash loses at most those 10 seconds.

Saving runs on its own thread: the interface never waits for it. Only the
lines that changed since the last save are converted again.

### Where it is

In the data folder (see [configuration](configuration.md#where-the-files-are)):

```text
session.json            windows, tabs, blocks (JSON)
session.lock            the instance that owns the session
session.corrupt.json    a session.json that could not be read, if any
session/<key>.ansi      the output of each tab (text with color codes)
```

At most `session.max_lines_per_tab` lines (5,000 by default) are kept per
tab: the last ones of the main screen.

The query windows of the [SQL client](sql-client.md) are saved in
`session.json` too: their connection and their text (up to 256 KB), never
results or passwords. They connect on their first run.

### Privacy

The saved output is plain text, **not encrypted**: anything printed in the
terminal (tokens, passwords shown by a command, file contents) is in the
`.ansi` files until it scrolls out of the saved lines. To keep less or
nothing:

- `session.max_lines_per_tab: 0` saves the tabs, folders and blocks without
  any output;
- **Clear Saved Session** (command palette, or Settings → Session) deletes
  `session.json`, `session.corrupt.json` and the `session` folder. The tabs
  open now are saved again at the next change, so clear it last, or close
  xlr8 right after;
- `session.restore: false` starts with a single new tab. The session is still
  saved, so turning it on again restores the last one.

### Several windows

The first xlr8 that starts owns the saved session (`session.lock`): it
restores it and saves it. Another xlr8 opened at the same time starts with a
new tab and does not read nor write the session. The lock is released when
the owner exits, even if it crashes.

`xlr8 --profile <name>` restores the session and also opens that profile, as
the active tab.

### When something goes wrong

- A `session.json` that cannot be read is renamed to `session.corrupt.json`
  (replacing the previous one) and xlr8 starts clean, with a notice.
- A `session.json` written by a newer xlr8 is left alone and xlr8 starts
  clean.
- A missing `.ansi` file restores its tab without output.

![A restored session with an interrupted command](images/spec-14/restored-session-dark.png)

Light theme: [restored session](images/spec-14/restored-session-light.png).
Settings › Session: [dark](images/spec-14/settings-session-dark.png),
[light](images/spec-14/settings-session-light.png).

## Closing safely

Closing the window does not kill what runs. Each tab running a command or a
full-screen program gets `Ctrl+C`, a second `Ctrl+C` 300 ms later (Claude Code
needs two) and, if it is still running after `session.close_timeout_ms` (1.5
s), it is killed. The window stays open meanwhile with `Stopping N
processes…`; closing it again ends at once. Then the session is saved one last
time and xlr8 exits.

On Linux and macOS a tab without shell integration counts as busy when
something other than the shell is in the foreground. On Windows xlr8 cannot
tell, so such a tab gets both `Ctrl+C` and is not waited for.

Closing a tab works the same way in the background: the tab disappears at
once and its program is stopped and, if needed, killed.

`session.confirm_close` asks first: `"never"` (default), `"running"` (only
when something runs) or `"always"`. `Don't ask again` sets it back to
`"never"`.

**macOS:** `Cmd+Q`, Quit from the Dock, logging out and shutting down close
the same way (v1.13.1). Holding `Cmd+Q` counts as one press; a second press
ends at once. A logout or shutdown is interrupted so xlr8 can close: repeat
it once xlr8 is gone.

![The closing strip while a process stops](images/spec-14/closing-strip-dark.png)

Light theme: [closing strip](images/spec-14/closing-strip-light.png).

## Built-in browser

![The browser docked beside the terminal](images/spec-14/browser-docked-dark.png)

Light theme: [docked browser](images/spec-14/browser-docked-light.png).

> **Browser** is an [extension](extensions.md): with it off, links open in the
> system browser and Live Preview leaves the menus.

xlr8 has its own browser panel, a tab of the tools panel (the terminal gets
narrower; since v0.17.0 it no longer floats). The page is the system's web
engine (WebView2 on Windows, WKWebView on macOS, WebKitGTK on Linux);
xlr8 draws the toolbar around it:

`←` `→` `⟳` · address field · viewport · console · DevTools · system browser
· close · close page

- **Open it** with **Browser** in the menu of `xlr8` or `Ctrl+Shift+B` /
  `Cmd+Shift+B`. If the active tab has a local server listening, the panel
  opens on it; otherwise the address field takes the keyboard. Press the
  shortcut again (also inside the page) to close it.
- **Address field:** type a **port** (`3000`, `:5173`, `8080/api/users`) to
  open `http://localhost:<port>`, a local host (`127.0.0.1:8000`, `[::1]:3000`,
  `0.0.0.0:8080` opens as `localhost`), any URL (`https://docs.rs`), a host
  (`docs.rs/wry` gets `https://`) or anything else to search it
  (`browser.search_url`). `Enter` opens, `Esc` leaves, `Ctrl+A` selects all,
  `Ctrl+V` pastes. `Ctrl+L` (`Cmd+L`) inside the page goes to the field.
  The icon in the field is green for a local server.
- **Local servers:** when a program prints a local URL
  (`http://localhost:5173/`, `127.0.0.1:3000`, `0.0.0.0:8080`,
  `http://[::1]:4000`, even with the port colored as Vite does), xlr8 checks
  that something listens on that port. The listening servers of every tab
  (the active tab's first) appear as chips under the toolbar and as buttons on
  the start page; one click opens each. The Browser button shows how many the
  active tab has. A server that prints its URL before it listens is checked
  again three times, every half second; when a command ends the ports are
  checked again and the stopped ones go. A port printed without a host
  (`Listening on port 3000`) is not detected; type it in the field.
- **`Ctrl+click`** (`Cmd+click`) on a local URL in the terminal opens it in the
  panel; other links still go to the system browser.
- **Development helpers:**
  - **Reload on restart** (`browser.reload_on_restart`): when the server of the
    page prints its URL again (`nodemon`, `cargo watch`, `--watch` modes) the
    page reloads as soon as it answers.
  - **Open on new server** (`browser.open_on_detect`, off by default): the
    panel opens by itself on the first server of the active tab.
  - **Console:** errors, warnings, uncaught exceptions and rejected promises
    of the page are counted in a red (or yellow) badge in the toolbar; its
    tooltip shows the last one and a click opens DevTools.
  - **DevTools** (`F12` in the page, or the bug button).
  - **HTML Live Preview:** opening **Live Preview** on any `.html`/`.htm` file
    (via the editor header button, `Ctrl+Shift+V` / `Cmd+Shift+V`, or the Files
    context menu) serves its folder over `127.0.0.1:<port>` with automatic SSE
    reload on save or disk changes, while keeping DevTools, the console badge,
    and Responsive/Mobile/Tablet viewports. **Close page** or closing the
    browser panel stops the local server.
  - **Viewport:** Responsive (the whole panel), Mobile (390 × 844) and Tablet
    (820 × 1180), centered in the panel, to check a layout without resizing
    the window.
  - **Zoom** (`Ctrl+=`/`Ctrl+-` in the page or the palette), **Copy URL**,
    **Open Page in System Browser** and **Clear Data and Reload** (cookies,
    storage and cache) in the command palette (`Browser: …`).
  - Links that open a new window (`target="_blank"`) open in the panel; other
    schemes (`mailto:`, editor links) go to the system.
- **Close page** (the power button, or `Browser: Close Page` in the palette)
  destroys the web view, so its processes, memory and CPU are freed, stops Live
  Preview and shows the start page. The panel stays open; the viewport, zoom,
  cookies and site data are kept, and the next xlr8 starts on the start page
  too. Hiding the panel does not close the page.
- **Resize** the panel by dragging its edge (it always leaves the terminal at
  least 320 px).
- The panel, its viewport, zoom and page are saved with the session and come back when xlr8 opens (the page loads again).
- The page is a native view drawn above xlr8: while the command palette,
  Settings, a dialog or a menu covers it, it hides for a moment.
- Browser data (cookies, storage, cache) lives in `webview/` in xlr8's data
  folder, apart from your own browser.

**Without the panel:** with `browser.embedded: false`, or when the web engine
is not available, the Browser button opens the system browser as before: with
one server it opens it, with none or several a menu lists them (`listening` /
`checking…`) with `Open port…`. On Linux the panel needs **X11** and
**WebKitGTK 4.1** (`libwebkit2gtk-4.1`); under Wayland xlr8 says so once and
uses the system browser. On Windows it needs the WebView2 runtime (part of
Windows 11 and current Windows 10).

`browser.detect_ports: false` turns the server detection off (typing a port
still works). It is also off while neither Browser nor API Client is on.

## Sessions panel and top tabs

The Sessions panel lists the terminals of each group. The files, diffs, endpoints and
git output you open hang from a terminal in a list that folds: the one whose folder
holds the file (the deepest one), else the one it was opened from. The number on the
terminal says how many there are.

With the panel closed (`layout.mode: "both"`), the top tabs show the terminals of every
group, each group after its name.

**Panels.** Right click on a panel's header to move it to the other side, float it, open
it in its own window or close it. **Merge panels** puts Files, Source Control, Project,
API and Browser in the Sessions panel as tabs with an icon; **Split panels** takes them
back. Each tab's tooltip shows its shortcut.

**Sizes.** Drag the edge of a panel or the gap between two terminals: a grip shows where
to hold. `layout.sessions_zoom`, `layout.tools_zoom` and `layout.content_zoom` change the
size of what each area shows.

## Maximized windows

The arrows button of a window's header (or `Ctrl+Shift+Enter`,
`Cmd+Shift+Enter` on macOS) maximizes it. The mode belongs to the session, not to the
window: picking another of its windows (Sessions panel, tab, shortcut, palette) or
opening a file, a diff, a terminal or Git Output shows that one maximized. Each
session remembers its own mode. With `"layout.maximize_on_switch": "restore"`,
switching or opening goes back to the mosaic. The mode ends when the session is left
with one window, and it is not saved: after a restart every session shows its mosaic.

## Splits by hand

A group tiles automatically until its first split. `split_right` (`Ctrl+Alt+D`,
`Cmd+D`) and `split_down` (`Ctrl+Alt+S`, `Cmd+Shift+D`), the palette and the
menu of a window's header (right click) halve the focused window, also a file
window, with a new terminal that has the same profile and folder and the focus.
The windows of the group keep their place and size at the first split.

- A new window of the group (terminal, file, diff) halves the focused one along
  its longer side; closing one gives its space to the other half of its split.
- Each split has its own divider: drag it, or double click to equalize both
  halves. A window is never under 160 × 90 px; a split that does not fit shows
  «Not enough room to split», and a new window that does not fit halves the
  largest one.
- Dragging a header swaps the window with the one under it.
- A window in a window of its own leaves its space to its neighbor and takes it
  back when it returns. Splitting a maximized group restores it first.
- **Reset to Automatic Layout** (`reset_layout`) tiles the group automatically
  again, with equal sizes, and closes nothing.

`session.json` saves the tree of each group arranged by hand and the column and
row sizes of the automatic ones that are not equal. A damaged entry or a window
that did not restore leaves that group tiled automatically; the rest restores.

## Windows of their own

A terminal, a file or diff window, or the tools panel (Files and Source
Control) can leave xlr8's window for a separate system window (v0.19.0): the
picture-in-picture button in its header («Open in a new window»). Move it
anywhere, another monitor too; it works as in the main window (its shortcuts,
search, history search and context menus included). The palette, Settings,
Stats and the session menus open in the main window, which comes to the front.

Its title bar is xlr8's own: what it shows at the left; the button that brings
it back, minimize, maximize and close at the right. Drag it to move the window,
double click it to maximize and right click it for the session menu. The
content reaches the edges, with no border around it. With
`window.decorations: "native"` the system's title bar is over it; on macOS the
traffic lights are in it.

Between monitors with different scales the window keeps its size while you drag
it and takes the one of the new monitor when you let go (Windows).

It comes back with the button in its title bar («Return to the main window»),
with its close button, or by dragging it onto the main window: while it moves, a
«Drop here to dock» zone shows in the middle of the terminals, and letting go
with its title bar over it docks it. On Linux and macOS, which do not tell when
a drag ends, resting there for a moment is enough. Choosing a detached session in the main
window's list brings its window to the front.

The main window always keeps one window of its own; the built-in browser
stays in the main window (the Browser and API tabs of a detached tools panel
bring the panel back; an API endpoint window can be detached on its own). Detached windows are not saved: after a restart they are
docked again.

## Notifications

When something happens in a tab you are not looking at (another tab, or the
window minimized or in the background), xlr8 shows a desktop notification,
asks for attention (the taskbar button flashes, the Dock icon bounces) and
puts a dot on the tab and its sidebar row until you look at it. In the tab
you are looking at, nothing happens.

What notifies:

- **Programs**, with these escape sequences (Claude Code and other tools use
  them):
  - `OSC 9 ; <message>`: shown as `xlr8 · <tab title>` with the message.
    `printf '\e]9;Build done\a'`.
  - `OSC 777 ; notify ; <title> ; <body>`.
    `printf '\e]777;notify;Tests;All green\a'`.

  `OSC 9 ; 4 ; …` (the progress bar of ConEmu and Windows Terminal) and the
  other numbered `OSC 9` commands are ignored, as is `OSC 99`. Text is limited
  to 200 characters, without control characters.
- **Long commands:** a command that ran at least
  `notifications.long_command_secs` (10 s) shows `✓ <command>` or
  `✗ <command> · exit N` with its duration.

At most one notification per tab every 2 seconds; the others only leave the
dot. If the system does not allow notifications (they are off, or Linux has
no notification server), xlr8 logs it once and keeps the dot and the
attention request.

On Windows and macOS the notifications do not carry xlr8's name and icon yet
(that needs the installer or app bundle, coming with v1.0). Clicking a
notification does nothing yet.

`notifications.enabled: false` turns everything off (notifications, dots,
attention); `notifications.osc: false` ignores the escape sequences and keeps
the long command notification.

## Settings

All of it is in Settings → **Session** and in `config.json`; see
[configuration](configuration.md#keys):

| Key | Default |
| --- | --- |
| `session.restore` | `true` |
| `session.max_lines_per_tab` | `5000` (0–50000) |
| `session.max_save_delay_secs` | `10` (2–60) |
| `session.confirm_close` | `"never"` |
| `session.close_timeout_ms` | `1500` (500–10000) |
| `browser.embedded` | `true` |
| `browser.detect_ports` | `true` |
| `browser.open_on_detect` | `false` |
| `browser.reload_on_restart` | `true` |
| `browser.capture_console` | `true` |
| `browser.search_url` | `"https://duckduckgo.com/?q=%s"` |
| `notifications.enabled` | `true` |
| `notifications.osc` | `true` |
| `notifications.long_command_secs` | `10` (0–3600; 0 turns it off) |
