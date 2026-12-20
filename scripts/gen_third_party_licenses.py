#!/usr/bin/env python3
"""Generates THIRD_PARTY_LICENSES.md from embedded asset notices and `cargo metadata`.

Run from the repository root:
    python scripts/gen_third_party_licenses.py

Pass `--check` to verify that THIRD_PARTY_LICENSES.md is up to date without
modifying it (exits with status 1 if it differs).
"""

from __future__ import annotations

import argparse
import collections
import json
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT_PATH = ROOT / "THIRD_PARTY_LICENSES.md"


def load_rust_packages() -> list[dict]:
    """Reads all resolved third-party Rust crates via `cargo metadata`."""
    raw = subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked"],
        cwd=ROOT,
        text=True,
        encoding="utf-8",
    )
    meta = json.loads(raw)
    workspace_ids = set(meta.get("workspace_members", []))
    seen: set[tuple[str, str]] = set()
    pkgs: list[dict] = []
    for pkg in meta.get("packages", []):
        if pkg.get("id") in workspace_ids:
            continue
        key = (pkg["name"], pkg["version"])
        if key in seen:
            continue
        seen.add(key)
        pkgs.append(pkg)
    pkgs.sort(key=lambda p: (p["name"].lower(), p["version"]))
    return pkgs


def escape_cell(value: str) -> str:
    return value.replace("|", "\\|").replace("\n", " ").strip()


def package_license(pkg: dict) -> str:
    lic = pkg.get("license")
    if lic:
        return str(lic).strip()
    lic_file = pkg.get("license_file")
    if lic_file:
        return f"See `{lic_file}`"
    return "Unknown"


def package_source(pkg: dict) -> str:
    url = pkg.get("repository") or pkg.get("homepage") or ""
    if not url:
        return f"https://crates.io/crates/{pkg['name']}/{pkg['version']}"
    return str(url).strip()


def build_document(packages: list[dict]) -> str:
    lines: list[str] = [
        "# Third-Party Licenses",
        "",
        "`xlr8` itself is licensed under the [MIT License](LICENSE). This document",
        "consolidates the licenses and attribution notices for all third-party assets",
        "bundled in the repository and all Rust crates resolved in `Cargo.lock`.",
        "",
        "To regenerate this file after updating dependencies or assets:",
        "",
        "```bash",
        "python scripts/gen_third_party_licenses.py",
        "```",
        "",
        "## Bundled Assets",
        "",
        "| Directory | Contents | License | Full Notice |",
        "| --------- | -------- | ------- | ----------- |",
        "| `assets/themes/` | 4 xlr8 themes (MIT) + 6 third-party color palettes (Catppuccin Mocha & Latte, Dracula, Nord, Gruvbox Dark, Tokyo Night) | MIT, MIT/X11, Apache-2.0 | [assets/themes/LICENSES.md](assets/themes/LICENSES.md) |",
        "| `assets/code-themes/` | Code themes built from the One, GitHub, Tokyo Night and Catppuccin palettes, with syntax colors adjusted for contrast | MIT | [assets/themes/LICENSES.md](assets/themes/LICENSES.md) |",
        "| `assets/icons/` | `lucide-subset.ttf` (subset of Lucide `1.86.0` UI icon font, including Feather-derived icons) | ISC, MIT | [assets/icons/LICENSE.md](assets/icons/LICENSE.md) |",
        "| `assets/brands/` | Official tool/runtime logos collected via [svgl](https://github.com/pheralb/svgl) (trademarks of their respective owners) | MIT (collection) / Brand trademarks | [assets/brands/LICENSE.md](assets/brands/LICENSE.md) |",
        "| `assets/file-icons/` | File and folder icons from [Symbols](https://github.com/miguelsolorio/vscode-symbols), packed by `scripts/file_icons.py` | MIT | [assets/file-icons/LICENSE.md](assets/file-icons/LICENSE.md) |",
        "| `assets/logo/` | xlr8 application logo and icons | MIT (part of xlr8) | [LICENSE](LICENSE) |",
        "| (linked in) | `dav1d`, the AV1 decoder behind AVIF images, built from source | BSD-2-Clause | [videolan/dav1d](https://code.videolan.org/videolan/dav1d/-/blob/master/COPYING) |",
        "",
        "### Asset Attribution Summary",
        "",
        "- **Catppuccin** (Catppuccin Mocha, Catppuccin Latte) — MIT License, Copyright (c) 2021 Catppuccin.",
        "- **Dracula Theme** (Dracula) — MIT License, Copyright (c) 2023 Dracula Theme.",
        "- **Nord** (Nord) — MIT License, Copyright (c) 2016-present Sven Greb.",
        "- **gruvbox** (Gruvbox Dark) — MIT/X11 License, Copyright (c) Pavel Pertsev (`morhetz/gruvbox`).",
        "- **Tokyo Night** (`tokyonight.nvim`) — Apache License 2.0, Copyright (c) Folke Lemaitre.",
        "- **Code themes** (`assets/code-themes/`) — MIT License: Copyright (c) 2011-2022 GitHub Inc. (Atom One), (c) 2020 Primer (GitHub), (c) 2018-present Enkia (Tokyo Night), (c) 2021 Catppuccin.",
        "- **Lucide Icons** (`assets/icons/lucide-subset.ttf`) — ISC License, Copyright (c) 2026 Lucide Icons and Contributors; Feather-derived icons additionally under MIT License, Copyright (c) 2013-present Cole Bemis.",
        "- **Symbols** (`assets/file-icons/`) — MIT License, Copyright (c) 2020-22 Miguel Solorio.",
        "- **dav1d** — BSD 2-Clause License, Copyright (c) 2018-2025 VideoLAN and dav1d authors. Redistribution and use in source and binary forms, with or without modification, are permitted provided that redistributions retain this copyright notice and the BSD 2-Clause disclaimer: the software is provided \"as is\", without warranty of any kind.",
        "- **Tool Logos** (`assets/brands/`) — Collection sourced from `svgl` (MIT). All logos remain trademarks of their respective owners and are used solely to identify detected shells and tools.",
        "",
        "See the linked files in `assets/` for complete verbatim license texts.",
        "",
        f"## Rust Dependencies ({len(packages)} crates)",
        "",
        "Extracted from `cargo metadata --format-version 1 --locked`.",
        "",
        "### License Summary",
        "",
        "| SPDX License Expression | Crate Count |",
        "| ----------------------- | ----------- |",
    ]

    counts = collections.Counter(package_license(p) for p in packages)
    for lic, count in sorted(counts.items(), key=lambda kv: (-kv[1], kv[0].lower())):
        lines.append(f"| `{escape_cell(lic)}` | {count} |")

    lines.extend(
        [
            "",
            "### Full Crate Inventory",
            "",
            "| Crate | Version | License | Source |",
            "| ----- | ------- | ------- | ------ |",
        ]
    )

    for pkg in packages:
        name = escape_cell(pkg["name"])
        version = escape_cell(pkg["version"])
        lic = escape_cell(package_license(pkg))
        src = escape_cell(package_source(pkg))
        lines.append(f"| `{name}` | `{version}` | `{lic}` | <{src}> |")

    lines.append("")
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--check",
        action="store_true",
        help="Verify THIRD_PARTY_LICENSES.md is up to date without writing it.",
    )
    args = parser.parse_args()

    packages = load_rust_packages()
    content = build_document(packages)

    if args.check:
        if not OUT_PATH.exists():
            print("THIRD_PARTY_LICENSES.md does not exist.", file=sys.stderr)
            return 1
        existing = OUT_PATH.read_text(encoding="utf-8")
        if existing != content:
            print(
                "THIRD_PARTY_LICENSES.md is out of date. Run: python scripts/gen_third_party_licenses.py",
                file=sys.stderr,
            )
            return 1
        print(f"THIRD_PARTY_LICENSES.md is up to date ({len(packages)} crates).")
        return 0

    OUT_PATH.write_text(content, encoding="utf-8", newline="\n")
    print(f"Wrote {OUT_PATH} ({len(packages)} crates).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
