"""Packs the official tool logos (assets/brands/svg/) for the interface.

Run from the repository root: `python scripts/brands.py` (needs Pillow and
Node with @resvg/resvg-js: `npm i --no-save @resvg/resvg-js` in scripts/).

Each logo becomes assets/brands/<name>.bin: the logo at SIDE px, quantized
to at most COLORS colors with an alpha per pixel, in one or two variants
(for dark and for light backgrounds). The interface draws each color as a
layer of the one-channel glyph atlas (src/ui/brands.rs).

Format: `XLB1`, the side (u16 LE), the variant count (u8); per variant the
color count K (u8), K RGB triples, the run count (u32 LE) and the runs of
`(length u8, color index u8, alpha u8)` over the pixels, row by row.
"""

import os
import shutil
import struct
import subprocess
import tempfile
from PIL import Image

SVG = 'assets/brands/svg'
OUT = 'assets/brands'
SIDE = 128
COLORS = 24

# name: (for dark backgrounds, for light backgrounds or None, recolor or None)
# A recolor fills every pixel with one brand color (the official color of a
# logo the library only has in black and white).
BRANDS = {
    'claude': ('claude-ai-icon', None, None),
    'gemini': ('gemini', None, None),
    'openai': ('openai_dark', 'openai', None),
    'codex': ('codex_dark', 'codex_light', None),
    'opencode': ('opencode-dark', 'opencode', None),
    'copilot': ('copilot_dark', 'copilot_dark:#000000', None),
    'ollama': ('ollama_dark', 'ollama_light', None),
    'cursor': ('cursor_dark', 'cursor_light', None),
    'amp': ('amp', None, None),
    'qwen': ('qwen_dark', 'qwen_light', None),
    'antigravity': ('antigravity', None, None),
    'pnpm': ('pnpm_dark', 'pnpm', None),
    'npm': ('npm', None, None),
    'node': ('nodejs', None, None),
    'yarn': ('yarn', None, None),
    'bun': ('bun', None, None),
    'deno': ('deno_dark', 'deno', None),
    'python': ('python', None, None),
    'docker': ('docker', None, None),
    'git': ('git', None, None),
    'bash': ('bash_dark', 'bash', None),
    'powershell': ('powershell', None, None),
    'rust': ('rust_dark', 'rust', None),
    # Go Blue, the color of the Go logo (go.dev/brand).
    'go': ('golang', None, '#00ADD8'),
    'vite': ('vite', None, None),
    'windows': ('windows', None, None),
    # Editors and database engines (SPEC 39).
    'vscode': ('vscode', None, None),
    'zed': ('zed_dark', 'zed_light', None),
    'sublime': ('sublime', None, None),
    'intellij': ('intellij', None, None),
    'rustrover': ('rustrover', None, None),
    'webstorm': ('webstorm', None, None),
    'pycharm': ('pycharm', None, None),
    'goland': ('goland', None, None),
    'clion': ('clion', None, None),
    'windsurf': ('windsurf_dark', 'windsurf_light', None),
    'neovim': ('neovim', None, None),
    'vim': ('vim', None, None),
    'helix': ('helix', None, None),
    'sqlite': ('sqlite', None, None),
    'postgres': ('postgresql', None, None),
}

# Logos listed together: trimmed of their transparent margin and scaled so
# the longest side fills the canvas, or they would look uneven in a menu.
TRIMMED = {
    'vscode', 'zed', 'sublime', 'intellij', 'rustrover', 'webstorm',
    'pycharm', 'goland', 'clion', 'windsurf', 'neovim', 'vim', 'helix',
    'sqlite', 'postgres',
}
# Already packed before and shown in the same lists: only checked.
CHECKED = TRIMMED | {'cursor', 'antigravity'}
# How far the longest side may be from the canvas.
TOLERANCE = 0.05
# Trimmed logos are rendered larger first, so scaling never blurs them.
OVERSAMPLE = 4


def hex_rgb(text):
    v = int(text.lstrip('#'), 16)
    return (v >> 16, (v >> 8) & 0xFF, v & 0xFF)


def fit(im):
    im = im.crop(im.getchannel('A').getbbox())
    scale = SIDE / max(im.size)
    size = tuple(max(1, round(v * scale)) for v in im.size)
    return im.resize(size, Image.Resampling.LANCZOS)


def check_box(name, im):
    left, top, right, bottom = im.getchannel('A').getbbox()
    side = max(right - left, bottom - top)
    if abs(side - SIDE) > SIDE * TOLERANCE:
        raise SystemExit(f'{name}: longest side {side} px, expected {SIDE} within {TOLERANCE:.0%}')


def load(png_dir, spec, recolor, trim=False):
    name, _, color = spec.partition(':')
    im = Image.open(os.path.join(png_dir, name + '.png')).convert('RGBA')
    color = color or recolor
    if color:
        rgb = hex_rgb(color)
        alpha = im.getchannel('A')
        im = Image.new('RGBA', im.size, rgb + (255,))
        im.putalpha(alpha)
    if trim:
        im = fit(im)
    # Centered on a square canvas.
    canvas = Image.new('RGBA', (SIDE, SIDE), (0, 0, 0, 0))
    canvas.paste(im, ((SIDE - im.width) // 2, (SIDE - im.height) // 2), im)
    return canvas


def pack(im):
    alpha = im.getchannel('A')
    # Transparent pixels take the color of the opaque ones so they do not
    # use a palette slot.
    rgb = im.convert('RGB')
    solid = Image.new('RGB', im.size, rgb.getpixel(alpha.getbbox()[:2]) if alpha.getbbox() else (0, 0, 0))
    solid.paste(rgb, (0, 0), alpha.point(lambda a: 255 if a > 0 else 0))
    q = solid.quantize(colors=COLORS, method=Image.Quantize.MEDIANCUT,
                       dither=Image.Dither.NONE)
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
    tmp = tempfile.mkdtemp(prefix='xlr8-brands-')
    try:
        large = os.path.join(tmp, 'large')
        for out, side in ((tmp, SIDE), (large, SIDE * OVERSAMPLE)):
            subprocess.run(['node', 'scripts/brands-render.mjs', out, str(side)], check=True)
        for name, (dark, light, recolor) in BRANDS.items():
            trim = name in TRIMMED
            source = large if trim else tmp
            variants = [load(source, spec, recolor, trim) for spec in (dark, light) if spec]
            if name in CHECKED:
                for variant in variants:
                    check_box(name, variant)
            data = b'XLB1' + struct.pack('<HB', SIDE, len(variants))
            data += b''.join(pack(v) for v in variants)
            with open(os.path.join(OUT, name + '.bin'), 'wb') as f:
                f.write(data)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == '__main__':
    main()
