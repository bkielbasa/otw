#!/usr/bin/env python3
"""Generate crates/otw-win32-core/src/win32/unicode/dbcs_tables.rs and
dbcs_tables/cpNNN.rs (one file per code page, so that none is thousands
of lines; dbcs_tables.rs says how they were measured and re-exports
them): the double-byte code pages 932 (Japanese, Shift-JIS), 936 (Simplified
Chinese, GBK), 949 (Korean) and 950 (Traditional Chinese, Big5) as real
Windows converts them (#934), and the single-byte code pages named with
--single (1253, Greek: #915).

    scripts/gen-dbcs.py --dir MEASURED [--single 1253 ...] [--out FILE] [--check]

FILE is dbcs_tables.rs; the code pages' files go in the folder of its
name beside it. --check writes nothing and fails if a file differs from
what would be written (the committed files were made with --single 1253).

The tables are measurements, not a copy of anybody's file: the
windows-oracle workflow (scripts/windows-oracle/notes/oemfit.md, oemfit.py
there) calls, on a GitHub Actions Windows runner and for each code page,

- GetCPInfoExW (the lead-byte ranges, the default characters),
- MultiByteToWideChar for every single byte and for every lead byte with
  every second byte, with no flags, with MB_ERR_INVALID_CHARS and with
  MB_COMPOSITE,
- WideCharToMultiByte for every BMP code point, with best fit on and
  with WC_NO_BEST_FIT_CHARS.

MEASURED is that run's `oemfit` folder (meta.txt and cpNNN.txt from the
`oracle` artifact); the measurements themselves are not kept in the
repository (they are megabytes), this script's output is.

What is written, per double-byte code page:

- the 256 single bytes as MultiByteToWideChar gives them with no flags
  (a lead byte alone: the code page's default character), and which of
  the bytes that are no lead bytes MB_ERR_INVALID_CHARS refuses;
- the pairs: for each lead byte, the units of the second bytes
  TRAIL_FIRST..=TRAIL_LAST, 0 where the two are no character (then the
  default character with no flags, ERROR_NO_UNICODE_TRANSLATION with
  MB_ERR_INVALID_CHARS);
- the bytes of each character: those of the first byte form in the
  tables that gives it, but for the characters listed as EXACT (Windows
  picks another of several forms);
- the best fits: characters the code page lacks that WideCharToMultiByte
  gives bytes other than the default character's when
  WC_NO_BEST_FIT_CHARS is off.

Checks before writing (any failure stops it): every measured line is
what the written tables give when read as unicode/dbcs.rs reads them;
with MB_COMPOSITE a pair is its character taken apart as
compose-windows.txt's D lines say for the code page (unicode.rs's
`decomposed`), or the character itself.
"""

import argparse
import os
import re
import sys

DOUBLE = [932, 936, 949, 950]
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "crates/otw-win32-core/src/win32/unicode/dbcs_tables.rs")
COMPOSE = os.path.join(ROOT, "crates/otw-win32-core/src/win32/unicode/testdata/compose-windows.txt")


def fail(text):
    sys.exit(f"gen-dbcs: {text}")


def read_meta(directory):
    meta = {}
    with open(os.path.join(directory, "meta.txt"), encoding="utf-8") as f:
        for line in f:
            key, _, value = line.partition(":")
            meta[key.strip()] = value.strip()
    return meta


def units(text):
    """"3042" or "30fb,0000" as a list; None for "!error"."""
    return None if text.startswith("!") else [int(u, 16) for u in text.split(",")]


def read_code_page(directory, code_page):
    info, single, pairs, wide, lone = None, {}, {}, {}, {}
    with open(os.path.join(directory, f"cp{code_page}.txt"), encoding="ascii") as f:
        for line in f:
            fields = line.split()
            if not fields or fields[0] == "#":
                continue
            if fields[0] == "I":
                info = fields[1:]
            elif fields[0] == "M":
                single[int(fields[1], 16)] = (units(fields[2]), units(fields[3]), units(fields[4]))
            elif fields[0] == "P":
                pairs[(int(fields[1], 16), int(fields[2], 16))] = (units(fields[3]), units(fields[4]), units(fields[5]))
            elif fields[0] == "Z":
                lone[int(fields[1], 16)] = (units(fields[2]), units(fields[3]), units(fields[4]))
            elif fields[0] == "W":
                wide[int(fields[1], 16)] = (bytes.fromhex(fields[2]), fields[3] == "1", bytes.fromhex(fields[4]), fields[5] == "1")
    if info is None or len(single) != 256 or len(wide) != 0x10000 - 0x800:
        fail(f"cp{code_page}.txt is not whole")
    return info, single, pairs, lone, wide


def decompositions():
    """compose-windows.txt's D lines: unit -> {code page: units}."""
    out = {}
    with open(COMPOSE, encoding="ascii") as f:
        for line in f:
            if not line.startswith("D "):
                continue
            unit, _, rest = line[2:].partition(" : ")
            for part in rest.split(" ; "):
                fields = part.split()
                pages = [int(p) for p in fields[-1].split(",")]
                for page in pages:
                    out.setdefault(int(unit, 16), {})[page] = [int(u, 16) for u in fields[:-1]]
    return out


def value(data):
    """A character's bytes as dbcs.rs keeps them: the byte, or lead << 8 | second."""
    return data[0] if len(data) == 1 else (data[0] << 8) | data[1]


def double_byte(code_page, measured, taken_apart):
    info, single, pairs, lone, wide = measured
    if info[0] != "2" or info[1] != "3f00":
        fail(f"{code_page}: GetCPInfoExW gave {info}")
    default_unit = int(info[3], 16)
    lead_bytes = bytes.fromhex(info[2])
    ranges = [(lead_bytes[i], lead_bytes[i + 1]) for i in range(0, 12, 2) if lead_bytes[i]]
    leads = [lead for first, last in ranges for lead in range(first, last + 1)]
    # The single bytes.
    table, refused = [], []
    for byte in range(256):
        plain, glyph, strict = single[byte]
        if plain != glyph or len(plain) != 1:
            fail(f"{code_page}: byte {byte:02x} alone is {plain} / {glyph}")
        if byte in leads:
            if plain != [default_unit] or strict is not None:
                fail(f"{code_page}: the lead byte {byte:02x} alone is {plain} / {strict}")
        elif strict is None:
            refused.append(byte)
        elif strict != plain:
            fail(f"{code_page}: byte {byte:02x} is {plain} / {strict}")
        table.append(plain[0])
    # The pairs.
    good = sorted({trail for (lead, trail), (plain, strict, _) in pairs.items() if strict is not None})
    trail_first, trail_last = good[0], good[-1]
    grid = []
    for lead in leads:
        plain, last, last_strict = lone[lead]
        if plain != [default_unit, 0] or last != [0x41, default_unit] or last_strict is not None:
            fail(f"{code_page}: the lead byte {lead:02x} before a NUL / last: {lone[lead]}")
        for trail in range(256):
            plain, strict, apart = pairs[(lead, trail)]
            if strict is None:
                if plain != ([default_unit, 0] if trail == 0 else [default_unit]) or apart != plain:
                    fail(f"{code_page}: {lead:02x} {trail:02x} is no character and gives {plain} / {apart}")
            else:
                if plain != strict or len(plain) != 1 or plain[0] == 0 or not trail_first <= trail <= trail_last:
                    fail(f"{code_page}: {lead:02x} {trail:02x} gives {plain} / {strict}")
                if apart != taken_apart.get(plain[0], {}).get(code_page, plain):
                    fail(f"{code_page}: MB_COMPOSITE of {lead:02x} {trail:02x} gives {apart}, compose-windows.txt says otherwise")
            if trail_first <= trail <= trail_last:
                grid.append(plain[0] if strict is not None else 0)
    # The bytes of each character: the first form, but for `exact`.
    first = {}
    for byte in range(256):
        if byte not in leads:
            first.setdefault(table[byte], byte)
    for index, unit in enumerate(grid):
        if unit:
            lead = leads[index // (trail_last - trail_first + 1)]
            first.setdefault(unit, (lead << 8) | (trail_first + index % (trail_last - trail_first + 1)))
    exact, fits = [], []
    for unit, (fit, fit_used, plain, plain_used) in sorted(wide.items()):
        have = first.get(unit)
        if plain_used:
            if plain != b"?" or have is not None:
                fail(f"{code_page}: U+{unit:04X} without best fit gives {plain.hex()} (default used), the tables {have}")
            if fit_used:
                if fit != b"?":
                    fail(f"{code_page}: U+{unit:04X} gives {fit.hex()} with the default character used")
            else:
                fits.append((unit, value(fit)))
        else:
            if have is None or fit != plain or fit_used:
                fail(f"{code_page}: U+{unit:04X} gives {plain.hex()} / {fit.hex()}, the tables {have}")
            if value(plain) != have:
                back = single[plain[0]][0] if len(plain) == 1 else pairs[(plain[0], plain[1])][0]
                if back != [unit]:
                    fail(f"{code_page}: U+{unit:04X} gives {plain.hex()}, which is not it")
                exact.append((unit, value(plain)))
    return {"code_page": code_page, "default_unit": default_unit, "ranges": ranges, "leads": len(leads), "trail_first": trail_first,
            "trail_last": trail_last, "single": table, "refused": refused, "grid": grid, "exact": exact, "fits": fits,
            "characters": sum(1 for unit in grid if unit)}


def single_byte(code_page, measured):
    info, single, pairs, lone, wide = measured
    if info[0] != "1" or info[1] != "3f00" or pairs:
        fail(f"{code_page}: GetCPInfoExW gave {info}")
    table, refused = [], []
    for byte in range(256):
        plain, glyph, strict = single[byte]
        if plain != glyph or len(plain) != 1 or (byte < 0x80 and plain != [byte]):
            fail(f"{code_page}: byte {byte:02x} is {plain} / {glyph}")
        if strict is None:
            refused.append(byte)
        table.append(plain[0])
    first = {}
    for byte in range(256):
        first.setdefault(table[byte], byte)
    fits = []
    for unit, (fit, fit_used, plain, plain_used) in sorted(wide.items()):
        have = first.get(unit)
        if plain_used:
            if plain != b"?" or have is not None or len(fit) != 1 or (fit_used and fit != b"?"):
                fail(f"{code_page}: U+{unit:04X} gives {plain.hex()} / {fit.hex()}")
            if not fit_used:
                fits.append((unit, fit[0]))
        elif have is None or plain != bytes([have]) or fit != plain or fit_used:
            fail(f"{code_page}: U+{unit:04X} gives {plain.hex()} / {fit.hex()}, the table {have}")
    return {"code_page": code_page, "single": table, "refused": refused, "fits": fits}


def rows(items, per_line, fmt):
    lines = []
    for start in range(0, len(items), per_line):
        lines.append("    " + " ".join(fmt(item) + "," for item in items[start:start + per_line]))
    return lines


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--dir", required=True)
    parser.add_argument("--single", type=int, nargs="*", default=[])
    parser.add_argument("--out", default=OUT)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    meta = read_meta(args.dir)
    taken_apart = decompositions()
    doubles = [double_byte(cp, read_code_page(args.dir, cp), taken_apart) for cp in DOUBLE]
    singles = [single_byte(cp, read_code_page(args.dir, cp)) for cp in args.single]
    names = ", ".join(map(str, DOUBLE))
    out = [
        "// Generated by scripts/gen-dbcs.py; do not edit.",
        f"//! The double-byte code pages {names} (#934)" + (" and the single-byte" if singles else "") ,
    ]
    if singles:
        out.append(f"//! code page{'s' if len(singles) > 1 else ''} {', '.join(str(s['code_page']) for s in singles)} (#915)")
    out += [
        "//! as Windows converts them: the characters of their bytes, the bytes",
        "//! of their characters where a character has several forms, and the",
        "//! best fits of characters they lack.",
        "//!",
        "//! Measured on real Windows by OTW's windows-oracle workflow",
        "//! (scripts/windows-oracle/oemfit.py): MultiByteToWideChar called for",
        "//! every byte and every lead byte with every second byte (no flags,",
        "//! MB_ERR_INVALID_CHARS, MB_COMPOSITE), WideCharToMultiByte for every",
        "//! BMP code point (with and without WC_NO_BEST_FIT_CHARS), GetCPInfoExW;",
        f"//! on {meta['windows_product']} {meta['windows_display_version']} (build {meta['windows_build']}),",
        f"//! runner image {meta['runner_image']}, on {meta['measured_at']},",
        f"//! in GitHub Actions run {meta['run_url']}.",
        "//! scripts/gen-dbcs.py checked every measured line against these",
        "//! tables as unicode/dbcs.rs reads them. No file of Microsoft's or of",
        "//! anybody else's went into them.",
        "",
        *(f"mod cp{cp};" for cp in sorted((t["code_page"] for t in doubles + singles), key=str)),
        "",
        # In rustfmt's order (edition 2021: as text), like the modules above.
        *sorted([f"pub(super) use cp{t['code_page']}::CP{t['code_page']};" for t in doubles]
                + [f"pub(super) use cp{cp}::{{BEST_FIT_{cp}, CP{cp}, REFUSED_{cp}}};" for cp in (t["code_page"] for t in singles)]),
    ]
    files = {args.out: out}
    folder = os.path.splitext(args.out)[0]

    def page(cp):
        """The lines of code page `cp`'s file, begun."""
        files[os.path.join(folder, f"cp{cp}.rs")] = lines = [
            "// Generated by scripts/gen-dbcs.py; do not edit.",
            f"//! Code page {cp} as Windows converts it; ../dbcs_tables.rs says how it",
            "//! was measured.",
        ]
        return lines

    for table in doubles:
        cp = table["code_page"]
        out = page(cp)
        out += [
            "",
            "use super::super::dbcs::Dbcs;",
            "",
            f"/// Code page {cp}: {table['characters']} characters of two bytes, {len(table['exact'])} with another form first,",
            f"/// {len(table['fits'])} best fits.",
            f"pub(in super::super) static CP{cp}: Dbcs = Dbcs {{",
            f"    code_page: {cp},",
            f"    default_unit: 0x{table['default_unit']:04X},",
            "    leads: &[" + ", ".join(f"(0x{a:02X}, 0x{b:02X})" for a, b in table["ranges"]) + "],",
            f"    trail_first: 0x{table['trail_first']:02X},",
            f"    trail_last: 0x{table['trail_last']:02X},",
            f"    single: &SINGLE_{cp},",
            "    refused: &[" + ", ".join(f"0x{b:02X}" for b in table["refused"]) + "],",
            f"    pairs: &PAIRS_{cp},",
            f"    exact: EXACT_{cp},",
            f"    best_fit: BEST_FIT_{cp},",
            "};",
            "",
            "#[rustfmt::skip]",
            f"static SINGLE_{cp}: [u16; 256] = [",
            *rows(table["single"], 16, lambda u: f"0x{u:04X}"),
            "];",
            "",
            "#[rustfmt::skip]",
            f"static PAIRS_{cp}: [u16; {len(table['grid'])}] = [",
            *rows(table["grid"], 16, lambda u: f"0x{u:04X}" if u else "0"),
            "];",
            "",
            "#[rustfmt::skip]",
            f"static EXACT_{cp}: &[(u16, u16)] = &[",
            *rows(table["exact"], 8, lambda p: f"(0x{p[0]:04X}, 0x{p[1]:04X})"),
            "];",
            "",
            "#[rustfmt::skip]",
            f"static BEST_FIT_{cp}: &[(u16, u16)] = &[",
            *rows(table["fits"], 8, lambda p: f"(0x{p[0]:04X}, 0x{p[1]:04X})"),
            "];",
        ]
    for table in singles:
        cp = table["code_page"]
        out = page(cp)
        out += [
            "",
            f"/// Code page {cp}'s characters at 0x80-0xFF, as MultiByteToWideChar gives",
            "/// them with no flags (MB_ERR_INVALID_CHARS refuses "
            + (", ".join(f"0x{b:02X}" for b in table["refused"]) or "none") + ").",
            "#[rustfmt::skip]",
            f"pub(in super::super) const CP{cp}: [u16; 128] = [",
            *rows(table["single"][128:], 8, lambda u: f"0x{u:04X}"),
            "];",
            "",
            f"/// The bytes of code page {cp} that MB_ERR_INVALID_CHARS refuses.",
            f"pub(in super::super) const REFUSED_{cp}: &[u8] = &[" + ", ".join(f"0x{b:02X}" for b in table["refused"]) + "];",
            "",
            f"/// Code page {cp}'s best fits: (UTF-16 unit, byte), by unit.",
            "#[rustfmt::skip]",
            f"pub(in super::super) const BEST_FIT_{cp}: &[(u16, u8)] = &[",
            *rows(table["fits"], 8, lambda p: f"(0x{p[0]:04X}, 0x{p[1]:02X})"),
            "];",
        ]
    stale = []
    for path, lines in files.items():
        text = "\n".join(lines) + "\n"
        if args.check:
            try:
                with open(path, encoding="utf-8", newline="") as f:
                    same = f.read() == text
            except FileNotFoundError:
                same = False
            if not same:
                stale.append(os.path.relpath(path, ROOT))
            continue
        os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
        with open(path, "w", encoding="utf-8", newline="\n") as f:
            f.write(text)
    if stale:
        fail("not what would be written: " + ", ".join(stale))
    for table in doubles:
        print(f"{table['code_page']}: {table['characters']} pairs, {len(table['exact'])} exact, {len(table['fits'])} best fits, "
              f"second bytes {table['trail_first']:02x}-{table['trail_last']:02x}")
    for table in singles:
        print(f"{table['code_page']}: {len(table['fits'])} best fits")
    for path in files:
        print(f"{'checked' if args.check else 'wrote'} {os.path.relpath(path, ROOT)}")


if __name__ == "__main__":
    main()
