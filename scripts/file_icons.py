"""Generates and packs the colored file and folder icons for xlr8 (SPEC 18).

Run from the repository root: `python scripts/file_icons.py`
Needs Pillow and Node with `@resvg/resvg-js` (installed in `scripts/node_modules`).

Each icon becomes `assets/file-icons/<name>.bin` at 64 px, quantized to at most
16 colors with an alpha channel per pixel, in 1 or 2 variants (dark background,
light background) using the `XLB1` RLE format shared with `src/ui/brands.rs`.
"""

import os
import shutil
import struct
import subprocess
import tempfile
from PIL import Image

OUT = os.path.join('assets', 'file-icons')
SIDE = 64
COLORS = 16

NODE_RENDER = r"""
import { readdirSync, readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { createRequire } from 'node:module';

const [src, out, pxStr, pkg] = process.argv.slice(2);
const px = Number(pxStr || 64);
const require = createRequire(pkg);
const { Resvg } = require('@resvg/resvg-js');
mkdirSync(out, { recursive: true });

for (const file of readdirSync(src).filter((f) => f.endsWith('.svg'))) {
  const svg = readFileSync(join(src, file), 'utf8');
  const png = new Resvg(svg, { fitTo: { mode: 'width', value: px } })
    .render()
    .asPng();
  writeFileSync(join(out, file.replace(/\.svg$/, '.png')), png);
}
"""


def svg_doc(body):
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" '
        'width="24" height="24" fill="none">'
        f'{body}</svg>'
    )


def badge_rect(bg, inner):
    return svg_doc(
        f'<rect x="2" y="2" width="20" height="20" rx="4" fill="{bg}"/>'
        f'{inner}'
    )


def doc_sheet(bg, fold, inner):
    return svg_doc(
        f'<path d="M5 2.5h9l5 5v14a1.5 1.5 0 0 1-1.5 1.5h-12A1.5 1.5 0 0 1 4 21.5v-17.5A1.5 1.5 0 0 1 5.5 2.5Z" fill="{bg}"/>'
        f'<path d="M14 2.5v4a1 1 0 0 0 1 1h4l-5-5Z" fill="{fold}"/>'
        f'{inner}'
    )


def folder_closed(back, front, badge=''):
    return svg_doc(
        f'<path d="M2 6a2 2 0 0 1 2-2h5.2l1.8 2H20a2 2 0 0 1 2 2v2H2V6Z" fill="{back}"/>'
        f'<rect x="2" y="7.5" width="20" height="12.5" rx="2" fill="{front}"/>'
        f'{badge}'
    )


def folder_open(back, front, badge=''):
    return svg_doc(
        f'<path d="M2 6a2 2 0 0 1 2-2h5.2l1.8 2H19a2 2 0 0 1 2 2v2H2V6Z" fill="{back}"/>'
        f'<path d="M2 9.5h20l-1.9 9a2 2 0 0 1-1.95 1.5H4.2A2 2 0 0 1 2.25 18.5L2 9.5Z" fill="{front}"/>'
        f'{badge}'
    )


# ---------------------------------------------------------------------------
# File icons: name -> (dark_svg, light_svg_or_None)
# ---------------------------------------------------------------------------

def make_file_icons():
    icons = {}

    # Rust: distinctive gear with bold 'R' silhouette in Rust orange
    def rust_svg(ring, inner):
        teeth = []
        import math
        cx, cy = 12.0, 12.0
        pts = []
        n = 12
        for i in range(n * 2):
            ang = i * math.pi / n
            r = 10.2 if i % 2 == 0 else 8.4
            pts.append(f'{cx + r * math.cos(ang):.2f},{cy + r * math.sin(ang):.2f}')
        gear = f'<polygon points="{" ".join(pts)}" fill="{ring}"/>'
        # Inner dark/light cutout + R bar
        hole = f'<circle cx="12" cy="12" r="6.2" fill="{inner}"/>'
        r_mark = (
            f'<path d="M9 16V8h4.1a2.4 2.4 0 0 1 0 4.8H9m3.2 0L15.2 16" '
            f'stroke="{ring}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>'
        )
        return svg_doc(gear + hole + r_mark)

    icons['rust'] = (rust_svg('#f07442', '#1a1210'), rust_svg('#c8471c', '#ffffff'))

    # TypeScript: #3178c6 square with crisp white TS
    ts_letters = (
        '<path d="M5.5 11.5h5.2M8.1 11.5v7" stroke="#ffffff" stroke-width="2.1" stroke-linecap="round"/>'
        '<path d="M18.2 12.5c-.5-.8-1.4-1.2-2.5-1.2-1.4 0-2.3.7-2.3 1.7 0 1 .7 1.4 2.2 1.8 1.7.4 2.7 1 2.7 2.2 0 1.3-1.1 2.1-2.8 2.1-1.3 0-2.4-.5-3-1.3" '
        'stroke="#ffffff" stroke-width="2.0" stroke-linecap="round" stroke-linejoin="round"/>'
    )
    icons['typescript'] = (badge_rect('#3178c6', ts_letters), None)

    # JavaScript: #f7df1e square with crisp dark JS
    js_letters = (
        '<path d="M10.2 11.2v5.3c0 1.4-.8 2.2-2.1 2.2-1 0-1.7-.4-2.1-1.1" '
        'stroke="#1a1a1a" stroke-width="2.1" stroke-linecap="round"/>'
        '<path d="M18.2 12.4c-.5-.8-1.4-1.2-2.5-1.2-1.4 0-2.3.7-2.3 1.7 0 1 .7 1.4 2.2 1.8 1.7.4 2.7 1 2.7 2.2 0 1.3-1.1 2.1-2.8 2.1-1.3 0-2.4-.5-3-1.3" '
        'stroke="#1a1a1a" stroke-width="2.0" stroke-linecap="round" stroke-linejoin="round"/>'
    )
    icons['javascript'] = (badge_rect('#f7df1e', js_letters), badge_rect('#eab308', js_letters))

    # React: 3-orbit atom
    def react_svg(c):
        return svg_doc(
            f'<circle cx="12" cy="12" r="2.2" fill="{c}"/>'
            f'<ellipse cx="12" cy="12" rx="9.5" ry="3.8" stroke="{c}" stroke-width="1.7"/>'
            f'<ellipse cx="12" cy="12" rx="9.5" ry="3.8" stroke="{c}" stroke-width="1.7" transform="rotate(60 12 12)"/>'
            f'<ellipse cx="12" cy="12" rx="9.5" ry="3.8" stroke="{c}" stroke-width="1.7" transform="rotate(120 12 12)"/>'
        )
    icons['react'] = (react_svg('#61dafb'), react_svg('#0284c7'))

    # Python: blue & yellow interlocking snakes
    py_svg = svg_doc(
        '<path d="M11.8 3C8.5 3 8.8 4.4 8.8 4.4v2.1h3.2v.8H6.5S4 7 4 10.5s2.2 3.3 2.2 3.3h1.3v-1.9s-.1-2.2 2.2-2.2h3.8s2.1 0 2.1-2V4.9S16 3 11.8 3Zm-1.7 1.4a.9.9 0 1 1 0 1.8.9.9 0 0 1 0-1.8Z" fill="#3776ab"/>'
        '<path d="M12.2 21c3.3 0 3-1.4 3-1.4v-2.1H12v-.8h5.5s2.5.3 2.5-3.2-2.2-3.3-2.2-3.3h-1.3v1.9s.1 2.2-2.2 2.2h-3.8s-2.1 0-2.1 2v2.8S8 21 12.2 21Zm1.7-1.4a.9.9 0 1 1 0-1.8.9.9 0 0 1 0 1.8Z" fill="#ffd43b"/>'
    )
    icons['python'] = (py_svg, None)

    # Go: cyan pill/badge with crisp GO + speed lines
    def go_svg(bg):
        return svg_doc(
            f'<rect x="2" y="5" width="20" height="14" rx="4" fill="{bg}"/>'
            '<path d="M10.8 10.2A3 3 0 1 0 11 13.5v-1.2H8.9" stroke="#ffffff" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"/>'
            '<circle cx="16.2" cy="12" r="2.8" stroke="#ffffff" stroke-width="1.9"/>'
        )
    icons['go'] = (go_svg('#00add8'), go_svg('#008fb3'))

    # HTML: orange shield with < >
    html_svg = svg_doc(
        '<path d="M3.5 3h17l-1.6 15.6L12 21l-6.9-2.4L3.5 3Z" fill="#e34f26"/>'
        '<path d="M12 4.6h6.9l-1.3 12.8L12 19.3V4.6Z" fill="#ef652a"/>'
        '<path d="M9.8 8.8 6.8 12l3 3.2M14.2 8.8l3 3.2-3 3.2" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>'
    )
    icons['html'] = (html_svg, None)

    # CSS: blue shield with #
    css_svg = svg_doc(
        '<path d="M3.5 3h17l-1.6 15.6L12 21l-6.9-2.4L3.5 3Z" fill="#264de4"/>'
        '<path d="M12 4.6h6.9l-1.3 12.8L12 19.3V4.6Z" fill="#2965f1"/>'
        '<path d="M9.5 7.5 8.5 16.5M15.5 7.5l-1 9M7.2 10.2h9.8M6.8 13.8h9.8" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round"/>'
    )
    icons['css'] = (css_svg, None)

    # SCSS: pink badge with stylized S
    scss_svg = badge_rect(
        '#cf649a',
        '<path d="M15.8 8.4c-.6-1.2-2-1.8-3.7-1.8-2.2 0-3.7 1.1-3.7 2.7 0 1.6 1.2 2.3 3.5 2.8 2.6.6 4.1 1.4 4.1 3.3 0 2-1.7 3.2-4.2 3.2-2 0-3.5-.7-4.3-2" '
        'stroke="#ffffff" stroke-width="2.2" stroke-linecap="round"/>'
    )
    icons['scss'] = (scss_svg, None)

    # JSON: crisp curly braces { }
    def json_svg(c):
        return svg_doc(
            f'<path d="M9.5 4.5C7.5 4.5 7 5.5 7 7.2v2.3c0 1.4-.8 2.2-2 2.5 1.2.3 2 1.1 2 2.5v2.3c0 1.7.5 2.7 2.5 2.7" '
            f'stroke="{c}" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round"/>'
            f'<path d="M14.5 4.5c2 0 2.5 1 2.5 2.7v2.3c0 1.4.8 2.2 2 2.5-1.2.3-2 1.1-2 2.5v2.3c0 1.7-.5 2.7-2.5 2.7" '
            f'stroke="{c}" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round"/>'
            f'<circle cx="12" cy="12" r="1.4" fill="{c}"/>'
        )
    icons['json'] = (json_svg('#f5b041'), json_svg('#c97a00'))

    # TOML: [T] emblem
    def toml_svg(bracket, letter):
        return svg_doc(
            f'<path d="M6.8 5H4v14h2.8M17.2 5H20v14h-2.8" stroke="{bracket}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>'
            f'<path d="M8.5 8h7M12 8v9" stroke="{letter}" stroke-width="2.4" stroke-linecap="round"/>'
        )
    icons['toml'] = (toml_svg('#a1a1a1', '#f07442'), toml_svg('#555555', '#b84317'))

    # YAML: crisp crimson Y + config lines
    def yaml_svg(accent, bars):
        return svg_doc(
            f'<path d="M4.5 6 8.5 12 12.5 6M8.5 12v6.5" stroke="{accent}" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>'
            f'<path d="M14.5 9.5h5.5M14.5 13.5h5.5M14.5 17.5h3.5" stroke="{bars}" stroke-width="2.2" stroke-linecap="round"/>'
        )
    icons['yaml'] = (yaml_svg('#f75f8f', '#a1a1a1'), yaml_svg('#d11a61', '#555555'))

    # Markdown: rounded frame with M + down arrow
    def md_svg(c):
        return svg_doc(
            f'<rect x="2" y="5" width="20" height="14" rx="2.5" stroke="{c}" stroke-width="2"/>'
            f'<path d="M5.5 15V9l2.6 3.3L10.7 9v6" stroke="{c}" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"/>'
            f'<path d="M16.5 9v6m0 0-2.1-2.1m2.1 2.1 2.1-2.1" stroke="{c}" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"/>'
        )
    icons['markdown'] = (md_svg('#52a8ff'), md_svg('#0068d6'))

    # Shell: green terminal prompt >_
    def shell_svg(bg, fg):
        return svg_doc(
            f'<rect x="2" y="3.5" width="20" height="17" rx="3" fill="{bg}"/>'
            f'<path d="M6.5 9.2 10.5 12.5 6.5 15.8" stroke="{fg}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>'
            f'<path d="M12.5 15.8h5" stroke="{fg}" stroke-width="2.2" stroke-linecap="round"/>'
        )
    icons['shell'] = (shell_svg('#1f3b28', '#62c073'), shell_svg('#166534', '#ffffff'))

    # SQL: database cylinder
    def sql_svg(top, body):
        return svg_doc(
            f'<ellipse cx="12" cy="6.2" rx="7.5" ry="3.2" fill="{top}"/>'
            f'<path d="M4.5 6.2v5.3c0 1.8 3.4 3.2 7.5 3.2s7.5-1.4 7.5-3.2V6.2" stroke="{body}" stroke-width="2.1"/>'
            f'<path d="M4.5 11.5v5.8c0 1.8 3.4 3.2 7.5 3.2s7.5-1.4 7.5-3.2v-5.8" stroke="{body}" stroke-width="2.1"/>'
        )
    icons['sql'] = (sql_svg('#f59e0b', '#fbbf24'), sql_svg('#d97706', '#b45309'))

    # C: blue hexagon with C
    c_svg = svg_doc(
        '<polygon points="12,2 20.6,7 20.6,17 12,22 3.4,17 3.4,7" fill="#5c9ce6"/>'
        '<path d="M15.4 9.2A4.5 4.5 0 1 0 15.4 14.8" stroke="#ffffff" stroke-width="2.5" stroke-linecap="round"/>'
    )
    icons['c'] = (c_svg, None)

    # C++: deep blue hexagon with C+
    cpp_svg = svg_doc(
        '<polygon points="12,2 20.6,7 20.6,17 12,22 3.4,17 3.4,7" fill="#00599c"/>'
        '<path d="M13 9.3A4.1 4.1 0 1 0 13 14.7" stroke="#ffffff" stroke-width="2.3" stroke-linecap="round"/>'
        '<path d="M14.5 12h3.4M16.2 10.3v3.4" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round"/>'
    )
    icons['cpp'] = (cpp_svg, None)

    # Java: coffee cup + steam
    java_svg = svg_doc(
        '<path d="M5 11h10.5v4.5a4.5 4.5 0 0 1-4.5 4.5H9.5A4.5 4.5 0 0 1 5 15.5V11Z" fill="#e76f00"/>'
        '<path d="M15.5 12h1.8a2.2 2.2 0 0 1 0 4.4h-1.8" stroke="#e76f00" stroke-width="2" stroke-linecap="round"/>'
        '<path d="M8.5 8.5c0-1.2 1-1.6 1-2.8M12 8.5c0-1.2 1-1.6 1-2.8" stroke="#5382a1" stroke-width="1.9" stroke-linecap="round"/>'
    )
    icons['java'] = (java_svg, None)

    # Kotlin: geometric tri-color K ribbon
    kt_svg = svg_doc(
        '<polygon points="3,3 12.5,3 3,13" fill="#0095d5"/>'
        '<polygon points="3,21 21,3 12.5,3 3,13" fill="#7f52ff"/>'
        '<polygon points="3,21 12.5,12 21,21" fill="#e44857"/>'
    )
    icons['kotlin'] = (kt_svg, None)

    # Vue: iconic green + dark-slate V chevron
    vue_svg = svg_doc(
        '<polygon points="2,4 12,21 22,4 18,4 12,14.2 6,4" fill="#41b883"/>'
        '<polygon points="6,4 12,14.2 18,4 14.4,4 12,8.1 9.6,4" fill="#35495e"/>'
    )
    icons['vue'] = (vue_svg, None)

    # Svelte: orange S ribbon
    svelte_svg = svg_doc(
        '<path d="M17.8 5.2c-1.8-2.4-5.2-3-7.6-1.4L6.1 6.5c-1.7 1.1-2.5 3.1-2 5 .3 1.1 1 2 1.9 2.6-.5 1.1-.6 2.4-.2 3.6.7 2.2 2.9 3.6 5.2 3.3 1-.1 2-.5 2.8-1.1l4.1-2.7c1.7-1.1 2.5-3.1 2-5-.3-1.1-1-2-1.9-2.6.5-1.1.6-2.4.2-3.6-.1-.3-.2-.6-.4-.8Z" fill="#ff3e00"/>'
        '<path d="M14.5 9.2c-.8-.9-2.1-1.1-3.1-.5L8.6 10.6c-.6.4-.8 1.2-.5 1.8.3.6 1 .9 1.6.7l3.7-1.2c1.4-.4 3 .2 3.7 1.5.7 1.3.4 3-.8 3.9l-2.8 1.9c-1.5 1-3.5.7-4.6-.7" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round"/>'
    )
    icons['svelte'] = (svelte_svg, None)

    # Docker: blue whale + containers
    docker_svg = svg_doc(
        '<rect x="6" y="7" width="2.6" height="2.6" rx="0.4" fill="#2496ed"/>'
        '<rect x="9.3" y="7" width="2.6" height="2.6" rx="0.4" fill="#2496ed"/>'
        '<rect x="12.6" y="7" width="2.6" height="2.6" rx="0.4" fill="#2496ed"/>'
        '<rect x="9.3" y="3.8" width="2.6" height="2.6" rx="0.4" fill="#2496ed"/>'
        '<rect x="12.6" y="3.8" width="2.6" height="2.6" rx="0.4" fill="#2496ed"/>'
        '<path d="M2.5 11.2h15.6c.4-1.3 1.4-2.1 2.8-2.2.8 1 .9 2.4.2 3.5 1 .4 1.6 1.1 1.6 1.1s-1.2 1.2-2.7 1.1c-1.3 3.2-4.6 5.3-9 5.3-5.2 0-8.5-3.1-8.5-8.8Z" fill="#1d63ed"/>'
        '<circle cx="7.4" cy="14.5" r="0.9" fill="#ffffff"/>'
    )
    icons['docker'] = (docker_svg, None)

    # Git: orange-red rotated diamond with branch graph
    git_svg = svg_doc(
        '<rect x="4.5" y="4.5" width="15" height="15" rx="2.5" transform="rotate(45 12 12)" fill="#f05032"/>'
        '<path d="M9.5 6.8 14.5 11.8M11.5 8.8v6.2" stroke="#ffffff" stroke-width="1.9" stroke-linecap="round"/>'
        '<circle cx="11.5" cy="8.8" r="1.5" fill="#ffffff"/>'
        '<circle cx="11.5" cy="15.3" r="1.5" fill="#ffffff"/>'
        '<circle cx="14.8" cy="12" r="1.5" fill="#ffffff"/>'
    )
    icons['git'] = (git_svg, None)

    # Env: gold/amber gear/sliders badge
    def env_svg(bg, fg):
        return badge_rect(
            bg,
            f'<path d="M6.5 8.5h11M6.5 12h11M6.5 15.5h11" stroke="{fg}" stroke-width="1.9" stroke-linecap="round"/>'
            f'<circle cx="9.5" cy="8.5" r="1.6" fill="{fg}"/>'
            f'<circle cx="14.5" cy="12" r="1.6" fill="{fg}"/>'
            f'<circle cx="10.5" cy="15.5" r="1.6" fill="{fg}"/>'
        )
    icons['env'] = (env_svg('#e2b93b', '#1a1a1a'), env_svg('#ca8a04', '#ffffff'))

    # Lockfile: padlock
    def lock_svg(shackle, body, keyhole):
        return svg_doc(
            f'<path d="M8 10.5V7.8a4 4 0 0 1 8 0v2.7" stroke="{shackle}" stroke-width="2.2" stroke-linecap="round"/>'
            f'<rect x="5" y="10.5" width="14" height="10.5" rx="2.5" fill="{body}"/>'
            f'<circle cx="12" cy="15" r="1.5" fill="{keyhole}"/>'
            f'<path d="M12 16v2.2" stroke="{keyhole}" stroke-width="1.8" stroke-linecap="round"/>'
        )
    icons['lock'] = (
        lock_svg('#d4a72c', '#9a7b2c', '#141414'),
        lock_svg('#926500', '#b47b00', '#ffffff'),
    )

    # Package manifest (package.json): red/coral isometric package cube
    pkg_svg = svg_doc(
        '<polygon points="12,2.5 20.5,7 12,11.5 3.5,7" fill="#e5534b"/>'
        '<polygon points="3.5,7 12,11.5 12,21.5 3.5,17" fill="#cb3837"/>'
        '<polygon points="20.5,7 12,11.5 12,21.5 20.5,17" fill="#a82625"/>'
        '<path d="M7.8 4.8 16.2 9.3" stroke="#ffffff" stroke-width="1.4" stroke-linecap="round"/>'
    )
    icons['package'] = (pkg_svg, None)

    # Image: purple photo frame with mountains + sun
    def img_svg(bg, m1, m2, sun):
        return svg_doc(
            f'<rect x="2.5" y="3.5" width="19" height="17" rx="3" fill="{bg}"/>'
            f'<circle cx="8.2" cy="8.8" r="1.9" fill="{sun}"/>'
            f'<polygon points="4.5,18.2 10.5,11.5 15,16.5 17,14.2 19.5,18.2" fill="{m1}"/>'
            f'<polygon points="12.5,18.2 16.8,13.4 19.5,18.2" fill="{m2}"/>'
        )
    icons['image'] = (
        img_svg('#8b5cf6', '#e9d5ff', '#c4b5fd', '#fde047'),
        img_svg('#7c3aed', '#f5f3ff', '#ddd6fe', '#fde047'),
    )

    # Archive: amber zipper box
    def arch_svg(bg, zip_c):
        return svg_doc(
            f'<rect x="3" y="3" width="18" height="18" rx="3" fill="{bg}"/>'
            f'<rect x="10.2" y="3" width="3.6" height="11" fill="{zip_c}"/>'
            f'<rect x="9.5" y="13.5" width="5" height="4.2" rx="1" fill="{zip_c}"/>'
            '<circle cx="12" cy="15.8" r="0.9" fill="#1a1a1a"/>'
        )
    icons['archive'] = (arch_svg('#d97706', '#fef3c7'), arch_svg('#b45309', '#fef3c7'))

    # Plain text: clean document with lines
    def text_svg(bg, fold, line):
        return doc_sheet(
            bg,
            fold,
            f'<path d="M8 11.5h8M8 14.8h8M8 18.1h5" stroke="{line}" stroke-width="1.8" stroke-linecap="round"/>'
        )
    icons['text'] = (
        text_svg('#3a3f4b', '#525866', '#d4d4d4'),
        text_svg('#e5e7eb', '#cbd5e1', '#4b5563'),
    )

    # SPEC 22: web formats and the project files highlighted by name.
    def stroke(color, paths, width=1.8):
        return (
            f'<g stroke="{color}" stroke-width="{width}" fill="none" '
            f'stroke-linecap="round" stroke-linejoin="round">{paths}</g>'
        )

    def pair(make, dark, light):
        return (make(dark), make(light))

    # Astro: a rocket-like 'A' over its flame.
    icons['astro'] = pair(
        lambda c: svg_doc(
            f'<path d="M9 3h6l4.6 13.6c-1.6-.9-3.6-1.4-5.2-1.6L12 7.2 9.6 15c-1.6.2-3.6.7-5.2 1.6L9 3Z" fill="{c}"/>'
            '<path d="M9 16.2c1 .9 2 1.2 3 1.2s2-.3 3-1.2c.5 2.6-.6 4.4-3 5.3.6-1.4.3-2.3-.7-3-.5 1.3-1.200 1.6-2.100 2 0-1-.6-2.300-.2-4.300Z" fill="#ff5d01"/>'
        ),
        '#e8e8ec', '#17181c',
    )
    # MDX: the Markdown 'M' beside a JSX chevron pair.
    icons['mdx'] = pair(
        lambda c: svg_doc(
            stroke(c, '<path d="M3 17V7l4 5 4-5v10"/>', 2)
            + stroke('#f9ac00', '<path d="m16 8-3 4 3 4M18.500 8l3 4-3 4"/>', 1.8)
        ),
        '#e8e8ec', '#24292f',
    )
    # Prisma: the faceted prism.
    icons['prisma'] = pair(
        lambda c: svg_doc(
            stroke(c, '<path d="M12.5 2.5 4 16.5l4.5 5 11.5-3.5-7.5-15.500ZM12.5 2.5 8.500 21.500"/>')
        ),
        '#7ee0c8', '#0c6b58',
    )

    icons['robot'] = pair(
        lambda c: svg_doc(
            stroke(c, '<rect x="4" y="8" width="16" height="12" rx="3"/><path d="M12 8V4M2 13v3M22 13v3M9 17h6"/>')
            + f'<circle cx="9" cy="13" r="1.600" fill="{c}"/><circle cx="15" cy="13" r="1.600" fill="{c}"/>'
            + f'<circle cx="12" cy="3.500" r="1.600" fill="{c}"/>'
        ),
        '#c4a1ff', '#6d28d9',
    )
    icons['book'] = pair(
        lambda c: svg_doc(
            stroke(c, '<path d="M12 6.500C10 4.500 6.500 4 3 4.500v14c3.500-.5 7 0 9 2 2-2 5.500-2.500 9-2v-14c-3.500-.5-7 0-9 2ZM12 6.500v14"/>')
        ),
        '#52a8ff', '#0068d6',
    )
    icons['shield'] = pair(
        lambda c: svg_doc(
            stroke(c, '<path d="M12 2.500 4.500 5.500v6c0 5 3.200 8.200 7.500 10 4.300-1.800 7.500-5 7.500-10v-6L12 2.500Z"/><path d="m8.500 12 2.500 2.500 4.500-5"/>')
        ),
        '#62d26f', '#15803d',
    )
    icons['balance'] = pair(
        lambda c: svg_doc(
            stroke(c, '<path d="M12 3.500v17M7 20.500h10M4 7h16M4 7l-2.500 6.500a3 3 0 0 0 5 0L4 7ZM20 7l-2.500 6.500a3 3 0 0 0 5 0L20 7Z"/>', 1.700)
        ),
        '#f5c451', '#a16207',
    )
    icons['history'] = pair(
        lambda c: svg_doc(
            stroke(c, '<path d="M4 9a8.500 8.500 0 1 1-.5 4M3.500 4.500V9H8M12 7.500V12l3.500 2"/>', 1.900)
        ),
        '#f59e5b', '#c2410c',
    )
    icons['people'] = pair(
        lambda c: svg_doc(
            stroke(c, '<circle cx="9" cy="8" r="3.500"/><path d="M2.500 20c0-4 2.900-6 6.500-6s6.500 2 6.500 6M16 5a3.500 3.500 0 0 1 0 6.500M18 14.500c2.300.7 3.500 2.600 3.500 5.500"/>')
        ),
        '#5fd3e8', '#0e7490',
    )
    icons['heart'] = pair(
        lambda c: svg_doc(
            f'<path d="M12 20.500C6 16.500 2.500 13 2.500 8.800 2.500 6 4.700 4 7.300 4c2 0 3.700 1.100 4.700 2.900C13 5.100 14.700 4 16.700 4c2.600 0 4.800 2 4.800 4.800 0 4.200-3.500 7.700-9.500 11.700Z" fill="{c}"/>'
        ),
        '#f7768e', '#be123c',
    )
    icons['map'] = pair(
        lambda c: svg_doc(
            stroke(c, '<path d="m3 6 6-2.500 6 2.500 6-2.500v14.500L15 20.500l-6-2.500-6 2.500V6ZM9 3.500V18M15 6v14.500"/>')
        ),
        '#7dd3a8', '#047857',
    )
    icons['todo'] = pair(
        lambda c: svg_doc(
            stroke(c, '<rect x="3.500" y="3.500" width="17" height="17" rx="3.500"/><path d="m7.500 12 3 3 6-6.500"/>', 2)
        ),
        '#9ece6a', '#3f6212',
    )

    return icons


# ---------------------------------------------------------------------------
# Semantic folders: base + 11 named folders (each closed and open)
# ---------------------------------------------------------------------------

def make_folder_icons():
    # (key, dark_back, dark_front, light_back, light_front, badge_fn(color))
    def b_code(c):
        return (
            f'<path d="M10 11.8 7.5 14l2.5 2.2M14 11.8l2.5 2.2-2.5 2.2" '
            f'stroke="{c}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>'
        )

    def b_grid(c):
        return (
            f'<rect x="8" y="11" width="3.2" height="3.2" rx="0.7" fill="{c}"/>'
            f'<rect x="12.8" y="11" width="3.2" height="3.2" rx="0.7" fill="{c}"/>'
            f'<rect x="8" y="15.2" width="3.2" height="3.2" rx="0.7" fill="{c}"/>'
            f'<rect x="12.8" y="15.2" width="3.2" height="3.2" rx="0.7" fill="{c}"/>'
        )

    def b_ui(c):
        return (
            f'<rect x="7.5" y="11" width="9" height="6.8" rx="1.2" stroke="{c}" stroke-width="1.7"/>'
            f'<path d="M10.8 11v6.8" stroke="{c}" stroke-width="1.5"/>'
        )

    def b_test(c):
        return (
            f'<path d="M8.5 14.3 11 16.8 15.8 11.5" stroke="{c}" stroke-width="2.1" '
            f'stroke-linecap="round" stroke-linejoin="round"/>'
        )

    def b_docs(c):
        return (
            f'<path d="M8 12h8M8 14.8h8M8 17.5h5" stroke="{c}" stroke-width="1.7" stroke-linecap="round"/>'
        )

    def b_assets(c):
        return (
            f'<circle cx="9.6" cy="12.4" r="1.2" fill="{c}"/>'
            f'<polygon points="7.5,17.5 11.2,13.6 13.6,16 15,14.5 17,17.5" fill="{c}"/>'
        )

    def b_config(c):
        return (
            f'<circle cx="12" cy="14.2" r="2.2" stroke="{c}" stroke-width="1.8"/>'
            f'<path d="M12 10.6v1.2M12 16.6v1.2M8.4 14.2h1.2M14.4 14.2h1.2" stroke="{c}" stroke-width="1.7" stroke-linecap="round"/>'
        )

    def b_git(c):
        return (
            f'<path d="M10 11.5v5.5M10 14l4-2.5" stroke="{c}" stroke-width="1.7" stroke-linecap="round"/>'
            f'<circle cx="10" cy="11.5" r="1.2" fill="{c}"/>'
            f'<circle cx="10" cy="17" r="1.2" fill="{c}"/>'
            f'<circle cx="14.2" cy="11.5" r="1.2" fill="{c}"/>'
        )

    def b_node(c):
        return (
            f'<polygon points="12,10.8 15.2,12.6 15.2,16.1 12,17.9 8.8,16.1 8.8,12.6" '
            f'stroke="{c}" stroke-width="1.7" stroke-linejoin="round"/>'
        )

    def b_dist(c):
        return (
            f'<path d="M8.5 12.2 12 10.5l3.5 1.7v4.1L12 18l-3.5-1.7v-4.1Z" stroke="{c}" stroke-width="1.6" stroke-linejoin="round"/>'
            f'<path d="M12 14.2V18" stroke="{c}" stroke-width="1.5"/>'
        )

    def b_scripts(c):
        return (
            f'<path d="M8.2 12 11 14.2 8.2 16.4M12.5 16.4h3.5" stroke="{c}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>'
        )

    specs = [
        # (name, dark_back, dark_front, light_back, light_front, dark_badge, light_badge, fn)
        ('folder', '#3b82f6', '#60a5fa', '#1d4ed8', '#3b82f6', None, None, None),
        ('folder_src', '#16a34a', '#4ade80', '#15803d', '#22c55e', '#052e16', '#ffffff', b_code),
        ('folder_components', '#0891b2', '#22d3ee', '#0e7490', '#06b6d4', '#083344', '#ffffff', b_grid),
        ('folder_ui', '#7c3aed', '#a78bfa', '#6d28d9', '#8b5cf6', '#1e1033', '#ffffff', b_ui),
        ('folder_tests', '#059669', '#34d399', '#047857', '#10b981', '#022c22', '#ffffff', b_test),
        ('folder_docs', '#2563eb', '#60a5fa', '#1d4ed8', '#3b82f6', '#0c1b3a', '#ffffff', b_docs),
        ('folder_assets', '#db2777', '#f472b6', '#be185d', '#ec4899', '#3b0724', '#ffffff', b_assets),
        ('folder_config', '#475569', '#94a3b8', '#334155', '#64748b', '#0f172a', '#ffffff', b_config),
        ('folder_git', '#c2410c', '#f05032', '#9a3412', '#dc2626', '#ffffff', '#ffffff', b_git),
        ('folder_node', '#4d7c0f', '#84cc16', '#3f6212', '#65a30d', '#1a2e05', '#ffffff', b_node),
        ('folder_dist', '#d97706', '#fbbf24', '#b45309', '#f59e0b', '#2b1600', '#ffffff', b_dist),
        ('folder_scripts', '#ca8a04', '#facc15', '#a16207', '#eab308', '#241a00', '#ffffff', b_scripts),
    ]

    icons = {}
    for name, db, df, lb, lf, dbg, lbg, fn in specs:
        badge_d = fn(dbg) if fn else ''
        badge_l = fn(lbg) if fn else ''
        icons[name] = (
            folder_closed(db, df, badge_d),
            folder_closed(lb, lf, badge_l),
        )
        icons[name + '_open'] = (
            folder_open(db, df, badge_d),
            folder_open(lb, lf, badge_l),
        )
    return icons


def pack(im):
    alpha = im.getchannel('A')
    rgb = im.convert('RGB')
    bbox = alpha.getbbox()
    fill_rgb = rgb.getpixel(bbox[:2]) if bbox else (0, 0, 0)
    solid = Image.new('RGB', im.size, fill_rgb)
    solid.paste(rgb, (0, 0), alpha.point(lambda a: 255 if a > 0 else 0))
    q = solid.quantize(
        colors=COLORS,
        method=Image.Quantize.MEDIANCUT,
        dither=Image.Dither.NONE,
    )
    used = sorted(set(q.tobytes()))
    remap = {old: new for new, old in enumerate(used)}
    pal = q.getpalette()
    palette = b''.join(bytes(pal[i * 3:i * 3 + 3]) for i in used)
    index = [remap[i] for i in q.tobytes()]
    alphas = alpha.tobytes()
    runs = []
    for i, a in zip(index, alphas):
        idx = i if a else 0
        if runs and runs[-1][0] < 255 and runs[-1][1] == idx and runs[-1][2] == a:
            runs[-1][0] += 1
        else:
            runs.append([1, idx, a])
    body = struct.pack('<B', len(used)) + palette + struct.pack('<I', len(runs))
    body += b''.join(struct.pack('<BBB', *r) for r in runs)
    return body


def main():
    os.makedirs(OUT, exist_ok=True)
    all_icons = {}
    all_icons.update(make_file_icons())
    all_icons.update(make_folder_icons())

    tmp = tempfile.mkdtemp(prefix='xlr8-file-icons-')
    try:
        svg_dir = os.path.join(tmp, 'svg')
        png_dir = os.path.join(tmp, 'png')
        os.makedirs(svg_dir)
        for name, (dark_svg, light_svg) in all_icons.items():
            with open(os.path.join(svg_dir, f'{name}__dark.svg'), 'w', encoding='utf-8') as f:
                f.write(dark_svg)
            if light_svg:
                with open(os.path.join(svg_dir, f'{name}__light.svg'), 'w', encoding='utf-8') as f:
                    f.write(light_svg)

        render_js = os.path.join(tmp, 'render.mjs')
        with open(render_js, 'w', encoding='utf-8') as f:
            f.write(NODE_RENDER)

        pkg_json = os.path.abspath(os.path.join('scripts', 'package.json'))
        subprocess.run(
            ['node', render_js, svg_dir, png_dir, str(SIDE), pkg_json],
            check=True,
        )

        total_bytes = 0
        for name, (_, light_svg) in sorted(all_icons.items()):
            variants = [Image.open(os.path.join(png_dir, f'{name}__dark.png')).convert('RGBA')]
            if light_svg:
                variants.append(Image.open(os.path.join(png_dir, f'{name}__light.png')).convert('RGBA'))
            data = b'XLB1' + struct.pack('<HB', SIDE, len(variants))
            data += b''.join(pack(v) for v in variants)
            out_path = os.path.join(OUT, f'{name}.bin')
            with open(out_path, 'wb') as f:
                f.write(data)
            total_bytes += len(data)
        print(f'Packed {len(all_icons)} icons into {OUT} ({total_bytes / 1024:.1f} KB total)')
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == '__main__':
    main()
