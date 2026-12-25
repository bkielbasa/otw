#!/usr/bin/env python3
"""OTW's argument counts against the Win32 metadata's (#2127).

    scripts/arg-counts.py --counts DUMP     write the list of differences
    scripts/arg-counts.py --check [--counts DUMP]
    scripts/arg-counts.py --self-test

A 32-bit stdcall function pops its arguments' stack dwords: OTW's
`arg_count` (`SystemCalls::arg_count`, what the CPU hook reads and the
handlers pop as `args.len()`) has to be that many, or the program's
stack pointer moves and its frame is corrupt. On x86 a double, a 64-bit
integer and an 8-byte structure by value take two dwords; a cdecl or
varargs function pops nothing (the caller does), so its count is not
compared. A 64-bit call has one register or stack slot per argument
(`SystemCalls::arg_count64`; x64.rs's `split_args` takes the 32-bit
handler's second dword of a 64-bit value away).

The metadata's side is scripts/win32-metadata/x64-args.txt (one letter
per argument) and x86-args.txt (the x86 calls that are not one stdcall
dword per argument), both written by scripts/win32-pointers.py. OTW's
side is what `src/leaves/arg_counts_tests.rs` asks the real chains: with
`OTW_ARG_COUNTS_OUT=FILE` it writes `DLL NAME COUNT32 COUNT64` per
function OTW counts (`-` none). From that dump, `--counts` writes
scripts/win32-metadata/arg-count-diffs.txt: `ARCH DLL NAME OTW METADATA
STATUS`, STATUS `allowed` (OTW is right: arg-counts-allowed.txt says why),
`#N` (OTW is wrong, issue N is to fix it) or `wrong` (not looked at).

`--check` fails on a `wrong` line, an allow-list entry without a reason
or one that is no difference any more, and a list whose metadata numbers
are not the tables' (regenerate it). Without `--counts` it reads the
committed list (no build needed: under a second); the Rust test fails
on a difference the allow-list does not have.
"""

import argparse
import collections
import importlib.util
import os
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TABLES = "scripts/win32-metadata"
DIFFS = os.path.join(TABLES, "arg-count-diffs.txt")
ALLOWED = os.path.join(TABLES, "arg-counts-allowed.txt")


def pointers_module(root):
    spec = importlib.util.spec_from_file_location("win32_pointers", os.path.join(root, "scripts", "win32-pointers.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def expected(x64, x86):
    """{(dll, name): (x64 arguments or None, (x86 dwords, convention) or
    None)} from the two tables (`read_table`, `read_x86_table`)."""
    found = {}
    for key, (kinds, _) in x64.items():
        found[key] = (len(kinds), (len(kinds), "s"))
    for key, call in x86.items():
        found[key] = (found.get(key, (None, None))[0], call)
    return found


def read_counts(path):
    """{(dll, name): (count32, count64)} of the Rust test's dump."""
    found = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            if not line.strip():
                continue
            dll, name, c32, c64 = line.split()
            found[(dll, name)] = (None if c32 == "-" else int(c32), None if c64 == "-" else int(c64))
    return found


def differences(want, counts):
    """(arch, dll, name, OTW's count, the metadata's) of each difference,
    as the Rust test finds them."""
    out = []
    for (dll, name), (c32, c64) in sorted(counts.items()):
        x64, x86 = want.get((dll, name), (None, None))
        if c32 is not None and x86 is not None and x86[1] == "s" and c32 != x86[0]:
            out.append(("x86", dll, name, c32, x86[0]))
        convention = x86[1] if x86 else "s"
        if c64 is not None and x64 is not None and convention != "v" and c64 != x64:
            out.append(("x64", dll, name, c64, x64))
    return out


def read_allowed(path):
    """{(arch, dll, name, count): reason}; a line without a reason has ""."""
    found = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            if line.startswith("#") or not line.strip():
                continue
            parts = line.split(None, 4)
            found[(parts[0], parts[1], parts[2], int(parts[3]))] = parts[4].strip() if len(parts) > 4 else ""
    return found


def status(allowed, arch, dll, name, count):
    reason = allowed.get((arch, dll, name, count))
    if reason is None:
        return "wrong"
    if reason.startswith("#") and reason[1:].split()[0].isdigit():
        return reason.split()[0]
    return "allowed"


def diff_lines(diffs, allowed, notice, version):
    header = [
        "# OTW's argument counts that are not the Win32 metadata's (#2127):",
        "# ARCH DLL FUNCTION OTW'S-COUNT METADATA'S STATUS; `x86` a 32-bit stdcall",
        "# function's stack dwords, `x64` a 64-bit call's arguments; STATUS",
        "# `allowed` (OTW is right, arg-counts-allowed.txt says why), `#N` (wrong in",
        "# OTW, issue N) or `wrong`. Written by scripts/arg-counts.py from the counts",
        "# src/leaves/arg_counts_tests.rs writes; the metadata's numbers are from",
        f"# Windows.Win32.winmd of Microsoft's Win32 metadata {version}",
        "# (https://github.com/microsoft/win32metadata), under the MIT License;",
        "# names and numbers only. Do not edit.",
        "#",
    ] + ["# " + line if line else "#" for line in notice.splitlines()]
    return header + [f"{a} {d} {n} {c} {m} {status(allowed, a, d, n, c)}" for a, d, n, c, m in diffs]


def read_diffs(path):
    out = []
    with open(path, encoding="utf-8") as f:
        for line in f:
            if line.startswith("#") or not line.strip():
                continue
            a, d, n, c, m, s = line.split()
            out.append((a, d, n, int(c), int(m), s))
    return out


def problems(diffs, allowed, want):
    """What `--check` fails on, as text lines."""
    found = []
    seen = set()
    for a, d, n, c, m, *_ in diffs:
        seen.add((a, d, n, c))
        if status(allowed, a, d, n, c) == "wrong":
            found.append(f"{a} {d} {n}: OTW counts {c}, the metadata {m} (fix it, or allow it with its reason)")
        x64, x86 = want.get((d, n), (None, None))
        now = x64 if a == "x64" else (x86[0] if x86 else None)
        if now != m:
            found.append(f"{a} {d} {n}: the list says the metadata has {m}, the tables {now} (run --counts again)")
    for key, reason in sorted(allowed.items()):
        if not reason:
            found.append(f"{' '.join(map(str, key))}: allowed without a reason")
        if key not in seen:
            found.append(f"{' '.join(map(str, key))}: allowed, but no difference (take it out)")
    return found


def metadata_version(path):
    with open(path, encoding="utf-8") as f:
        for line in f:
            if "Win32 metadata " in line:
                return line.split("Win32 metadata ", 1)[1].split()[0]
    return "(version unknown)"


def summary(diffs):
    by = collections.Counter((s if s != "allowed" else "allowed", a, d) for a, d, _, _, _, s in diffs)
    return [f"{n:4} {a} {d} {s}" for (s, a, d), n in sorted(by.items(), key=lambda x: (-x[1], x[0]))]


def self_test():
    tmp = tempfile.mkdtemp()
    x64 = {("k.dll", "Two"): ("ii", "i"), ("k.dll", "Point"): ("hv", "i"), ("k.dll", "Print"): ("p", "i"),
           ("k.dll", "Ok"): ("p", "i"), ("k.dll", "Free"): ("pp", "i")}
    x86 = {("k.dll", "Point"): (3, "s"), ("k.dll", "Print"): (1, "v"), ("k.dll", "Free"): (2, "c")}
    want = expected(x64, x86)
    assert want[("k.dll", "Two")] == (2, (2, "s")) and want[("k.dll", "Point")] == (2, (3, "s"))
    counts = {("k.dll", "Two"): (3, 2), ("k.dll", "Point"): (2, 2), ("k.dll", "Print"): (4, 9),
              ("k.dll", "Ok"): (1, 1), ("k.dll", "Free"): (0, None)}
    path = os.path.join(tmp, "counts.txt")
    with open(path, "w", encoding="utf-8") as f:
        for (d, n), (a, b) in counts.items():
            f.write(f"{d} {n} {'-' if a is None else a} {'-' if b is None else b}\n")
    assert read_counts(path) == counts
    # A count of two dwords where the POINT takes three; a varargs and a
    # cdecl function are not compared on x86 (nor varargs on x64).
    got = differences(want, counts)
    assert got == [("x86", "k.dll", "Point", 2, 3), ("x86", "k.dll", "Two", 3, 2)], got
    allowed_path = os.path.join(tmp, "allowed.txt")
    with open(allowed_path, "w", encoding="utf-8") as f:
        f.write("# x\nx86 k.dll Point 2 #77 the POINT is read as one dword\nx86 k.dll Gone 1 a reason\nx64 k.dll Ok 1\n")
    allowed = read_allowed(allowed_path)
    lines = diff_lines(got, allowed, "MIT License", "0")
    assert lines[-2:] == ["x86 k.dll Point 2 3 #77", "x86 k.dll Two 3 2 wrong"], lines[-2:]
    with open(os.path.join(tmp, "diffs.txt"), "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    diffs = read_diffs(os.path.join(tmp, "diffs.txt"))
    found = problems(diffs, allowed, want)
    assert any("Two: OTW counts 3" in p for p in found), found
    assert any("Gone 1: allowed, but no difference" in p for p in found), found
    assert any("Ok 1: allowed without a reason" in p for p in found), found
    assert not any("Point" in p for p in found), found
    stale = problems([("x86", "k.dll", "Point", 2, 4, "#77")], allowed, want)
    assert any("the tables 3" in p for p in stale), stale
    print("arg-counts self-test: ok")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", default=ROOT)
    parser.add_argument("--counts", help="the counts src/leaves/arg_counts_tests.rs wrote")
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--summary", action="store_true", help="the differences by DLL")
    parser.add_argument("--self-test", action="store_true")
    options = parser.parse_args()
    if options.self_test:
        self_test()
        return 0
    root = options.root
    wp = pointers_module(root)
    want = expected(wp.read_table(os.path.join(root, wp.OUT)), wp.read_x86_table(os.path.join(root, wp.OUT_X86)))
    allowed = read_allowed(os.path.join(root, ALLOWED))
    diffs_path = os.path.join(root, DIFFS)
    if options.counts:
        got = differences(want, read_counts(options.counts))
        lines = diff_lines(got, allowed, wp.MIT_NOTICE, metadata_version(os.path.join(root, wp.OUT)))
        if not options.check:
            with open(diffs_path, "w", encoding="utf-8") as f:
                f.write("\n".join(lines) + "\n")
            print(f"arg-counts: {len(read_counts(options.counts))} functions counted, {len(got)} differences -> {DIFFS}")
        diffs = [(a, d, n, c, m, status(allowed, a, d, n, c)) for a, d, n, c, m in got]
    else:
        diffs = read_diffs(diffs_path)
    if options.summary:
        print("\n".join(summary(diffs)))
    if options.check:
        found = problems(diffs, allowed, want)
        for line in found:
            print("arg-counts:", line)
        if found:
            return 1
        print(f"arg-counts: {len(diffs)} differences, each allowed or an issue's")
    return 0


if __name__ == "__main__":
    sys.exit(main())
