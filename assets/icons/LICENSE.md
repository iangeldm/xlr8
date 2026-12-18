# Lucide Icon Font Subset

`lucide-subset.ttf` is a subset of the official **Lucide** icon font (`lucide-static`, `font/lucide.ttf`), containing only the glyphs used by xlr8's UI toolkit (~18.2 KiB, family name `"lucide"`; glyphs from `lucide-static` 1.86.0).

## Included glyphs

| Icon | Lucide name | Codepoint |
| --- | --- | --- |
| Terminal | `terminal` | `U+E181` |
| Square terminal | `square-terminal` | `U+E20A` |
| Folder | `folder` | `U+E0D7` |
| Folder open | `folder-open` | `U+E247` |
| Globe (browser) | `globe` | `U+E0E8` |
| Settings | `settings` | `U+E154` |
| Git branch | `git-branch` | `U+E0E2` |
| Arrow up (ahead) | `arrow-up` | `U+E04A` |
| Arrow down (behind) | `arrow-down` | `U+E042` |
| Close | `x` | `U+E1B2` |
| Info | `info` | `U+E0F9` |
| Warning | `triangle-alert` | `U+E193` |
| Alert circle | `circle-alert` | `U+E077` |
| Error | `circle-x` | `U+E084` |
| Success | `circle-check` | `U+E226` |
| Plus | `plus` | `U+E13D` |
| Search | `search` | `U+E151` |
| Sidebar | `panel-left` | `U+E12A` |
| Chevron right | `chevron-right` | `U+E06F` |
| Chevron down | `chevron-down` | `U+E06D` |
| File | `file` | `U+E0C0` |
| Code file | `file-code` | `U+E0C3` |
| Copy | `copy` | `U+E09E` |
| Check | `check` | `U+E06C` |
| Chart | `chart-column` | `U+E2A3` |
| Reset | `rotate-ccw` | `U+E148` |
| Minus | `minus` | `U+E11C` |
| Chevron up | `chevron-up` | `U+E070` |
| Download | `download` | `U+E0B2` |
| Upload | `upload` | `U+E19E` |
| Trash | `trash-2` | `U+E18E` |
| Pencil | `pencil` | `U+E1F9` |
| Text file | `file-text` | `U+E0CC` |
| JSON file | `file-json` | `U+E36B` |
| Image file | `file-image` | `U+E31C` |
| Archive file | `file-archive` | `U+E30D` |
| Lock file | `file-lock` | `U+E31E` |
| Config file | `file-cog` | `U+E316` |
| Diff | `git-compare` | `U+E359` |
| File tree | `list-tree` | `U+E408` |
| External link | `external-link` | `U+E0B9` |
| Folder search | `folder-search` | `U+E339` |
| Eye | `eye` | `U+E0BA` |
| Bell (notifications) | `bell` | `U+E059` |
| History (session) | `history` | `U+E1F5` |
| Back (browser) | `arrow-left` | `U+E048` |
| Forward (browser) | `arrow-right` | `U+E049` |
| Reload (browser) | `rotate-cw` | `U+E149` |
| Mobile viewport | `smartphone` | `U+E163` |
| Tablet viewport | `tablet` | `U+E17E` |
| Desktop viewport | `monitor` | `U+E11D` |
| DevTools | `bug` | `U+E20C` |
| Dock to the right | `panel-right` | `U+E431` |
| Float panel | `picture-in-picture-2` | `U+E3AF` |
| Start page | `house` | `U+E0F5` |
| CPU usage | `cpu` | `U+E0A9` |
| GPU usage | `gpu` | `U+E66A` |
| RAM usage | `memory-stick` | `U+E445` |
| API client | `send` | `U+E152` |

## Regenerating the subset

1. Download `font/lucide.ttf` and `font/info.json` from [`lucide-static`](https://unpkg.com/lucide-static@latest/).
2. Strip the `GSUB`/`GPOS`/`GDEF` tables and subset the codepoints above with `fonttools`:

```python
from fontTools.ttLib import TTFont
from fontTools.subset import Subsetter, Options

font = TTFont("lucide.ttf")
for tbl in ("GSUB", "GPOS", "GDEF"):
    if tbl in font:
        del font[tbl]

subsetter = Subsetter(options=Options())
subsetter.populate(unicodes=[
    0xE152,  # SPEC 28: API client.
    0xE181, 0xE20A, 0xE0D7, 0xE247, 0xE0E8, 0xE154,
    0xE0E2, 0xE04A, 0xE042, 0xE1B2, 0xE0F9, 0xE193,
    0xE077, 0xE084, 0xE226, 0xE13D, 0xE151, 0xE12A,
    0xE06F, 0xE06D, 0xE0C0, 0xE0C3, 0xE09E, 0xE06C,
    0xE2A3,
    0xE148, 0xE11C, 0xE070, 0xE0B2, 0xE19E, 0xE18E, 0xE1F9,
    # SPEC 13: file explorer, viewer and diff.
    0xE0CC, 0xE36B, 0xE31C, 0xE30D, 0xE31E, 0xE316,
    0xE359, 0xE408, 0xE0B9, 0xE339, 0xE0BA,
    # SPEC 14: sessions and notifications.
    0xE059, 0xE1F5,
])
subsetter.subset(font)
font.save("assets/icons/lucide-subset.ttf")
```

## License

ISC License

Copyright (c) 2026 Lucide Icons and Contributors

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

---

Icons derived from the Feather project (`arrow-down`, `arrow-up`, `check`,
`bell`, `chevron-down`, `chevron-right`, `copy`, `external-link`, `eye`, `file`,
`file-text`, `folder`, `globe`, `info`, `plus`, `search`, `settings`, `terminal`,
`x`, and related circle/alert variants)
are additionally licensed under the MIT License:

Copyright (c) 2013-present Cole Bemis

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
