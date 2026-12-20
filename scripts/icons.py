"""Builds `assets/icons/lucide-subset.ttf`, the interface's icons.

Run from the repository root with the folder of `lucide-static`
(https://unpkg.com/lucide-static) unpacked:

    python scripts/icons.py <lucide-static folder>

Needs `fonttools` and `skia-pathops`. The glyphs are drawn from the package's
SVG files with a thinner stroke than its own font (1.5 of 24 instead of 2), and
keep its codepoints, so `src/ui/icons.rs` needs no change when it is rebuilt.
"""

import json
import os
import re
import sys
import xml.etree.ElementTree as ET

import pathops
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.subset import Options, Subsetter
from fontTools.svgLib.path import parse_path
from fontTools.ttLib import TTFont

OUT = os.path.join('assets', 'icons', 'lucide-subset.ttf')
SOURCE = os.path.join('src', 'ui', 'icons.rs')
STROKE = 1.5
BOX = 24.0


def names():
    """Lucide names of the icons, from the comments of `Icon::codepoint`."""
    text = open(SOURCE, encoding='utf-8').read()
    block = text[text.index('fn codepoint'):text.index('PROFILE_NAMES')]
    found = re.findall(r"'\\u\{([0-9A-F]+)\}',\s*// ([a-z0-9-]+)", block)
    if len(found) != block.count('Self::'):
        raise SystemExit('an icon of codepoint() has no Lucide name')
    return found


def number(node, key, default=0.0):
    return float(node.get(key, default))


def outline(path, node):
    """Adds the shape of an SVG element to `path`."""
    pen = path.getPen()
    tag = node.tag.split('}')[-1]
    if tag == 'path':
        parse_path(node.get('d'), pen)
    elif tag == 'line':
        pen.moveTo((number(node, 'x1'), number(node, 'y1')))
        pen.lineTo((number(node, 'x2'), number(node, 'y2')))
        pen.endPath()
    elif tag in ('polyline', 'polygon'):
        values = [float(v) for v in re.split(r'[\s,]+', node.get('points').strip())]
        points = list(zip(values[::2], values[1::2]))
        pen.moveTo(points[0])
        for point in points[1:]:
            pen.lineTo(point)
        pen.closePath() if tag == 'polygon' else pen.endPath()
    elif tag in ('circle', 'ellipse'):
        cx, cy = number(node, 'cx'), number(node, 'cy')
        rx = number(node, 'r', node.get('rx', 0))
        ry = number(node, 'r', node.get('ry', 0))
        parse_path(
            f'M{cx - rx} {cy}A{rx} {ry} 0 1 0 {cx + rx} {cy}A{rx} {ry} 0 1 0 {cx - rx} {cy}Z', pen)
    elif tag == 'rect':
        x, y = number(node, 'x'), number(node, 'y')
        w, h = number(node, 'width'), number(node, 'height')
        r = number(node, 'rx', node.get('ry', 0))
        parse_path(
            f'M{x + r} {y}H{x + w - r}A{r} {r} 0 0 1 {x + w} {y + r}V{y + h - r}'
            f'A{r} {r} 0 0 1 {x + w - r} {y + h}H{x + r}A{r} {r} 0 0 1 {x} {y + h - r}'
            f'V{y + r}A{r} {r} 0 0 1 {x + r} {y}Z' if r else f'M{x} {y}h{w}v{h}h{-w}Z', pen)
    else:
        raise SystemExit(f'unsupported element: {tag}')


def glyph(svg, scale, descent):
    shape = pathops.Path()
    for node in ET.parse(svg).getroot():
        part = pathops.Path()
        outline(part, node)
        part.stroke(STROKE, pathops.LineCap.ROUND_CAP, pathops.LineJoin.ROUND_JOIN, 4)
        part.convertConicsToQuads()
        part.draw(shape.getPen())
    shape.simplify(fix_winding=True)
    shape.convertConicsToQuads()
    pen = TTGlyphPen(None)
    # SVG grows downwards; TrueType fills clockwise, as the flip leaves it.
    flipped = TransformPen(
        Cu2QuPen(pen, max_err=1.0, reverse_direction=True),
        (scale, 0, 0, -scale, 0, BOX * scale + descent),
    )
    shape.draw(flipped)
    return pen.glyph()


def main():
    package = sys.argv[1]
    font = TTFont(os.path.join(package, 'font', 'lucide.ttf'))
    points = json.load(open(os.path.join(package, 'font', 'codepoints.json'), encoding='utf-8'))
    for table in ('GSUB', 'GPOS', 'GDEF'):
        if table in font:
            del font[table]
    upem = font['head'].unitsPerEm
    descent = font['hhea'].descent
    cmap = font.getBestCmap()
    wanted = names()
    for code, name in wanted:
        if points[name] != int(code, 16):
            raise SystemExit(f'{name}: Lucide has U+{points[name]:04X}, icons.rs U+{code}')
        svg = os.path.join(package, 'icons', f'{name}.svg')
        glyph_name = cmap[int(code, 16)]
        shape = glyph(svg, upem / BOX, descent)
        shape.recalcBounds(font['glyf'])
        font['glyf'][glyph_name] = shape
        font['hmtx'][glyph_name] = (upem, shape.xMin)
    subsetter = Subsetter(options=Options())
    subsetter.populate(unicodes=[int(code, 16) for code, _ in wanted])
    subsetter.subset(font)
    font.save(OUT)
    print(f'{len(wanted)} icons, {os.path.getsize(OUT) / 1024:.1f} KB')


if __name__ == '__main__':
    main()
