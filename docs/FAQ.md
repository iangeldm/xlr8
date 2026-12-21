# Frequently Asked Questions (FAQ)

## Installation & Platform Notes

### macOS says "xlr8 is damaged" or "cannot be opened because the developer cannot be verified"

`xlr8 v1.0.0` release binaries are not yet signed with an Apple Developer ID or
notarized (code signing and notarization are planned post-1.0 in
[docs/ROADMAP.md](ROADMAP.md)). Because of this, macOS Gatekeeper quarantines
downloads from GitHub Releases.

To open `xlr8.app` after dragging it to `/Applications`:

**Option 1 — Remove the quarantine attribute (recommended):**
```bash
xattr -cr /Applications/xlr8.app
```

**Option 2 — Finder bypass:**
1. Open `/Applications` in Finder.
2. Right-click (or Control-click) **xlr8.app** and choose **Open**.
3. Click **Open** in the Gatekeeper dialog (macOS remembers your choice).

---

### Windows SmartScreen shows "Windows protected your PC"

Like macOS, `v1.0.0` Windows binaries (`.msi` and `.zip`) are not yet signed
with a paid Authenticode certificate. Click **More info → Run anyway** after
verifying the file hash against `SHA256SUMS.txt` from the GitHub Release:

```powershell
Get-FileHash .\xlr8-v1.0.0-windows-x86_64.msi -Algorithm SHA256
```

---

### Linux: built-in browser fails to start or `.deb` / `AppImage` reports missing `libwebkit2gtk-4.1`

Linux release binaries are compiled with the `browser` feature enabled so the
built-in localhost preview panel works out of the box. At runtime, this
requires **WebKitGTK 4.1** and **GTK 3**:

- **Debian / Ubuntu:**
  ```bash
  sudo apt-get install libwebkit2gtk-4.1-0 libgtk-3-0
  ```
- **Fedora:**
  ```bash
  sudo dnf install webkit2gtk4.1 gtk3
  ```
- **Arch Linux:**
  ```bash
  sudo pacman -S webkit2gtk-4.1 gtk3
  ```

The `.deb` package declares `libwebkit2gtk-4.1-0` and `libgtk-3-0` in
`Depends:`, so `sudo apt install ./xlr8_1.0.0_amd64.deb` installs them
automatically. If you prefer a build without WebKitGTK/GTK3, compile from
source with:

```bash
cargo build --release --no-default-features
```

Without the `browser` feature, clicking the Browser button opens URLs in your
system browser instead.

---

## Shell Integration & Command Blocks

### Why don't command blocks or the input editor appear in my shell?

Command blocks and the built-in multiline input editor rely on non-invasive
shell integration (`OSC 133`, `OSC 633;E`, `OSC 7`), which is automatically
injected for:

- **Windows:** PowerShell 7 (`pwsh`), Windows PowerShell 5.1, Git Bash (`bash`)
- **macOS / Linux:** `bash`, `zsh`, `fish`, `pwsh`

If blocks are not appearing:

1. Check that `"blocks": { "enabled": true }` in `config.json`.
2. Verify you are using a supported shell (for example, `cmd.exe` and `nu` run
   in classic terminal mode without blocks).
3. If your shell profile overrides `PROMPT_COMMAND`, `precmd`/`preexec`, or
   `prompt`, see [docs/shell-integration.md](shell-integration.md) for how
   `xlr8` hooks into them without modifying your dotfiles.
4. Full-screen TUIs (`vim`, `htop`, Claude Code, Codex CLI) intentionally hide
   the input editor and pass all keys straight to the PTY.

---

## SSH

### An SSH tab opens but has no blocks

The integration needs a POSIX `/bin/sh`, `base64`, `gzip` and `mktemp` on the host, and
`bash`, `zsh` or `fish` as login shell. With `"integration": "off"`, or on a Windows
host, the tab runs in classic mode. See [SSH profiles](ssh.md).

### My saved password is not typed

xlr8 answers only `ssh`'s own questions naming the profile's host (or the `HostName`
`~/.ssh/config` gives it), only before the shell is up and before you type anything, and
once per connection. A jump host's password is never filled in.

## Sessions & Recovery

### Where are saved sessions stored, and how do I clear a stuck session?

`xlr8` saves your open tabs, groups, working directories, open editor/diff
views, and scrollback snapshots in the platform data directory (see
[docs/sessions.md](sessions.md)):

- **Windows:** `%LOCALAPPDATA%\xlr8\`
- **macOS:** `~/Library/Application Support/xlr8/`
- **Linux:** `~/.local/share/xlr8/` (or `$XDG_DATA_HOME/xlr8/`)

Background saves run off the UI thread at most once every 10 seconds, so a
crash loses at most 10 seconds of output. To start fresh without restoring the
previous session, run **Clear saved session** from the Command Palette
(`Ctrl+Shift+P` / `Cmd+Shift+P`), or delete `session.json` and the `session/`
folder from the data directory while `xlr8` is closed.

### Why does closing `xlr8` pause briefly when a command is running?

Safe close sends `Ctrl+C` to running foreground commands (up to twice, waiting
up to 1.5 s before killing) so dev servers and shells shut down cleanly instead
of leaving orphaned processes. Pressing close a second time kills remaining
processes immediately. You can configure this under **Settings › Session**.

---

## Performance & Rendering

### How do I change the GPU present mode or troubleshoot tearing/stuttering?

By default, `xlr8` selects `Mailbox` when available and falls back to `Fifo`.
You can override it with an environment variable:

```bash
XLR8_PRESENT_MODE=fifo xlr8       # VSync (lowest power)
XLR8_PRESENT_MODE=mailbox xlr8    # Low-latency tear-free
XLR8_PRESENT_MODE=immediate xlr8  # Uncapped (may tear)
```

### Why is idle CPU slightly above 0 %?

With default settings, an idle `xlr8` window renders **0 frames** and uses
**~0 % CPU**. If you enabled `ui.show_app_usage: true` (the live CPU/GPU/RAM
badge in the status area), `xlr8` polls OS performance counters every 1.5 s
and redraws the badge. Turning `ui.show_app_usage` off returns idle redraws to
`0`.

### How do I run the built-in benchmarks?

Build in release mode (`cargo build --release`) and run any of:

```bash
./target/release/xlr8 --bench          # 100 MB PTY throughput & frame p99
./target/release/xlr8 --bench typing   # Key-to-present latency
./target/release/xlr8 --bench files    # 50k-file index, 10k-line viewer & diff
./target/release/xlr8 --bench session  # 10-tab session restore & snapshots
./target/release/xlr8 --bench ssh      # SSH profiles with a fake ssh
./target/release/xlr8 --bench perf     # Startup, idle 1 & 10 tabs RAM/CPU, Tab latency
```

See [docs/PERFORMANCE.md](PERFORMANCE.md) for reference numbers and the
terminal comparison script (`scripts/bench-compare.ps1`).

---

## Troubleshooting

### Clipboard contents disappear after closing `xlr8` on Linux (X11)

This is standard X11 behavior: X11 clipboards are owned by the application that
copied the text. Run a lightweight clipboard manager (such as `clipit`,
`parcellite`, `copyq`, or your desktop environment's built-in manager) to keep
copied text after closing `xlr8`.

### My `config.json` has an error — did I lose my settings?

No. If `config.json` has a JSON syntax error, `xlr8` shows a warning toast and
keeps your previous working settings active until you fix the file. Invalid
individual fields fall back to their defaults while the rest of the file still
applies.

### How do I collect debug logs for a bug report?

Launch `xlr8` from another terminal with `RUST_LOG=xlr8=debug`:

```bash
# Linux / macOS
RUST_LOG=xlr8=debug xlr8

# PowerShell (Windows)
$env:RUST_LOG = "xlr8=debug"; .\xlr8.exe
```

Please redact any sensitive paths, tokens, or command output before attaching
logs to a GitHub issue.
