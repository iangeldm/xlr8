# Manual tests

What CI cannot check: it compiles and runs the tests on Linux and macOS, but
nobody sees a window there. Run these on a real machine and record the result
in the table of each section. A test that was not run stays empty, and its
item stays in [ROADMAP.md](ROADMAP.md).

Build from the commit under test with `cargo build --release` and run
`target/release/xlr8`.

## 1. Windows of their own

Linux (once under X11 and once under Wayland) and macOS.

1. Open two terminals. In one, run a command that keeps printing (for example
   `ping 127.0.0.1`).
2. Press the picture-in-picture button in that terminal's header («Open in a
   new window»).
   - **Expected:** a window of its own with the terminal, still printing; the
     main window's terminals take its space. It has xlr8's title bar (on macOS
     with the traffic lights in it, not over the title) and no border around
     the terminal.
3. Press the button in the new window's title bar («Return to the main window»).
   - **Expected:** the window closes and the terminal is back in the mosaic.
4. Detach it again and close that window with its close button.
   - **Expected:** it docks back; the command keeps running.
5. Detach it again and drag its title bar over the middle of the main window.
   - **Expected (X11, macOS):** while it moves, «Drop here to dock» shows on
     the main window; letting go over it docks the terminal.
   - **Expected (Wayland):** no drop zone ever shows, and moving the window
     does nothing else. The button and the close button still dock it.
6. Repeat steps 2 to 5 with a file window (open a file from Files).
7. Repeat steps 2 to 5 with the tools panel (the button in the header of Files
   or Source Control).
8. Type, search (`Ctrl+Shift+F`, `Cmd+F` on macOS) and open a context menu in
   a detached window.
   - **Expected:** all work there, not in the main window.
9. Move a detached window by its title bar, resize it from every edge, double
   click the title bar and use its three window buttons.
   - **Expected:** as in the main window.
10. With two monitors of different scales, drag it slowly from one to the other
    and back.
    - **Expected:** it follows the pointer without jumping back; its text ends
      at the size of the new monitor.

| System | Version | Session (X11/Wayland) | Date | Result |
| --- | --- | --- | --- | --- |
|  |  |  |  |  |
|  |  |  |  |  |
|  |  |  |  |  |

## 2. Built-in browser

Linux under X11 (needs `libwebkit2gtk-4.1`) and macOS. Start a local server
first, for example `python3 -m http.server 8000`, in an xlr8 terminal.

1. Click `xlr8` at the top left and choose Browser.
   - **Expected:** the panel opens docked on the right with the server's page.
2. Navigate to a folder link, then use back, forward and reload.
3. Drag the panel's left edge.
   - **Expected:** the page follows the panel's size; the terminal keeps at
     least 320 px.
4. Press the float button, move the panel by its header and resize it by an
   edge and a corner.
   - **Expected:** the page stays inside the panel.
5. Press the dock button.
6. Open the command palette over the page, then close it.
   - **Expected:** the page hides while the palette covers it and comes back.
7. Hide the panel with the Browser button, show it again, then press «Close
   browser».
8. With the page open and idle for one minute, watch xlr8 and its web process
   in the system's monitor.
   - **Expected:** CPU close to 0 %.

9. Open the page again and press the power button («Close page»).
   - **Expected:** the start page shows, the panel stays open and the web
     process is gone within 5 s. Typing the address again loads the page.
10. Open **Live Preview** on an `.html` file, note its port and press «Close
    page».
    - **Expected:** nothing answers on that port.

Linux under Wayland:

11. Press the Browser button.
   - **Expected:** one notice that the built-in browser needs X11, and the
     system browser opens the server. Pressing it again opens the system
     browser without repeating the notice.

| System | Version | Session (X11/Wayland) | Date | Result |
| --- | --- | --- | --- | --- |
|  |  |  |  |  |
|  |  |  |  |  |
|  |  |  |  |  |

## 3. The folder menu

Linux and macOS, with at least one editor installed.

1. Click the folder in the status bar.
   - **Expected:** a menu with **Open in file manager** selected, **Copy path**
     and one entry per editor, each with its logo.
2. Press `Enter`.
   - **Expected:** the file manager opens on the folder.
3. Open the menu again and pick an editor.
   - **Expected:** the editor opens the folder, also when its path has spaces.
4. macOS with Antigravity IDE: check that it is in the list.

| System | Version | Date | Result |
| --- | --- | --- | --- |
|  |  |  |  |
|  |  |  |  |

## 4. Quitting on macOS

`Cmd+Q`, the Dock and logging out must close like the window's red button.

1. Run `ping 127.0.0.1` and press `Cmd+Q`. If xlr8 asks to confirm, accept.
   - **Expected:** the strip «Stopping 1 process…», the process stops, xlr8
     closes. Opened again, the session comes back.
2. Edit a file in xlr8 without saving and press `Cmd+Q`.
   - **Expected:** xlr8 asks before closing.
3. Run `sh -c 'trap "" INT; sleep 60'` (it ignores `Ctrl+C`) and hold `Cmd+Q`
   for three seconds.
   - **Expected:** one close only: the strip stays, the process is not killed
     at once.
4. Press `Cmd+Q` again while the strip shows.
   - **Expected:** xlr8 closes at once.
5. With `ping 127.0.0.1` running, choose Quit from xlr8's Dock menu.
   - **Expected:** the same safe close as step 1.
6. With `ping 127.0.0.1` running, log out from the Apple menu.
   - **Expected:** macOS interrupts the logout while xlr8 closes safely.
     Logging out again works.
7. In the system bash (`/bin/bash`, set as a profile), run `(exit 7)`.
   - **Expected:** a failed block with exit code 7.

| macOS version | Date | Steps 1–7 | Notes |
| --- | --- | --- | --- |
|  |  |  |  |

## Images in diffs

1. Change a PNG tracked by git and click it in Source Control. Turn
   `Ctrl+wheel` (`Cmd+wheel` on macOS) over one side, then drag it.
   - **Expected:** both sides zoom around the same point and move together.
2. Right click **Before**, choose Copy image and paste it in another program.
   - **Expected:** the old version, at its full size.
3. In a repository with Git LFS, change a PNG it tracks and open its diff.
   - **Expected:** the side git only has a pointer for says so.

| System | Version | Date | Steps 1–3 | Notes |
| --- | --- | --- | --- | --- |
|  |  |  |  |  |

## Keys, editor and diffs (v1.15.0)

On each system, with its own keys ([shortcuts](shortcuts.md)):

1. Type a line in PowerShell, bash and Claude Code, and press `Alt+Backspace`
   (`Cmd+Backspace` on macOS), then `Alt+Del` in the middle of another.
   - **Expected:** the first deletes to the start of the line, the second to its
     end, in the three.
2. With a program running, then in a full-screen TUI, select with `Ctrl+Shift` and
   `Alt+Shift` plus the arrows, and copy.
   - **Expected:** the selection starts at the cursor, and `Esc` removes it.
3. Click `xlr8` at the top left. Move with the arrows, open each row.
   - **Expected:** drag the window from the text at its right; it still moves.
4. Open a changed file from Source Control, type in the new side, press **Stage**,
   then **Discard** on another hunk and `Ctrl+Z`.
   - **Expected:** only that hunk is staged, and the discarded one comes back.
5. Rest the pointer on a color of a CSS file and change it, in a light and a dark
   theme, at 100, 150 and 200 % of scale.
   - **Expected:** swatch and palette are sharp and in place; `Esc` restores it.
6. In a `.tsx` and an `.astro` file of a real project, with their servers
   installed: `F12`, `Ctrl+Shift+I`, `Ctrl+.` on a name not imported, and accept
   an auto-import.
7. Preview the README of a project with badges, and its diff.

## Code review (v1.15.1)

Linux and macOS, except where it says otherwise.

1. Run `sleep 30` (or any program that does not read) in a terminal, paste a
   text of 1 MB into it and press some keys.
   - **Expected:** the window keeps answering; the text arrives when the program
     ends or reads it.
2. Repeat it in an SSH terminal.
3. In a repository, create a link to a folder (`ln -s src link`) and discard it
   from Changes.
   - **Expected:** the link goes away and the folder stays.
4. Open a file through a symbolic link, edit it and save.
   - **Expected:** the link is still a link, and its file has the change.
5. Set the interface to 125, 150 and 200 % and look at the sidebar, the header
   of a file and the status bar.
   - **Expected:** no icon covers its text.
6. Name a tab `🚀 build` and open a file with emoji.
   - **Expected:** they show in color with the system's font.
7. Any system, with a phone paired: open the diff of a changed `.env` in Remote.
   - **Expected:** its keys, with the values covered.

## Extensions (v1.16.0)

Linux and macOS, except where it says otherwise. Start with an empty profile
(`XDG_CONFIG_HOME` and `XDG_DATA_HOME` pointing to empty folders; on macOS the
data stays in `~/Library/Application Support/xlr8`: move it away first).

1. Open xlr8 for the first time, any system.
   - **Expected:** the welcome points to Extensions, and the nine are off.
2. Open the view with the blocks icon, the menu of `xlr8` and the palette. Search
   `sql`, choose it and turn it on using only the keyboard.
   - **Expected:** the SQL tab shows up at once; turning it off takes it away.
3. Turn on Browser, open a page, and turn it off. Wait 5 s and run
   `pgrep -fl WebKit`.
   - **Expected:** no process of xlr8's page is left.
4. Turn on SSH, connect to a host and turn it off.
   - **Expected:** it asks first. The tab keeps its output with **Turn on** and
     **Reconnect**, and no `ssh` of xlr8 is running.
5. Turn on Language Servers, open a file whose server is installed, and turn it off.
   - **Expected:** the server ends within 5 s and the text you typed stays.
6. With Remote and a paired phone connected, turn the extension off, then on.
   - **Expected:** the phone disconnects and `tailscale serve status` has no route.
     On again, the access stays closed and the device is still approved.
7. Make a request in API Client, a query in SQL Client, and look at **Right now**.
   - **Expected:** its threads, connections and memory are there, and go to zero
     after turning it off.
8. Copy a profile of `v1.15.3` with an API project and open it, twice.
   - **Expected:** API Client is on. The notice shows the first time only.

| System | Version | Date | Steps 1–8 | Notes |
| --- | --- | --- | --- | --- |
|  |  |  |  |  |

## Resource usage and Source Control (v1.16.1)

Any system, in a repository with several changed files. In 1 and 2, open the
same repository in VS Code beside xlr8.

1. Stage and unstage a file, a folder of files and a hunk, discard a file, and
   commit.
   - **Expected:** the list changes as you click, and nothing feels slower than
     in VS Code.
2. Stage five files one after another without waiting, and commit at once.
   - **Expected:** the commit has the five. No row blinks or comes back.
3. Create an empty `.git/index.lock` and stage a file. Delete it afterwards.
   - **Expected:** the row goes back and a notice says why.
4. Make a hook `pre-commit` that fails, and commit.
   - **Expected:** the files and the message come back.
5. Drag a divider, scroll a file and a terminal, open menus, the palette and
   Settings, and change the theme.
   - **Expected:** everything looks as in v1.16.0, with no leftover pieces.
6. Open a page in the browser panel, write in a form of it, close the panel and
   open it again.
   - **Expected:** the page is as you left it.
