#!/usr/bin/env python3
"""Generate crates/otw-win32-core/src/win32/ttfont/measured_data.rs (#1377)
and its replay's test data from scripts/windows-oracle/width1377.c's output.

The probe prints, for Segoe UI, Tahoma and Arial (each face asked for by
name, weight and italic) at lfHeight -6..-36, -40 and -48, TEXTMETRIC and
GetCharWidth32W of the characters each face has in the Latin, Greek,
Cyrillic and punctuation blocks, and each face's design advances
(GGO_METRICS | GGO_UNHINTED at an em of its units per em). This keeps, per
face, only the characters the font standing in for it in OTW has
(Selawik, Wine's Tahoma, Liberation Sans: fonts/, read with fontTools):
their design advances, and per size the cell, the external leading, the
average and greatest widths and the widths that are not the design
advance scaled and rounded, as (index << 4 | width - scaled + 8).

Only measured numbers: no outlines, bitmaps, names or other data of the
fonts. The raw output is not in the repository (the probe's notes say how
to make it again).

usage: scripts/gen-measured-widths.py RAW.txt RAW-dt.txt
  writes crates/otw-win32-core/src/win32/ttfont/measured_data.rs and
  crates/otw-win32-core/src/win32/ttfont/testdata/width1377-windows.txt
"""
import os
import sys

from fontTools.ttLib import TTFont

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, 'crates/otw-win32-core/src/win32/ttfont/measured_data.rs')
KEPT = os.path.join(ROOT, 'crates/otw-win32-core/src/win32/ttfont/testdata/width1377-windows.txt')

# The faces the table has: (the probe's font line's start, family, bold,
# italic, the file OTW realizes for it). "Segoe UI" of weight 600 is the
# regular face emboldened on Windows: not a face of its own here.
FACES = [
    ('"Segoe UI" weight 400 italic 0', 'Segoe UI', False, False, 'selawk.ttf'),
    ('"Segoe UI" weight 700 italic 0', 'Segoe UI', True, False, 'selawkb.ttf'),
    ('"Segoe UI" weight 400 italic 1', 'Segoe UI', False, True, 'selawk.ttf'),
    ('"Segoe UI" weight 700 italic 1', 'Segoe UI', True, True, 'selawkb.ttf'),
    ('"Segoe UI Semibold" weight 400 italic 0', 'Segoe UI Semibold', False, False, 'selawksb.ttf'),
    ('"Tahoma" weight 400 italic 0', 'Tahoma', False, False, 'tahoma.ttf'),
    ('"Tahoma" weight 700 italic 0', 'Tahoma', True, False, 'tahomabd.ttf'),
    ('"Arial" weight 400 italic 0', 'Arial', False, False, 'LiberationSans-Regular.ttf'),
    ('"Arial" weight 700 italic 0', 'Arial', True, False, 'LiberationSans-Bold.ttf'),
    ('"Arial" weight 400 italic 1', 'Arial', False, True, 'LiberationSans-Italic.ttf'),
    ('"Arial" weight 700 italic 1', 'Arial', True, True, 'LiberationSans-BoldItalic.ttf'),
]
# The heights whose widths the kept test data has (all heights' TEXTMETRIC
# and extents are kept).
KEPT_WIDTHS = (-11, -12, -16, -20)


def parse(path):
    """{font line start: {'line', 'design': {cp: adv}, 'em', 'tm': {h: [...]}, 'w': {h: {cp: w}}}}"""
    faces, cur, h = {}, None, None
    for line in open(path, encoding='utf-8'):
        line = line.rstrip('\n')
        if line.startswith('font '):
            key = line[5:].split(':')[0]
            parts = line.split()
            cur = {'line': line, 'design': {}, 'em': int(parts[parts.index('em') + 1]), 'tm': {}, 'w': {}, 'cell': [], 'x': {}}
            faces[key] = cur
        elif line.startswith('design '):
            start, rest = line[7:].split(':')
            for i, v in enumerate(rest.split()):
                if v != '-':
                    cur['design'][int(start, 16) + i] = int(v)
        elif line.startswith('cell '):
            cur['cell'].append(line)
        elif line.startswith('h '):
            p = line.split()
            h = int(p[1]) if p[3] == '0' else None
            if h is not None:
                cur['tm'][h] = (line, list(map(int, p[5:])))
                cur['w'][h] = {}
                cur['wl'] = cur.get('wl', {})
                cur['wl'][h] = []
                cur['x'][h] = []
        elif h is None:
            continue
        elif line.startswith('w '):
            cur['wl'][h].append(line)
            start, rest = line[2:].split(':')
            for i, v in enumerate(rest.split()):
                if v != '-':
                    cur['w'][h][int(start, 16) + i] = int(v)
        elif line.startswith('x '):
            cur['x'][h].append(line)
    return faces


def runs(cps):
    out = []
    for cp in cps:
        if out and out[-1][0] + out[-1][1] == cp:
            out[-1][1] += 1
        else:
            out.append([cp, 1])
    return out


def wrap(items, indent, width=140):
    lines, line = [], indent
    for item in items:
        if len(line) + len(item) + 2 > width and line.strip():
            lines.append(line.rstrip())
            line = indent
        line += item + ', '
    if line.strip():
        lines.append(line.rstrip())
    return '\n'.join(lines)


def main():
    raw, dt = sys.argv[1], sys.argv[2]
    faces = parse(raw)
    out = []
    total = 0
    for key, family, bold, italic, file in FACES:
        f = faces[key]
        font = TTFont(os.path.join(ROOT, 'fonts', file))
        cmap = font.getBestCmap()
        cps = sorted(cp for cp in f['design'] if cp in cmap)
        index = {cp: i for i, cp in enumerate(cps)}
        upem = f['em']
        sizes = []
        for h in sorted(f['tm'], reverse=True):
            ppem = -h
            tm = f['tm'][h][1]
            height, ascent, descent, internal, external, average, maximum = tm[:7]
            assert height - internal == ppem, (key, h, tm)
            deltas = []
            for cp in cps:
                w = f['w'][h][cp]
                d = f['design'][cp]
                delta = w - (d * ppem * 2 + upem) // (2 * upem)
                if delta:
                    assert -8 <= delta <= 7, (key, h, cp, delta)
                    deltas.append(index[cp] << 4 | (delta + 8))
            total += len(deltas)
            sizes.append((ppem, ascent, descent, external, average, maximum, deltas))
        out.append((family, bold, italic, upem, runs(cps), [f['design'][cp] for cp in cps], sizes))

    src = [
        '//! Advance widths and cells GDI gives Segoe UI, Tahoma and Arial (#1377):',
        '//! generated by scripts/gen-measured-widths.py; do not edit by hand.',
        '//!',
        "//! Measured numbers only: GetCharWidth32W, TEXTMETRICW and each face's",
        '//! design advances (GetGlyphOutlineW, GGO_METRICS | GGO_UNHINTED at an em',
        '//! of its units per em) as scripts/windows-oracle/width1377.c printed them',
        '//! on Windows Server 2025 (10.0.26100, 96 dpi; run 51095670253). The',
        "//! faces are Microsoft's fonts (Arial's design is Monotype's); no part of",
        '//! the fonts themselves is here, no outline, bitmap or name. Kept: the characters',
        "//! of U+0020..U+024F, Greek, Cyrillic, Latin Extended Additional, general",
        '//! punctuation, currency symbols, letterlike symbols and the Latin',
        '//! ligatures that both the face and the font standing in for it in OTW',
        "//! have; per size (an em of 6 to 36, 40 and 48 pixels) the cell's ascent",
        '//! and descent, the external leading, the average and greatest widths, and',
        '//! the widths that are not the design advance scaled and rounded, each as',
        '//! (index << 4 | width - scaled + 8), the index into the face\'s',
        '//! characters (`runs`, ascending).',
        '',
        'use super::{MeasuredFace as F, MeasuredSize as S};',
        '',
        'pub(super) const FACES: [F; %d] = [' % len(out),
    ]
    for family, bold, italic, upem, rs, design, sizes in out:
        src.append('    F {')
        src.append('        family: "%s",' % family)
        src.append('        bold: %s,' % ('true' if bold else 'false'))
        src.append('        italic: %s,' % ('true' if italic else 'false'))
        src.append('        upem: %d,' % upem)
        src.append('        runs: &[')
        src.append(wrap(['(0x%04X, %d)' % (a, n) for a, n in rs], '            '))
        src.append('        ],')
        src.append('        design: &[')
        src.append(wrap([str(d) for d in design], '            '))
        src.append('        ],')
        src.append('        sizes: &[')
        for ppem, ascent, descent, external, average, maximum, deltas in sizes:
            head = 'S { ppem: %d, cell: (%d, %d), external: %d, average: %d, max: %d, widths: &[' % (ppem, ascent, descent, external, average, maximum)
            if not deltas:
                src.append('            ' + head + '] },')
            else:
                src.append('            ' + head)
                src.append(wrap([str(d) for d in deltas], '                '))
                src.append('            ] },')
        src.append('        ],')
        src.append('    },')
    src.append('];')
    open(OUT, 'w').write('\n'.join(src) + '\n')

    # The replay's lines: every face's font and cell lines, each height's
    # TEXTMETRIC and extents, the widths at KEPT_WIDTHS, DrawText's lines.
    kept = ['# scripts/windows-oracle/width1377.c on Windows Server 2025 (run 51095670253, `dt`: 51096347012),',
            '# lfQuality DEFAULT (the other qualities measure the same); trimmed by scripts/gen-measured-widths.py.']
    for key, f in faces.items():
        kept.append(f['line'])
        kept.extend(f['cell'])
        for h in sorted(f['tm'], reverse=True):
            kept.append(f['tm'][h][0])
            if h in KEPT_WIDTHS:
                kept.extend(f['wl'][h])
            kept.extend(f['x'][h])
    for line in open(dt, encoding='utf-8'):
        line = line.rstrip('\n')
        if line.startswith('font '):
            kept.append('dt ' + line)
        elif line.startswith('d '):
            kept.append(line)
    open(KEPT, 'w').write('\n'.join(kept) + '\n')
    print('faces %d, characters %d, widths kept %d, %d bytes of source' % (len(out), sum(len(o[5]) for o in out), total, os.path.getsize(OUT)), file=sys.stderr)


if __name__ == '__main__':
    main()
