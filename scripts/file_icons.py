"""Packs the colored file and folder icons of xlr8 (SPEC 18, v1.10.0).

Run from the repository root: `python scripts/file_icons.py`
Needs Pillow and Node with `@resvg/resvg-js` (installed in `scripts/node_modules`).

Every `assets/file-icons/svg/<name>.svg` (the Symbols icon theme and a few
Lucide glyphs, see `assets/file-icons/LICENSE.md`) becomes
`assets/file-icons/<name>.bin` at 48 px, quantized to at most 12 colors with an
alpha channel per pixel, in 1 or 2 variants (dark background, light background)
using the `XLB1` RLE format shared with `src/ui/brands.rs`. The website and
Remote show the same artwork as SVG (`website/public/file-icons/`);
`python scripts/file_icons.py --web` writes only those.
"""

import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
from PIL import Image

SRC = os.path.join('assets', 'file-icons', 'svg')
OUT = os.path.join('assets', 'file-icons')
WEB = os.path.join('website', 'public', 'file-icons')
SIDE = 48
COLORS = 12

# The theme's slate becomes the neutral grey of the interface.
NEUTRAL = {'#64748b': ('#8a8a8a', '#6b6b6b')}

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


def luminance(hex_color):
    channels = [int(hex_color[i:i + 2], 16) / 255 for i in (1, 3, 5)]
    linear = [c / 12.92 if c <= 0.03928 else ((c + 0.055) / 1.055) ** 2.4 for c in channels]
    return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]


def for_light(hex_color):
    """Darkens a color that does not read on white; whites inside a badge stay."""
    if luminance(hex_color) > 0.8:
        return hex_color
    rgb = [int(hex_color[i:i + 2], 16) for i in (1, 3, 5)]
    while 1.05 / (luminance('#%02x%02x%02x' % tuple(rgb)) + 0.05) < 3.0:
        rgb = [int(c * 0.94) for c in rgb]
    return '#%02x%02x%02x' % tuple(rgb)


def variant(svg, light):
    def color(match):
        value = match.group(0).lower()
        if value in NEUTRAL:
            return NEUTRAL[value][1 if light else 0]
        return for_light(value) if light else value
    return re.sub(r'#[0-9A-Fa-f]{6}\b', color, svg)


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


def square(im):
    """Artwork that is not square, centered in the icon's square."""
    if im.size == (SIDE, SIDE):
        return im
    im.thumbnail((SIDE, SIDE), Image.Resampling.LANCZOS)
    out = Image.new('RGBA', (SIDE, SIDE), (0, 0, 0, 0))
    out.paste(im, ((SIDE - im.width) // 2, (SIDE - im.height) // 2))
    return out


def web(names):
    """The same icons for the website, `-light` only where they differ."""
    for stale in os.listdir(WEB):
        if stale.endswith('.svg'):
            os.remove(os.path.join(WEB, stale))
    light_names = []
    for name in names:
        with open(os.path.join(SRC, f'{name}.svg'), encoding='utf-8') as f:
            svg = f.read()
        dark, light = variant(svg, False), variant(svg, True)
        variants = [('', dark)]
        if light != dark:
            variants.append(('-light', light))
            light_names.append(name)
        for suffix, text in variants:
            with open(os.path.join(WEB, f'{name}{suffix}.svg'), 'w', encoding='utf-8', newline='\n') as f:
                f.write(text)
    shutil.copyfile(os.path.join(OUT, 'LICENSE.md'), os.path.join(WEB, 'LICENSE.md'))
    print('With a light variant:', ' '.join(light_names))


def main():
    names = sorted(f[:-4] for f in os.listdir(SRC) if f.endswith('.svg'))
    web(names)
    if '--web' in sys.argv:
        return
    for stale in os.listdir(OUT):
        if stale.endswith('.bin') and stale[:-4] not in names:
            os.remove(os.path.join(OUT, stale))
    tmp = tempfile.mkdtemp(prefix='xlr8-file-icons-')
    try:
        svg_dir = os.path.join(tmp, 'svg')
        png_dir = os.path.join(tmp, 'png')
        os.makedirs(svg_dir)
        two = set()
        for name in names:
            with open(os.path.join(SRC, f'{name}.svg'), encoding='utf-8') as f:
                svg = f.read()
            dark, light = variant(svg, False), variant(svg, True)
            with open(os.path.join(svg_dir, f'{name}__dark.svg'), 'w', encoding='utf-8') as f:
                f.write(dark)
            if light != dark:
                two.add(name)
                with open(os.path.join(svg_dir, f'{name}__light.svg'), 'w', encoding='utf-8') as f:
                    f.write(light)

        render_js = os.path.join(tmp, 'render.mjs')
        with open(render_js, 'w', encoding='utf-8') as f:
            f.write(NODE_RENDER)
        pkg_json = os.path.abspath(os.path.join('scripts', 'package.json'))
        subprocess.run(['node', render_js, svg_dir, png_dir, str(SIDE), pkg_json], check=True)

        total_bytes = 0
        for name in names:
            kinds = ['dark', 'light'] if name in two else ['dark']
            images = [
                square(Image.open(os.path.join(png_dir, f'{name}__{kind}.png')).convert('RGBA'))
                for kind in kinds
            ]
            data = b'XLB1' + struct.pack('<HB', SIDE, len(images))
            data += b''.join(pack(image) for image in images)
            with open(os.path.join(OUT, f'{name}.bin'), 'wb') as f:
                f.write(data)
            total_bytes += len(data)
        print(f'Packed {len(names)} icons into {OUT} ({total_bytes / 1024:.1f} KB total)')
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == '__main__':
    main()
