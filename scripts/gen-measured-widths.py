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

Kerning (#1420, the `pairs` rounds): per face, the amount DrawTextW kerns
each pair of characters by at an em of 2048 (the design units), where it
is not 0; at every other measured em DrawTextW's amount is that scaled
and rounded (floor(amount * em / 2048 + 0.5)), which this checks. Tahoma
and Segoe UI Italic are not kerned (no pairs).

Courier New and Times New Roman (#1432, `width1377.exe 1432`, its main,
`dt`, `pairs` and `pairs greek` rounds as the four more arguments): the
same, at every em from 6 to 64, in files of their own (FACES1432).

Microsoft Sans Serif (#1261, `width1377.exe 1261`, all its rounds but
`cells`, as main.txt, dt.txt, weights.txt, pairs.txt, greek.txt,
controls.txt, comboex.txt and big.txt in a folder): the one face it is, over Liberation Sans, at
every em from 6 to 64 and at 72, 80, 96 and 128, and checks of what
`measured.rs` makes of it: bold, italic and MS Shell Dlg.

usage: scripts/gen-measured-widths.py 1261 FOLDER
  writes measured_data_sans.rs, testdata/width1261-windows.txt and big1261-windows.txt, and the
  `controls` and `comboex` lines in crates/otw-win32-core/src/win32/controls/testdata/ and
  crates/otw-win32-comctl/src/win32/testdata/controls1261-windows.txt
usage: scripts/gen-measured-widths.py RAW.txt RAW-dt.txt RAW-pairs.txt RAW-greek.txt
         [RAW1432.txt RAW1432-dt.txt RAW1432-pairs.txt RAW1432-greek.txt]
  writes crates/otw-win32-core/src/win32/ttfont/measured_data.rs,
  crates/otw-win32-core/src/win32/ttfont/measured_kern_data.rs and
  crates/otw-win32-core/src/win32/ttfont/testdata/width1377-windows.txt;
  with the #1432 outputs also measured_data_mono.rs, measured_data_serif.rs,
  measured_kern_serif.rs and testdata/width1432-windows.txt
"""
import os
import sys
import unicodedata

from fontTools.ttLib import TTFont

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, 'crates/otw-win32-core/src/win32/ttfont/measured_data.rs')
KERN = os.path.join(ROOT, 'crates/otw-win32-core/src/win32/ttfont/measured_kern_data.rs')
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
# Courier New and Times New Roman (#1432, `width1377.exe 1432`), each in a
# file of its own (a source file's length is limited): (the file, the
# kerning's file or None where the faces do not kern, the faces).
FACES1432 = [
    ('measured_data_mono.rs', None, [
        ('"Courier New" weight 400 italic 0', 'Courier New', False, False, 'LiberationMono-Regular.ttf'),
        ('"Courier New" weight 700 italic 0', 'Courier New', True, False, 'LiberationMono-Bold.ttf'),
        ('"Courier New" weight 400 italic 1', 'Courier New', False, True, 'LiberationMono-Italic.ttf'),
        ('"Courier New" weight 700 italic 1', 'Courier New', True, True, 'LiberationMono-BoldItalic.ttf'),
    ]),
    ('measured_data_serif.rs', 'measured_kern_serif.rs', [
        ('"Times New Roman" weight 400 italic 0', 'Times New Roman', False, False, 'LiberationSerif-Regular.ttf'),
        ('"Times New Roman" weight 700 italic 0', 'Times New Roman', True, False, 'LiberationSerif-Bold.ttf'),
        ('"Times New Roman" weight 400 italic 1', 'Times New Roman', False, True, 'LiberationSerif-Italic.ttf'),
        ('"Times New Roman" weight 700 italic 1', 'Times New Roman', True, True, 'LiberationSerif-BoldItalic.ttf'),
    ]),
]
KEPT1432 = os.path.join(ROOT, 'crates/otw-win32-core/src/win32/ttfont/testdata/width1432-windows.txt')
# The heights whose widths the kept test data has (all heights' TEXTMETRIC
# and extents are kept).
KEPT_WIDTHS = (-11, -12, -16, -20)
# Microsoft Sans Serif (#1261): one face, which Windows slants and
# emboldens; Liberation Sans has 90 of its 95 ASCII design advances (Wine's
# Tahoma, which stood in for it before, none).
FACES1261 = [('"Microsoft Sans Serif" weight 400 italic 0', 'Microsoft Sans Serif', False, False, 'LiberationSans-Regular.ttf')]
RUN1261 = '52391317710'
KEPT1261 = os.path.join(ROOT, 'crates/otw-win32-core/src/win32/ttfont/testdata/width1261-windows.txt')
RUN_BIG1261 = '52399516842'
KEPT_BIG1261 = os.path.join(ROOT, 'crates/otw-win32-core/src/win32/ttfont/testdata/big1261-windows.txt')
# (8 points at 100, 125 and 150 %, the em MS Shell Dlg has none of, and one
# where bold's narrow letters are not a pixel wider.)
KEPT_WIDTHS1261 = (-11, -12, -13, -16, -53)
CONTROLS1261 = [
    ('controls', RUN1261, ('units', 'edit'), os.path.join(ROOT, 'crates/otw-win32-core/src/win32/controls/testdata/controls1261-windows.txt')),
    ('controls', RUN1261, ('bar',), os.path.join(ROOT, 'crates/otw-win32-comctl/src/win32/testdata/controls1261-windows.txt')),
    ('comboex', '52398119263', ('ex',), os.path.join(ROOT, 'crates/otw-win32-core/src/win32/controls/testdata/comboex1261-windows.txt')),
]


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


def parse_pairs(paths):
    """{pf line: {em: {(first, second): amount}}} from the `pairs` rounds."""
    faces, cur, em = {}, None, None
    for path in paths:
        for line in open(path, encoding='utf-8'):
            line = line.rstrip('\r\n')
            if line.startswith('pf '):
                cur = faces.setdefault(line[3:], {})
            elif line.startswith('ph '):
                p = line.split()
                em = -int(p[1])
                assert p[5] == '0', line
                cur.setdefault(em, {})
            elif line.startswith('p '):
                first, rest = line[2:].split(':')
                for item in rest.split():
                    second, amount = item.split('=')
                    key = (int(first, 16), int(second, 16))
                    # A combining mark (U+0483..U+0489) is not kerned:
                    # its ink makes the pair wider or narrower.
                    if any(unicodedata.category(chr(c)) in ('Mn', 'Me') for c in key):
                        continue
                    assert cur[em].get(key, int(amount)) == int(amount), (line, key)
                    cur[em][key] = int(amount)
    return faces


def kerning(measured, key, cps, upem):
    """The face's pairs of characters it and its stand-in have, in design
    units, checked against every measured em."""
    sizes = measured.get(key)
    if sizes is None:
        return []
    design = sizes[upem]
    for em, amounts in sizes.items():
        for pair in set(amounts) | set(design):
            # (Greek and Cyrillic are measured at 16, 24 and 2048 alone.)
            if em not in (16, 24, upem) and any(0x370 <= c < 0x530 for c in pair):
                continue
            want = (2 * design.get(pair, 0) * em + upem) // (2 * upem)
            assert amounts.get(pair, 0) == want, (key, em, pair)
    index = {cp: i for i, cp in enumerate(cps)}
    out = []
    for (a, b), v in sorted(design.items()):
        if a in index and b in index:
            assert index[a] < 2048 and index[b] < 2048 and -512 <= v < 512, (key, a, b, v)
            out.append(index[a] << 21 | index[b] << 10 | (v + 512))
    return out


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


def build(faces, measured, face_list):
    """Each face's (family, bold, italic, upem, runs, design, sizes,
    kerning) and the number of widths kept."""
    out = []
    total = 0
    for key, family, bold, italic, file in face_list:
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
                # (More than an entry holds: Microsoft Sans Serif's '~' at an
                # em of 40 is 10 less. Two entries, which add up.)
                while delta:
                    part = max(-8, min(7, delta))
                    deltas.append(index[cp] << 4 | (part + 8))
                    delta -= part
            total += len(deltas)
            sizes.append((ppem, ascent, descent, external, average, maximum, deltas))
        kern = kerning(measured, key, cps, upem)
        out.append((family, bold, italic, upem, runs(cps), [f['design'][cp] for cp in cps], sizes, kern))
    return out, total


def faces_source(out, kerning):
    """`FACES`' lines; `kerning(at, kern)`: a face's `kerning:` value."""
    src = ['pub(super) const FACES: [F; %d] = [' % len(out)]
    for at, (family, bold, italic, upem, rs, design, sizes, kern) in enumerate(out):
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
        src.append('        kerning: %s,' % kerning(at, kern))
        src.append('    },')
    src.append('];')
    return src


def write(path, src):
    open(path, 'w').write('\n'.join(src) + '\n')
    # (No source file over 3000 lines; these stay well under.)
    assert len(src) < 2500, (path, len(src))


def kern_source(out, head):
    """`KERNING`'s lines: each face's pairs, in `out`'s order."""
    src = head + ['', 'pub(super) const KERNING: [&[u32]; %d] = [' % len(out)]
    for family, bold, italic, upem, rs, design, sizes, kern in out:
        if kern:
            src.append('    &[')
            src.append(wrap([str(k) for k in kern], '        '))
            src.append('    ],')
        else:
            src.append('    &[],')
    src.append('];')
    return src


def keep(path, head, faces, dt, widths=KEPT_WIDTHS):
    """The replay's lines: every face's font and cell lines, each height's
    TEXTMETRIC and extents, the widths at `widths`, DrawText's lines."""
    kept = list(head)
    for key, f in faces.items():
        kept.append(f['line'])
        kept.extend(f['cell'])
        for h in sorted(f['tm'], reverse=True):
            kept.append(f['tm'][h][0])
            if h in widths:
                kept.extend(f['wl'][h])
            kept.extend(f['x'][h])
    for line in open(dt, encoding='utf-8'):
        line = line.rstrip('\n')
        if line.startswith('font '):
            kept.append('dt ' + line)
        elif line.startswith('d '):
            kept.append(line)
    open(path, 'w').write('\n'.join(kept) + '\n')


def big_source(path, main):
    """`big`: DESIGN, CELLS and the replay's lines, the ems and cell heights
    the main round has not; every em the main round has is the same there."""
    tms = {}
    for line in open(path, encoding='utf-8'):
        kind, height, _, *tm = line.split()
        tms[kind, int(height)] = [int(n) for n in tm]
    for h, (_, tm) in main['tm'].items():
        assert tms['em', -h] == tm[:7], (h, tm)
    _, ascent, descent, _, external, average, greatest = tms['em', 2048]
    # The average and greatest widths are those scaled at every em, and
    # there is no external leading; so are the cells but by a table's or two
    # pixels, and exactly from an em of 256.
    scaled = lambda units, em: (units * em * 2 + 2048) // 4096
    for em in range(2, 301):
        tm = tms['em', em]
        assert tm[4:] == [external, scaled(average, em), scaled(greatest, em)] and external == 0, (em, tm)
        assert 8 <= em <= 255 or tm[1:3] == [scaled(ascent, em), scaled(descent, em)], (em, tm)
    with open(KEPT_BIG1261, 'w') as kept:
        kept.write('# scripts/windows-oracle/width1377.c 1261 big on Windows Server 2025 (run %s): Microsoft Sans Serif;\n' % RUN_BIG1261)
        kept.write('# the ems and cell heights width1261-windows.txt has not, kept by scripts/gen-measured-widths.py.\n')
        for (kind, height), tm in tms.items():
            if height < 6 or height > (64 if kind == 'em' else 60):
                kept.write('%s %d tm %s\n' % (kind, height, ' '.join(map(str, tm))))
    src = [
        "/// TEXTMETRIC's ascent, descent, average and greatest width at an em of",
        '/// 2048 pixels, its units per em (`width1377.exe 1261 big`, run %s).' % RUN_BIG1261,
        'pub(super) const DESIGN: Design = Design { cell: (%d.0, %d.0), average: %d, greatest: %d.0 };' % (ascent, descent, average, greatest),
        '',
        "/// TEXTMETRIC's ascent and descent at each em from 8 to 255 (the same",
        '/// run); the design ones scaled and rounded at every other.',
        '#[rustfmt::skip]',
        'pub(super) const CELLS: [(u8, u8); 248] = [',
    ]
    cells = ['(%d, %d)' % tuple(tms['em', em][1:3]) for em in range(8, 256)]
    src += ['    %s,' % ', '.join(cells[at:at + 12]) for at in range(0, len(cells), 12)]
    return src + ['];', '']


def main1261(folder):
    """Microsoft Sans Serif's file and the replays' lines (#1261)."""
    at = lambda name: os.path.join(folder, name)
    faces = parse(at('main.txt'))
    regular = faces[FACES1261[0][0]]
    # What measured.rs makes of the one face: italic is the same widths and
    # cells; from 600 it is a pixel wider, but i, j, l and the letters built
    # on them (467 units, not U+0457) at three ems, which are the design's.
    narrow = {cp for cp, d in regular['design'].items() if d == 467 and cp != 0x0457}
    for key, f in faces.items():
        if 'Microsoft Sans Serif' not in key:
            continue
        bold = 'weight 700' in key
        for h, widths in regular['w'].items():
            tm = list(regular['tm'][h][1])
            if bold:
                tm[5] += 1
                tm[6] += 1
            assert f['tm'][h][1] == tm, (key, h)
            for cp, w in widths.items():
                if bold and w:
                    w = (467 * -h * 2 + 2048) // 4096 if h in (-53, -60, -128) and cp in narrow else w + 1
                assert f['w'][h][cp] == w, (key, h, cp)
    # MS Shell Dlg is it, at the ems of 11 for 9 to 12 and of 13 for 13 to 15.
    for weight in (400, 700):
        shell, sans = (faces['"%s" weight %d italic 0' % (name, weight)] for name in ('MS Shell Dlg', 'Microsoft Sans Serif'))
        for h in shell['w']:
            em = -11 if -12 <= h <= -9 else -13 if -15 <= h <= -13 else h
            assert (shell['w'][h], shell['tm'][h][1]) == (sans['w'][em], sans['tm'][em][1]), (weight, h)
    # No pair is kerned.
    assert not any(line.startswith('p ') for name in ('pairs.txt', 'greek.txt') for line in open(at(name), encoding='utf-8'))

    out, total = build(faces, {}, FACES1261)
    src = [
        '//! Advance widths and cells GDI gives Microsoft Sans Serif (#1261):',
        '//! generated by scripts/gen-measured-widths.py; do not edit by hand.',
        '//!',
        "//! Measured numbers only, as `measured_data`'s: GetCharWidth32W,",
        "//! TEXTMETRICW and the face's design advances (GetGlyphOutlineW,",
        '//! GGO_METRICS | GGO_UNHINTED at an em of its units per em) as',
        '//! scripts/windows-oracle/width1377.c (`width1377.exe 1261`) printed them',
        '//! on Windows Server 2025 (10.0.26100, 96 dpi; run %s). The' % RUN1261,
        "//! face is Microsoft's font; no part of the font itself is here: no font",
        '//! file, outline, bitmap, name or table of the font. Kept: the characters',
        "//! of the blocks `measured_data` has that both the face and Liberation Sans,",
        '//! standing in for it in OTW, have; per size (an em of 6 to 64, 72, 80, 96',
        "//! and 128 pixels) TEXTMETRIC's ascent and descent, the external leading,",
        '//! the average and greatest widths, and the widths that are not the design',
        '//! advance scaled and rounded, each as (index << 4 | width - scaled + 8),',
        "//! the index into the face's characters (`runs`, ascending).",
        '//!',
        '//! DrawTextW does not kern it (the `pairs` rounds: no pair of characters',
        '//! at any em is other than its two widths).',
        '',
        'use super::{Design, MeasuredFace as F, MeasuredSize as S};',
        '',
    ] + big_source(at('big.txt'), faces[FACES1261[0][0]]) + faces_source(out, lambda at, kern: '&[]')
    write(os.path.join(os.path.dirname(OUT), 'measured_data_sans.rs'), src)
    head = '# scripts/windows-oracle/width1377.c 1261%s on Windows Server 2025 (run %s)%s'
    keep(KEPT1261, [head % ('', RUN1261, ', lfQuality DEFAULT'), '# (the other qualities measure the same); trimmed by scripts/gen-measured-widths.py.'],
         faces, at('dt.txt'), KEPT_WIDTHS1261)
    for name, run, words, path in CONTROLS1261:
        os.makedirs(os.path.dirname(path), exist_ok=True)
        lines = [line.rstrip() for line in open(at(name + '.txt'), encoding='utf-8') if line.split(' ')[0] in words]
        open(path, 'w').write('\n'.join([head % (' ' + name, run, '; kept by scripts/gen-measured-widths.py.')] + lines) + '\n')
    print('Microsoft Sans Serif: characters %d, widths kept %d' % (len(out[0][5]), total), file=sys.stderr)


def main():
    if len(sys.argv) == 3 and sys.argv[1] == '1261':
        return main1261(sys.argv[2])
    if len(sys.argv) not in (5, 9):
        sys.exit(__doc__)
    raw, dt = sys.argv[1], sys.argv[2]
    faces = parse(raw)
    measured = parse_pairs(sys.argv[3:5])
    out, total = build(faces, measured, FACES)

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
        '//!',
        "//! Kerning (#1420): the amount DrawTextW kerns a pair of those characters",
        '//! by at an em of 2048 pixels (the design units) where it is not 0, as',
        "//! (first << 21 | second << 10 | amount + 512), the characters' indices,",
        '//! ascending; at the other ems it measured (11 to',
        "//! 16, 20, 24 and 32) DrawTextW's amount is that scaled and rounded. The",
        "//! pairs of U+0020..U+007E, U+00A0..U+017F and common punctuation, and in",
        '//! Arial Greek and Cyrillic too (runs 51130964215 and 51131604575, the',
        "//! probe's `pairs` rounds). Tahoma and Segoe UI Italic: none, DrawTextW",
        '//! does not kern them.',
        '',
        'use super::measured_kern_data::KERNING as K;',
        'use super::{MeasuredFace as F, MeasuredSize as S};',
        '',
    ] + faces_source(out, lambda at, kern: 'K[%d]' % at)
    write(OUT, src)

    # The kerning in a file of its own (a source file's length is limited).
    write(KERN, kern_source(out, [
        '//! The pairs DrawTextW kerns in Segoe UI and Arial (#1420), a face of',
        "//! `measured_data::FACES` each, in its order: generated by",
        '//! scripts/gen-measured-widths.py; do not edit by hand. What the numbers',
        "//! are and where they are from: `measured_data`'s header.",
    ]))

    keep(KEPT, ['# scripts/windows-oracle/width1377.c on Windows Server 2025 (run 51095670253, `dt`: 51096347012),',
                '# lfQuality DEFAULT (the other qualities measure the same); trimmed by scripts/gen-measured-widths.py.'], faces, dt)
    print('faces %d, characters %d, widths kept %d, kerning pairs %d, %d bytes of source' % (len(out), sum(len(o[5]) for o in out), total, sum(len(o[7]) for o in out), os.path.getsize(OUT) + os.path.getsize(KERN)), file=sys.stderr)
    if len(sys.argv) == 9:
        main1432(*sys.argv[5:9])


def main1432(raw, dt, pairs, greek):
    """Courier New's and Times New Roman's files (#1432)."""
    faces = parse(raw)
    measured = parse_pairs([pairs, greek])
    here = os.path.dirname(OUT)
    for name, kern_name, face_list in FACES1432:
        out, total = build(faces, measured, face_list)
        family = face_list[0][1]
        kerned = any(o[7] for o in out)
        assert kerned == (kern_name is not None), family
        src = [
            '//! Advance widths and cells GDI gives %s (#1432): generated by' % family,
            '//! scripts/gen-measured-widths.py; do not edit by hand.',
            '//!',
            "//! Measured numbers only, as `measured_data`'s: GetCharWidth32W,",
            "//! TEXTMETRICW and each face's design advances (GetGlyphOutlineW,",
            '//! GGO_METRICS | GGO_UNHINTED at an em of its units per em) as',
            '//! scripts/windows-oracle/width1377.c (`width1377.exe 1432`) printed them',
            '//! on Windows Server 2025 (10.0.26100, 96 dpi; run 51157945555). The',
            "//! faces are Microsoft's fonts (their designs are Monotype's); no part of",
            '//! the fonts themselves is here: no font file, outline, bitmap, name or',
            '//! table of the fonts. Kept: the characters of the blocks',
            "//! `measured_data` has that both the face and the font standing in for it",
            "//! in OTW have; per size (an em of 6 to 64 pixels) TEXTMETRIC's ascent and",
            '//! descent, the external leading, the average and greatest widths, and the',
            '//! widths that are not the design advance scaled and rounded, each as',
            "//! (index << 4 | width - scaled + 8), the index into the face's",
            '//! characters (`runs`, ascending).',
        ]
        if kerned:
            src += [
                '//!',
                "//! Kerning: `%s`, as `measured_data`'s (the probe's `pairs` and" % kern_name[:-3],
                "//! `pairs greek` rounds, every face's Greek and Cyrillic too).",
                '',
                'use super::%s::KERNING as K;' % kern_name[:-3],
            ]
        else:
            src += [
                '//!',
                '//! DrawTextW does not kern them (the `pairs` rounds: no pair of',
                '//! characters in any face at any em is other than its two widths).',
                '',
            ]
        src += ['use super::{MeasuredFace as F, MeasuredSize as S};', '']
        src += faces_source(out, (lambda at, kern: 'K[%d]' % at) if kerned else (lambda at, kern: '&[]'))
        write(os.path.join(here, name), src)
        if kerned:
            write(os.path.join(here, kern_name), kern_source(out, [
                '//! The pairs DrawTextW kerns in %s (#1432), a face of' % family,
                "//! `%s::FACES` each, in its order: generated by" % name[:-3],
                '//! scripts/gen-measured-widths.py; do not edit by hand. What the numbers',
                "//! are and where they are from: `%s`'s header." % name[:-3],
            ]))
        print('%s: faces %d, characters %d, widths kept %d, kerning pairs %d' % (family, len(out), sum(len(o[5]) for o in out), total, sum(len(o[7]) for o in out)), file=sys.stderr)
    keep(KEPT1432, ['# scripts/windows-oracle/width1377.c 1432 on Windows Server 2025 (run 51157945555), lfQuality DEFAULT',
                    '# (the other qualities measure the same); trimmed by scripts/gen-measured-widths.py.'], faces, dt)


if __name__ == '__main__':
    main()
