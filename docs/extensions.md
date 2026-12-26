# Extensions

xlr8 starts as a terminal with blocks, tabs, git, files and an editor. Nine more
features come in the same binary and are **optional** (SPEC 42, `v1.16.0`): turn on
the ones you use. One that is off shows nothing and does nothing: no entries in
menus, palette or Settings, no shortcuts, and no threads, processes, connections
or redraws of its own.

Nothing is downloaded to turn one on, and it takes effect at once.

## The view

Open it with the blocks icon at the right of the top bar, **Extensions** in the
menu of `xlr8` or in the palette, or the `open_extensions` action (no default
shortcut). Under 600 px of width the icon hides; the menu and the palette stay.

The list has a search box and a switch per extension. The detail says what the
extension adds, what it works with and, under **Right now**, what it is using:
threads, processes and their memory, open connections and the size of the open
results. It is measured every 2 s and only while the view is open.
**Open settings** goes to its options.

`↑`/`↓` change the extension, `Tab` goes through the controls, `Space` or `Enter`
press the one with the focus, and `Esc` clears the search and then closes the view.

## The nine

| Extension | Key | What it adds | What tells that you use it |
| --- | --- | --- | --- |
| [API Client](api-client.md) | `api` | The API tab, request windows and their settings | A saved project, or the `api` section |
| [SQL Client](sql-client.md) | `sql` | The SQL tab, query windows and their settings | A connection, a query window, or the `sql` section |
| [Browser](sessions.md#built-in-browser) | `browser` | The Browser tab and [Live Preview](editor.md#html-live-preview) | Always turned on |
| [Remote](remote.md) | `remote` | Your terminals on your phone, over Tailscale | Remote was on, or a device was approved |
| [SSH](ssh.md) | `ssh` | Profiles for your hosts, blocks on them and forwarded ports | An SSH profile or tab, or `~/.ssh/config` |
| [Language Servers](editor.md#language-server-protocol-lsp--astro-support-v140) | `language_servers` | Types, imports, definitions and errors while you edit | A server installed, or its section |
| Linters & Formatters | `linters` | The linter and the formatter of the project | Always turned on |
| [AI Commit Messages](source-control.md) | `ai_commit` | The AI button of Changes | A model, a key, or its section |
| [Text Utilities](utilities.md) | `utilities` | The **Utility** entries of the palette | Always turned on |

- **New installation:** the nine are off.
- **Update from `v1.15.3` or earlier:** the ones with a trace of use stay on, as the
  last column says. A notice points to the view, once.

None needs another one. Some do more together:

- **Browser or API Client** turn on the detection of the local servers that your
  terminals start (`browser.detect_ports`). With both off nothing looks for them.
- **SSH** and **Project** open their ports in the browser panel, or in the system's
  browser without it. The links of a Markdown preview do the same.
- **Language Servers** spare the linters the checks they already do.

The six language servers and Biome are programs: install, repair or remove them
from the details of **Language Servers** and **Linters & Formatters**.

## Turning one off

With something open, xlr8 lists it and asks first:

| Extension | What closes | What stays |
| --- | --- | --- |
| API Client | Requests in progress and their windows | Every project. What was not saved yet is written first; if it cannot be, the extension stays on |
| SQL Client | Queries, exports and connections. **An open transaction is rolled back** | The query windows, with their text, for when it is on again. They do not run by themselves |
| Browser | The page and Live Preview | Cookies and site data |
| Remote | The phone's connection and the Tailscale route | The approved devices |
| SSH | The connections, with Ctrl+C first | The tabs, with their output |
| Language Servers, Linters, AI Commit Messages | The servers and the jobs in progress | Your text. A save that waited for its format is done without it |

Turning **Remote** on again never opens the access: that is its own switch in
Settings › Remote.

Without an extension, some places offer it: a SQLite file (**Turn on** opens it in
the client), code whose language has a server (**Dismiss** hides that for good), and
an SSH tab, where **Turn on** brings **Reconnect** back.

## In `config.json`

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

One that is missing is off. Changes in the file apply without restarting. If what
you turn off there has something open, nothing closes: it waits for you to close it,
and the view offers **Turn off now**.

Exported settings include this section. **Reset all settings** keeps it, and so does
importing a file without it.

## What they cost

One that is on and not used costs nothing that can be measured. With the nine on
or off, xlr8 at rest takes the same memory (250.6 and 250.5 MB), threads (28) and
time to start: turning them off tidies the app, it does not make it faster.

What one takes while in use, and gives back when you turn it off (Windows):

| Extension | Memory of xlr8 in use | Its processes | Left after turning it off |
| --- | --- | --- | --- |
| API Client | +65 MB | — | +6.4 MB |
| SQL Client | +13 MB | — | +6.8 MB |
| Browser | +5 MB | 6, 340 MB | +5.0 MB |
| Remote | +1 MB | — | +0.6 MB |
| SSH | +3 MB | 2, 28 MB | +0.1 MB |
| Language Servers | +9 MB | 4, 84 MB | +7.8 MB |
| Linters & Formatters | +4 MB | one per check | +2.6 MB |
| AI Commit Messages | +0.2 MB | — | +0.1 MB |
| Text Utilities | +0.5 MB | — | +0.3 MB |

What is left does not add up each time you turn it on and off. How it was measured,
and the figures over the limits: [Performance](PERFORMANCE.md#spec-42--extensions-v1153-baseline--v1160).
