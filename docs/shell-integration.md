# Shell integration

xlr8 injects small shell scripts into supported shells so it can track where each
prompt starts and ends, the command text you ran, where its output begins and ends,
its exit code, and the current working directory. Your dotfiles are never modified.

## How it works

The scripts are embedded in the xlr8 binary (`assets/shell-integration/`). Right
before launching an integrated shell, xlr8 writes only the script(s) for that shell
to `<data_dir>/shell-integration/` (see
[where the files are](configuration.md#where-the-files-are)), atomically and only
when their content has changed.

On the PTY reader thread, xlr8 scans incoming bytes for `OSC 133`, `OSC 633;E` and
`OSC 7` using `memchr`, without copying the buffer. Every byte still reaches the VT
parser unchanged, so screen output is identical to classic mode.

Each command creates an in-memory record (up to 10,000 per session) containing:

- Prompt, input, output and end line positions (tracked as absolute lines across the
  scrollback buffer).
- Command text (from `OSC 633;E`, when verified by the session nonce).
- Working directory when the command started.
- Start/finish timestamps, duration, exit code and final state (`Running`,
  `Succeeded`, `Failed`, `Interrupted`).

> **Note:** Absolute line positions of past commands are not adjusted after a window
> resize with text reflow.

## Injection per shell

xlr8 loads its script **after** your own startup files. When `blocks.enabled` is
`true` (the default), xlr8 passes `XLR8_BLOCKS=1` (immediately cleared from the
environment so child processes never inherit it) and the script emits a minimal
single-line prompt containing only `OSC 133;A`, `OSC 133;B` and `OSC 7` so
multiline prompts or right-hand themes (`starship`, `oh-my-posh`, `RPROMPT`) do
not produce redraw artifacts. When `blocks.enabled` is `false` (or `XLR8_BLOCKS`
is unset), the script wraps your original prompt without replacing it.

### PowerShell 7 (`pwsh`) and Windows PowerShell 5.1 (`powershell`)

- **Launch:** `-NoLogo -NoExit -Command ". '<data_dir>/shell-integration/xlr8.ps1'"`
  (`-Login` is prepended on Linux and macOS).
- `-Command` runs after `$PROFILE`, so custom prompts (oh-my-posh, Starship, etc.)
  and PSReadLine are already loaded.
- Wraps `function:prompt` (preserving `$?` for your prompt) and
  `PSConsoleHostReadLine` (to capture the command line before execution).
- If PSReadLine is not loaded, `E` and `C` marks are skipped and records have no
  command text.
- Exit code: `0` when `$?` is true; `$LASTEXITCODE` for native commands (translating
  `0xC000013A` / `-1073741510` from Ctrl+C to `130`); `1` when a cmdlet fails.

### bash (≥ 3.2, including macOS bash and Git Bash)

- **Launch:** `--rcfile <data_dir>/shell-integration/xlr8.bash -i`.
- Because `--rcfile` skips `~/.bashrc`, the script loads your startup files first:
  - Normal interactive shell: `/etc/bash.bashrc` and `~/.bashrc`.
  - Login shell (`XLR8_BASH_LOGIN=1`, set on macOS and Git Bash): `/etc/profile` and
    the first existing file among `~/.bash_profile`, `~/.bash_login` and
    `~/.profile`. This emulates `--login`, which would otherwise ignore `--rcfile`.
- Hooks into `PROMPT_COMMAND` (preserving both string and bash 5.1+ array forms),
  wraps `PS1`, and chains onto any existing `DEBUG` trap (such as `bash-preexec` or
  `atuin`).
- Command text comes from `history 1` (without the history number), falling back to
  `$BASH_COMMAND` when the line did not enter history (for example, a leading space
  with `HISTCONTROL=ignorespace`, a duplicate, or history disabled).
- A line that is only a subshell (`(exit 7)`) fires no `DEBUG` trap: it gets its
  block from the history at the next prompt. When it does not reach the history
  (a leading space with `ignorespace`, history off) it gets none. macOS's bash
  3.2 reports `HISTCMD=1` at every prompt, so there the number of `history 1`
  is compared instead.
- No processes are forked on the prompt path: builtin output (`history 1`, `pwd -W`)
  is captured through a small per-shell file next to the script (removed on shell
  exit; on Git Bash it stays open on file descriptors 37 and 38 to avoid per-open
  overhead).
- On Git Bash, the script path is passed in MSYS form (`/c/...`) and the working
  directory is queried with the MSYS builtin `pwd -W`, so xlr8 receives Windows
  paths (`C:\...`).

### zsh

- **Launch:** `ZDOTDIR=<data_dir>/shell-integration/zsh` and `XLR8_USER_ZDOTDIR` set
  to your original `ZDOTDIR` (or `$HOME`). On macOS, `-l` is added.
- Four shim files (`.zshenv`, `.zprofile`, `.zshrc`, `.zlogin`) reproduce zsh's
  normal startup sequence: each temporarily restores `ZDOTDIR` to yours, sources your
  matching file, and follows any change your `.zshenv` or `.zprofile` makes to
  `ZDOTDIR`. The last startup file restores `ZDOTDIR` permanently and unsets
  `XLR8_USER_ZDOTDIR`.
- `.zshrc` registers `preexec` and `precmd` hooks via `add-zsh-hook` and wraps `PS1`
  (command text comes from `$1` in `preexec`).

### fish

- **Launch:** `--init-command "source '<data_dir>/shell-integration/xlr8.fish'"`
  (with `-l` on macOS).
- Your `config.fish` runs first automatically.
- Renames your `fish_prompt` to `__xlr8_user_prompt`, wraps it while preserving
  `$status`, and registers `--on-event fish_preexec` and `--on-event fish_postexec`
  handlers (command text comes from `$argv[1]` in `fish_preexec`).

## Marks and format

The scripts terminate every OSC sequence with `BEL` (`\x07`); the parser accepts
both `BEL` and `ST` (`ESC \`). Marks larger than 8 KiB are discarded.

| Sequence | Meaning |
| --- | --- |
| `OSC 133;A` | Prompt start. |
| `OSC 133;B` | Prompt end / user input start. |
| `OSC 633;E;<command>;<nonce>` | Command text, emitted right before `C`. Escaped using the VS Code format: `\` → `\\`, `;` and bytes below `0x20` → `\xHH`. |
| `OSC 133;C` | Command output start. Pressing Enter on an empty line emits neither `E` nor `C`. |
| `OSC 133;D;<exit>` | Command end with exit code (`OSC 133;D` without a code is also accepted). |
| `OSC 7;file://<host>/<path>` | Current working directory, percent-encoded (`file://<host>/C:/Users/...` on Windows). |

Rules:

- **Exit state:** `0` → `Succeeded`; `130` (or `> 128` on Unix) → `Interrupted`; any
  other code → `Failed`. A new `133;A` or shell exit while a command is still
  `Running` closes it as `Interrupted` without an exit code.
- **Deduplication:** repeated `A` without `B` updates the prompt line; `B` without
  `A`, `D` without `C`, and repeated `C` are ignored.
- **Remote hosts (`OSC 7`):** `OSC 7` is accepted only when `<host>` is empty,
  `localhost`, or the local hostname (`COMPUTERNAME` on Windows, `gethostname` on
  Unix, case-insensitive). Paths emitted by a remote `ssh` session are ignored.

## Nonce and security

Before starting an integrated shell, xlr8 generates a random 128-bit hexadecimal
nonce and passes it in `XLR8_NONCE`. Each script immediately copies it to an
unexported shell variable and removes `XLR8_NONCE` from the environment, so child
processes do not inherit it.

The parser ignores any `OSC 633;E` whose nonce is missing or does not match the
session's nonce. This prevents untrusted output (such as `cat` on a file containing
crafted escape sequences, or output from a remote program) from injecting fake
command records.

## Classic mode

A session starts in **classic mode** (no script injected) when any of the following
applies:

- The shell has no xlr8 integration script (`cmd.exe`, WSL profiles, `nu`, `tcsh`,
  `C:\Windows\System32\bash.exe`, or custom commands).
- The profile sets `"integration": "off"`.
- The profile defines non-empty `"args"` (combining custom arguments with injection
  flags is ambiguous).
- The data directory is unavailable or writing the script fails (xlr8 logs a warning
  and starts the shell normally).

Even in classic mode, the mark parser remains active. Shells or prompts that emit
standard `OSC 133` and `OSC 7` themselves (such as Nushell or Starship) still
produce command records and update the working directory, just without `OSC 633;E`
command text.

## Coexistence with prompts and other integrations

Because xlr8's scripts run after your startup files and wrap existing prompts and
hooks rather than replacing them, prompt engines (Starship, oh-my-posh, Powerlevel10k,
custom prompts) and shell tools (`bash-preexec`, `atuin`) keep working.

If another integration (such as Starship, WezTerm or VS Code) also emits `OSC 133`
marks, the parser deduplicates repeated `A`, `B`, `C` and `D` sequences.

**Caveat:** If a tool loaded *after* shell startup (for example, a directory-change
hook) overwrites `function:prompt`, `PROMPT_COMMAND`, or the `DEBUG` trap wholesale
instead of chaining onto it, xlr8's hooks can be lost. In bash and zsh, xlr8
re-wraps `PS1` when a theme rebuilds it, but replacing `PROMPT_COMMAND` or the
`DEBUG` trap completely requires preserving the previous value or loading xlr8's
script manually afterwards.

## Disabling shell integration

To turn off injection for a profile, set `"integration": "off"` in `config.json`
(see [profiles](configuration.md#profiles)). For a detected profile, add an entry
with the same `name` and `command`:

```json
{
  "$schema": "./config.schema.json",
  "version": 1,
  "profiles": [
    {
      "name": "PowerShell",
      "command": "pwsh.exe",
      "integration": "off"
    }
  ]
}
```

Any profile with custom `args` also runs without injection automatically.

## On SSH hosts

Tabs of [SSH profiles](ssh.md) use these same bash, zsh and fish scripts, sent inside
the command `ssh` runs. Three things differ: the nonce is sent over the terminal after
the bootstrap prints `OSC 633;P;xlr8-boot`, `OSC 7` of any host is accepted, and the
scripts delete their temporary directory once loaded.

## Manual integration

If you use a profile with custom `args` or `"integration": "off"` and still want
`OSC 133` and `OSC 7` marks, you can copy the script from
`assets/shell-integration/` (or `<data_dir>/shell-integration/`) and source it at
the end of your rc file:

- **PowerShell (`$PROFILE`):**
  ```powershell
  . "$HOME\path\to\xlr8.ps1"
  ```
- **bash (`~/.bashrc`):**
  ```sh
  source "$HOME/path/to/xlr8.bash"
  ```
- **zsh (`~/.zshrc`):** copy the hook section of `zsh/.zshrc` (after the `ZDOTDIR`
  user-file loading block) to the end of your `~/.zshrc`.
- **fish (`~/.config/fish/config.fish`):**
  ```fish
  source "$HOME/path/to/xlr8.fish"
  ```

When sourced manually without xlr8's launcher, `XLR8_NONCE` is not set: prompt
boundaries, exit codes (`OSC 133`) and working directory (`OSC 7`) work normally,
while command text (`OSC 633;E`) is not emitted.
