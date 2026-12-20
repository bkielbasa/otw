#!/usr/bin/env python3
"""Generate crates/otw-win32-core/src/win32/unicode/oem_bestfit.rs: the
best fits of the OEM code pages 437, 850, 852 and 866, as measured on
real Windows (#781).

    scripts/gen-oem-bestfit.py --dir MEASURED [--same-as OTHER ...] [--out FILE]

No licensed table of the OEM code pages' best fits is published (unicode.org's
WindowsBestFit folder has only the ANSI code pages), so OTW records what
Windows itself does: the windows-oracle workflow
(scripts/windows-oracle/windows-oracle.yml and notes/oemfit.md, oemfit.py there)
calls WideCharToMultiByte for every BMP code point in each code page, with
best fit on and with WC_NO_BEST_FIT_CHARS, and MultiByteToWideChar for every
byte. MEASURED is that run's `oemfit` folder (meta.txt, cpNNN.txt from the
`oracle` artifact, out/oemfit); the measurements are not kept in the
repository. --same-as names another run's folder (another Windows build)
that must have measured the very same conversions; the generated file
names it too.

Checks before writing (any failure stops it):
- every byte converts as OTW's own table (oem.rs, from unicode.org's
  CPnnn.TXT) says;
- with WC_NO_BEST_FIT_CHARS, a character in the table is its byte and any
  other character the default character '?' with lpUsedDefaultChar set;
- with best fit on, a character in the table is its byte, any other one
  byte: a best fit (lpUsedDefaultChar clear) or '?' (set).

A best fit is a character not in the code page that Windows gives a byte
other than '?'; one Windows gives '?' needs no entry (OTW gives the default
character for it, and says the default character was used, as Windows does).
"""

import argparse
import os
import re
import sys

CODE_PAGES = [437, 850, 852, 866]
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OEM_RS = os.path.join(ROOT, "crates/otw-win32-core/src/win32/unicode/oem.rs")
OUT = os.path.join(ROOT, "crates/otw-win32-core/src/win32/unicode/oem_bestfit.rs")


def otw_tables():
    """OTW's own OEM tables: code page -> 256 units."""
    with open(OEM_RS, encoding="utf-8") as f:
        source = f.read()
    tables = {}
    for code_page in CODE_PAGES:
        match = re.search(rf"CP{code_page}: \[u16; 128\] = \[(.*?)\];", source, re.S)
        upper = [int(u, 16) for u in re.findall(r"0x([0-9A-F]{4})", match.group(1))]
        tables[code_page] = list(range(0x80)) + upper
    return tables


def read_meta(directory):
    meta = {}
    with open(os.path.join(directory, "meta.txt"), encoding="utf-8") as f:
        for line in f:
            key, _, value = line.partition(":")
            meta[key.strip()] = value.strip()
    return meta


def best_fits(directory, code_page, table):
    """The best fits Windows gave in `code_page`: [(unit, byte)], by unit."""
    byte_of = {unit: byte for byte, unit in enumerate(table)}
    seen_units, seen_bytes, fits, problems = set(), set(), [], []
    with open(os.path.join(directory, f"cp{code_page}.txt"), encoding="ascii") as f:
        for line in f:
            fields = line.split()
            if not fields or fields[0].startswith("#"):
                continue
            if fields[0] == "M":
                byte, units = int(fields[1], 16), fields[2]
                seen_bytes.add(byte)
                if units != f"{table[byte]:04x}":
                    problems.append(f"byte {byte:02x}: Windows U+{units}, OTW U+{table[byte]:04X}")
                continue
            unit = int(fields[1], 16)
            fit, fit_used, exact, exact_used = fields[2:6]
            seen_units.add(unit)
            own = byte_of.get(unit)
            want = (f"{own:02x}", "0") if own is not None else ("3f", "1")
            if (exact, exact_used) != want:
                problems.append(f"U+{unit:04X} without best fit: Windows {exact} used={exact_used}, OTW {want}")
            if own is not None:
                if (fit, fit_used) != want:
                    problems.append(f"U+{unit:04X}: Windows {fit} used={fit_used}, OTW {want}")
            elif len(fit) != 2 or (fit == "3f") != (fit_used == "1"):
                problems.append(f"U+{unit:04X}: Windows {fit} used={fit_used}: not one byte, or '?' and used disagree")
            elif fit != "3f":
                fits.append((unit, int(fit, 16)))
    expected_units = set(range(0x10000)) - set(range(0xD800, 0xE000))
    if seen_units != expected_units or seen_bytes != set(range(0x100)):
        problems.append("the measurement does not cover every BMP code point and byte")
    if problems:
        sys.exit(f"cp{code_page}.txt disagrees with OTW's table:\n  " + "\n  ".join(problems[:50]))
    return sorted(fits)


def describe(meta):
    return f"{meta['windows_product']} {meta['windows_display_version']} (build {meta['windows_build']})"


def same_as_lines(directory, others):
    """Check that other runs measured the same; the header's lines naming them."""
    lines = []
    for other in others:
        for code_page in CODE_PAGES:
            name = f"cp{code_page}.txt"
            with open(os.path.join(directory, name), "rb") as a, open(os.path.join(other, name), "rb") as b:
                if a.read().replace(b"\r", b"") != b.read().replace(b"\r", b""):
                    sys.exit(f"{other}/{name} differs from {directory}/{name}")
        meta = read_meta(other)
        lines += ["//! The same conversions, every one, were measured on", f"//! {describe(meta)}", f"//! in run {meta['run_url']}."]
    return lines


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--dir", required=True, help="the oracle artifact's oemfit folder")
    parser.add_argument("--same-as", action="append", default=[], help="another run's folder that must agree")
    parser.add_argument("--out", default=OUT)
    args = parser.parse_args()

    meta = read_meta(args.dir)
    tables = otw_tables()
    windows = describe(meta)
    parts = [
        "// Generated by scripts/gen-oem-bestfit.py; do not edit.",
        "//! The best fits of the OEM code pages 437, 850, 852 and 866 (#781): the",
        "//! byte WideCharToMultiByte gives, without WC_NO_BEST_FIT_CHARS, for a",
        "//! character the code page lacks (ż as 'z', ☺ as 0x01). A character with",
        "//! no entry is the default character.",
        "//!",
        "//! Measured on real Windows by OTW's windows-oracle workflow",
        "//! (scripts/windows-oracle/oemfit.py): WideCharToMultiByte called",
        "//! for every BMP code point in each code page, with and without",
        "//! WC_NO_BEST_FIT_CHARS, and MultiByteToWideChar for every byte;",
        f"//! on {windows},",
        f"//! runner image {meta['runner_image']}, on {meta['measured_at']},",
        f"//! in GitHub Actions run {meta['run_url']}.",
        *same_as_lines(args.dir, args.same_as),
        "//! The characters each code page has agreed with oem.rs (unicode.org's",
        "//! CPnnn.TXT) for every byte and every code point.",
        "",
    ]
    for code_page in CODE_PAGES:
        fits = best_fits(args.dir, code_page, tables[code_page])
        print(f"{code_page}: {len(fits)} best fits")
        parts.append(f"/// Code page {code_page}'s best fits: (UTF-16 unit, byte), by unit.")
        parts.append(f"pub(super) const BEST_FIT_{code_page}: &[(u16, u8)] = &[")
        for i in range(0, len(fits), 8):
            parts.append("    " + " ".join(f"(0x{u:04X}, 0x{b:02X})," for u, b in fits[i:i + 8]))
        parts.append("];")
        parts.append("")
    with open(args.out, "w", encoding="utf-8") as f:
        f.write("\n".join(parts).rstrip("\n") + "\n")
    print(f"wrote {args.out}")


if __name__ == "__main__":
    main()
