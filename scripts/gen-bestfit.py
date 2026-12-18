#!/usr/bin/env python3
"""Generate crates/otw-win32-core/src/win32/unicode/bestfit.rs: the
best-fit mappings of Windows-1250, 1251 and 1252 and the canonical
compositions WideCharToMultiByte uses (#707).

    scripts/gen-bestfit.py [--dir DIR] [--out FILE]

WideCharToMultiByte, without WC_NO_BEST_FIT_CHARS, gives a character a
code page lacks the byte of a similar one (U+0105 a-ogonek as 'a' in
1252). Microsoft published the tables it uses, as bestfitNNNN.txt in
unicode.org's Public/MAPPINGS/VENDORS/MICSFT/WindowsBestFit: each has the
code page's byte -> Unicode table (MBTABLE) and its Unicode -> byte one
(WCTABLE); a WCTABLE entry whose byte is not that character in the
MBTABLE is a best fit. Only those entries go into the generated file (the
round trips are unicode.rs's CP1250/CP1251/CP1252 tables, which this
script checks against the MBTABLEs). The raw files are not kept in the
repository.

Source and license: generated from Microsoft's WindowsBestFit tables
(bestfit1250/1251/1252.txt) published by Unicode, Inc. at
https://www.unicode.org/Public/MAPPINGS/VENDORS/MICSFT/WindowsBestFit/
Those files and the UCD files below are under the Unicode License v3
(https://www.unicode.org/license.txt); its copyright and permission notice
is UNICODE_LICENSE below, and the generated file carries it.

WC_COMPOSITECHECK puts a base character and a combining mark
(U+0300-U+036F) together into the precomposed character, as Unicode's
canonical composition does: the pairs come from the UCD's UnicodeData.txt
less CompositionExclusions.txt (pinned to UCD_VERSION below).

The files are downloaded, or read from --dir DIR, where they lie under
their own names.
"""

import argparse
import os
import re
import sys
import urllib.request

CODE_PAGES = [1250, 1251, 1252]
BESTFIT_URL = "https://www.unicode.org/Public/MAPPINGS/VENDORS/MICSFT/WindowsBestFit/bestfit{}.txt"
UCD_VERSION = "16.0.0"
UCD_URL = "https://www.unicode.org/Public/{}/ucd/{}"

# The Unicode License v3's copyright and permission notice, as
# https://www.unicode.org/license.txt gives it; the generated file carries it.
UNICODE_LICENSE = """\
UNICODE LICENSE V3

COPYRIGHT AND PERMISSION NOTICE

Copyright © 1991-2026 Unicode, Inc.

NOTICE TO USER: Carefully read the following legal agreement. BY
DOWNLOADING, INSTALLING, COPYING OR OTHERWISE USING DATA FILES, AND/OR
SOFTWARE, YOU UNEQUIVOCALLY ACCEPT, AND AGREE TO BE BOUND BY, ALL OF THE
TERMS AND CONDITIONS OF THIS AGREEMENT. IF YOU DO NOT AGREE, DO NOT
DOWNLOAD, INSTALL, COPY, DISTRIBUTE OR USE THE DATA FILES OR SOFTWARE.

Permission is hereby granted, free of charge, to any person obtaining a
copy of data files and any associated documentation (the "Data Files") or
software and any associated documentation (the "Software") to deal in the
Data Files or Software without restriction, including without limitation
the rights to use, copy, modify, merge, publish, distribute, and/or sell
copies of the Data Files or Software, and to permit persons to whom the
Data Files or Software are furnished to do so, provided that either (a)
this copyright and permission notice appear with all copies of the Data
Files or Software, or (b) this copyright and permission notice appear in
associated Documentation.

THE DATA FILES AND SOFTWARE ARE PROVIDED "AS IS", WITHOUT WARRANTY OF ANY
KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF
THIRD PARTY RIGHTS.

IN NO EVENT SHALL THE COPYRIGHT HOLDER OR HOLDERS INCLUDED IN THIS NOTICE
BE LIABLE FOR ANY CLAIM, OR ANY SPECIAL INDIRECT OR CONSEQUENTIAL DAMAGES,
OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS,
WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION,
ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THE DATA
FILES OR SOFTWARE.

Except as contained in this notice, the name of a copyright holder shall
not be used in advertising or otherwise to promote the sale, use or other
dealings in these Data Files or Software without prior written
authorization of the copyright holder.
"""

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
UNICODE_RS = os.path.join(ROOT, "crates/otw-win32-core/src/win32/unicode.rs")
OUT = os.path.join(ROOT, "crates/otw-win32-core/src/win32/unicode/bestfit.rs")


def fetch(name, url, directory):
    if directory:
        with open(os.path.join(directory, name), encoding="latin-1") as f:
            return f.read()
    with urllib.request.urlopen(url, timeout=60) as response:
        return response.read().decode("latin-1")


def parse_bestfit(text):
    """(MBTABLE byte -> unit, WCTABLE unit -> byte) of a single-byte code page."""
    mb, wc, section = {}, {}, None
    for line in text.splitlines():
        line = line.split(";")[0].strip()
        if not line:
            continue
        fields = line.split()
        if fields[0] in ("CODEPAGE", "CPINFO"):
            if fields[0] == "CPINFO" and (fields[1] != "1" or int(fields[2], 16) != 0x3F):
                sys.exit("not a single-byte code page with '?' as its default")
            continue
        if fields[0] == "MBTABLE":
            section = mb
            continue
        if fields[0] == "WCTABLE":
            section = wc
            continue
        if fields[0] == "ENDCODEPAGE":
            break
        section[int(fields[0], 16)] = int(fields[1], 16)
    if len(mb) != 256:
        sys.exit("MBTABLE does not have 256 bytes")
    return mb, wc


def rust_upper_half(code_page):
    """unicode.rs's CPnnnn table (0x80-0xFF)."""
    with open(UNICODE_RS, encoding="utf-8") as f:
        source = f.read()
    match = re.search(r"const CP%d: \[u16; 128\] = \[(.*?)\];" % code_page, source, re.S)
    if not match:
        sys.exit(f"unicode.rs has no CP{code_page} table")
    return [int(v, 16) for v in re.findall(r"0x[0-9A-Fa-f]+", match.group(1))]


def compositions(unicode_data, exclusions):
    excluded = set()
    for line in exclusions.splitlines():
        line = line.split("#")[0].strip()
        if line:
            excluded.add(int(line, 16))
    ccc, pairs = {}, []
    decompositions = {}
    for line in unicode_data.splitlines():
        fields = line.split(";")
        code = int(fields[0], 16)
        ccc[code] = int(fields[3])
        if fields[5] and not fields[5].startswith("<"):
            decompositions[code] = [int(v, 16) for v in fields[5].split()]
    for code, parts in decompositions.items():
        if len(parts) != 2 or code in excluded or max(code, *parts) > 0xFFFF:
            continue
        base, mark = parts
        # (A non-starter's decomposition is no primary composite.)
        if ccc.get(code, 0) or ccc.get(base, 0) or not 0x300 <= mark <= 0x36F:
            continue
        pairs.append((base, mark, code))
    return sorted(pairs)


def rows(items, per_line, fmt):
    out = []
    for i in range(0, len(items), per_line):
        out.append("    " + " ".join(fmt(item) for item in items[i:i + per_line]))
    return "\n".join(out)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--dir", help="read the source files from here instead of downloading them")
    parser.add_argument("--out", default=OUT)
    args = parser.parse_args()

    parts = [
        "// Generated by scripts/gen-bestfit.py; do not edit.",
        "//! The best-fit mappings of the code pages OTW has and the canonical",
        "//! compositions of a letter and a combining mark (#707).",
        "//!",
        "//! Generated from Microsoft's WindowsBestFit tables (bestfit1250/1251/1252.txt)",
        "//! published by Unicode, Inc. at",
        "//! https://www.unicode.org/Public/MAPPINGS/VENDORS/MICSFT/WindowsBestFit/",
        f"//! and from the Unicode Character Database {UCD_VERSION} (UnicodeData.txt,",
        "//! CompositionExclusions.txt), under the Unicode License v3:",
        "//!",
        *[f"//! {line}".rstrip() for line in UNICODE_LICENSE.strip("\n").splitlines()],
        "",
    ]
    for code_page in CODE_PAGES:
        mb, wc = parse_bestfit(fetch(f"bestfit{code_page}.txt", BESTFIT_URL.format(code_page), args.dir))
        upper = [mb[b] for b in range(0x80, 0x100)]
        if upper != rust_upper_half(code_page):
            sys.exit(f"unicode.rs's CP{code_page} differs from bestfit{code_page}.txt's MBTABLE")
        if any(mb[b] != b for b in range(0x80)):
            sys.exit(f"{code_page}'s lower half is not ASCII")
        for byte, unit in mb.items():
            if wc.get(unit) != byte:
                sys.exit(f"{code_page}: byte {byte:#x} does not round-trip")
        best = sorted((unit, byte) for unit, byte in wc.items() if mb[byte] != unit)
        parts.append(f"/// Windows-{code_page}'s best fits: (UTF-16 unit, byte), by unit.")
        parts.append(f"pub(super) const BEST_FIT_{code_page}: &[(u16, u8)] = &[")
        parts.append(rows(best, 8, lambda e: f"(0x{e[0]:04X}, 0x{e[1]:02X}),"))
        parts.append("];")
        parts.append("")
    pairs = compositions(
        fetch("UnicodeData.txt", UCD_URL.format(UCD_VERSION, "UnicodeData.txt"), args.dir),
        fetch("CompositionExclusions.txt", UCD_URL.format(UCD_VERSION, "CompositionExclusions.txt"), args.dir),
    )
    parts.append("/// Canonical compositions (letter, combining mark, composed), by letter")
    parts.append("/// and mark.")
    parts.append("pub(super) const COMPOSE: &[(u16, u16, u16)] = &[")
    parts.append(rows(pairs, 5, lambda e: f"(0x{e[0]:04X}, 0x{e[1]:04X}, 0x{e[2]:04X}),"))
    parts.append("];")
    with open(args.out, "w", encoding="utf-8") as f:
        f.write("\n".join(parts) + "\n")
    print(f"wrote {args.out}: {len(pairs)} compositions")


if __name__ == "__main__":
    main()
