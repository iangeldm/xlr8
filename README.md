<div align="center">

<img src="assets/logo/xlr8-256.png" width="112" height="112" alt="xlr8 logo">

# xlr8

### **accelerate**, shortened. A fast, GPU-accelerated terminal written in Rust

[![CI](https://github.com/iangeldm/xlr8/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/iangeldm/xlr8/actions/workflows/ci.yml)
[![Version](https://img.shields.io/github/v/release/iangeldm/xlr8?label=version&color=10B981)](https://github.com/iangeldm/xlr8/releases/latest)
[![Rust](https://img.shields.io/badge/Rust-1.92+-000000?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![wgpu](https://img.shields.io/badge/wgpu-GPU-3B82F6)](https://wgpu.rs/)
[![Platforms](https://img.shields.io/badge/platforms-Windows_%7C_macOS_%7C_Linux-64748B)](#downloads)
[![License](https://img.shields.io/badge/license-MIT-000000)](LICENSE)
[![Buy Me a Coffee](https://img.shields.io/badge/Buy%20Me%20a%20Coffee-iangeldm-FFDD00?logo=buy-me-a-coffee&logoColor=black)](https://buymeacoffee.com/iangeldm)

[**Download**](#downloads) &nbsp;•&nbsp;
[**Website**](https://xlr8-terminal-website.vercel.app) &nbsp;•&nbsp;
[**Performance**](#performance) &nbsp;•&nbsp;
[**Documentation**](#documentation) &nbsp;•&nbsp;
[**Changelog**](CHANGELOG.md) &nbsp;•&nbsp;
[**Contributing**](CONTRIBUTING.md) &nbsp;•&nbsp;
[**Support**](#support-the-project)

<img src="assets/screenshots/hero-workspace.png" width="880" alt="xlr8 workspace showing Sessions sidebar with tool logos, GPU terminal running pnpm dev, built-in localhost browser preview, and Git Source Control panel">

</div>

---

## What it is

**xlr8** is a cross-platform, GPU-accelerated terminal emulator built in Rust with `wgpu`. It pairs a low-latency VT terminal engine with modern developer ergonomics — command blocks, a multiline input editor, mosaic workspaces, a file explorer and code editor with diagnostics, Git source control, session persistence, and a built-in localhost browser — configured from plain, hot-reloaded JSON.

## Downloads

[![Download the latest version](https://img.shields.io/badge/Download-latest_version-10B981?style=for-the-badge)](https://github.com/iangeldm/xlr8/releases/latest)

| System                          | Installer                                                                                             | Without installing                                                                                                                                                                                                      |
| ------------------------------- | ----------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Windows (x86_64)                | [`.msi`](https://github.com/iangeldm/xlr8/releases/download/v1.16.1/xlr8-v1.16.1-windows-x86_64.msi)  | [`.zip`](https://github.com/iangeldm/xlr8/releases/download/v1.16.1/xlr8-v1.16.1-windows-x86_64.zip)                                                                                                                    |
| macOS (Apple Silicon and Intel) | [`.dmg`](https://github.com/iangeldm/xlr8/releases/download/v1.16.1/xlr8-v1.16.1-macos-universal.dmg) | —                                                                                                                                                                                                                       |
| Linux (x86_64)                  | [`.deb`](https://github.com/iangeldm/xlr8/releases/download/v1.16.1/xlr8_1.16.1_amd64.deb)            | [`.AppImage`](https://github.com/iangeldm/xlr8/releases/download/v1.16.1/xlr8-v1.16.1-linux-x86_64.AppImage) · [`.tar.gz`](https://github.com/iangeldm/xlr8/releases/download/v1.16.1/xlr8-v1.16.1-linux-x86_64.tar.gz) |

The links are for `v1.16.1`. [All the versions](https://github.com/iangeldm/xlr8/releases) come with
`SHA256SUMS.txt` to verify the files.

## Features

### Terminal & GPU Rendering

- **Custom `wgpu` engine:** instanced glyph atlas and SDF UI toolkit, damaged-line redraws only, `frame p99 < 2 ms` under heavy PTY load, and zero redraws at rest.
- **Full VT & keyboard protocol support:** truecolor, 256/16 colors, 5 underline styles (`SGR 58`), wide/CJK characters, combining marks, font fallback, kitty keyboard protocol, `win32-input-mode` on Windows, clickable URLs (`OSC 8`), and TUI mouse reporting (`vim`, `htop`, Claude Code, Codex CLI).
- **Procedural drawing glyphs:** gap-free box drawing, blocks, sextants, smooth mosaics, octants, Braille, and Powerline glyphs rendered at exact cell dimensions (`font.builtin_box_drawing`).

### Shell Integration & Productivity

- **Command blocks:** non-invasive shell integration for `pwsh`, Windows PowerShell 5.1, `bash` (including Git Bash), `zsh`, and `fish` without modifying your dotfiles — each command becomes a navigable block with `cwd`, git branch, duration, exit badge, sticky header, and quick actions.
- **Built-in multiline input editor:** syntax-highlighted input card with undo/redo, selection, and automatic hand-off to running commands and full-screen TUIs.
- **SSH hosts as profiles:** your saved hosts and `~/.ssh/config` in the profile menu, opened with the system's `ssh`, with blocks, status and remote cwd on the host without touching its dotfiles; optional passwords in the OS keyring, port forwarding and reconnect. [Guide](docs/ssh.md).
- **An input that keeps up:** quotes close themselves, long lines scroll with the cursor, and the view stays where you leave it while output arrives.
- **Local history & instant completion:** frecency-ranked persistent history (exit code `0` only; leading space stays private), ghost text (`→`/`End`, `Ctrl+→`), single-press `Tab` completion (executables, directories, git branches, `npm`/`pnpm`/`yarn`/`bun` scripts, `make` targets, `cargo` subcommands), and fuzzy `Ctrl+R` search.

### Workspaces & Built-in Dev Tools

- **Extensions:** the API and SQL clients, the browser, Remote, SSH, language servers, linters, AI commit messages and text utilities are optional. Turn on the ones you use, with nothing to download; the rest stay out of the menus and take no resources. [Guide](docs/extensions.md).
- **Mosaic, groups & detachable windows:** tile terminals in rounded windows, organize them into groups, pop any terminal, editor, diff, or tools panel out into its own OS window, and drag it back to dock.
- **Session persistence & safe close:** automatically restores windows, tabs, groups, open files/diffs, and colored scrollback snapshots off the UI thread; stops running commands gracefully with `Ctrl+C`.
- **Files explorer & code editor:** `.gitignore`-aware file tree with fuzzy 50k-file search, full CRUD + drag & drop, 147 colored file/folder icons, multi-tab code editor (~200 grammars, including Astro, MDX and Prisma) with light/dark code themes, code folding, word wrap, indentation guides and bracket matching, problems shown next to the code, Find & Replace, atomic save, instant local validation (JSON/JSONC/TOML/YAML), external CLI linters (`biome`, `eslint`, `tsc`, `ruff`, `cargo check`), Problems tray (`F8` / `Ctrl+Shift+M`), stdin/stdout formatting (`Shift+Alt+F`), **lazy multi-language LSP** (TypeScript/JS, Astro with auto-`tsdk`, Rust, Python, Go, HTML/CSS/JSON + custom servers) with live diagnostics, semantic completion + auto-import with its module, hover (`Ctrl+Shift+I`), Go to Definition (`F12` / `Alt+←`), signature help, and Quick Fixes (`Ctrl+.`), plus **per-language snippets with tabstops** (built-in `!` HTML5 boilerplate, `loremN`, VS Code JSON import/export). HTML, Astro and JSX get tags that close themselves and their own attributes and events, and every color has a swatch and a palette.
- **Images, PDF, Markdown & HTML Live Preview:** PNG, JPG, GIF, WebP, BMP, ICO, AVIF, SVG and PDF open in the file window, with zoom, animation, an SVG code view, continuous PDF pages with thumbnails, text selection and search, and a details panel with EXIF and PDF metadata. Any `.md`, `.markdown` or `.mdx` tab toggles with `Ctrl+Shift+V` (`Cmd+Shift+V` on macOS) into a live preview that looks as on GitHub (badges, HTML, emoji, `<picture>`) with glyph-accurate text selection, unified scrollbar, read-only context menu, GitHub alerts, local/remote images, and pure-Rust Mermaid diagrams. Any `.html`/`.htm` file opens in **Live Preview** (`Ctrl+Shift+V` / button / Files menu) via a sandboxed pure-Rust local HTTP server (`127.0.0.1:0`) with automatic SSE reload on save or disk changes.
- **Source Control (`Ctrl+Shift+X`):** file/hunk staging and discard, **diffs you can edit** with the whole code editor, Markdown previews of both versions, commit/amend/undo, branch picker, pull/push/fetch/sync, stashes, conflict handling, tags, remotes, commit graph, GitHub publish via `gh`, and optional AI commit messages via OpenRouter (key stored in OS keyring).
- **API client:** Postman-style projects, environments and `{{variables}}`, secrets in the OS keyring, formatted responses with history and diff, cURL, Postman and OpenAPI import. Costs nothing until opened.
- **SQL client:** SQLite and PostgreSQL connections, schema tree, highlighted editor, virtualized results, streamed CSV/JSON export, history and engine-enforced read-only production connections. Costs nothing until opened. [Guide](docs/sql-client.md).
- **Remote:** your live terminals in an installable web app on your phone, over your own Tailscale network and only from devices you approve, with your command history and favorites, each command's output as blocks, the project's files and changes, its tasks and the servers you are developing. Off by default, with no cost while off. [Guide](docs/remote.md).
- **Built-in localhost browser (`Ctrl+Shift+B`):** webview in the tools panel that auto-detects local dev servers in your tabs, reloads on restart, and includes DevTools (`F12`), console error badge, responsive viewports, and a **Close page** button that frees the page's memory.
- **Project search & replace (`Ctrl+Alt+F`):** find text in every file of the project with case, whole word, regex and `.gitignore` filters, results streamed as you wait, and replace one match, one file or all with a preview, an atomic write and **Undo Replace**. [Guide](docs/search.md).
- **Splits & drops:** `Ctrl+Alt+D` / `Ctrl+Alt+S` halve a window by hand, each split with its own divider and saved with the session; drop a file on a terminal to paste its path, quoted for its shell.
- **Utilities:** decode a JWT, Base64, URL, timestamps, UUID, hashes, JSON and a regex tester from the palette, all local. [Guide](docs/utilities.md).
- **Quick search (`Ctrl+P` / `Ctrl+Shift+P`):** open files, create them by path, run commands and reach every action from one modal, with your recent items first.
- **Project panel:** saved commands with `{{variables}}`, tasks from `package.json`, Cargo, `make` and `just` in one click, listening ports with their process, `.env` checks against `.env.example`, and alerts for secrets in git, conflicts and errors. [Guide](docs/project-panel.md).
- **Local Stats:** an instrument panel with your commands, success rate and focused time, plus the tokens, cost and tasks of Claude Code, Codex CLI, Gemini CLI, and OpenCode from their local logs — nothing leaves your machine.

### Customization

- **Hot-reloaded JSON:** `config.json` and `themes/*.json` apply immediately on save with JSON Schema validation.
- **Visual Settings center (`Ctrl+,`):** GUI for every option, 10 bundled themes (`xlr8 Dark`, `xlr8 Light`, `xlr8 Mono`, `Catppuccin`, `Dracula`, `Nord`, `Gruvbox Dark`, `Tokyo Night`), live theme editor, keybinding editor, and single-file `--export-settings` / `--import-settings`.
- **Make it yours:** override any color per dark/light variant, choose density, corner radius and UI text size, dock panels, pick status bar items, style the mosaic, size each area and make the background translucent, from `config.json` or **Settings › Customize**.
- **Per-session maximize:** maximize a window (`Ctrl+Shift+Enter`) and the session stays maximized as you switch between its windows.

## Performance

Performance is verified with built-in benchmarks (`--bench`, `typing`, `files`, `perf`, `scm`…). Medians of `v1.16.1` on the Windows 11 reference machine (RTX 4050, Vulkan):

- **100 MB PTY dump:** `1.26 ms` per frame at p99 (well inside a 165 Hz frame)
- **Typing latency (input editor):** `1.85 ms` mean / `3.82 ms` p99
- **10k-line file:** `13.1 ms` to open, `2.31 ms` per frame at p99 while scrolling
- **Startup:** `1.34 s` to first frame

### Compared with other terminals and VS Code

Same machine and same method, with `scripts/bench-compare.ps1` (2026-12-29, medians of 3 rounds):

| Lower is better | xlr8 | Windows Terminal | Alacritty | WezTerm | Warp | VS Code |
| --- | --- | --- | --- | --- | --- | --- |
| Startup (ms) | 1,747 | 1,425 | 1,212 | 1,272 | 5,641 | 10,372 |
| Memory at rest (MiB) | 78.2 | 27.6 | 45.6 | 43.1 | 321 | 1,048 |
| CPU at rest (% of a core) | 0.31 | 0.15 | 0.00 | 0.41 | 15.44 | 15.34 |
| GPU at rest (%) | 0.00 | 0.00 | 0.00 | 0.00 | 0.39 | 0.17 |
| 100 MB of text (s) | 128.1 | 143.6 | 127.1 | 168.8 | 104.2 | 139.0 |
| CPU time of the 100 MB (s) | 147.6 | 130.8 | 162.2 | 315.0 | 111.9 | 537.4 |
| GPU during the 100 MB (%) | 27.7 | 7.2 | 2.3 | 10.6 | 13.5 | 9.5 |
| Memory peak of the 100 MB (MiB) | 118 | 37.4 | 83.6 | 110 | 449 | 2,823 |
| Size of the program (MiB) | 44.0 | 33.3 | 5.7 | 180 | 399 | 966 |

xlr8 is not the lightest of these: Windows Terminal, Alacritty and WezTerm open
sooner and take less memory. It is far lighter than Warp and VS Code, which is an
editor. The times of the 100 MB have ranges that overlap, because the speed of the
machine changed during the session: do not read an order there. The ranges, the versions and the method are in
[the full comparison](docs/PERFORMANCE.md#spec-44--terminal-comparison-v1161).

Full methodology, historical baselines, and terminal comparisons live in [docs/PERFORMANCE.md](docs/PERFORMANCE.md).

## Stack

[Rust](https://www.rust-lang.org/) (edition 2024) with [wgpu](https://wgpu.rs/)
for the rendering (Vulkan, Metal and Direct3D 12), `winit` for the windows,
`alacritty_terminal` for the VT engine and `cosmic-text` for the type. The
[website](website/README.md) is made with [Astro](https://astro.build/).

## Getting started

### Windows (`x86_64`)

- **MSI Installer (recommended):** download `xlr8-v1.16.1-windows-x86_64.msi` — installs to `Program Files\xlr8`, adds a Start Menu shortcut, optionally adds `xlr8` to `PATH`, and includes a clean uninstaller.
- **Portable ZIP:** download `xlr8-v1.16.1-windows-x86_64.zip`, extract, and run `xlr8.exe`.

### macOS (Apple Silicon & Intel — Universal)

1. Download `xlr8-v1.16.1-macos-universal.dmg` and drag **xlr8.app** into **Applications**.
2. Because xlr8 is not yet notarized with an Apple Developer ID, clear the Gatekeeper quarantine flag before opening the first time:
   ```bash
   xattr -cr /Applications/xlr8.app
   ```
   Or right-click **xlr8.app** in `/Applications` → **Open** → **Open**. See [docs/FAQ.md](docs/FAQ.md) for details.

### Linux (`x86_64`)

Prebuilt Linux releases include the built-in browser panel and require `libwebkit2gtk-4.1-0` and `libgtk-3-0` at runtime.

- **Debian / Ubuntu (`.deb`):**
  ```bash
  sudo apt install ./xlr8_1.16.1_amd64.deb
  ```
- **AppImage:**
  ```bash
  chmod +x xlr8-v1.16.1-linux-x86_64.AppImage
  ./xlr8-v1.16.1-linux-x86_64.AppImage
  ```
- **Tarball (`.tar.gz`):**
  ```bash
  tar -xzf xlr8-v1.16.1-linux-x86_64.tar.gz
  ./xlr8-v1.16.1-linux-x86_64/xlr8
  ```

### Build from Source

Requires **Rust 1.92+** (MSRV `1.92`, edition `2024`).

AVIF images are decoded by `dav1d`, built from source and linked in. Building it
needs `meson`, `ninja`, `nasm`, `pkg-config` and `git`:

```bash
# Windows
winget install NASM.NASM bloodrock.pkg-config-lite
pip install meson ninja
# macOS
brew install meson ninja nasm pkg-config
# Debian/Ubuntu
sudo apt-get install meson ninja-build nasm pkg-config
```

On Windows add `%LOCALAPPDATA%\bin\NASM` to `PATH`. To build without AVIF and
without those tools: `cargo build --release --no-default-features --features browser`.

On Debian/Ubuntu, install the windowing and WebKitGTK development packages first:

```bash
sudo apt-get update
sudo apt-get install -y \
  libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev \
  libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev
```

Build and run:

```bash
git clone https://github.com/iangeldm/xlr8.git
cd xlr8
cargo build --release
./target/release/xlr8
```

To build on Linux without WebKitGTK/GTK3 (the Browser button opens your system browser instead):

```bash
cargo build --release --no-default-features
```

## Configuration

`xlr8` creates its configuration directory on first launch and hot-reloads `config.json` and `themes/*.json` on save:

| OS      | Config directory                             |
| ------- | -------------------------------------------- |
| Windows | `%APPDATA%\xlr8\`                            |
| macOS   | `~/Library/Application Support/xlr8/`        |
| Linux   | `~/.config/xlr8/` (`$XDG_CONFIG_HOME/xlr8/`) |

You can edit settings visually with `Ctrl+,` (`Cmd+,` on macOS) or directly in `config.json`:

```json
{
  "$schema": "./config.schema.json",
  "version": 1,
  "theme": "xlr8 Dark",
  "font": {
    "family": "Cascadia Mono",
    "size": 14
  }
}
```

Useful CLI flags:

```bash
xlr8 --list-profiles              # List detected and custom shell profiles
xlr8 --profile "Git Bash"         # Launch a specific profile
xlr8 --export-settings s.json     # Export config, themes, history & stats
xlr8 --import-settings s.json     # Import settings (backs up existing files)
xlr8 --bench perf                 # Run built-in performance profile
```

## Keyboard Shortcuts

Every shortcut can be customized in **Settings › Keybindings** or `config.json`. See [docs/shortcuts.md](docs/shortcuts.md) for the full reference.

| Action                                     | Windows / Linux                                  | macOS                                         |
| ------------------------------------------ | ------------------------------------------------ | --------------------------------------------- |
| New terminal / with profile                | `Ctrl+Shift+T` / `Ctrl+Shift+N`                  | `Cmd+T` / `Cmd+Shift+N`                       |
| Close terminal / reopen closed             | `Ctrl+Shift+W` / `Ctrl+Alt+T`                    | `Cmd+W` / `Cmd+Shift+T`                       |
| New group                                  | `Ctrl+Shift+G`                                   | `Cmd+Shift+G`                                 |
| Next / previous tab / tab 1–9              | `Ctrl+Tab` / `Ctrl+Shift+Tab` / `Ctrl+1..9`      | `Ctrl+Tab` / `Ctrl+Shift+Tab` / `Cmd+1..9`    |
| Sessions / Tools panel                     | `Ctrl+B` / `Ctrl+Alt+B`                          | `Cmd+B` / `Cmd+Option+B`                      |
| Source Control / Files / Browser           | `Ctrl+Shift+X` / `Ctrl+Shift+E` / `Ctrl+Shift+B` | `Cmd+Shift+X` / `Cmd+Shift+E` / `Cmd+Shift+B` |
| Project / API tabs                         | `Ctrl+Shift+J` / `Ctrl+Shift+A`                  | `Cmd+Shift+J` / `Cmd+Shift+A`                 |
| Quick open files                           | `Ctrl+P`                                         | `Cmd+P`                                       |
| Command Palette / Settings                 | `Ctrl+Shift+P` / `Ctrl+,`                        | `Cmd+Shift+P` / `Cmd+,`                       |
| Select output by word or row / to the edge | `Ctrl+Shift+arrows` / `Alt+Shift+arrows`         | `Option+Shift+arrows` / `Cmd+Shift+arrows`    |
| Delete to start / end of the line          | `Alt+Backspace` / `Alt+Del`                      | `Cmd+Backspace` / `Cmd+Del`                   |
| Copy / Paste                               | `Ctrl+Shift+C` (or `Ctrl+C` w/ sel) / `Ctrl+V`   | `Cmd+C` / `Cmd+V`                             |
| Terminal search / History search           | `Ctrl+Shift+F` / `Ctrl+R`                        | `Cmd+F` / `Ctrl+R`                            |
| Previous / next command block              | `Ctrl+↑` / `Ctrl+↓`                              | `Cmd+↑` / `Cmd+↓`                             |
| Editor: Save / Find & Replace / Go to line | `Ctrl+S` / `Ctrl+H` / `Ctrl+G`                   | `Cmd+S` / `Cmd+Option+F` / `Cmd+L`            |
| Editor: Next problem / Problems tray       | `F8` (`Shift+F8`) / `Ctrl+Shift+M`               | `F8` (`Shift+F8`) / `Cmd+Shift+M`             |
| Editor: Format / Word completion           | `Shift+Alt+F` / `Ctrl+Space`                     | `Shift+Option+F` / `Ctrl+Space`               |
| Editor: Fold / Unfold                      | `Ctrl+Shift+[` / `Ctrl+Shift+]`                  | `Cmd+Option+[` / `Cmd+Option+]`               |
| Diff: Inline vs side-by-side / Hunks       | `Alt+V` / `F7`, `Shift+F7`                       | `Option+V` / `F7`, `Shift+F7`                 |
| Open in external editor                    | `Ctrl+Shift+O`                                   | `Cmd+Shift+O`                                 |
| Zoom in / out / reset                      | `Ctrl+=` / `Ctrl+-` / `Ctrl+0`                   | `Cmd+=` / `Cmd+-` / `Cmd+0`                   |

## Documentation

| Guide                                                  | Description                                                     |
| ------------------------------------------------------ | --------------------------------------------------------------- |
| [Configuration](docs/configuration.md)                 | All `config.json` keys, profiles, hot reload, export/import     |
| [Extensions](docs/extensions.md)                       | The optional features, what each one adds and what it costs     |
| [Themes](docs/themes.md)                               | Bundled themes, `theme.json` schema, creating & sharing themes  |
| [Shortcuts](docs/shortcuts.md)                         | Complete default keymaps and customization rules                |
| [Shell Integration](docs/shell-integration.md)         | Command blocks and shell hooks (`pwsh`, `bash`, `zsh`, `fish`)  |
| [SSH](docs/ssh.md)                                     | Host profiles, remote integration, passwords, port forwarding   |
| [Code Editor & Files](docs/editor.md)                  | Multi-tab editing, diagnostics, linters, formatting, Files CRUD |
| [Source Control](docs/source-control.md)               | Git panel, hunk staging, commit graph, OpenRouter AI commits    |
| [API Client](docs/api-client.md)                       | Requests, variables, secrets, captures, history, imports        |
| [SQL Client](docs/sql-client.md)                       | SQLite and PostgreSQL connections, queries, export              |
| [Quick Search & Project](docs/project-panel.md)        | Quick open, saved commands, tasks, ports, `.env`                |
| [Project Search](docs/search.md)                       | Search and replace across the project, with undo                |
| [Utilities](docs/utilities.md)                         | JWT, Base64, URL, timestamp, UUID, hash, JSON, regex            |
| [Sessions & Browser](docs/sessions.md)                 | Session restore, safe close, notifications, localhost browser   |
| [Design System](docs/design.md)                        | Visual tokens, typography, spacing, motion, and UI primitives   |
| [Performance](docs/PERFORMANCE.md)                     | Benchmarks, methodology, and terminal comparisons               |
| [FAQ](docs/FAQ.md)                                     | Gatekeeper, WebKitGTK, troubleshooting, and common questions    |
| [Roadmap](docs/ROADMAP.md) & [Changelog](CHANGELOG.md) | Release history and planned specs                               |

## Contributing

Contributions, bug reports, themes, and pull requests are welcome. Please read:

- [Contributing Guide](CONTRIBUTING.md)
- [Code of Conduct](CODE_OF_CONDUCT.md)
- [Security Policy](SECURITY.md)

## Support the project

If xlr8 helps you in your daily work, you can buy me a coffee or give the repo a
star ⭐.

[![Buy Me a Coffee](https://img.shields.io/badge/Buy%20Me%20a%20Coffee-Support%20xlr8-FFDD00?style=for-the-badge&logo=buy-me-a-coffee&logoColor=black)](https://buymeacoffee.com/iangeldm)

## Code Signing Policy

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

- **Signed artifacts:** Official Windows release binaries (`xlr8.exe` and `xlr8-v*-windows-x86_64.msi`) built from tagged releases (`v*.*.*`) via GitHub Actions ([`.github/workflows/release.yml`](.github/workflows/release.yml)).
- **Team roles (Committers, Reviewers, and Approvers):** [@iangeldm](https://github.com/iangeldm) (Angel De La Torre).
- **Privacy policy:** `xlr8` does not collect, store, or transmit any telemetry, analytics, or personal data. All configuration, history, session state, and usage statistics remain local to the user's machine. Once a few seconds after starting and every six hours xlr8 asks GitHub's public API whether a newer release exists (no identifiers are sent; turn it off with `updates.check: false`); it downloads one only when you press the update button. Every other outbound request happens only when you ask for it: the API client sends the requests you write to the servers you name, the built-in browser loads the pages you open, git and `gh` talk to your remotes, and commit messages can be generated through OpenRouter if you configure your own API key (stored in the OS credential manager). Remote is off by default and accepts only devices you approve on the computer; while it is on, terminal content travels through your own Tailscale network to your device. The Remote web app is loaded from Vercel, which receives no terminal content.

## License

Code released under the [MIT](LICENSE) license, copyright of
[Verlun](https://verlun.com). The notices of third-party assets and crates are in
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).

## Author

**Angel De La Torre**

- GitHub: [@iangeldm](https://github.com/iangeldm)
- LinkedIn: [@iangeldm](https://www.linkedin.com/in/iangeldm)
- X: [@iangeldm](https://x.com/iangeldm)
- Website: [angeldm.dev](https://angeldm.dev)

---

<div align="center">

If anything in this repo helped you, leave a star ⭐

A project by [Angel DM](https://angeldm.dev)

<a href="https://verlun.com">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/verlun-signature-dark.svg">
    <img src="assets/logo/verlun-signature-light.svg" width="136" height="48" alt="Developed by Verlun">
  </picture>
</a>

</div>
