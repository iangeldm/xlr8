# Contributing to xlr8

Thank you for your interest in contributing to `xlr8`! Every bug report,
documentation improvement, theme, and pull request is welcome.

Please read our [Code of Conduct](CODE_OF_CONDUCT.md) before participating.

## Development Workflow (Spec-Driven)

Non-trivial features and architectural changes in `xlr8` follow a lightweight
spec-driven process in `specs/`:

1. **`pending`** — Outline the scope, technical solution, implementation plan,
   acceptance criteria, decisions, and risks. Open a discussion or issue to
   align on design trade-offs before writing code.
2. **`approved`** — Ready for step-by-step implementation following the spec's
   plan.
3. **`in-progress`** — Being implemented, one commit per step.
4. **`implemented`** — All acceptance criteria verified, changelog and docs
   updated.

Contributors using AI-assisted workflows can use the
[SpecFlow](https://github.com/iangeldm/specflow) skills: `/spec` to draft a spec,
`/spec-approved` to approve it and `/spec-impl` to implement it. Small bug fixes, typo corrections,
and documentation tweaks do not need a full spec.

## Building from Source

### Prerequisites

- **Rust `1.92` or newer** (MSRV is `1.92`, edition `2024`).
- **`meson`, `ninja`, `nasm`, `pkg-config` and `git`**, to build `dav1d` for AVIF
  (see [README](README.md#build-from-source); not needed without the `avif`
  feature).
- **Windows:** MSVC Build Tools (Visual Studio Build Tools with the C++ desktop
  workload).
- **macOS:** Xcode Command Line Tools (`xcode-select --install`).
- **Linux (Debian/Ubuntu):**
  ```bash
  sudo apt-get update
  sudo apt-get install -y \
    libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev \
    libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev
  ```
  To build on Linux without the embedded browser panel (no WebKitGTK/GTK3
  dependency), pass `--no-default-features`.

### Common Commands

```bash
# Format check (required by CI)
cargo fmt --all -- --check

# Lint check (warnings are denied in CI)
cargo clippy --all-targets -- -D warnings

# Run all unit and integration tests
cargo test

# Optimized release build
cargo build --release
```

### Running Benchmarks

Any change that touches rendering, PTY I/O, the input editor, file indexing,
or session persistence must be verified against the benchmark suite on a
`release` build (see [docs/PERFORMANCE.md](docs/PERFORMANCE.md)).
`./scripts/bench-release.ps1` runs the ones of a release and compares them with
the previous version. One by one:

```bash
# 100 MB PTY throughput & frame times
./target/release/xlr8 --bench

# Key-to-present latency (input editor & classic mode)
./target/release/xlr8 --bench typing

# File tree, 50k-file index, 10k-line viewer, and diff
./target/release/xlr8 --bench files

# 10-tab session restore, snapshots, and port scanner overhead
./target/release/xlr8 --bench session

# Startup, idle RAM/CPU (1 & 10 tabs), binary size, and Tab latency
./target/release/xlr8 --bench perf
```

## Dependencies & Third-Party Licenses

- Keep `Cargo.toml` compatible with MSRV `1.92` and respect documented version
  pins in `Cargo.toml`.
- If you add, remove, or update dependencies or bundled assets, regenerate
  `THIRD_PARTY_LICENSES.md`:
  ```bash
  python scripts/gen_third_party_licenses.py
  ```

## Commits & Pull Requests

- Use [Conventional Commits](https://www.conventionalcommits.org/) style for
  commit messages (`feat:`, `fix:`, `perf:`, `docs:`, `refactor:`, `test:`,
  `chore:`).
- Keep pull requests focused on a single change or spec.
- Ensure `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`,
  and `cargo test` pass locally before opening a PR.
- Update relevant documentation (`docs/`, `CHANGELOG.md`) when changing
  user-facing behavior, configuration options, or shortcuts.
