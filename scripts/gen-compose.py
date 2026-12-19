#!/usr/bin/env python3
"""Generate crates/otw-win32-core/src/win32/unicode/compose.rs: what
Windows composes and decomposes when it converts text, as measured on
real Windows (#838).

    scripts/gen-compose.py [--dir DIR] [--out FILE]

WideCharToMultiByte with WC_COMPOSITECHECK makes a character and the
nonspacing mark after it one character, and MultiByteToWideChar with
MB_COMPOSITE takes a character apart. Windows has tables of its own for
both, which are not Unicode's canonical compositions (o and U+0338 are ø,
Greek's tonos is U+030D, が comes apart as か and the halfwidth U+FF9E,
and most of Unicode's later compositions are missing), and they are
published nowhere. So OTW records what Windows itself does: the
windows-oracle workflow's compose.py (scripts/windows-oracle) asks
WideCharToMultiByte about every BMP unit as a mark and every BMP base
with every mark, and MultiByteToWideChar about every character of 38 code
pages. Its output is kept as
crates/otw-win32-core/src/win32/unicode/testdata/compose-windows.txt, and
this script reads its lines:

    N mark                 a nonspacing mark
    C base mark composed   a pair that becomes one character; `composed`
                           is the character read back from a code page
                           that has it, or "----" when none of the 38 has
    D unit : units         a character MB_COMPOSITE takes apart

For a "----" pair the character is the one Unicode composes the two to
(from the Unicode Character Database's UnicodeData.txt, pinned to
UCD_VERSION: the character whose canonical decomposition is the base's
and the mark, in canonical order), or one of INFERRED below, or none (0):
a character no code page of OTW's has, which converts as the default
character whichever it is. The tests of unicode.rs replay what Windows
gave for every pair in every code page OTW has (the file's B lines), so a
wrong character here fails them.

UnicodeData.txt is downloaded, or read from --dir DIR; it is under the
Unicode License v3 (https://www.unicode.org/license.txt), whose notice
the generated file carries. The measurement file is OTW's own.
"""

import argparse
import importlib.util
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MEASURED = os.path.join(ROOT, "crates/otw-win32-core/src/win32/unicode/testdata/compose-windows.txt")
OUT = os.path.join(ROOT, "crates/otw-win32-core/src/win32/unicode/compose.rs")

# The pairs Windows composes to a character that none of the 38 code pages
# has and Unicode does not compose them to, but whose best fit in OTW's
# code pages Windows gave (the B lines: G and U+0335 as 'G'): the letters
# with a stroke or a hook that have those best fits.
INFERRED = {
    (0x0047, 0x0335): 0x01E4, (0x0049, 0x0335): 0x0197, (0x004F, 0x0335): 0x019F, (0x0054, 0x0322): 0x01AE,
    (0x0062, 0x0335): 0x0180, (0x0067, 0x0335): 0x01E5, (0x006C, 0x0335): 0x019A, (0x0074, 0x0321): 0x01AB,
    (0x007A, 0x0335): 0x01B6,
}


def bestfit_script():
    """gen-bestfit.py, for the Unicode files and the license notice."""
    sys.dont_write_bytecode = True
    spec = importlib.util.spec_from_file_location("gen_bestfit", os.path.join(ROOT, "scripts", "gen-bestfit.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def unicode_compositions(unicode_data):
    """Canonical decomposition (in full, in canonical order) -> character,
    for the BMP."""
    ccc, direct = {}, {}
    for line in unicode_data.splitlines():
        fields = line.split(";")
        code = int(fields[0], 16)
        ccc[code] = int(fields[3])
        if fields[5] and not fields[5].startswith("<"):
            direct[code] = [int(v, 16) for v in fields[5].split()]

    def full(code):
        return [u for part in direct[code] for u in full(part)] if code in direct else [code]

    def ordered(units):
        units = list(units)
        # Canonical ordering: marks of a lower class before those of a higher one.
        for i in range(1, len(units)):
            j = i
            while j > 0 and ccc.get(units[j], 0) and ccc.get(units[j - 1], 0) > ccc.get(units[j], 0):
                units[j - 1], units[j] = units[j], units[j - 1]
                j -= 1
        return tuple(units)

    by_parts = {}
    for code in sorted(direct):
        if code <= 0xFFFF:
            by_parts.setdefault(ordered(full(code)), code)
    return lambda base, mark: by_parts.get(ordered(full(base) + [mark]))


def ranges(units):
    out = []
    for unit in sorted(units):
        if out and out[-1][1] == unit - 1:
            out[-1][1] = unit
        else:
            out.append([unit, unit])
    return out


def rows(items, per_line, fmt):
    return "\n".join("    " + " ".join(fmt(item) for item in items[i:i + per_line]) for i in range(0, len(items), per_line))


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--dir", help="read UnicodeData.txt from here instead of downloading it")
    parser.add_argument("--out", default=OUT)
    args = parser.parse_args()
    bestfit = bestfit_script()
    composed_of = unicode_compositions(
        bestfit.fetch("UnicodeData.txt", bestfit.UCD_URL.format(bestfit.UCD_VERSION, "UnicodeData.txt"), args.dir))

    marks, pairs, apart, header = [], [], [], []
    counts = {"measured": 0, "unicode": 0, "inferred": 0, "none": 0}
    for line in open(MEASURED, encoding="ascii"):
        fields = line.split()
        if line.startswith("#") and len(header) < 9:
            header.append(line.rstrip("\n"))
        if not fields:
            continue
        if fields[0] == "N":
            marks.append(int(fields[1], 16))
        elif fields[0] == "C":
            base, mark = int(fields[1], 16), int(fields[2], 16)
            unicode = composed_of(base, mark)
            if fields[3] != "----":
                composed = int(fields[3], 16)
                if ";" in fields:
                    sys.exit(f"{line.strip()}: code pages disagree")
                # Where Unicode composes the pair too, to the same character.
                if unicode is not None and unicode != composed:
                    sys.exit(f"{line.strip()}: Unicode composes U+{unicode:04X}")
                counts["measured"] += 1
            elif unicode is not None:
                composed = unicode
                counts["unicode"] += 1
            elif (base, mark) in INFERRED:
                composed = INFERRED[(base, mark)]
                counts["inferred"] += 1
            else:
                composed = 0
                counts["none"] += 1
            pairs.append((base, mark, composed))
        elif fields[0] == "D":
            unit = int(fields[1], 16)
            text = line.split(":", 1)[1]
            if ";" in text:
                sys.exit(f"{line.strip()}: code pages disagree")
            units = [int(v, 16) for v in text.split()[:-1]]
            if not 2 <= len(units) <= 3:
                sys.exit(f"{line.strip()}: {len(units)} units")
            apart.append((unit, units + [0] * (3 - len(units))))
    pairs.sort()
    apart.sort()
    if len(set((b, m) for b, m, _ in pairs)) != len(pairs) or not all(m in set(marks) for _, m, _ in pairs):
        sys.exit("a pair twice, or a mark that is none")
    spans = ranges(marks)

    parts = [
        "// Generated by scripts/gen-compose.py; do not edit.",
        "//! What Windows composes and decomposes when it converts text (#838):",
        "//! the nonspacing marks and the pairs of WideCharToMultiByte's",
        "//! WC_COMPOSITECHECK, and what MultiByteToWideChar's MB_COMPOSITE takes",
        "//! a character apart into. Windows' own tables, not Unicode's canonical",
        "//! compositions (those are `bestfit::COMPOSE`).",
        "//!",
        "//! Measured on real Windows by OTW's windows-oracle workflow",
        "//! (scripts/windows-oracle/compose.py; its output is",
        "//! testdata/compose-windows.txt here, whose first lines say which",
        "//! Windows and which run):",
        "//!",
        *[f"//! > {line.lstrip('# ')}" for line in header],
        "//!",
        f"//! Of the {len(pairs)} pairs, {counts['measured']} gave their character in a code page that has",
        f"//! it. The others' characters are in none of the 38 code pages asked:",
        f"//! {counts['unicode']} are the character Unicode composes the pair to (the Unicode",
        f"//! Character Database {bestfit.UCD_VERSION}, UnicodeData.txt), {counts['inferred']} the letter with a stroke",
        f"//! or hook whose best fits Windows gave (gen-compose.py's INFERRED), and",
        f"//! {counts['none']} are not known (0): no code page OTW has holds them or a best",
        "//! fit for them. UnicodeData.txt is under the Unicode License v3:",
        "//!",
        *[f"//! {line}".rstrip() for line in bestfit.UNICODE_LICENSE.strip("\n").splitlines()],
        "",
        "/// The nonspacing marks of WC_COMPOSITECHECK: inclusive ranges, in order.",
        f"pub(super) const NONSPACING: &[(u16, u16)] = &[",
        rows(spans, 7, lambda e: f"(0x{e[0]:04X}, 0x{e[1]:04X}),"),
        "];",
        "",
        "/// The pairs WC_COMPOSITECHECK makes one character: (base, mark,",
        "/// character), by base and mark; 0 for a character that is not known",
        "/// (the default character in every code page OTW has).",
        "pub(super) const COMPOSE: &[(u16, u16, u16)] = &[",
        rows(pairs, 5, lambda e: f"(0x{e[0]:04X}, 0x{e[1]:04X}, 0x{e[2]:04X}),"),
        "];",
        "",
        "/// What MB_COMPOSITE takes a character apart into: (character, its",
        "/// units, 0 after the last), by character.",
        "pub(super) const DECOMPOSE: &[(u16, [u16; 3])] = &[",
        rows(apart, 4, lambda e: f"(0x{e[0]:04X}, [0x{e[1][0]:04X}, 0x{e[1][1]:04X}, 0x{e[1][2]:04X}]),"),
        "];",
        "",
    ]
    with open(args.out, "w", encoding="utf-8", newline="\n") as f:
        f.write("\n".join(parts))
    print(f"{args.out}: {len(marks)} marks in {len(spans)} ranges, {len(pairs)} pairs {counts}, {len(apart)} decompositions")


if __name__ == "__main__":
    main()
