#!/usr/bin/env python3
"""unicode/idna_tables.rs from what Windows printed for idn2622.c (#2622),
kept as testdata/idn2622-map-windows.txt. Run from the repository root:

    python3 scripts/gen-idna.py

The mapping of a code point is mostly its form KC in lower case, which OTW
has the tables of; kept are the lower-case pairs (CASE) and the code points
that map some other way (OTHER).
"""
import unicodedata

ROOT = 'crates/otw-win32-core/src/win32/'
SOURCE = ROOT + 'testdata/idn2622-map-windows.txt'
TARGET = ROOT + 'unicode/idna_tables.rs'


def text(units):
    data = b''.join(int(u, 16).to_bytes(2, 'little') for u in units.split(',') if u != '-')
    return [ord(c) for c in data.decode('utf-16-le', 'surrogatepass')]


def read():
    mapped, refused, removed, unassigned = {}, set(), set(), set()
    plain, taken = set(), set()
    for line in open(SOURCE):
        words = line.split()
        if not words or words[0] == '#':
            continue
        tag, first, last = words[0], int(words[1], 16), int(words[2], 16)
        for code in range(first, last + 1):
            if tag == 'b1':
                unassigned.add(code)
                continue
            what = words[3]
            if tag == 'm0':
                plain.add(code)
            elif tag == 'i':
                if what == '=61,62':
                    removed.add(code)
                elif what[0] == '=':
                    # Not refused: it fails alone for what it becomes (a
                    # dot, an @).
                    refused.discard(code)
                    taken.add(code)
                    if text(what[1:])[1:-1] != [code]:
                        mapped[code] = text(what[1:])[1:-1]
            elif what[0] == 'e':
                refused.add(code)
            elif what[0] == 'd':
                mapped[code] = [code + int(what[1:])]
            else:
                mapped[code] = text(what[1:])
    # Refused without flags, taken with IDN_ALLOW_UNASSIGNED: unassigned.
    unassigned_idn = plain - refused - taken
    only_idn = unassigned_idn - unassigned
    assert not unassigned - plain - refused, 'unassigned that IDN takes'
    assert not set(mapped) & unassigned, 'a mapped unassigned code point'
    return mapped, refused - removed, removed, unassigned, only_idn


def ranges(codes):
    out = []
    for code in sorted(codes):
        if out and out[-1][1] + 1 == code:
            out[-1][1] = code
        else:
            out.append([code, code])
    return out


def main():
    mapped, refused, removed, unassigned, only_idn = read()
    case = {}
    for code, to in mapped.items():
        if len(to) == 1 and unicodedata.normalize('NFKC', chr(code)) == chr(code):
            case[code] = to[0]
    for code in range(ord('A'), ord('Z') + 1):
        case[code] = code + 32

    def base(code):
        return [case.get(ord(c), ord(c)) for c in unicodedata.normalize('NFKC', chr(code))]

    other = {}
    for code in range(0x110000):
        if code in refused or code in removed or code in unassigned or 0xD800 <= code < 0xE000:
            continue
        # A-Z alone are left as they are: a text all ASCII is not mapped.
        want = mapped.get(code, [case.get(code, code)] if code < 128 else [code])
        if base(code) != want:
            other[code] = want

    runs = []  # [first, count, stride, delta]
    for code in sorted(case):
        delta = case[code] - code
        if runs:
            first, count, stride, d = runs[-1]
            step = code - (first + (count - 1) * stride)
            if d == delta and (step == stride or (count == 1 and step in (1, 2))):
                runs[-1] = [first, count + 1, step, d]
                continue
        runs.append([code, 1, 1, delta])

    out = ['//! Windows\' IDN tables (#2622), made by `scripts/gen-idna.py` from what',
           '//! Windows Server 2025 answered `idn2622.c` (GitHub Actions runs',
           '//! 52427711789 and 52428427132); do not edit. The behaviour is Microsoft\'s.',
           '']

    def table(name, doc, kind, rows):
        out.append('/// ' + doc)
        out.append('#[rustfmt::skip]')
        out.append(f'pub(super) static {name}: &[{kind}] = &[')
        line = '   '
        for row in rows:
            if len(line) + len(row) > 96:
                out.append(line)
                line = '   '
            line += ' ' + row + ','
        out.append(line)
        out.append('];')

    def pairs(codes):
        return [f'(0x{a:X}, 0x{b:X})' for a, b in ranges(codes)]

    table('UNASSIGNED', 'What NormalizationC|0x100 refuses: first and last.', '(u32, u32)', pairs(unassigned))
    table('UNASSIGNED_NAMES', 'What no name takes without IDN_ALLOW_UNASSIGNED besides.', '(u32, u32)',
          pairs(only_idn))
    table('REFUSED', 'What no name takes.', '(u32, u32)', pairs(refused))
    table('REMOVED', 'What a name loses.', '(u32, u32)', pairs(removed))
    table('CASE', 'Lower case: (first, how many, how far apart, to add).', '(u32, u16, u8, i32)',
          [f'(0x{f:X}, {c}, {s}, {d})' for f, c, s, d in runs])
    units, rows = [], []
    for code, to in sorted(other.items()):
        data = ''.join(chr(c) for c in to).encode('utf-16-le')
        rows.append(f'(0x{code:X}, {len(units)}, {len(data) // 2})')
        units += [int.from_bytes(data[i:i + 2], 'little') for i in range(0, len(data), 2)]
    table('OTHER', 'What maps some other way: (code point, place in UNITS, length).', '(u32, u16, u8)', rows)
    table('UNITS', 'The texts of OTHER.', 'u16', [f'0x{u:X}' for u in units])
    open(TARGET, 'w').write('\n'.join(out) + '\n')
    print(f'case runs {len(runs)}, other {len(other)}, units {len(units)}, unassigned {len(ranges(unassigned))}')


main()
