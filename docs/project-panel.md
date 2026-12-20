# Quick search and Project panel

Find, open, create and run anything in the project of the focused terminal
(SPEC 32, `v1.8.0`). Nothing is read or created until you open it, and it is
freed when you close it.

The **project** is the git root of the focused terminal's folder, or the folder
itself outside a repository. With a file window focused, the last focused
terminal counts.

## Quick search

A modal with one field, five buttons (**New File**, **New Folder**, **Run
Command**, **New Terminal**, **Settings**) and the results.

| Mode | Opens with | Searches |
| ---- | ---------- | -------- |
| Files | `Ctrl+P` (`Cmd+P` on macOS) | The project's files |
| Actions | `Ctrl+Shift+P` (`Cmd+Shift+P`), or `>` in an empty field | Actions, terminals, profiles, themes, Settings pages, saved commands and tasks |
| Run | **Run Command**, or `!` in an empty field | The typed text and your history |
| Create | **New File**, **New Folder** | Nothing: you type a path |

`↑`/`↓` move, `Enter` runs, `Esc` closes. `Tab` moves between the field and the
buttons, `←`/`→` between buttons. `Backspace` in an empty field goes back to the
mode it opened in. With an empty field it lists recent files, commands,
terminals and actions; **Clear Recent Items** forgets them.

`Ctrl+P` wins over the shells and full-screen programs (bash's previous command,
vim's completion). Set `"quick_open": null` in `keybindings` to give it back to
them; `↑` still recalls the previous command.

**Creating.** Type a path relative to the project, like `src/ui/new.rs`. Missing
folders are created; a path ending in `/` is a folder. An existing file is opened
and left as it is. Absolute paths and `..` are refused.

**Running.** `Enter` runs in the focused terminal when it has shell integration
and is at its prompt; otherwise in a new terminal at the project's root.
`Ctrl+Enter` (`Cmd+Enter`) always opens a new one. The foot of the modal says
which. The draft of the input editor is kept.

## Project tab

The **Project** tab of the tools panel (`Ctrl+Shift+J`, `Cmd+Shift+J` on macOS, or
`Project: Open Panel`) follows the focused terminal. Its five sections fold, and the folding is remembered. It is not available in the
tools panel's own window.

### Alerts

What may be going wrong in the project, worst first. The Project tab shows how
many there are in red, also while another tab is open. With none, it says so.

| Alert | Level | A click |
| ----- | ----- | ------- |
| `.env` or a private key is in git | Error | Copies `git rm --cached <file>` |
| Files with conflicts | Error | Opens the first one |
| Errors in the open files | Error | Opens the file |
| `.env` is not ignored | Warning | Adds it to `.gitignore` |
| A possible token or key in a file of git | Warning | Opens the file |
| Variables missing in `.env` | Warning | Opens the `.env` |

A secret that was ever committed stays in git's history: change it. Tokens are found
by known formats (AWS, GitHub, OpenAI, Anthropic, Stripe, Slack, Google and PEM
keys), so a clean list does not prove there are none.

It looks again 2 s after something changes and at most every 10 s, on its own
thread; with nothing changing, it does nothing. `project.alerts: false` turns it off.

### Commands

Saved commands for **this project** or **global**: add with `+` on the group,
click to run, drag to reorder, edit, duplicate, or delete (a second click
confirms).

Project commands live in the data folder. **Move to repository** puts them in
`<repo>/.xlr8/commands.json` to share through git; **Copy to local** brings them
back. A command from the repository shows its text and asks for confirmation the
first time on your computer, and again if its text changes.

`{{name}}` asks for a value when the command runs, filled with the last one of
this session or the default. Values are inserted as typed, without added quotes;
the form shows the final command. `\{{` writes `{{`. `{{$port}}`,
`{{$timestamp}}` and `{{$uuid}}` work as in the [API client](api-client.md).

### Tasks

Read as text (no tool runs) from the focused folder and its parents up to the
root, plus Cargo workspace members:

| File | Tasks | Runs as |
| ---- | ----- | ------- |
| `package.json` | `scripts` | `pnpm`, `yarn`, `bun` or `npm run X`, by `packageManager` or the lock file |
| `Cargo.toml` | `build`, `check`, `test`, `clippy`, `run`, binaries, examples, aliases | `cargo …` |
| `Makefile` | targets | `make X` |
| `justfile` | public recipes (required parameters are asked) | `just X` |

One click runs a task in its own terminal, reused on the next run. **Stop** sends
`Ctrl+C` (twice if needed) and offers to close the terminal if it does not stop;
**Restart** runs it again. **More › Run in focused terminal** types it where you
are. Without shell integration (`cmd.exe`) the state is only «Started».

### Ports

TCP ports in listen state with their process, PID and xlr8 terminal. By default
only those started from xlr8's terminals; the eye button shows every port of the
computer. It refreshes every 3 s while the section is on screen, and never when
it is folded, hidden or minimized.

**Open in browser**, **Show terminal** and **Kill process** (with confirmation;
it ends only that process, and checks the PID still belongs to it). On Linux and
macOS `SIGTERM` is sent first and **Force kill** is offered after 3 s. xlr8, the
system's processes and `wslrelay.exe` cannot be killed, and it never asks for
elevation. Processes inside WSL or an SSH session are not listed.

### Environment

The `.env` and `.env.*` files of the folder and the project root, compared with
`.env.example`, `.env.sample` or `.env.template`: **Missing**, **Empty**, **Not
in example** and **Not expanded** (`${OTHER}` is not expanded).

`+` on a missing or empty variable asks for its value, hidden as you type, and adds it
to the file. **Wrap in quotes** decides how it is written (`project.env_quotes` is how
it starts). Pasting `NAME=value` takes only the value. A variable that has a value is
never overwritten, and the rest of the file stays as it was.

Values are hidden. Show or copy one at a time; they are hidden again when you
change file, fold the section or leave the tab.

## Using `.env` values: `{{env.NAME}}`

In saved commands, the Run mode and API endpoints, `{{env.NAME}}` reads `NAME`
from the chosen `.env`.

- **Commands:** the value is never written in the terminal. The command runs in a
  new terminal whose environment has only the names it uses, and the line holds
  the shell's own reference (`$env:NAME`, `%NAME%`, `"${NAME}"`). Inside single
  quotes it would not expand, so it is refused.
- **Endpoints:** the value is read when you send; history and **Copy as cURL**
  keep `{{env.NAME}}`.

xlr8 cannot stop a program from printing its own secret.

## Files

| File | Content |
| ---- | ------- |
| `<data_dir>/commands/global.json` | Global commands |
| `<data_dir>/commands/projects/<id>.json` | A project's local commands |
| `<repo>/.xlr8/commands.json` | Commands shared with the repository ([schema](../schemas/commands.schema.json)) |
| `<data_dir>/quick-open.json` | Recent files and actions, the chosen `.env` and approved commands |

A file that is not valid is never overwritten; one from a newer xlr8 is read only.
