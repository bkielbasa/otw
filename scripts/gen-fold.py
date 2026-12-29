#!/usr/bin/env python3
"""Generate crates/otw-win32-core/src/win32/unicode/fold.rs: what
FoldString makes of each character, as measured on real Windows, and
Unicode's canonical (de)compositions and combining classes (#2260).

    scripts/gen-fold.py --measured FILE --normalize MAP [--dir DIR] [--out FILE]

MAP is the output of `norm2572 map` (scripts/windows-oracle/norm2572.c,
#2572), which says what Windows has above the BMP. FILE is the output of
`kern2260 fold` (scripts/windows-oracle/kern2260.c, an artifact of the
kern2260 workflow). Its "fold digits", "fold zone" and "fold ligatures"
lines are the whole of MAP_FOLDDIGITS, MAP_FOLDCZONE and
MAP_EXPAND_LIGATURES, a character or a run of them at a time:

    FROM-LAST=TO   each becomes TO
    FROM-LAST>TO   FROM becomes TO, the next one the next, ...
    C:A,B,...      C becomes the units A, B, ... (or, with nothing there,
                   the call fails)

No published table is the same: Windows folds the Hangzhou numerals to
digits and has ligatures for AE and Thorn, which Unicode's
decompositions do not have.

MAP_COMPOSITE and MAP_PRECOMPOSED are Unicode's normalization forms D and
C. Those tables are made from the Unicode Character Database
(UnicodeData.txt and CompositionExclusions.txt, pinned as in
gen-bestfit.py, downloaded or read from --dir DIR), and checked here
against every line Windows printed for the BMP: what each character comes
apart into ("fold apart"), what does not come together again ("fold not
together") and the marks' order ("fold order"). The generated file
carries the Unicode License v3's notice.
"""

import argparse
import importlib.util
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "crates/otw-win32-core/src/win32/unicode/fold.rs")
RUN = "GitHub Actions run 52394652215 (2026-12-28), Windows Server 2025"
WORD = re.compile(r"^([0-9A-F]+)(?:-([0-9A-F]+))?([>=:])([0-9A-F,]*)$")


def bestfit_script():
    """gen-bestfit.py, for the Unicode files and the license notice."""
    sys.dont_write_bytecode = True
    spec = importlib.util.spec_from_file_location("gen_bestfit", os.path.join(ROOT, "scripts", "gen-bestfit.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def measured(lines, kind):
    """(the runs (first, last, to, step), the characters that become a
    sequence) of a "fold KIND PLANE word..." table and the "fold pairs
    KIND word..." one (above the BMP)."""
    runs, sequences = [], []
    for line in lines:
        fields = line.split()
        if fields[:2] != ["fold", kind] and fields[:3] != ["fold", "pairs", kind]:
            continue
        for word in fields[3:]:
            match = WORD.match(word)
            if not match:
                sys.exit(f"fold {kind}: {word}?")
            first, last, sign, to = match.groups()
            first, last = int(first, 16), int(last or first, 16)
            if sign == ":":
                sequences.append((first, [int(unit, 16) for unit in to.split(",") if unit]))
            else:
                runs.append((first, last, int(to, 16), 1 if sign == ">" else 0))
    if not runs and not sequences:
        sys.exit(f"no fold {kind} lines")
    # Of what Unicode says is no character MAP_FOLDCZONE makes nothing: the
    # call fails (`folding`), as a composition's does.
    refused = {code for code, units in sequences if not units}
    if refused not in (set(), {code for code in range(0x110000) if 0xFDD0 <= code <= 0xFDEF or code & 0xFFFE == 0xFFFE}):
        sys.exit(f"fold {kind}: nothing made of {[hex(code) for code in sorted(refused)]}")
    return sorted(runs), sorted((code, units) for code, units in sequences if units)


def unicode_tables(unicode_data, exclusions):
    """(combining classes, canonical decompositions, the characters that
    are not composed), each a dictionary or a set."""
    classes, direct = {}, {}
    for line in unicode_data.splitlines():
        fields = line.split(";")
        code = int(fields[0], 16)
        if int(fields[3]):
            classes[code] = int(fields[3])
        if fields[5] and not fields[5].startswith("<"):
            direct[code] = [int(unit, 16) for unit in fields[5].split()]
    excluded = set()
    for line in exclusions.splitlines():
        line = line.split("#")[0].strip()
        if line:
            first, _, last = line.partition("..")
            excluded.update(range(int(first, 16), int(last or first, 16) + 1))
    for code, parts in direct.items():
        if len(parts) == 1 or classes.get(code) or classes.get(parts[0]):
            excluded.add(code)
    return classes, direct, excluded


def check(lines, classes, direct, excluded):
    """What Windows printed for MAP_COMPOSITE and MAP_PRECOMPOSED is what
    the tables say."""

    def apart(code):
        return [unit for part in direct[code] for unit in apart(part)] if code in direct else [code]

    seen, not_together, marks = {}, set(), {}
    for line in lines:
        fields = line.split()
        if fields[:2] == ["fold", "apart"]:
            for word in fields[2:]:
                code, _, units = word.partition(":")
                seen[int(code, 16)] = [int(unit, 16) for unit in units.split(",")]
        elif fields[:3] == ["fold", "not", "together"]:
            not_together = {int(word.partition(":")[0], 16) for word in fields[3:]}
        elif fields[:2] == ["fold", "order"]:
            for word in fields[2:]:
                span, _, level = word.partition("=")
                first, _, last = span.partition("-")
                marks.update({code: int(level) for code in range(int(first, 16), int(last, 16) + 1)})
    # (The probe prints UTF-16 units.)
    def units(codes):
        data = "".join(map(chr, codes)).encode("utf-16-le")
        return [int.from_bytes(data[i:i + 2], "little") for i in range(0, len(data), 2)]

    wanted = {code: units(apart(code)) for code in direct if code <= 0xFFFF}
    if seen != wanted:
        sys.exit(f"MAP_COMPOSITE is not form D: {[(hex(c), wanted.get(c), seen.get(c)) for c in wanted.keys() | seen.keys() if seen.get(c) != wanted.get(c)][:20]}")
    kept_apart = {code for code in direct if code <= 0xFFFF and code in excluded}
    if not_together != kept_apart:
        sys.exit(f"MAP_PRECOMPOSED is not form C: {[hex(c) for c in not_together ^ kept_apart][:20]}")
    # Windows' Unicode is an older one: the marks of Unicode 12 and later
    # are none to it, and stay where they are. (A mark that itself comes
    # apart was not asked.)
    newer = {code for code in classes if 0x300 <= code <= 0xFFFF and code not in direct and code not in marks}
    if not marks.keys() <= classes.keys():
        sys.exit("a mark that is none in Unicode")
    for code in newer:
        del classes[code]
    print(f"{len(newer)} marks Windows does not know: {' '.join(f'{code:04X}' for code in sorted(newer))}")
    # Each class has one place in the order, a higher class none before a
    # lower one's.
    levels = {}
    for code, level in marks.items():
        levels.setdefault(classes[code], set()).add(level)
    places = [levels[value] for value in sorted(levels)]
    if any(len(place) != 1 for place in places) or [min(place) for place in places] != sorted(min(place) for place in places):
        sys.exit(f"the marks' order is not Unicode's: {levels}")


def above_the_bmp(lines, classes, direct):
    """Drop the decompositions and marks above the BMP that Windows does not
    have either, by `norm2572 map`'s lines: every one NormalizeString's form
    D takes apart or orders (FoldString has the same ones). Those in the BMP
    must be what the fold lines left."""
    apart, marks = set(), set()
    for line in lines:
        fields = line.split()
        if len(fields) == 3 and fields[:2] == ["map", "d"]:
            apart.add(int(fields[2].split(":")[0], 16))
        elif len(fields) == 2 and fields[0] == "order":
            first, _, last = fields[1].split("=")[0].partition("-")
            marks.update(range(int(first, 16), int(last, 16) + 1))
    if not apart or not marks:
        sys.exit("no map or order lines")
    wrong = {c for c in apart ^ set(direct) if c <= 0xFFFF} | {c for c in marks ^ {c for c in classes if c not in direct} if c <= 0xFFFF}
    wrong |= apart - set(direct) | marks - set(classes)
    if wrong:
        sys.exit(f"NormalizeString and FoldString differ: {[hex(c) for c in sorted(wrong)][:20]}")
    for code in [c for c in direct if c not in apart]:
        del direct[code]
        classes.pop(code, None)
    for code in [c for c in classes if c > 0xFFFF and c not in marks]:
        del classes[code]


def rows(items, per_line, fmt):
    return "\n".join("    " + " ".join(fmt(item) for item in items[i:i + per_line]) for i in range(0, len(items), per_line))


def class_ranges(classes):
    out = []
    for code in sorted(classes):
        if out and out[-1][1] == code - 1 and out[-1][2] == classes[code]:
            out[-1][1] = code
        else:
            out.append([code, code, classes[code]])
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--measured", required=True, help="the output of `kern2260 fold` on Windows")
    parser.add_argument("--normalize", required=True, help="the output of `norm2572 map` on Windows")
    parser.add_argument("--dir", help="read the Unicode files from here instead of downloading them")
    parser.add_argument("--out", default=OUT)
    args = parser.parse_args()
    bestfit = bestfit_script()
    with open(args.measured, encoding="latin-1") as f:
        lines = f.read().replace("\r", "").splitlines()
    files = [bestfit.fetch(name, bestfit.UCD_URL.format(bestfit.UCD_VERSION, name), args.dir)
             for name in ("UnicodeData.txt", "CompositionExclusions.txt")]
    classes, direct, excluded = unicode_tables(*files)
    check(lines, classes, direct, excluded)
    with open(args.normalize, encoding="latin-1") as f:
        above_the_bmp(f.read().splitlines(), classes, direct)

    apart = sorted(direct)
    together = sorted((index for index, code in enumerate(apart) if code not in excluded), key=lambda index: direct[apart[index]])
    parts = [
        "// Generated by scripts/gen-fold.py; do not edit.",
        "//! FoldString's tables (#2260): what MAP_FOLDDIGITS, MAP_FOLDCZONE and",
        "//! MAP_EXPAND_LIGATURES make of each character, all of it as Windows",
        "//! printed it for scripts/windows-oracle/kern2260.c (section `fold`),",
        f"//! {RUN}. Windows Server 2022 gave",
        "//! the same but for U+3378 and U+3379, whose first letter is e there.",
        "//!",
        "//! And Unicode's canonical decompositions, compositions and combining",
        f"//! classes (Unicode Character Database {bestfit.UCD_VERSION}, UnicodeData.txt and",
        "//! CompositionExclusions.txt), which MAP_COMPOSITE and MAP_PRECOMPOSED",
        "//! are in the whole BMP (gen-fold.py checks it). Those files are under",
        "//! the Unicode License v3:",
        "//!",
        *[f"//! {line}".rstrip() for line in bestfit.UNICODE_LICENSE.strip("\n").splitlines()],
        "",
        "/// Characters that become one other: the first and the last of a run,",
        "/// what the first becomes, and 1 where the next becomes the next one (0:",
        "/// all of the run become the same).",
        "pub(super) type Run = (u32, u32, u16, u16);",
        "/// Characters that become several UTF-16 units.",
        "pub(super) type Sequence = (u32, &'static [u16]);",
        "",
    ]
    for kind, name, flag in (("digits", "DIGITS", "MAP_FOLDDIGITS"), ("zone", "ZONE", "MAP_FOLDCZONE"), ("ligatures", "LIGATURES", "MAP_EXPAND_LIGATURES")):
        runs, sequences = measured(lines, kind)
        parts += [
            f"/// {flag}'s characters that become one.",
            f"pub(super) static {name}: &[Run] = &[",
            rows(runs, 5, lambda r: f"(0x{r[0]:X}, 0x{r[1]:X}, 0x{r[2]:X}, {r[3]}),"),
            "];",
            f"/// {flag}'s characters that become several.",
            f"pub(super) static {name}_LONG: &[Sequence] = &[",
            rows(sequences, 5, lambda s: f"(0x{s[0]:X}, &[{', '.join(f'0x{unit:X}' for unit in s[1])}]),"),
            "];",
            "",
        ]
    parts += [
        "/// The canonical decompositions: a character and the one or two (0: none)",
        "/// it comes apart into, which may come apart themselves. By character.",
        "pub(super) static APART: &[(u32, u32, u32)] = &[",
        rows([(code, *(direct[code] + [0])[:2]) for code in apart], 6, lambda e: f"(0x{e[0]:X}, 0x{e[1]:X}, 0x{e[2]:X}),"),
        "];",
        "/// The entries of [`APART`] that are composed again, by what they come",
        "/// apart into.",
        "pub(super) static TOGETHER: &[u16] = &[",
        rows(together, 20, lambda index: f"{index},"),
        "];",
        "/// The combining classes that are not 0: ranges of characters, in order.",
        "/// Without the marks (and, above, the decompositions) of Unicode 12 and",
        "/// later, which Windows does not know (run 52420898237 above the BMP).",
        "pub(super) static CLASSES: &[(u32, u32, u8)] = &[",
        rows(class_ranges(classes), 7, lambda e: f"(0x{e[0]:X}, 0x{e[1]:X}, {e[2]}),"),
        "];",
        "",
    ]
    with open(args.out, "w", encoding="utf-8") as f:
        f.write("\n".join(parts))
    print(f"{args.out}: {len(apart)} decompositions, {len(together)} compositions, {len(classes)} marks")


if __name__ == "__main__":
    main()
