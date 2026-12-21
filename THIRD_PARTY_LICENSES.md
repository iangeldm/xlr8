# Third-Party Licenses

`xlr8` itself is licensed under the [MIT License](LICENSE). This document
consolidates the licenses and attribution notices for all third-party assets
bundled in the repository and all Rust crates resolved in `Cargo.lock`.

To regenerate this file after updating dependencies or assets:

```bash
python scripts/gen_third_party_licenses.py
```

## Bundled Assets

| Directory | Contents | License | Full Notice |
| --------- | -------- | ------- | ----------- |
| `assets/themes/` | 4 xlr8 themes (MIT) + 6 third-party color palettes (Catppuccin Mocha & Latte, Dracula, Nord, Gruvbox Dark, Tokyo Night) | MIT, MIT/X11, Apache-2.0 | [assets/themes/LICENSES.md](assets/themes/LICENSES.md) |
| `assets/code-themes/` | Code themes built from the One, GitHub, Tokyo Night and Catppuccin palettes, with syntax colors adjusted for contrast | MIT | [assets/themes/LICENSES.md](assets/themes/LICENSES.md) |
| `assets/icons/` | `lucide-subset.ttf` (UI icons of Lucide `1.94.0`, including Feather-derived icons) | ISC, MIT | [assets/icons/LICENSE.md](assets/icons/LICENSE.md) |
| `assets/brands/` | Official tool/runtime logos collected via [svgl](https://github.com/pheralb/svgl) (trademarks of their respective owners) | MIT (collection) / Brand trademarks | [assets/brands/LICENSE.md](assets/brands/LICENSE.md) |
| `assets/file-icons/` | File and folder icons from [Symbols](https://github.com/miguelsolorio/vscode-symbols), packed by `scripts/file_icons.py` | MIT | [assets/file-icons/LICENSE.md](assets/file-icons/LICENSE.md) |
| `assets/logo/` | xlr8 application logo and icons | MIT (part of xlr8) | [LICENSE](LICENSE) |
| (linked in) | SQLite, compiled from source for the SQL client through `libsqlite3-sys` (the `rusqlite` crate is MIT) | Public domain | [sqlite.org/copyright](https://www.sqlite.org/copyright.html) |
| (linked in) | `dav1d`, the AV1 decoder behind AVIF images, built from source | BSD-2-Clause | [videolan/dav1d](https://code.videolan.org/videolan/dav1d/-/blob/master/COPYING) |

### Asset Attribution Summary

- **Catppuccin** (Catppuccin Mocha, Catppuccin Latte) — MIT License, Copyright (c) 2021 Catppuccin.
- **Dracula Theme** (Dracula) — MIT License, Copyright (c) 2023 Dracula Theme.
- **Nord** (Nord) — MIT License, Copyright (c) 2016-present Sven Greb.
- **gruvbox** (Gruvbox Dark) — MIT/X11 License, Copyright (c) Pavel Pertsev (`morhetz/gruvbox`).
- **Tokyo Night** (`tokyonight.nvim`) — Apache License 2.0, Copyright (c) Folke Lemaitre.
- **Code themes** (`assets/code-themes/`) — MIT License: Copyright (c) 2011-2022 GitHub Inc. (Atom One), (c) 2020 Primer (GitHub), (c) 2018-present Enkia (Tokyo Night), (c) 2021 Catppuccin.
- **Lucide Icons** (`assets/icons/lucide-subset.ttf`) — ISC License, Copyright (c) 2026 Lucide Icons and Contributors; Feather-derived icons additionally under MIT License, Copyright (c) 2013-present Cole Bemis.
- **Symbols** (`assets/file-icons/`) — MIT License, Copyright (c) 2020-22 Miguel Solorio.
- **dav1d** — BSD 2-Clause License, Copyright (c) 2018-2025 VideoLAN and dav1d authors. Redistribution and use in source and binary forms, with or without modification, are permitted provided that redistributions retain this copyright notice and the BSD 2-Clause disclaimer: the software is provided "as is", without warranty of any kind.
- **Tool Logos** (`assets/brands/`) — Collection sourced from `svgl` (MIT). All logos remain trademarks of their respective owners and are used solely to identify detected shells and tools.

See the linked files in `assets/` for complete verbatim license texts.

## Rust Dependencies (743 crates)

Extracted from `cargo metadata --format-version 1 --locked`.

### License Summary

| SPDX License Expression | Crate Count |
| ----------------------- | ----------- |
| `MIT OR Apache-2.0` | 335 |
| `MIT` | 180 |
| `Apache-2.0 OR MIT` | 66 |
| `MIT/Apache-2.0` | 28 |
| `Unicode-3.0` | 18 |
| `Apache-2.0` | 13 |
| `Zlib OR Apache-2.0 OR MIT` | 12 |
| `Unlicense OR MIT` | 11 |
| `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | 8 |
| `BSD-3-Clause` | 7 |
| `Apache-2.0/MIT` | 6 |
| `MIT OR Apache-2.0 OR Zlib` | 6 |
| `MPL-2.0` | 6 |
| `ISC` | 5 |
| `Zlib` | 4 |
| `BSD-2-Clause` | 3 |
| `BSD-3-Clause OR Apache-2.0` | 3 |
| `(MIT OR Apache-2.0) AND Unicode-3.0` | 2 |
| `Apache-2.0 OR ISC OR MIT` | 2 |
| `Apache-2.0 WITH LLVM-exception` | 2 |
| `BSD-2-Clause OR Apache-2.0 OR MIT` | 2 |
| `BSD-3-Clause OR MIT OR Apache-2.0` | 2 |
| `BSL-1.0` | 2 |
| `CC0-1.0` | 2 |
| `CDLA-Permissive-2.0` | 2 |
| `MIT OR Apache-2.0 OR LGPL-2.1-or-later` | 2 |
| `MIT OR Zlib OR Apache-2.0` | 2 |
| `Unlicense/MIT` | 2 |
| `(Apache-2.0 OR MIT) AND BSD-3-Clause` | 1 |
| `0BSD OR MIT OR Apache-2.0` | 1 |
| `Apache-2.0 / MIT` | 1 |
| `Apache-2.0 AND ISC` | 1 |
| `Apache-2.0 AND MIT` | 1 |
| `Apache-2.0 OR GPL-2.0-only` | 1 |
| `BSD-2-Clause OR Apache-2.0` | 1 |
| `BSD-3-Clause AND MIT` | 1 |
| `BSD-3-Clause/MIT` | 1 |
| `CC0-1.0 OR MIT-0 OR Apache-2.0` | 1 |

### Full Crate Inventory

| Crate | Version | License | Source |
| ----- | ------- | ------- | ------ |
| `ab_glyph` | `0.2.32` | `Apache-2.0` | <https://github.com/alexheretic/ab-glyph> |
| `ab_glyph_rasterizer` | `0.1.10` | `Apache-2.0` | <https://github.com/alexheretic/ab-glyph> |
| `adler2` | `2.0.1` | `0BSD OR MIT OR Apache-2.0` | <https://github.com/oyvindln/adler2> |
| `aes` | `0.8.4` | `MIT OR Apache-2.0` | <https://github.com/RustCrypto/block-ciphers> |
| `ahash` | `0.8.17` | `MIT OR Apache-2.0` | <https://github.com/tkaitchuck/ahash> |
| `aho-corasick` | `1.1.5` | `Unlicense OR MIT` | <https://github.com/BurntSushi/aho-corasick> |
| `alacritty_terminal` | `0.26.0` | `Apache-2.0` | <https://github.com/alacritty/alacritty> |
| `alloc-no-stdlib` | `2.0.4` | `BSD-3-Clause` | <https://github.com/dropbox/rust-alloc-no-stdlib> |
| `alloc-stdlib` | `0.2.4` | `BSD-3-Clause` | <https://github.com/dropbox/rust-alloc-no-stdlib> |
| `android-activity` | `0.6.1` | `MIT OR Apache-2.0` | <https://github.com/rust-mobile/android-activity> |
| `android-properties` | `0.2.2` | `MIT` | <https://github.com/miklelappo/android-properties> |
| `android_system_properties` | `0.1.7` | `MIT OR Apache-2.0` | <https://github.com/nical/android_system_properties> |
| `anstream` | `1.0.1` | `MIT OR Apache-2.0` | <https://github.com/rust-cli/anstyle.git> |
| `anstyle` | `1.0.15` | `MIT OR Apache-2.0` | <https://github.com/rust-cli/anstyle.git> |
| `anstyle-parse` | `1.0.1` | `MIT OR Apache-2.0` | <https://github.com/rust-cli/anstyle.git> |
| `anstyle-query` | `1.1.6` | `MIT OR Apache-2.0` | <https://github.com/rust-cli/anstyle.git> |
| `anstyle-wincon` | `3.0.12` | `MIT OR Apache-2.0` | <https://github.com/rust-cli/anstyle.git> |
| `anyhow` | `1.0.105` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/anyhow> |
| `arboard` | `3.7.0` | `MIT OR Apache-2.0` | <https://github.com/1Password/arboard> |
| `arraydeque` | `0.5.1` | `MIT/Apache-2.0` | <https://github.com/andylokandy/arraydeque> |
| `arrayref` | `0.3.9` | `BSD-2-Clause` | <https://github.com/droundy/arrayref> |
| `arrayvec` | `0.7.9` | `MIT OR Apache-2.0` | <https://github.com/bluss/arrayvec> |
| `as-raw-xcb-connection` | `1.0.1` | `MIT OR Apache-2.0` | <https://github.com/psychon/as-raw-xcb-connection> |
| `ash` | `0.38.0+1.3.281` | `MIT OR Apache-2.0` | <https://github.com/ash-rs/ash> |
| `ashpd` | `0.11.1` | `MIT` | <https://github.com/bilelmoussaoui/ashpd> |
| `async-broadcast` | `0.7.2` | `MIT OR Apache-2.0` | <https://github.com/smol-rs/async-broadcast> |
| `async-channel` | `2.5.0` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/async-channel> |
| `async-executor` | `1.14.1` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/async-executor> |
| `async-fs` | `2.3.0` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/async-fs> |
| `async-io` | `2.6.0` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/async-io> |
| `async-lock` | `3.5.0` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/async-lock> |
| `async-net` | `2.0.0` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/async-net> |
| `async-process` | `2.6.0` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/async-process> |
| `async-recursion` | `1.2.0` | `MIT OR Apache-2.0` | <https://github.com/dcchut/async-recursion> |
| `async-signal` | `0.2.15` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/async-signal> |
| `async-task` | `4.8.0` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/async-task> |
| `async-trait` | `0.1.92` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/async-trait> |
| `atk` | `0.18.2` | `MIT` | <https://github.com/gtk-rs/gtk3-rs> |
| `atk-sys` | `0.18.2` | `MIT` | <https://github.com/gtk-rs/gtk3-rs> |
| `atomic-waker` | `1.1.2` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/atomic-waker> |
| `autocfg` | `1.5.1` | `Apache-2.0 OR MIT` | <https://github.com/cuviper/autocfg> |
| `av-data` | `0.4.4` | `MIT` | <https://github.com/rust-av/rust-av> |
| `base64` | `0.22.1` | `MIT OR Apache-2.0` | <https://github.com/marshallpierce/rust-base64> |
| `base64` | `0.23.1` | `MIT OR Apache-2.0` | <https://github.com/marshallpierce/rust-base64> |
| `bincode` | `1.3.3` | `MIT` | <https://github.com/servo/bincode> |
| `bit-set` | `0.11.1` | `Apache-2.0 OR MIT` | <https://github.com/contain-rs/bit-vec> |
| `bit-set` | `0.8.0` | `Apache-2.0 OR MIT` | <https://github.com/contain-rs/bit-set> |
| `bit-vec` | `0.10.2` | `Apache-2.0 OR MIT` | <https://github.com/contain-rs/bit-vec> |
| `bit-vec` | `0.8.0` | `Apache-2.0 OR MIT` | <https://github.com/contain-rs/bit-vec> |
| `bitflags` | `1.3.2` | `MIT/Apache-2.0` | <https://github.com/bitflags/bitflags> |
| `bitflags` | `2.13.2` | `MIT OR Apache-2.0` | <https://github.com/bitflags/bitflags> |
| `bitreader` | `0.3.11` | `MIT OR Apache-2.0` | <https://github.com/irauta/bitreader> |
| `block` | `0.1.6` | `MIT` | <http://github.com/SSheldon/rust-block> |
| `block-buffer` | `0.10.4` | `MIT OR Apache-2.0` | <https://github.com/RustCrypto/utils> |
| `block-padding` | `0.3.3` | `MIT OR Apache-2.0` | <https://github.com/RustCrypto/utils> |
| `block2` | `0.5.1` | `MIT` | <https://github.com/madsmtm/objc2> |
| `block2` | `0.6.2` | `MIT` | <https://github.com/madsmtm/objc2> |
| `blocking` | `1.7.0` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/blocking> |
| `brotli` | `8.0.4` | `BSD-3-Clause AND MIT` | <https://github.com/dropbox/rust-brotli> |
| `brotli-decompressor` | `5.0.3` | `BSD-3-Clause/MIT` | <https://github.com/dropbox/rust-brotli-decompressor> |
| `bstr` | `1.14.0` | `MIT OR Apache-2.0` | <https://github.com/BurntSushi/bstr> |
| `bumpalo` | `3.20.4` | `MIT OR Apache-2.0` | <https://github.com/fitzgen/bumpalo> |
| `byte-slice-cast` | `1.2.3` | `MIT` | <https://github.com/sdroege/bytes-num-slice-cast> |
| `bytemuck` | `1.25.2` | `Zlib OR Apache-2.0 OR MIT` | <https://github.com/Lokathor/bytemuck> |
| `bytemuck_derive` | `1.12.1` | `Zlib OR Apache-2.0 OR MIT` | <https://github.com/Lokathor/bytemuck> |
| `byteorder` | `1.5.1` | `Unlicense OR MIT` | <https://github.com/BurntSushi/byteorder> |
| `byteorder-lite` | `0.1.0` | `Unlicense OR MIT` | <https://github.com/image-rs/byteorder-lite> |
| `bytes` | `1.12.2` | `MIT` | <https://github.com/tokio-rs/bytes> |
| `cairo-rs` | `0.18.5` | `MIT` | <https://github.com/gtk-rs/gtk-rs-core> |
| `cairo-sys-rs` | `0.18.2` | `MIT` | <https://github.com/gtk-rs/gtk-rs-core> |
| `calloop` | `0.13.0` | `MIT` | <https://github.com/Smithay/calloop> |
| `calloop-wayland-source` | `0.3.0` | `MIT` | <https://github.com/smithay/calloop-wayland-source> |
| `cbc` | `0.1.2` | `MIT OR Apache-2.0` | <https://github.com/RustCrypto/block-modes> |
| `cc` | `1.13.0` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/cc-rs> |
| `cesu8` | `1.1.0` | `Apache-2.0/MIT` | <https://github.com/emk/cesu8-rs> |
| `cfg-expr` | `0.15.8` | `MIT OR Apache-2.0` | <https://github.com/EmbarkStudios/cfg-expr> |
| `cfg-expr` | `0.20.11` | `MIT OR Apache-2.0` | <https://github.com/EmbarkStudios/cfg-expr> |
| `cfg-if` | `1.0.5` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/cfg-if> |
| `cfg_aliases` | `0.1.1` | `MIT` | <https://github.com/katharostech/cfg_aliases> |
| `cfg_aliases` | `0.2.2` | `MIT` | <https://github.com/katharostech/cfg_aliases> |
| `chrono` | `0.4.45` | `MIT OR Apache-2.0` | <https://github.com/chronotope/chrono> |
| `cipher` | `0.4.4` | `MIT OR Apache-2.0` | <https://github.com/RustCrypto/traits> |
| `clipboard-win` | `5.5.0` | `BSL-1.0` | <https://github.com/DoumanAsh/clipboard-win> |
| `codespan-reporting` | `0.12.0` | `Apache-2.0` | <https://github.com/brendanzab/codespan> |
| `color` | `0.3.3` | `Apache-2.0 OR MIT` | <https://github.com/linebender/color> |
| `color_quant` | `1.1.0` | `MIT` | <https://github.com/image-rs/color_quant.git> |
| `colorchoice` | `1.0.6` | `MIT OR Apache-2.0` | <https://github.com/rust-cli/anstyle.git> |
| `combine` | `4.6.10` | `MIT` | <https://github.com/Marwes/combine> |
| `concurrent-queue` | `2.5.0` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/concurrent-queue> |
| `cookie` | `0.18.3` | `MIT OR Apache-2.0` | <https://github.com/SergioBenitez/cookie-rs> |
| `core-foundation` | `0.10.1` | `MIT OR Apache-2.0` | <https://github.com/servo/core-foundation-rs> |
| `core-foundation` | `0.9.4` | `MIT OR Apache-2.0` | <https://github.com/servo/core-foundation-rs> |
| `core-foundation-sys` | `0.8.7` | `MIT OR Apache-2.0` | <https://github.com/servo/core-foundation-rs> |
| `core-graphics` | `0.23.2` | `MIT OR Apache-2.0` | <https://github.com/servo/core-foundation-rs> |
| `core-graphics-types` | `0.1.3` | `MIT OR Apache-2.0` | <https://github.com/servo/core-foundation-rs> |
| `cosmic-text` | `0.14.2` | `MIT OR Apache-2.0` | <https://github.com/pop-os/cosmic-text> |
| `cpufeatures` | `0.2.17` | `MIT OR Apache-2.0` | <https://github.com/RustCrypto/utils> |
| `crc32fast` | `1.5.6` | `MIT OR Apache-2.0` | <https://github.com/srijs/rust-crc32fast> |
| `crossbeam-channel` | `0.5.17` | `MIT OR Apache-2.0` | <https://github.com/crossbeam-rs/crossbeam> |
| `crossbeam-deque` | `0.8.8` | `MIT OR Apache-2.0` | <https://github.com/crossbeam-rs/crossbeam> |
| `crossbeam-epoch` | `0.9.21` | `MIT OR Apache-2.0` | <https://github.com/crossbeam-rs/crossbeam> |
| `crossbeam-utils` | `0.8.23` | `MIT OR Apache-2.0` | <https://github.com/crossbeam-rs/crossbeam> |
| `crunchy` | `0.2.4` | `MIT` | <https://github.com/eira-fransham/crunchy> |
| `crypto-common` | `0.1.7` | `MIT OR Apache-2.0` | <https://github.com/RustCrypto/traits> |
| `cssparser` | `0.38.0` | `MPL-2.0` | <https://github.com/servo/rust-cssparser> |
| `cssparser-macros` | `0.7.1` | `MPL-2.0` | <https://github.com/servo/rust-cssparser> |
| `cursor-icon` | `1.2.0` | `MIT OR Apache-2.0 OR Zlib` | <https://github.com/rust-windowing/cursor-icon> |
| `data-url` | `0.3.2` | `MIT OR Apache-2.0` | <https://github.com/servo/rust-url> |
| `dav1d` | `0.11.1` | `MIT` | <https://github.com/rust-av/dav1d-rs> |
| `dav1d-sys` | `0.8.3` | `MIT` | <https://github.com/rust-av/dav1d-rs> |
| `dbus` | `0.9.12` | `Apache-2.0/MIT` | <https://github.com/diwic/dbus-rs> |
| `dbus-secret-service` | `4.2.0` | `MIT OR Apache-2.0` | <https://github.com/open-source-cooperative/dbus-secret-service.git> |
| `deranged` | `0.5.9` | `MIT OR Apache-2.0` | <https://github.com/jhpratt/deranged> |
| `derive_more` | `2.1.1` | `MIT` | <https://github.com/JelteF/derive_more> |
| `derive_more-impl` | `2.1.1` | `MIT` | <https://github.com/JelteF/derive_more> |
| `digest` | `0.10.7` | `MIT OR Apache-2.0` | <https://github.com/RustCrypto/traits> |
| `dirs` | `7.0.0` | `MIT OR Apache-2.0` | <https://codeberg.org/dirs/dirs-rs> |
| `dirs-sys` | `0.5.0` | `MIT OR Apache-2.0` | <https://github.com/dirs-dev/dirs-sys-rs> |
| `dispatch` | `0.2.0` | `MIT` | <http://github.com/SSheldon/rust-dispatch> |
| `dispatch2` | `0.3.1` | `Zlib OR Apache-2.0 OR MIT` | <https://github.com/madsmtm/objc2> |
| `displaydoc` | `0.2.7` | `MIT OR Apache-2.0` | <https://github.com/yaahc/displaydoc> |
| `dlib` | `0.5.3` | `MIT` | <https://github.com/elinorbgr/dlib> |
| `document-features` | `0.2.12` | `MIT OR Apache-2.0` | <https://github.com/slint-ui/document-features> |
| `dom_query` | `0.30.0` | `MIT` | <https://github.com/niklak/dom_query> |
| `downcast-rs` | `1.2.1` | `MIT/Apache-2.0` | <https://github.com/marcianx/downcast-rs> |
| `dpi` | `0.1.2` | `Apache-2.0 AND MIT` | <https://github.com/rust-windowing/winit> |
| `dtoa` | `1.0.11` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/dtoa> |
| `dtoa-short` | `0.3.5` | `MPL-2.0` | <https://github.com/upsuper/dtoa-short> |
| `dunce` | `1.0.5` | `CC0-1.0 OR MIT-0 OR Apache-2.0` | <https://gitlab.com/kornelski/dunce> |
| `dyn-clone` | `1.0.20` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/dyn-clone> |
| `encoding_rs` | `0.8.35` | `(Apache-2.0 OR MIT) AND BSD-3-Clause` | <https://github.com/hsivonen/encoding_rs> |
| `endi` | `1.1.1` | `MIT` | <https://github.com/zeenix/endi> |
| `enumflags2` | `0.7.12` | `MIT OR Apache-2.0` | <https://github.com/meithecatte/enumflags2> |
| `enumflags2_derive` | `0.7.12` | `MIT OR Apache-2.0` | <https://github.com/meithecatte/enumflags2> |
| `env_filter` | `2.1.0` | `MIT OR Apache-2.0` | <https://github.com/rust-cli/env_logger> |
| `env_logger` | `0.11.13` | `MIT OR Apache-2.0` | <https://github.com/rust-cli/env_logger> |
| `equivalent` | `1.0.3` | `Apache-2.0 OR MIT` | <https://github.com/indexmap-rs/equivalent> |
| `errno` | `0.3.15` | `MIT OR Apache-2.0` | <https://github.com/lambda-fairy/rust-errno> |
| `error-code` | `3.4.0` | `BSL-1.0` | <https://github.com/DoumanAsh/error-code> |
| `etagere` | `0.2.15` | `MIT/Apache-2.0` | <https://github.com/nical/etagere> |
| `euclid` | `0.22.14` | `MIT OR Apache-2.0` | <https://github.com/servo/euclid> |
| `event-listener` | `5.4.2` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/event-listener> |
| `event-listener-strategy` | `0.5.4` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/event-listener-strategy> |
| `fallible_collections` | `0.4.9` | `MIT/Apache-2.0` | <https://github.com/vcombey/fallible_collections.git> |
| `fancy-regex` | `0.16.2` | `MIT` | <https://github.com/fancy-regex/fancy-regex> |
| `fastrand` | `2.5.0` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/fastrand> |
| `fax` | `0.2.7` | `MIT` | <https://github.com/pdf-rs/fax> |
| `fdeflate` | `0.3.7` | `MIT OR Apache-2.0` | <https://github.com/image-rs/fdeflate> |
| `fearless_simd` | `1.3.0` | `Apache-2.0 OR MIT` | <https://github.com/linebender/fearless_simd> |
| `fearless_simd_macros` | `0.1.0` | `Apache-2.0 OR MIT` | <https://github.com/linebender/fearless_simd> |
| `field-offset` | `0.3.6` | `MIT OR Apache-2.0` | <https://github.com/Diggsey/rust-field-offset> |
| `filedescriptor` | `0.8.3` | `MIT` | <https://github.com/wezterm/wezterm> |
| `find-msvc-tools` | `0.1.17` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/cc-rs> |
| `fixedbitset` | `0.5.9` | `MIT OR Apache-2.0` | <https://github.com/petgraph/fixedbitset> |
| `flate2` | `1.1.11` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/flate2-rs> |
| `float-cmp` | `0.9.0` | `MIT` | <https://github.com/mikedilger/float-cmp> |
| `fnv` | `1.0.7` | `Apache-2.0 / MIT` | <https://github.com/servo/rust-fnv> |
| `foldhash` | `0.1.5` | `Zlib` | <https://github.com/orlp/foldhash> |
| `foldhash` | `0.2.0` | `Zlib` | <https://github.com/orlp/foldhash> |
| `font-types` | `0.12.7` | `MIT OR Apache-2.0` | <https://github.com/googlefonts/fontations> |
| `fontconfig-parser` | `0.5.9` | `MIT` | <https://github.com/Riey/fontconfig-parser> |
| `fontdb` | `0.16.2` | `MIT` | <https://github.com/RazrFalcon/fontdb> |
| `fontdb` | `0.24.0` | `MIT` | <https://github.com/RazrFalcon/fontdb> |
| `foreign-types` | `0.5.0` | `MIT/Apache-2.0` | <https://github.com/sfackler/foreign-types> |
| `foreign-types-macros` | `0.2.4` | `MIT/Apache-2.0` | <https://github.com/sfackler/foreign-types> |
| `foreign-types-shared` | `0.3.1` | `MIT/Apache-2.0` | <https://github.com/sfackler/foreign-types> |
| `form_urlencoded` | `1.2.3` | `MIT OR Apache-2.0` | <https://github.com/servo/rust-url> |
| `futures-channel` | `0.3.34` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/futures-rs> |
| `futures-core` | `0.3.34` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/futures-rs> |
| `futures-executor` | `0.3.34` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/futures-rs> |
| `futures-io` | `0.3.34` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/futures-rs> |
| `futures-lite` | `2.7.0` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/futures-lite> |
| `futures-macro` | `0.3.34` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/futures-rs> |
| `futures-sink` | `0.3.34` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/futures-rs> |
| `futures-task` | `0.3.34` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/futures-rs> |
| `futures-util` | `0.3.34` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/futures-rs> |
| `gdk` | `0.18.2` | `MIT` | <https://github.com/gtk-rs/gtk3-rs> |
| `gdk-pixbuf` | `0.18.5` | `MIT` | <https://github.com/gtk-rs/gtk-rs-core> |
| `gdk-pixbuf-sys` | `0.18.0` | `MIT` | <https://github.com/gtk-rs/gtk-rs-core> |
| `gdk-sys` | `0.18.2` | `MIT` | <https://github.com/gtk-rs/gtk3-rs> |
| `gdkx11` | `0.18.2` | `MIT` | <https://github.com/gtk-rs/gtk3-rs> |
| `gdkx11-sys` | `0.18.2` | `MIT` | <https://github.com/gtk-rs/gtk3-rs> |
| `generic-array` | `0.14.7` | `MIT` | <https://github.com/fizyk20/generic-array.git> |
| `gethostname` | `1.1.0` | `Apache-2.0` | <https://codeberg.org/swsnr/gethostname.rs.git> |
| `getrandom` | `0.2.17` | `MIT OR Apache-2.0` | <https://github.com/rust-random/getrandom> |
| `getrandom` | `0.3.4` | `MIT OR Apache-2.0` | <https://github.com/rust-random/getrandom> |
| `getrandom` | `0.4.4` | `MIT OR Apache-2.0` | <https://github.com/rust-random/getrandom> |
| `gif` | `0.14.2` | `MIT OR Apache-2.0` | <https://github.com/image-rs/image-gif> |
| `gio` | `0.18.4` | `MIT` | <https://github.com/gtk-rs/gtk-rs-core> |
| `gio-sys` | `0.18.1` | `MIT` | <https://github.com/gtk-rs/gtk-rs-core> |
| `gl_generator` | `0.14.0` | `Apache-2.0` | <https://github.com/brendanzab/gl-rs/> |
| `glib` | `0.18.5` | `MIT` | <https://github.com/gtk-rs/gtk-rs-core> |
| `glib-macros` | `0.18.5` | `MIT` | <https://github.com/gtk-rs/gtk-rs-core> |
| `glib-sys` | `0.18.1` | `MIT` | <https://github.com/gtk-rs/gtk-rs-core> |
| `glifo` | `0.5.0` | `Apache-2.0 OR MIT` | <https://github.com/linebender/vello> |
| `globset` | `0.4.19` | `Unlicense OR MIT` | <https://github.com/BurntSushi/ripgrep/tree/master/crates/globset> |
| `glow` | `0.16.0` | `MIT OR Apache-2.0 OR Zlib` | <https://github.com/grovesNL/glow> |
| `glutin_wgl_sys` | `0.6.1` | `Apache-2.0` | <https://github.com/rust-windowing/glutin> |
| `gobject-sys` | `0.18.0` | `MIT` | <https://github.com/gtk-rs/gtk-rs-core> |
| `gpu-alloc` | `0.6.2` | `MIT OR Apache-2.0` | <https://github.com/zakarumych/gpu-alloc> |
| `gpu-alloc-types` | `0.3.1` | `MIT OR Apache-2.0` | <https://github.com/zakarumych/gpu-alloc> |
| `gpu-allocator` | `0.27.0` | `MIT OR Apache-2.0` | <https://github.com/Traverse-Research/gpu-allocator> |
| `gpu-descriptor` | `0.3.2` | `MIT OR Apache-2.0` | <https://github.com/zakarumych/gpu-descriptor> |
| `gpu-descriptor-types` | `0.2.0` | `MIT OR Apache-2.0` | <https://github.com/zakarumych/gpu-descriptor> |
| `gtk` | `0.18.2` | `MIT` | <https://github.com/gtk-rs/gtk3-rs> |
| `gtk-sys` | `0.18.2` | `MIT` | <https://github.com/gtk-rs/gtk3-rs> |
| `gtk3-macros` | `0.18.2` | `MIT` | <https://github.com/gtk-rs/gtk3-rs> |
| `guillotiere` | `0.7.0` | `MIT/Apache-2.0` | <https://github.com/nical/guillotiere> |
| `half` | `2.7.1` | `MIT OR Apache-2.0` | <https://github.com/VoidStarKat/half-rs> |
| `harfrust` | `0.15.0` | `MIT` | <https://github.com/harfbuzz/harfrust> |
| `hashbrown` | `0.13.2` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/hashbrown> |
| `hashbrown` | `0.15.5` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/hashbrown> |
| `hashbrown` | `0.17.2` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/hashbrown> |
| `hashlink` | `0.10.0` | `MIT OR Apache-2.0` | <https://github.com/kyren/hashlink> |
| `hayro` | `0.10.0` | `Apache-2.0 OR MIT` | <https://github.com/LaurenzV/hayro> |
| `hayro-ccitt` | `0.6.0` | `Apache-2.0 OR MIT` | <https://github.com/LaurenzV/hayro> |
| `hayro-cmap` | `0.1.2` | `Apache-2.0 OR MIT` | <https://github.com/LaurenzV/hayro> |
| `hayro-font` | `0.6.0` | `Apache-2.0 OR MIT` | <https://github.com/LaurenzV/hayro> |
| `hayro-interpret` | `0.10.0` | `Apache-2.0 OR MIT` | <https://github.com/LaurenzV/hayro> |
| `hayro-jbig2` | `0.5.0` | `Apache-2.0 OR MIT` | <https://github.com/LaurenzV/hayro> |
| `hayro-jpeg2000` | `0.6.0` | `Apache-2.0 OR MIT` | <https://github.com/LaurenzV/hayro> |
| `hayro-postscript` | `0.2.0` | `Apache-2.0 OR MIT` | <https://github.com/LaurenzV/hayro> |
| `hayro-syntax` | `0.10.0` | `Apache-2.0 OR MIT` | <https://github.com/LaurenzV/hayro> |
| `heck` | `0.4.1` | `MIT OR Apache-2.0` | <https://github.com/withoutboats/heck> |
| `heck` | `0.5.0` | `MIT OR Apache-2.0` | <https://github.com/withoutboats/heck> |
| `hermit-abi` | `0.5.3` | `MIT OR Apache-2.0` | <https://github.com/hermit-os/hermit-rs> |
| `hex` | `0.4.3` | `MIT OR Apache-2.0` | <https://github.com/KokaKiwi/rust-hex> |
| `hexf-parse` | `0.2.1` | `CC0-1.0` | <https://github.com/lifthrasiir/hexf> |
| `hkdf` | `0.12.4` | `MIT OR Apache-2.0` | <https://github.com/RustCrypto/KDFs/> |
| `hmac` | `0.12.1` | `MIT OR Apache-2.0` | <https://github.com/RustCrypto/MACs> |
| `home` | `0.5.11` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/cargo> |
| `html5ever` | `0.40.1` | `MIT OR Apache-2.0` | <https://github.com/servo/html5ever> |
| `http` | `1.6.0` | `MIT OR Apache-2.0` | <https://github.com/hyperium/http> |
| `iana-time-zone` | `0.1.65` | `MIT OR Apache-2.0` | <https://github.com/strawlab/iana-time-zone> |
| `iana-time-zone-haiku` | `0.1.2` | `MIT OR Apache-2.0` | <https://github.com/strawlab/iana-time-zone> |
| `icu_collections` | `2.1.1` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `icu_locale_core` | `2.1.1` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `icu_normalizer` | `2.1.1` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `icu_normalizer_data` | `2.1.1` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `icu_properties` | `2.1.2` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `icu_properties_data` | `2.1.2` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `icu_provider` | `2.1.1` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `idna` | `1.1.0` | `MIT OR Apache-2.0` | <https://github.com/servo/rust-url/> |
| `idna_adapter` | `1.2.1` | `Apache-2.0 OR MIT` | <https://github.com/hsivonen/idna_adapter> |
| `ignore` | `0.4.30` | `Unlicense OR MIT` | <https://github.com/BurntSushi/ripgrep/tree/master/crates/ignore> |
| `image` | `0.25.10` | `MIT OR Apache-2.0` | <https://github.com/image-rs/image> |
| `image-webp` | `0.2.5` | `MIT OR Apache-2.0` | <https://github.com/image-rs/image-webp> |
| `imagesize` | `0.15.0` | `MIT` | <https://github.com/Roughsketch/imagesize> |
| `indexmap` | `2.14.2` | `Apache-2.0 OR MIT` | <https://github.com/indexmap-rs/indexmap> |
| `inotify` | `0.11.5` | `ISC` | <https://github.com/hannobraun/inotify-rs> |
| `inotify-sys` | `0.1.8` | `ISC` | <https://github.com/hannobraun/inotify-sys> |
| `inout` | `0.1.4` | `MIT OR Apache-2.0` | <https://github.com/RustCrypto/utils> |
| `is-docker` | `0.2.0` | `MIT` | <https://github.com/TheLarkInn/is-docker> |
| `is-wsl` | `0.4.0` | `MIT` | <https://github.com/TheLarkInn/is-wsl> |
| `is_terminal_polyfill` | `1.70.2` | `MIT OR Apache-2.0` | <https://github.com/polyfill-rs/is_terminal_polyfill> |
| `itoa` | `1.0.19` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/itoa> |
| `javascriptcore-rs` | `1.1.2` | `MIT` | <https://github.com/tauri-apps/javascriptcore-rs> |
| `javascriptcore-rs-sys` | `1.1.1` | `MIT` | <https://github.com/tauri-apps/javascriptcore-rs> |
| `jiff` | `1.1.1` | `Unlicense OR MIT` | <https://github.com/BurntSushi/jiff> |
| `jiff-core` | `1.1.1` | `Unlicense OR MIT` | <https://github.com/BurntSushi/jiff> |
| `jiff-static` | `1.1.1` | `Unlicense OR MIT` | <https://github.com/BurntSushi/jiff> |
| `jni` | `0.21.1` | `MIT/Apache-2.0` | <https://github.com/jni-rs/jni-rs> |
| `jni` | `0.22.4` | `MIT OR Apache-2.0` | <https://github.com/jni-rs/jni-rs> |
| `jni-macros` | `0.22.4` | `MIT OR Apache-2.0` | <https://github.com/jni-rs/jni-rs> |
| `jni-sys` | `0.3.1` | `MIT OR Apache-2.0` | <https://github.com/jni-rs/jni-sys> |
| `jni-sys` | `0.4.1` | `MIT OR Apache-2.0` | <https://github.com/jni-rs/jni-sys> |
| `jni-sys-macros` | `0.4.1` | `MIT OR Apache-2.0` | <https://github.com/jni-rs/jni-sys> |
| `jobserver` | `0.1.35` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/jobserver-rs> |
| `js-sys` | `0.3.107` | `MIT OR Apache-2.0` | <https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/js-sys> |
| `kamadak-exif` | `0.6.2` | `BSD-2-Clause` | <https://github.com/kamadak/exif-rs> |
| `keyring` | `3.6.3` | `MIT OR Apache-2.0` | <https://github.com/hwchen/keyring-rs.git> |
| `khronos-egl` | `6.0.0` | `MIT/Apache-2.0` | <https://github.com/timothee-haudebourg/khronos-egl> |
| `khronos_api` | `3.1.0` | `Apache-2.0` | <https://github.com/brendanzab/gl-rs/> |
| `kqueue` | `1.2.1` | `MIT` | <https://gitlab.com/rust-kqueue/rust-kqueue> |
| `kqueue-sys` | `1.1.2` | `MIT` | <https://gitlab.com/rust-kqueue/rust-kqueue-sys> |
| `kurbo` | `0.13.1` | `Apache-2.0 OR MIT` | <https://github.com/linebender/kurbo> |
| `lazy_static` | `1.5.1` | `MIT OR Apache-2.0` | <https://github.com/rust-lang-nursery/lazy-static.rs> |
| `libc` | `0.2.191` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/libc> |
| `libdbus-sys` | `0.2.7` | `Apache-2.0/MIT` | <https://github.com/diwic/dbus-rs> |
| `libloading` | `0.8.9` | `ISC` | <https://github.com/nagisa/rust_libloading/> |
| `libm` | `0.2.16` | `MIT` | <https://github.com/rust-lang/compiler-builtins> |
| `libredox` | `0.1.25` | `MIT` | <https://gitlab.redox-os.org/redox-os/libredox.git> |
| `linebender_resource_handle` | `0.1.1` | `Apache-2.0 OR MIT` | <https://github.com/linebender/raw_resource_handle> |
| `linked-hash-map` | `0.5.6` | `MIT/Apache-2.0` | <https://github.com/contain-rs/linked-hash-map> |
| `linux-raw-sys` | `0.12.1` | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | <https://github.com/sunfishcode/linux-raw-sys> |
| `linux-raw-sys` | `0.4.15` | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | <https://github.com/sunfishcode/linux-raw-sys> |
| `litemap` | `0.8.3` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `litrs` | `1.1.0` | `MIT OR Apache-2.0` | <https://github.com/LukasKalbertodt/litrs> |
| `lock_api` | `0.4.14` | `MIT OR Apache-2.0` | <https://github.com/Amanieu/parking_lot> |
| `log` | `0.4.35` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/log> |
| `mac-notification-sys` | `0.6.16` | `MIT/Apache-2.0` | <https://github.com/h4llow3En/mac-notification-sys> |
| `malloc_buf` | `0.0.6` | `MIT` | <https://github.com/SSheldon/malloc_buf> |
| `markup5ever` | `0.40.0` | `MIT OR Apache-2.0` | <https://github.com/servo/html5ever> |
| `memchr` | `2.8.4` | `Unlicense OR MIT` | <https://github.com/BurntSushi/memchr> |
| `memmap2` | `0.9.12` | `MIT OR Apache-2.0` | <https://github.com/RazrFalcon/memmap2-rs> |
| `memoffset` | `0.9.1` | `MIT` | <https://github.com/Gilnaa/memoffset> |
| `mermaid-svg` | `0.8.0` | `MIT` | <https://github.com/xmiksay/mermaid> |
| `metal` | `0.31.0` | `MIT OR Apache-2.0` | <https://github.com/gfx-rs/metal-rs> |
| `miniz_oxide` | `0.8.9` | `MIT OR Zlib OR Apache-2.0` | <https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide> |
| `miniz_oxide` | `0.9.1` | `MIT OR Zlib OR Apache-2.0` | <https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide> |
| `mio` | `1.2.5` | `MIT` | <https://github.com/tokio-rs/mio> |
| `miow` | `0.6.1` | `MIT OR Apache-2.0` | <https://github.com/yoshuawuyts/miow> |
| `moxcms` | `0.8.2` | `BSD-3-Clause OR Apache-2.0` | <https://github.com/awxkee/moxcms.git> |
| `mp4parse` | `0.17.0` | `MPL-2.0` | <https://github.com/mozilla/mp4parse-rust> |
| `mutate_once` | `0.1.2` | `BSD-2-Clause` | <https://github.com/kamadak/mutate_once-rs> |
| `naga` | `25.0.1` | `MIT OR Apache-2.0` | <https://github.com/gfx-rs/wgpu/tree/trunk/naga> |
| `ndk` | `0.9.0` | `MIT OR Apache-2.0` | <https://github.com/rust-mobile/ndk> |
| `ndk-context` | `0.1.1` | `MIT OR Apache-2.0` | <https://github.com/rust-windowing/android-ndk-rs> |
| `ndk-sys` | `0.5.0+25.2.9519653` | `MIT OR Apache-2.0` | <https://github.com/rust-mobile/ndk> |
| `ndk-sys` | `0.6.0+11769913` | `MIT OR Apache-2.0` | <https://github.com/rust-mobile/ndk> |
| `new_debug_unreachable` | `1.0.6` | `MIT` | <https://github.com/mbrubeck/rust-debug-unreachable> |
| `nix` | `0.28.0` | `MIT` | <https://github.com/nix-rust/nix> |
| `nix` | `0.29.0` | `MIT` | <https://github.com/nix-rust/nix> |
| `nom` | `8.0.0` | `MIT` | <https://github.com/rust-bakery/nom> |
| `notify` | `8.2.1` | `CC0-1.0` | <https://github.com/notify-rs/notify.git> |
| `notify-rust` | `4.17.0` | `MIT/Apache-2.0` | <https://github.com/hoodie/notify-rust> |
| `notify-types` | `2.1.0` | `MIT OR Apache-2.0` | <https://github.com/notify-rs/notify.git> |
| `num` | `0.4.3` | `MIT OR Apache-2.0` | <https://github.com/rust-num/num> |
| `num-bigint` | `0.4.8` | `MIT OR Apache-2.0` | <https://github.com/rust-num/num-bigint> |
| `num-complex` | `0.4.6` | `MIT OR Apache-2.0` | <https://github.com/rust-num/num-complex> |
| `num-conv` | `0.1.0` | `MIT OR Apache-2.0` | <https://github.com/jhpratt/num-conv> |
| `num-derive` | `0.4.2` | `MIT OR Apache-2.0` | <https://github.com/rust-num/num-derive> |
| `num-integer` | `0.1.47` | `MIT OR Apache-2.0` | <https://github.com/rust-num/num-integer> |
| `num-iter` | `0.1.46` | `MIT OR Apache-2.0` | <https://github.com/rust-num/num-iter> |
| `num-rational` | `0.4.2` | `MIT OR Apache-2.0` | <https://github.com/rust-num/num-rational> |
| `num-traits` | `0.2.19` | `MIT OR Apache-2.0` | <https://github.com/rust-num/num-traits> |
| `num_enum` | `0.7.6` | `BSD-3-Clause OR MIT OR Apache-2.0` | <https://github.com/illicitonion/num_enum> |
| `num_enum_derive` | `0.7.6` | `BSD-3-Clause OR MIT OR Apache-2.0` | <https://github.com/illicitonion/num_enum> |
| `objc` | `0.2.7` | `MIT` | <http://github.com/SSheldon/rust-objc> |
| `objc-sys` | `0.3.5` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2` | `0.5.3` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2` | `0.6.5` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-app-kit` | `0.2.2` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-app-kit` | `0.3.2` | `Zlib OR Apache-2.0 OR MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-cloud-kit` | `0.2.2` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-contacts` | `0.2.2` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-core-data` | `0.2.2` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-core-foundation` | `0.3.2` | `Zlib OR Apache-2.0 OR MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-core-graphics` | `0.3.2` | `Zlib OR Apache-2.0 OR MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-core-image` | `0.2.2` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-core-location` | `0.2.2` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-core-services` | `0.3.2` | `Zlib OR Apache-2.0 OR MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-encode` | `4.1.0` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-exception-helper` | `0.1.1` | `Zlib OR Apache-2.0 OR MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-foundation` | `0.2.2` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-foundation` | `0.3.2` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-io-surface` | `0.3.2` | `Zlib OR Apache-2.0 OR MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-link-presentation` | `0.2.2` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-metal` | `0.2.2` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-quartz-core` | `0.2.2` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-symbols` | `0.2.2` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-ui-kit` | `0.2.2` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-ui-kit` | `0.3.2` | `Zlib OR Apache-2.0 OR MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-uniform-type-identifiers` | `0.2.2` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-user-notifications` | `0.2.2` | `MIT` | <https://github.com/madsmtm/objc2> |
| `objc2-web-kit` | `0.3.2` | `Zlib OR Apache-2.0 OR MIT` | <https://github.com/madsmtm/objc2> |
| `once_cell` | `1.21.4` | `MIT OR Apache-2.0` | <https://github.com/matklad/once_cell> |
| `once_cell_polyfill` | `1.70.2` | `MIT OR Apache-2.0` | <https://github.com/polyfill-rs/once_cell_polyfill> |
| `open` | `5.4.5` | `MIT` | <https://github.com/Byron/open-rs> |
| `openssl-probe` | `0.2.2` | `MIT OR Apache-2.0` | <https://github.com/rustls/openssl-probe> |
| `option-ext` | `0.2.0` | `MPL-2.0` | <https://github.com/soc/option-ext.git> |
| `orbclient` | `0.3.55` | `MIT` | <https://gitlab.redox-os.org/redox-os/orbclient> |
| `ordered-float` | `4.6.0` | `MIT` | <https://github.com/reem/rust-ordered-float> |
| `ordered-stream` | `0.2.0` | `MIT OR Apache-2.0` | <https://github.com/danieldg/ordered-stream> |
| `os_pipe` | `1.2.4` | `MIT` | <https://github.com/oconnor663/os_pipe.rs> |
| `owned_ttf_parser` | `0.25.1` | `Apache-2.0` | <https://github.com/alexheretic/owned-ttf-parser> |
| `pango` | `0.18.3` | `MIT` | <https://github.com/gtk-rs/gtk-rs-core> |
| `pango-sys` | `0.18.0` | `MIT` | <https://github.com/gtk-rs/gtk-rs-core> |
| `parking` | `2.2.1` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/parking> |
| `parking_lot` | `0.12.5` | `MIT OR Apache-2.0` | <https://github.com/Amanieu/parking_lot> |
| `parking_lot_core` | `0.9.12` | `MIT OR Apache-2.0` | <https://github.com/Amanieu/parking_lot> |
| `paste` | `1.0.15` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/paste> |
| `peniko` | `0.6.1` | `Apache-2.0 OR MIT` | <https://github.com/linebender/peniko> |
| `percent-encoding` | `2.3.2` | `MIT OR Apache-2.0` | <https://github.com/servo/rust-url/> |
| `petgraph` | `0.8.3` | `MIT OR Apache-2.0` | <https://github.com/petgraph/petgraph> |
| `phf` | `0.13.1` | `MIT` | <https://github.com/rust-phf/rust-phf> |
| `phf` | `0.14.0` | `MIT` | <https://github.com/rust-phf/rust-phf> |
| `phf_codegen` | `0.14.0` | `MIT` | <https://github.com/rust-phf/rust-phf> |
| `phf_generator` | `0.13.1` | `MIT` | <https://github.com/rust-phf/rust-phf> |
| `phf_generator` | `0.14.0` | `MIT` | <https://github.com/rust-phf/rust-phf> |
| `phf_macros` | `0.13.1` | `MIT` | <https://github.com/rust-phf/rust-phf> |
| `phf_macros` | `0.14.0` | `MIT` | <https://github.com/rust-phf/rust-phf> |
| `phf_shared` | `0.13.1` | `MIT` | <https://github.com/rust-phf/rust-phf> |
| `phf_shared` | `0.14.0` | `MIT` | <https://github.com/rust-phf/rust-phf> |
| `pic-scale` | `0.7.16` | `BSD-3-Clause OR Apache-2.0` | <https://github.com/awxkee/pic-scale> |
| `pico-args` | `0.5.0` | `MIT` | <https://github.com/RazrFalcon/pico-args> |
| `pin-project` | `1.2.0` | `Apache-2.0 OR MIT` | <https://github.com/taiki-e/pin-project> |
| `pin-project-internal` | `1.2.0` | `Apache-2.0 OR MIT` | <https://github.com/taiki-e/pin-project> |
| `pin-project-lite` | `0.2.19` | `Apache-2.0 OR MIT` | <https://github.com/taiki-e/pin-project-lite> |
| `piper` | `0.2.5` | `MIT OR Apache-2.0` | <https://github.com/smol-rs/piper> |
| `pkg-config` | `0.3.34` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/pkg-config-rs> |
| `plain` | `0.2.3` | `MIT/Apache-2.0` | <https://github.com/randomites/plain> |
| `png` | `0.18.1` | `MIT OR Apache-2.0` | <https://github.com/image-rs/image-png> |
| `polling` | `3.12.0` | `Apache-2.0 OR MIT` | <https://github.com/smol-rs/polling> |
| `pollster` | `0.4.0` | `Apache-2.0/MIT` | <https://github.com/zesterer/pollster> |
| `pollster` | `1.0.3` | `MIT OR Apache-2.0` | <https://github.com/zesterer/pollster> |
| `polycool` | `0.4.0` | `MIT OR Apache-2.0` | <https://github.com/linebender/kurbo> |
| `portable-atomic` | `1.15.0` | `Apache-2.0 OR MIT` | <https://github.com/taiki-e/portable-atomic> |
| `portable-atomic-util` | `0.2.8` | `Apache-2.0 OR MIT` | <https://github.com/taiki-e/portable-atomic-util> |
| `portable-pty` | `0.9.0` | `MIT` | <https://github.com/wezterm/wezterm> |
| `potential_utf` | `0.1.6` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `powerfmt` | `0.2.1` | `MIT OR Apache-2.0` | <https://github.com/jhpratt/powerfmt> |
| `ppv-lite86` | `0.2.21` | `MIT OR Apache-2.0` | <https://github.com/cryptocorrosion/cryptocorrosion> |
| `precomputed-hash` | `0.1.1` | `MIT` | <https://github.com/emilio/precomputed-hash> |
| `presser` | `0.3.1` | `MIT OR Apache-2.0` | <https://github.com/EmbarkStudios/presser> |
| `proc-macro-crate` | `1.3.1` | `MIT OR Apache-2.0` | <https://github.com/bkchr/proc-macro-crate> |
| `proc-macro-crate` | `2.0.2` | `MIT OR Apache-2.0` | <https://github.com/bkchr/proc-macro-crate> |
| `proc-macro-crate` | `3.5.0` | `MIT OR Apache-2.0` | <https://github.com/bkchr/proc-macro-crate> |
| `proc-macro-error` | `1.0.4` | `MIT OR Apache-2.0` | <https://gitlab.com/CreepySkeleton/proc-macro-error> |
| `proc-macro-error-attr` | `1.0.4` | `MIT OR Apache-2.0` | <https://gitlab.com/CreepySkeleton/proc-macro-error> |
| `proc-macro2` | `1.0.107` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/proc-macro2> |
| `profiling` | `1.0.18` | `MIT OR Apache-2.0` | <https://github.com/aclysma/profiling> |
| `pulldown-cmark` | `0.13.6` | `MIT` | <https://github.com/raphlinus/pulldown-cmark> |
| `pxfm` | `0.2.1` | `BSD-3-Clause OR Apache-2.0` | <https://github.com/awxkee/pxfm> |
| `qrcodegen` | `1.8.0` | `MIT` | <https://github.com/nayuki/QR-Code-generator> |
| `quick-error` | `2.0.1` | `MIT/Apache-2.0` | <http://github.com/tailhook/quick-error> |
| `quick-xml` | `0.41.0` | `MIT` | <https://github.com/tafia/quick-xml> |
| `quote` | `1.0.47` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/quote> |
| `r-efi` | `5.3.0` | `MIT OR Apache-2.0 OR LGPL-2.1-or-later` | <https://github.com/r-efi/r-efi> |
| `r-efi` | `7.2.0` | `MIT OR Apache-2.0 OR LGPL-2.1-or-later` | <https://github.com/r-efi/r-efi> |
| `rand` | `0.8.8` | `MIT OR Apache-2.0` | <https://github.com/rust-random/rand> |
| `rand` | `0.9.5` | `MIT OR Apache-2.0` | <https://github.com/rust-random/rand> |
| `rand_chacha` | `0.3.1` | `MIT OR Apache-2.0` | <https://github.com/rust-random/rand> |
| `rand_chacha` | `0.9.0` | `MIT OR Apache-2.0` | <https://github.com/rust-random/rand> |
| `rand_core` | `0.6.4` | `MIT OR Apache-2.0` | <https://github.com/rust-random/rand> |
| `rand_core` | `0.9.5` | `MIT OR Apache-2.0` | <https://github.com/rust-random/rand> |
| `range-alloc` | `0.1.5` | `MIT OR Apache-2.0` | <https://github.com/gfx-rs/range-alloc> |
| `rangemap` | `1.9.0` | `MIT/Apache-2.0` | <https://github.com/jeffparsons/rangemap> |
| `raw-window-handle` | `0.6.2` | `MIT OR Apache-2.0 OR Zlib` | <https://github.com/rust-windowing/raw-window-handle> |
| `read-fonts` | `0.41.0` | `MIT OR Apache-2.0` | <https://github.com/googlefonts/fontations> |
| `read-fonts` | `0.46.0` | `MIT OR Apache-2.0` | <https://github.com/googlefonts/fontations> |
| `read-fonts` | `0.47.0` | `MIT OR Apache-2.0` | <https://github.com/googlefonts/fontations> |
| `redox_syscall` | `0.4.1` | `MIT` | <https://gitlab.redox-os.org/redox-os/syscall> |
| `redox_syscall` | `0.5.18` | `MIT` | <https://gitlab.redox-os.org/redox-os/syscall> |
| `redox_syscall` | `0.9.5` | `MIT` | <https://gitlab.redox-os.org/redox-os/kernel> |
| `redox_users` | `0.5.3` | `MIT` | <https://gitlab.redox-os.org/redox-os/users> |
| `ref-cast` | `1.0.27` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/ref-cast> |
| `ref-cast-impl` | `1.0.27` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/ref-cast> |
| `regex` | `1.13.2` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/regex> |
| `regex-automata` | `0.4.19` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/regex> |
| `regex-syntax` | `0.8.12` | `MIT OR Apache-2.0` | <https://github.com/rust-lang/regex> |
| `renderdoc-sys` | `1.1.0` | `MIT OR Apache-2.0` | <https://github.com/ebkalderon/renderdoc-rs> |
| `resvg` | `0.50.0` | `Apache-2.0 OR MIT` | <https://github.com/linebender/resvg> |
| `rfd` | `0.16.1` | `MIT` | <https://github.com/PolyMeilex/rfd> |
| `rgb` | `0.8.53` | `MIT` | <https://github.com/kornelski/rust-rgb> |
| `ring` | `0.17.14` | `Apache-2.0 AND ISC` | <https://github.com/briansmith/ring> |
| `roxmltree` | `0.21.2` | `MIT OR Apache-2.0` | <https://github.com/RazrFalcon/roxmltree> |
| `rustc-hash` | `1.1.0` | `Apache-2.0/MIT` | <https://github.com/rust-lang-nursery/rustc-hash> |
| `rustc-hash` | `2.1.4` | `Apache-2.0 OR MIT` | <https://github.com/rust-lang/rustc-hash> |
| `rustc_version` | `0.4.1` | `MIT OR Apache-2.0` | <https://github.com/djc/rustc-version-rs> |
| `rustix` | `0.38.44` | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | <https://github.com/bytecodealliance/rustix> |
| `rustix` | `1.1.6` | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | <https://github.com/bytecodealliance/rustix> |
| `rustix-openpty` | `0.2.0` | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | <https://github.com/sunfishcode/rustix-openpty> |
| `rustls` | `0.23.48` | `Apache-2.0 OR ISC OR MIT` | <https://github.com/rustls/rustls> |
| `rustls-native-certs` | `0.8.5` | `Apache-2.0 OR ISC OR MIT` | <https://github.com/rustls/rustls-native-certs> |
| `rustls-pki-types` | `1.16.0` | `MIT OR Apache-2.0` | <https://github.com/rustls/pki-types> |
| `rustls-webpki` | `0.103.17` | `ISC` | <https://github.com/rustls/webpki> |
| `rustversion` | `1.0.23` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/rustversion> |
| `rustybuzz` | `0.14.1` | `MIT` | <https://github.com/RazrFalcon/rustybuzz> |
| `same-file` | `1.0.6` | `Unlicense/MIT` | <https://github.com/BurntSushi/same-file> |
| `schannel` | `0.1.31` | `MIT` | <https://github.com/steffengy/schannel-rs> |
| `schemars` | `1.2.3` | `MIT` | <https://github.com/GREsau/schemars> |
| `schemars_derive` | `1.2.3` | `MIT` | <https://github.com/GREsau/schemars> |
| `scoped-tls` | `1.0.1` | `MIT/Apache-2.0` | <https://github.com/alexcrichton/scoped-tls> |
| `scopeguard` | `1.2.0` | `MIT OR Apache-2.0` | <https://github.com/bluss/scopeguard> |
| `sctk-adwaita` | `0.10.1` | `MIT` | <https://github.com/PolyMeilex/sctk-adwaita> |
| `secret-service` | `4.0.0` | `MIT OR Apache-2.0` | <https://github.com/hwchen/secret-service-rs.git> |
| `security-framework` | `2.11.1` | `MIT OR Apache-2.0` | <https://github.com/kornelski/rust-security-framework> |
| `security-framework` | `3.7.0` | `MIT OR Apache-2.0` | <https://github.com/kornelski/rust-security-framework> |
| `security-framework-sys` | `2.17.0` | `MIT OR Apache-2.0` | <https://github.com/kornelski/rust-security-framework> |
| `selectors` | `0.41.0` | `MPL-2.0` | <https://github.com/servo/stylo> |
| `self_cell` | `1.3.0` | `Apache-2.0 OR GPL-2.0-only` | <https://github.com/Voultapher/self_cell> |
| `semver` | `1.0.28` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/semver> |
| `serde` | `1.0.230` | `MIT OR Apache-2.0` | <https://github.com/serde-rs/serde> |
| `serde_core` | `1.0.230` | `MIT OR Apache-2.0` | <https://github.com/serde-rs/serde> |
| `serde_derive` | `1.0.230` | `MIT OR Apache-2.0` | <https://github.com/serde-rs/serde> |
| `serde_derive_internals` | `0.30.0` | `MIT OR Apache-2.0` | <https://github.com/serde-rs/serde> |
| `serde_json` | `1.0.157` | `MIT OR Apache-2.0` | <https://github.com/serde-rs/json> |
| `serde_repr` | `0.1.21` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/serde-repr> |
| `serde_spanned` | `0.6.9` | `MIT OR Apache-2.0` | <https://github.com/toml-rs/toml> |
| `serde_spanned` | `1.1.3` | `MIT OR Apache-2.0` | <https://github.com/toml-rs/toml> |
| `serial2` | `0.2.39` | `BSD-2-Clause OR Apache-2.0` | <https://github.com/de-vri-es/serial2-rs> |
| `servo_arc` | `0.5.0` | `MIT OR Apache-2.0` | <https://github.com/servo/stylo> |
| `sha1` | `0.10.7` | `MIT OR Apache-2.0` | <https://github.com/RustCrypto/hashes> |
| `sha2` | `0.10.9` | `MIT OR Apache-2.0` | <https://github.com/RustCrypto/hashes> |
| `shared_library` | `0.1.9` | `Apache-2.0/MIT` | <https://github.com/tomaka/shared_library/> |
| `shell-words` | `1.1.1` | `MIT/Apache-2.0` | <https://github.com/tmiasko/shell-words> |
| `shlex` | `2.0.1` | `MIT OR Apache-2.0` | <https://github.com/comex/rust-shlex> |
| `signal-hook` | `0.4.6` | `MIT OR Apache-2.0` | <https://github.com/vorner/signal-hook> |
| `signal-hook-registry` | `1.4.9` | `MIT OR Apache-2.0` | <https://github.com/vorner/signal-hook> |
| `simd-adler32` | `0.3.10` | `MIT` | <https://github.com/mcountryman/simd-adler32> |
| `simd_cesu8` | `1.2.1` | `Apache-2.0 OR MIT` | <https://github.com/seancroach/simd_cesu8> |
| `simdutf8` | `0.1.5` | `MIT OR Apache-2.0` | <https://github.com/rusticstuff/simdutf8> |
| `similar` | `3.2.1` | `Apache-2.0` | <https://github.com/mitsuhiko/similar> |
| `simplecss` | `0.2.2` | `Apache-2.0 OR MIT` | <https://github.com/linebender/simplecss> |
| `siphasher` | `1.0.4` | `MIT OR Apache-2.0` | <https://github.com/jedisct1/rust-siphash> |
| `skrifa` | `0.44.0` | `MIT OR Apache-2.0` | <https://github.com/googlefonts/fontations> |
| `skrifa` | `0.49.0` | `MIT OR Apache-2.0` | <https://github.com/googlefonts/fontations> |
| `skrifa` | `0.50.0` | `MIT OR Apache-2.0` | <https://github.com/googlefonts/fontations> |
| `slab` | `0.4.12` | `MIT` | <https://github.com/tokio-rs/slab> |
| `slotmap` | `1.1.1` | `Zlib` | <https://github.com/orlp/slotmap> |
| `smallvec` | `1.16.6` | `MIT OR Apache-2.0` | <https://github.com/smallvec/smallvec> |
| `smithay-client-toolkit` | `0.19.2` | `MIT` | <https://github.com/smithay/client-toolkit> |
| `smol_str` | `0.2.2` | `MIT OR Apache-2.0` | <https://github.com/rust-analyzer/smol_str> |
| `soup3` | `0.5.0` | `MIT` | <https://gitlab.gnome.org/World/Rust/soup3-rs> |
| `soup3-sys` | `0.5.0` | `MIT` | <https://gitlab.gnome.org/World/Rust/soup3-rs> |
| `spirv` | `0.3.0+sdk-1.3.268.0` | `Apache-2.0` | <https://github.com/gfx-rs/rspirv> |
| `stable_deref_trait` | `1.2.1` | `MIT OR Apache-2.0` | <https://github.com/storyyeller/stable_deref_trait> |
| `static_assertions` | `1.1.0` | `MIT OR Apache-2.0` | <https://github.com/nvzqz/static-assertions-rs> |
| `strict-num` | `0.1.1` | `MIT` | <https://github.com/RazrFalcon/strict-num> |
| `string_cache` | `0.11.0` | `MIT OR Apache-2.0` | <https://github.com/servo/string-cache> |
| `string_cache_codegen` | `0.11.2` | `MIT OR Apache-2.0` | <https://github.com/servo/string-cache> |
| `strum` | `0.26.3` | `MIT` | <https://github.com/Peternator7/strum> |
| `strum_macros` | `0.26.4` | `MIT` | <https://github.com/Peternator7/strum> |
| `subtle` | `2.6.1` | `BSD-3-Clause` | <https://github.com/dalek-cryptography/subtle> |
| `svg_fmt` | `0.4.5` | `MIT/Apache-2.0` | <https://github.com/nical/rust_debug> |
| `svgtypes` | `0.16.2` | `Apache-2.0 OR MIT` | <https://github.com/linebender/svgtypes> |
| `swash` | `0.2.10` | `Apache-2.0 OR MIT` | <https://github.com/dfrg/swash> |
| `syn` | `1.0.109` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/syn> |
| `syn` | `2.0.119` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/syn> |
| `syn` | `3.0.10` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/syn> |
| `synstructure` | `0.14.0` | `MIT` | <https://github.com/mystor/synstructure> |
| `syntect` | `5.3.0` | `MIT` | <https://github.com/trishume/syntect> |
| `sys-locale` | `0.3.2` | `MIT OR Apache-2.0` | <https://github.com/1Password/sys-locale> |
| `system-deps` | `6.2.2` | `MIT OR Apache-2.0` | <https://github.com/gdesmott/system-deps> |
| `system-deps` | `7.0.8` | `MIT OR Apache-2.0` | <https://github.com/gdesmott/system-deps> |
| `tao-macros` | `0.1.4` | `MIT OR Apache-2.0` | <https://github.com/tauri-apps/tao> |
| `target-lexicon` | `0.12.16` | `Apache-2.0 WITH LLVM-exception` | <https://github.com/bytecodealliance/target-lexicon> |
| `target-lexicon` | `0.13.5` | `Apache-2.0 WITH LLVM-exception` | <https://github.com/bytecodealliance/target-lexicon> |
| `tauri-winrt-notification` | `0.7.3` | `MIT OR Apache-2.0` | <https://github.com/tauri-apps/winrt-notification> |
| `tempfile` | `3.27.0` | `MIT OR Apache-2.0` | <https://github.com/Stebalien/tempfile> |
| `tendril` | `0.5.1` | `MIT OR Apache-2.0` | <https://github.com/servo/html5ever> |
| `termcolor` | `1.4.1` | `Unlicense OR MIT` | <https://github.com/BurntSushi/termcolor> |
| `thiserror` | `1.0.69` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/thiserror> |
| `thiserror` | `2.0.21` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/thiserror> |
| `thiserror-impl` | `1.0.69` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/thiserror> |
| `thiserror-impl` | `2.0.21` | `MIT OR Apache-2.0` | <https://github.com/dtolnay/thiserror> |
| `tiff` | `0.11.3` | `MIT` | <https://github.com/image-rs/image-tiff> |
| `time` | `0.3.45` | `MIT OR Apache-2.0` | <https://github.com/time-rs/time> |
| `time-core` | `0.1.7` | `MIT OR Apache-2.0` | <https://github.com/time-rs/time> |
| `time-macros` | `0.2.25` | `MIT OR Apache-2.0` | <https://github.com/time-rs/time> |
| `tiny-skia` | `0.11.4` | `BSD-3-Clause` | <https://github.com/RazrFalcon/tiny-skia> |
| `tiny-skia` | `0.12.0` | `BSD-3-Clause` | <https://github.com/linebender/tiny-skia> |
| `tiny-skia-path` | `0.11.4` | `BSD-3-Clause` | <https://github.com/RazrFalcon/tiny-skia/tree/master/path> |
| `tiny-skia-path` | `0.12.0` | `BSD-3-Clause` | <https://github.com/linebender/tiny-skia/tree/master/path> |
| `tinystr` | `0.8.5` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `tinyvec` | `1.13.3` | `Zlib OR Apache-2.0 OR MIT` | <https://github.com/Lokathor/tinyvec> |
| `tokio` | `1.54.1` | `MIT` | <https://github.com/tokio-rs/tokio> |
| `toml` | `0.8.2` | `MIT OR Apache-2.0` | <https://github.com/toml-rs/toml> |
| `toml` | `1.2.3+spec-1.1.0` | `MIT OR Apache-2.0` | <https://github.com/toml-rs/toml> |
| `toml_datetime` | `0.6.3` | `MIT OR Apache-2.0` | <https://github.com/toml-rs/toml> |
| `toml_datetime` | `1.1.3+spec-1.1.0` | `MIT OR Apache-2.0` | <https://github.com/toml-rs/toml> |
| `toml_edit` | `0.19.15` | `MIT OR Apache-2.0` | <https://github.com/toml-rs/toml> |
| `toml_edit` | `0.20.2` | `MIT OR Apache-2.0` | <https://github.com/toml-rs/toml> |
| `toml_edit` | `0.25.21+spec-1.1.0` | `MIT OR Apache-2.0` | <https://github.com/toml-rs/toml> |
| `toml_parser` | `1.1.7+spec-1.1.0` | `MIT OR Apache-2.0` | <https://github.com/toml-rs/toml> |
| `toml_writer` | `1.2.0+spec-1.1.0` | `MIT OR Apache-2.0` | <https://github.com/toml-rs/toml> |
| `tracing` | `0.1.44` | `MIT` | <https://github.com/tokio-rs/tracing> |
| `tracing-attributes` | `0.1.31` | `MIT` | <https://github.com/tokio-rs/tracing> |
| `tracing-core` | `0.1.36` | `MIT` | <https://github.com/tokio-rs/tracing> |
| `trash` | `5.2.9` | `MIT` | <https://github.com/ArturKovacs/trash> |
| `tree_magic_mini` | `3.2.2` | `MIT` | <https://github.com/mbrubeck/tree_magic/> |
| `ttf-parser` | `0.20.0` | `MIT OR Apache-2.0` | <https://github.com/RazrFalcon/ttf-parser> |
| `ttf-parser` | `0.21.1` | `MIT OR Apache-2.0` | <https://github.com/RazrFalcon/ttf-parser> |
| `ttf-parser` | `0.25.1` | `MIT OR Apache-2.0` | <https://github.com/harfbuzz/ttf-parser> |
| `two-face` | `0.5.3+bat-0.27.0` | `MIT OR Apache-2.0` | <https://codeberg.org/CosmicHarper/two-face> |
| `typenum` | `1.20.1` | `MIT OR Apache-2.0` | <https://github.com/paholg/typenum> |
| `uds_windows` | `1.2.1` | `MIT` | <https://github.com/haraldh/rust_uds_windows> |
| `unicase` | `2.10.0` | `MIT OR Apache-2.0` | <https://github.com/seanmonstar/unicase> |
| `unicode-bidi` | `0.3.18` | `MIT OR Apache-2.0` | <https://github.com/servo/unicode-bidi> |
| `unicode-bidi-mirroring` | `0.2.0` | `MIT/Apache-2.0` | <https://github.com/RazrFalcon/unicode-bidi-mirroring> |
| `unicode-ccc` | `0.2.0` | `MIT/Apache-2.0` | <https://github.com/RazrFalcon/unicode-ccc> |
| `unicode-ident` | `1.0.27` | `(MIT OR Apache-2.0) AND Unicode-3.0` | <https://github.com/dtolnay/unicode-ident> |
| `unicode-linebreak` | `0.1.5` | `Apache-2.0` | <https://github.com/axelf4/unicode-linebreak> |
| `unicode-properties` | `0.1.5` | `(MIT OR Apache-2.0) AND Unicode-3.0` | <https://github.com/unicode-rs/unicode-properties> |
| `unicode-script` | `0.5.9` | `MIT OR Apache-2.0` | <https://github.com/unicode-rs/unicode-script> |
| `unicode-segmentation` | `1.14.0` | `MIT OR Apache-2.0` | <https://github.com/unicode-rs/unicode-segmentation> |
| `unicode-vo` | `0.1.0` | `MIT/Apache-2.0` | <https://github.com/RazrFalcon/unicode-vo> |
| `unicode-width` | `0.2.3` | `MIT OR Apache-2.0` | <https://github.com/unicode-rs/unicode-width> |
| `untrusted` | `0.9.0` | `ISC` | <https://github.com/briansmith/untrusted> |
| `ureq` | `2.12.1` | `MIT OR Apache-2.0` | <https://github.com/algesten/ureq> |
| `url` | `2.5.9` | `MIT OR Apache-2.0` | <https://github.com/servo/rust-url> |
| `urlencoding` | `2.1.3` | `MIT` | <https://github.com/kornelski/rust_urlencoding> |
| `usvg` | `0.50.0` | `Apache-2.0 OR MIT` | <https://github.com/linebender/resvg> |
| `utf8_iter` | `1.1.0` | `Apache-2.0 OR MIT` | <https://github.com/hsivonen/utf8_iter> |
| `utf8parse` | `0.2.2` | `Apache-2.0 OR MIT` | <https://github.com/alacritty/vte> |
| `utf_types` | `1.0.0` | `Apache-2.0 OR MIT` | <https://github.com/hsivonen/utf_types> |
| `uuid` | `1.26.1` | `Apache-2.0 OR MIT` | <https://github.com/uuid-rs/uuid> |
| `vello_common` | `0.4.0` | `Apache-2.0 OR MIT` | <https://github.com/linebender/vello> |
| `vello_cpu` | `0.4.0` | `Apache-2.0 OR MIT` | <https://github.com/linebender/vello> |
| `version-compare` | `0.2.1` | `MIT` | <https://gitlab.com/timvisee/version-compare> |
| `version_check` | `0.9.5` | `MIT/Apache-2.0` | <https://github.com/SergioBenitez/version_check> |
| `vte` | `0.15.0` | `Apache-2.0 OR MIT` | <https://github.com/alacritty/vte> |
| `walkdir` | `2.5.1` | `Unlicense/MIT` | <https://github.com/BurntSushi/walkdir> |
| `wasi` | `0.11.1+wasi-snapshot-preview1` | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | <https://github.com/bytecodealliance/wasi> |
| `wasip2` | `1.0.1+wasi-0.2.4` | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | <https://github.com/bytecodealliance/wasi-rs> |
| `wasm-bindgen` | `0.2.130` | `MIT OR Apache-2.0` | <https://github.com/wasm-bindgen/wasm-bindgen> |
| `wasm-bindgen-futures` | `0.4.80` | `MIT OR Apache-2.0` | <https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/futures> |
| `wasm-bindgen-macro` | `0.2.130` | `MIT OR Apache-2.0` | <https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/macro> |
| `wasm-bindgen-macro-support` | `0.2.130` | `MIT OR Apache-2.0` | <https://github.com/wasm-bindgen/wasm-bindgen/tree/main/crates/macro-support> |
| `wasm-bindgen-shared` | `0.2.130` | `MIT OR Apache-2.0` | <https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/shared> |
| `wayland-backend` | `0.3.17` | `MIT` | <https://github.com/smithay/wayland-rs> |
| `wayland-client` | `0.31.15` | `MIT` | <https://github.com/smithay/wayland-rs> |
| `wayland-csd-frame` | `0.3.0` | `MIT` | <https://github.com/rust-windowing/wayland-csd-frame> |
| `wayland-cursor` | `0.31.14` | `MIT` | <https://github.com/smithay/wayland-rs> |
| `wayland-protocols` | `0.32.12` | `MIT` | <https://github.com/smithay/wayland-rs> |
| `wayland-protocols-plasma` | `0.3.12` | `MIT` | <https://github.com/smithay/wayland-rs> |
| `wayland-protocols-wlr` | `0.3.12` | `MIT` | <https://github.com/smithay/wayland-rs> |
| `wayland-scanner` | `0.31.11` | `MIT` | <https://github.com/smithay/wayland-rs> |
| `wayland-sys` | `0.31.11` | `MIT` | <https://github.com/smithay/wayland-rs> |
| `web-sys` | `0.3.107` | `MIT OR Apache-2.0` | <https://github.com/wasm-bindgen/wasm-bindgen/tree/master/crates/web-sys> |
| `web-time` | `1.1.0` | `MIT OR Apache-2.0` | <https://github.com/daxpedda/web-time> |
| `web_atoms` | `0.3.0` | `MIT OR Apache-2.0` | <https://github.com/servo/html5ever> |
| `webkit2gtk` | `2.0.2` | `MIT` | <https://github.com/tauri-apps/webkit2gtk-rs> |
| `webkit2gtk-sys` | `2.0.2` | `MIT` | <https://github.com/tauri-apps/webkit2gtk-rs> |
| `webpki-roots` | `0.26.11` | `CDLA-Permissive-2.0` | <https://github.com/rustls/webpki-roots> |
| `webpki-roots` | `1.0.12` | `CDLA-Permissive-2.0` | <https://github.com/rustls/webpki-roots> |
| `webview2-com` | `0.39.1` | `MIT` | <https://github.com/wravery/webview2-rs> |
| `webview2-com-macros` | `0.8.1` | `MIT` | <https://github.com/wravery/webview2-rs> |
| `webview2-com-sys` | `0.39.1` | `MIT` | <https://github.com/wravery/webview2-rs> |
| `weezl` | `0.1.12` | `MIT OR Apache-2.0` | <https://github.com/image-rs/weezl> |
| `wgpu` | `25.0.2` | `MIT OR Apache-2.0` | <https://github.com/gfx-rs/wgpu> |
| `wgpu-core` | `25.0.2` | `MIT OR Apache-2.0` | <https://github.com/gfx-rs/wgpu> |
| `wgpu-core-deps-apple` | `25.0.0` | `MIT OR Apache-2.0` | <https://github.com/gfx-rs/wgpu> |
| `wgpu-core-deps-emscripten` | `25.0.0` | `MIT OR Apache-2.0` | <https://github.com/gfx-rs/wgpu> |
| `wgpu-core-deps-windows-linux-android` | `25.0.0` | `MIT OR Apache-2.0` | <https://github.com/gfx-rs/wgpu> |
| `wgpu-hal` | `25.0.2` | `MIT OR Apache-2.0` | <https://github.com/gfx-rs/wgpu> |
| `wgpu-types` | `25.0.0` | `MIT OR Apache-2.0` | <https://github.com/gfx-rs/wgpu> |
| `winapi` | `0.3.9` | `MIT/Apache-2.0` | <https://github.com/retep998/winapi-rs> |
| `winapi-i686-pc-windows-gnu` | `0.4.0` | `MIT/Apache-2.0` | <https://github.com/retep998/winapi-rs> |
| `winapi-util` | `0.1.11` | `Unlicense OR MIT` | <https://github.com/BurntSushi/winapi-util> |
| `winapi-x86_64-pc-windows-gnu` | `0.4.0` | `MIT/Apache-2.0` | <https://github.com/retep998/winapi-rs> |
| `windows` | `0.58.0` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows` | `0.61.3` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows` | `0.62.2` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-collections` | `0.2.0` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-collections` | `0.3.2` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-core` | `0.58.0` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-core` | `0.61.2` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-core` | `0.62.2` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-future` | `0.2.1` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-future` | `0.3.2` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-implement` | `0.58.0` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-implement` | `0.60.2` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-interface` | `0.58.0` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-interface` | `0.59.3` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-link` | `0.1.3` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-link` | `0.101.0` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-link` | `0.2.1` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-numerics` | `0.2.0` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-numerics` | `0.3.1` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-result` | `0.2.0` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-result` | `0.3.4` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-result` | `0.4.1` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-strings` | `0.1.0` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-strings` | `0.4.2` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-strings` | `0.5.1` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-sys` | `0.101.0` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-sys` | `0.45.0` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-sys` | `0.52.0` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-sys` | `0.59.0` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-sys` | `0.60.2` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-sys` | `0.61.2` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-targets` | `0.42.2` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-targets` | `0.52.6` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-targets` | `0.53.5` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-threading` | `0.1.0` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-threading` | `0.2.1` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows-version` | `0.1.7` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_aarch64_gnullvm` | `0.42.2` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_aarch64_gnullvm` | `0.52.6` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_aarch64_gnullvm` | `0.53.1` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_aarch64_msvc` | `0.42.2` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_aarch64_msvc` | `0.52.6` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_aarch64_msvc` | `0.53.1` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_i686_gnu` | `0.42.2` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_i686_gnu` | `0.52.6` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_i686_gnu` | `0.53.1` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_i686_gnullvm` | `0.52.6` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_i686_gnullvm` | `0.53.1` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_i686_msvc` | `0.42.2` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_i686_msvc` | `0.52.6` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_i686_msvc` | `0.53.1` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_x86_64_gnu` | `0.42.2` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_x86_64_gnu` | `0.52.6` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_x86_64_gnu` | `0.53.1` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_x86_64_gnullvm` | `0.42.2` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_x86_64_gnullvm` | `0.52.6` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_x86_64_gnullvm` | `0.53.1` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_x86_64_msvc` | `0.42.2` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_x86_64_msvc` | `0.52.6` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `windows_x86_64_msvc` | `0.53.1` | `MIT OR Apache-2.0` | <https://github.com/microsoft/windows-rs> |
| `winit` | `0.30.13` | `Apache-2.0` | <https://github.com/rust-windowing/winit> |
| `winnow` | `0.5.40` | `MIT` | <https://github.com/winnow-rs/winnow> |
| `winnow` | `0.7.15` | `MIT` | <https://github.com/winnow-rs/winnow> |
| `winnow` | `1.0.5` | `MIT` | <https://github.com/winnow-rs/winnow> |
| `winreg` | `0.10.1` | `MIT` | <https://github.com/gentoo90/winreg-rs> |
| `winresource` | `0.1.34` | `MIT` | <https://github.com/BenjaminRi/winresource> |
| `wit-bindgen` | `0.46.0` | `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | <https://github.com/bytecodealliance/wit-bindgen> |
| `wl-clipboard-rs` | `0.9.5` | `MIT OR Apache-2.0` | <https://github.com/YaLTeR/wl-clipboard-rs> |
| `writeable` | `0.6.4` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `wry` | `0.57.4` | `Apache-2.0 OR MIT` | <https://github.com/tauri-apps/wry> |
| `x11` | `2.21.0` | `MIT` | <https://github.com/AltF02/x11-rs.git> |
| `x11-dl` | `2.21.0` | `MIT` | <https://github.com/AltF02/x11-rs.git> |
| `x11rb` | `0.13.2` | `MIT OR Apache-2.0` | <https://github.com/psychon/x11rb> |
| `x11rb-protocol` | `0.13.2` | `MIT OR Apache-2.0` | <https://github.com/psychon/x11rb> |
| `xcursor` | `0.3.12` | `MIT` | <https://github.com/esposm03/xcursor-rs> |
| `xdg-home` | `1.3.0` | `MIT` | <https://github.com/zeenix/xdg-home> |
| `xkbcommon-dl` | `0.4.2` | `MIT` | <https://github.com/rust-windowing/xkbcommon-dl> |
| `xkeysym` | `0.2.1` | `MIT OR Apache-2.0 OR Zlib` | <https://github.com/notgull/xkeysym> |
| `xml-rs` | `0.8.29` | `MIT` | <https://github.com/kornelski/xml-rs> |
| `xmlwriter` | `0.1.0` | `MIT` | <https://github.com/RazrFalcon/xmlwriter> |
| `yaml-rust` | `0.4.5` | `MIT/Apache-2.0` | <https://github.com/chyh1990/yaml-rust> |
| `yaml-rust2` | `0.10.4` | `MIT OR Apache-2.0` | <https://github.com/Ethiraric/yaml-rust2> |
| `yazi` | `0.2.2` | `Apache-2.0 OR MIT` | <https://github.com/dfrg/yazi> |
| `yoke` | `0.8.4` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `yoke-derive` | `0.8.4` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `zbus` | `4.4.0` | `MIT` | <https://github.com/dbus2/zbus/> |
| `zbus` | `5.13.2` | `MIT` | <https://github.com/z-galaxy/zbus/> |
| `zbus_macros` | `4.4.0` | `MIT` | <https://github.com/dbus2/zbus/> |
| `zbus_macros` | `5.13.2` | `MIT` | <https://github.com/z-galaxy/zbus/> |
| `zbus_names` | `3.0.0` | `MIT` | <https://github.com/dbus2/zbus/> |
| `zbus_names` | `4.3.1` | `MIT` | <https://github.com/z-galaxy/zbus/> |
| `zeno` | `0.3.3` | `Apache-2.0 OR MIT` | <https://github.com/dfrg/zeno> |
| `zerocopy` | `0.8.66` | `BSD-2-Clause OR Apache-2.0 OR MIT` | <https://github.com/google/zerocopy> |
| `zerocopy-derive` | `0.8.66` | `BSD-2-Clause OR Apache-2.0 OR MIT` | <https://github.com/google/zerocopy> |
| `zerofrom` | `0.1.8` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `zerofrom-derive` | `0.1.8` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `zeroize` | `1.9.2` | `Apache-2.0 OR MIT` | <https://github.com/RustCrypto/utils> |
| `zeroize_derive` | `1.5.0` | `Apache-2.0 OR MIT` | <https://github.com/RustCrypto/utils> |
| `zerotrie` | `0.2.5` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `zerovec` | `0.11.9` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `zerovec-derive` | `0.11.7` | `Unicode-3.0` | <https://github.com/unicode-org/icu4x> |
| `zlib-rs` | `0.6.9` | `Zlib` | <https://github.com/trifectatechfoundation/zlib-rs> |
| `zmij` | `1.0.23` | `MIT` | <https://github.com/dtolnay/zmij> |
| `zune-core` | `0.5.4` | `MIT OR Apache-2.0 OR Zlib` | <https://github.com/etemesi254/zune-image> |
| `zune-jpeg` | `0.5.15` | `MIT OR Apache-2.0 OR Zlib` | <https://github.com/etemesi254/zune-image/tree/dev/crates/zune-jpeg> |
| `zvariant` | `4.2.0` | `MIT` | <https://github.com/dbus2/zbus/> |
| `zvariant` | `5.9.2` | `MIT` | <https://github.com/z-galaxy/zbus/> |
| `zvariant_derive` | `4.2.0` | `MIT` | <https://github.com/dbus2/zbus/> |
| `zvariant_derive` | `5.9.2` | `MIT` | <https://github.com/z-galaxy/zbus/> |
| `zvariant_utils` | `2.1.0` | `MIT` | <https://github.com/dbus2/zbus/> |
| `zvariant_utils` | `3.3.0` | `MIT` | <https://github.com/z-galaxy/zbus/> |
