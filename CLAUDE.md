# CLAUDE.md — xlr8

All-in-one GPU-accelerated terminal in Rust (Windows, Linux, macOS) with a modern UI: blocks, its own input editor, tabs and a sidebar, themes, git, files and a code viewer. Priorities: **latency and throughput first**, then features. If a design choice hurts performance, choose the faster one and record why in the spec.

Product vision and the planned specs (with their `/spec` prompts) live in `docs/SPEC-PLAN.md`.

## Stack

- `winit` (window/input), `wgpu` (GPU), `cosmic-text` + `swash` + `etagere` (fonts, glyph rasterizing, atlas packing), `alacritty_terminal` (VT parser + grid), `portable-pty` (ConPTY on Windows, Unix PTY elsewhere).
- Edition 2024, MSRV 1.92. Single binary crate for now; split into a workspace only when a spec says so.

## Workflow (spec-driven)

- No feature code without an approved spec in `specs/`.
- [SpecFlow](https://github.com/iangeldm/specflow) skills: `/spec` writes specs (status `pending`). The human approves them with `/spec-approved NN`. `/spec-impl NN` implements directly on `main` (no feature branches, no PRs: two-person project), with one commit per step that the human accepts first. `targetVersion` comes from `docs/SPEC-PLAN.md`.
- Implement exactly what the spec says. Out-of-scope ideas go to `docs/ROADMAP.md`, not into code.
- Closing a spec is a release (Definition of Done):
  1. Acceptance criteria verified; fmt, clippy, tests and release build pass.
  2. `Cargo.toml` version bumped to the spec's target version (see `docs/SPEC-PLAN.md`).
  3. `CHANGELOG.md`: new `## [X.Y.Z] - date` section + compare links.
  4. `README.md`, `docs/ROADMAP.md` and user-facing docs updated.
  5. Spec status `implemented`, with approved deviations recorded in it.
  6. The human tags `vX.Y.Z` and pushes.

### Keep a spec short

One spec is one whole feature, finished in a day: never split a feature into several specs to go faster. The time comes from the process, with the same tests and checks, each one run once and where it counts:

- **Each step:** fmt, clippy and `cargo test`. Nothing else, unless the step touches it.
- **Once, with every step committed:** `cargo test --no-default-features`, the review, one release build and the measurements. Linux and macOS are checked by CI after the push.
- **Measurements:** `./scripts/bench-release.ps1` (PowerShell 7, idle machine). It saves `docs/bench/vX.Y.Z.json` and compares with the file of the previous version: never measure the previous version again to get a baseline. A figure is over the limit only if it is more than 5 % worse and outside the range the previous version had; then measure both builds again, only that bench, with `-Kinds` and `-BaseExe`. If it is still over, say so and ask.
- **Specs** state performance criteria as "nothing over the limit in `bench-release.ps1`", plus the figures of what is new. A spec that does not touch startup, rendering, input or I/O needs no measurements.
- Before a long run, time one round and check that it leaves its report.

## Conventions

- Specs in Spanish. Status in the front matter: `pending`, `approved`, `in-progress`, `implemented`, `obsolete`. Specs 01–41 keep their old header (`Implementado`).
- Code, comments, README, commit messages in English.
- Conventional Commits (`feat:`, `fix:`, `docs:`, `chore:`, `refactor:`, `perf:`). SemVer tags `vX.Y.Z`.
- Versioning: each spec is a minor release (`0.N.0`), fixes are patch releases, the last planned spec ships `v1.0.0`.
- Cross-platform: every feature must build and work on Windows, Linux and macOS. Gate OS-specific code with `cfg` and keep a fallback.
- User data is JSON files in the platform config/data dirs (`config.json`, `themes/*.json`, session/history/stats). No database.
- No `unwrap()` in non-test code paths that can fail at runtime; log and degrade instead.
- No blocking work on the event loop thread (PTY I/O lives on its own thread).

## Commands

```sh
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo test
cargo run
cargo build --release
```

CI (`.github/workflows/ci.yml`) runs fmt, clippy and tests on Windows, Ubuntu and macOS. Release builds run only in `.github/workflows/release.yml` (tag push, or `gh workflow run release.yml` as a dry run).
