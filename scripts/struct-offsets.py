#!/usr/bin/env python3
"""OTW's structure layouts against the Win32 metadata's (#2125).

    scripts/struct-offsets.py            the differences and what was compared
    scripts/struct-offsets.py --check    fail on a difference not allowed
    scripts/struct-offsets.py --uncompared
                                         the structures OTW's functions take
                                         by pointer that no layout of OTW's
                                         names (read by literal offsets)
    scripts/struct-offsets.py --self-test

scripts/win32-metadata/x64-structs.txt (scripts/win32-pointers.py) has the
x64 and x86 offsets and sizes of the structures the functions OTW
implements take by pointer. What can be read from OTW's sources
mechanically is its layout helpers: `const NAME: Layout =
Layout::new(&[P, D, ...])` (x64.rs's `F` fields: a field's size and
alignment in either process, `Layout::offsets`), named as the structure
is (MSG; MENUITEMINFO for MENUITEMINFOW and MENUITEMINFOA). For each, in
both layouts, every field has to start where one of the metadata's does
(at any depth: a RECT inside is `A(4)` or four `D`s) and end where one
ends (or another starts), and the structure's size has to be the
metadata's (or less: a layout of the first fields only). The handlers'
literal offsets (`va + 24`, `if x64 { 48 } else { 28 }`) cannot be read
so: `--uncompared` lists the structures that have only those.

scripts/win32-metadata/struct-offsets-allowed.txt lists the differences
where OTW is right (`NAME ARCH FIELD-INDEX REASON`; `size` for the size).
"""

import argparse
import os
import re
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TABLE = "scripts/win32-metadata/x64-structs.txt"
ALLOWED = "scripts/win32-metadata/struct-offsets-allowed.txt"

LAYOUT = re.compile(r'const\s+([A-Z][A-Z0-9_]*)\s*:\s*(?:[\w:]*::)?Layout\s*=\s*(?:[\w:]*::)?Layout::(new|sized)\(\s*&\[(.*?)\]\s*\)', re.S)
FIELD = re.compile(r'(?:F::)?(AlignP|Bytes\((\d+)\)|A\((\d+)\)|[DWBPQ])')


def parse_fields(text):
    """x64.rs's `F` fields of a layout's text: ('D',), ('A', n), ..."""
    fields = []
    for part in [p.strip() for p in text.split(",") if p.strip()]:
        m = FIELD.fullmatch(part)
        if not m:
            return None
        if m.group(2):
            fields.append(("Bytes", int(m.group(2))))
        elif m.group(3):
            fields.append(("A", int(m.group(3))))
        else:
            fields.append((m.group(1),))
    return fields


def size_align(field, x64):
    kind = field[0]
    if kind == "D":
        return 4, 4
    if kind == "W":
        return 2, 2
    if kind == "B":
        return 1, 1
    if kind == "P":
        return (8, 8) if x64 else (4, 4)
    if kind == "Q":
        return 8, 8
    if kind == "A":
        return 4 * field[1], 4
    if kind == "Bytes":
        return field[1], 1
    return (0, 8) if x64 else (0, 4)


def offsets(fields, x64):
    """`Layout::offsets`: [(offset, size)] and the structure's size."""
    out, at, most = [], 0, 1
    for field in fields:
        size, align = size_align(field, x64)
        at = (at + align - 1) & ~(align - 1)
        out.append((at, size))
        at += size
        most = max(most, align)
    return out, (at + most - 1) & ~(most - 1)


SIZE_CONST = re.compile(r'const\s+([A-Z][A-Z0-9_]*?)_SIZE(32|64)?\s*:\s*(?:u32|u64|usize|i32)\s*=\s*(0x[0-9a-fA-F_]+|\d[\d_]*)\s*;')


def sources(root):
    """(relative path, text) of the non-test Rust sources."""
    for top in ("crates", "src"):
        for dirpath, dirnames, filenames in os.walk(os.path.join(root, top)):
            dirnames[:] = sorted(d for d in dirnames if d not in ("tests", "target", "testdata"))
            for f in sorted(filenames):
                if not f.endswith(".rs") or f.endswith("_tests.rs") or f == "tests.rs":
                    continue
                path = os.path.join(dirpath, f)
                with open(path, encoding="utf-8", errors="replace") as fh:
                    yield os.path.relpath(path, root).replace(os.sep, "/"), fh.read()


def layouts(root):
    """[(name, sized, fields, path, line)] of OTW's layout helpers."""
    found = []
    for rel, text in sources(root):
        for m in LAYOUT.finditer(text):
            fields = parse_fields(re.sub(r"//[^\n]*", "", m.group(3)))
            if fields is None:
                continue
            found.append((m.group(1), m.group(2) == "sized", fields, rel, text.count("\n", 0, m.start()) + 1))
    return found


def size_constants(root):
    """[(structure's name, arch or None, value, path, line)] of the
    constants named for a structure's size (`DEVMODEW_SIZE`,
    `CONTEXT_SIZE64`)."""
    found = []
    for rel, text in sources(root):
        for m in SIZE_CONST.finditer(text):
            arch = {"32": "x86", "64": "x64"}.get(m.group(2))
            found.append((m.group(1), arch, int(m.group(3).replace("_", ""), 0), rel, text.count("\n", 0, m.start()) + 1))
    return found


def read_table(path):
    """{name: (size64, size32, {field: (off64, size64, off32, size32)})}."""
    found = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            if line.startswith("#") or not line.strip():
                continue
            parts = line.split()
            numbers = [None if p == "-" else int(p) for p in parts[1:]]
            if len(parts) == 3:
                found[parts[0]] = (numbers[0], numbers[1], {})
            else:
                name, _, field = parts[0].partition(".")
                found[name][2][field] = tuple(numbers)
    return found


def candidates(name):
    """The metadata's names a layout's name may mean: itself, its W form,
    its A form (MENUITEMINFO), a tag's (`tagMSG`); NMTTDISPINFO's
    `DISPINFO_W` is NMTTDISPINFOW."""
    out = [name, name + "W", name + "A", "tag" + name]
    for suffix in ("_W", "_A"):
        if name.endswith(suffix):
            out.append(name[:-2] + suffix[1])
    return out


def structure_of(name, table):
    """The metadata's structure a layout's name means (`candidates`)."""
    for candidate in candidates(name):
        if candidate in table:
            return candidate
    return None


def compare(fields, structure, x64):
    """[(field index or 'size', what is wrong)] of a layout in one
    process's layout against the metadata's structure."""
    size64, size32, table = structure
    total = size64 if x64 else size32
    starts, ends = {0}, {total}
    for off64, s64, off32, s32 in table.values():
        at, size = (off64, s64) if x64 else (off32, s32)
        if at is None:
            continue
        starts.add(at)
        ends.update((at, at + size))
    placed, size = offsets(fields, x64)
    wrong = []
    for i, (at, length) in enumerate(placed):
        if length == 0:
            continue
        if at not in starts:
            wrong.append((i, f"starts at {at}, where no field of the metadata's does"))
        elif at + length not in ends:
            wrong.append((i, f"ends at {at + length}, inside a field of the metadata's"))
    if size > total:
        wrong.append(("size", f"is {size} bytes, the metadata's {total}"))
    return wrong


def read_allowed(path):
    found = {}
    if not os.path.exists(path):
        return found
    with open(path, encoding="utf-8") as f:
        for line in f:
            if line.startswith("#") or not line.strip():
                continue
            parts = line.split(None, 3)
            found[(parts[0], parts[1], parts[2])] = parts[3].strip() if len(parts) > 3 else ""
    return found


def survey(root):
    """(differences, compared, unknown layouts, uncompared structures):
    differences [(layout, structure, arch, field, text, path, line)]."""
    table = read_table(os.path.join(root, TABLE))
    differences, compared, unknown = [], set(), []
    for name, _, fields, path, line in layouts(root):
        structure = structure_of(name, table)
        if structure is None:
            unknown.append((name, path, line))
            continue
        compared.add(structure)
        for arch, x64 in (("x64", True), ("x86", False)):
            for field, text in compare(fields, table[structure], x64):
                differences.append((name, structure, arch, str(field), text, path, line))
    # A size constant is either process's size, or the one its name says.
    for name, arch, value, path, line in size_constants(root):
        structure = structure_of(name, table)
        if structure is None:
            continue
        compared.add(structure)
        size64, size32 = table[structure][:2]
        sizes = {"x64": [size64], "x86": [size32]}.get(arch, [size64, size32])
        if value not in sizes:
            differences.append((name + "_SIZE" + {"x64": "64", "x86": "32"}.get(arch, ""), structure, arch or "any", "size",
                                f"is {value}, the metadata's {' or '.join(map(str, sizes))}", path, line))
    uncompared = sorted(set(table) - compared)
    return differences, compared, unknown, uncompared


def self_test():
    assert parse_fields("P, D, A(4), Bytes(32), F::AlignP") == [("P",), ("D",), ("A", 4), ("Bytes", 32), ("AlignP",)]
    assert parse_fields("P, Foo") is None
    # MSG: hwnd, message, wParam, lParam, time, pt (x, y).
    msg = [("P",), ("D",), ("P",), ("P",), ("D",), ("D",), ("D",)]
    assert offsets(msg, True) == ([(0, 8), (8, 4), (16, 8), (24, 8), (32, 4), (36, 4), (40, 4)], 48)
    assert offsets(msg, False)[1] == 28
    table = {"hwnd": (0, 8, 0, 4), "message": (8, 4, 4, 4), "wParam": (16, 8, 8, 4), "lParam": (24, 8, 12, 4),
             "time": (32, 4, 16, 4), "pt": (36, 8, 20, 8), "pt.x": (36, 4, 20, 4), "pt.y": (40, 4, 24, 4)}
    structure = (48, 28, table)
    assert compare(msg, structure, True) == [] and compare(msg, structure, False) == []
    # The point as one A(2) is right too; a D for wParam is not (x64).
    assert compare(msg[:5] + [("A", 2)], structure, True) == []
    wrong = compare([("P",), ("D",), ("D",), ("P",)], structure, True)
    assert wrong == [(2, "ends at 20, inside a field of the metadata's"), (3, "starts at 24, where no field of the metadata's does")] or \
        wrong[0][0] == 2, wrong
    assert compare(msg + [("Q",)], structure, True)[-1][0] == "size"
    assert structure_of("MENUITEMINFO", {"MENUITEMINFOW": 1}) == "MENUITEMINFOW"
    tmp = tempfile.mkdtemp()
    os.makedirs(os.path.join(tmp, "crates", "c"))
    with open(os.path.join(tmp, "crates", "c", "a.rs"), "w") as f:
        f.write("pub const MSG: Layout = Layout::new(&[P, D, P, P,\n    D, D, D]);\nconst X: Layout = Layout::sized(&[D, Q]);\n"
                "const MSG_SIZE64: u32 = 48;\nconst MSG_SIZE: usize = 0x1C;\nconst MSG_FLAGS: u32 = 3;\n")
    found = layouts(tmp)
    assert [(n, s, len(fs), line) for n, s, fs, _, line in found] == [("MSG", False, 7, 1), ("X", True, 2, 3)], found
    sizes = [(n, a, v) for n, a, v, _, _ in size_constants(tmp)]
    assert sizes == [("MSG", "x64", 48), ("MSG", None, 28)], sizes
    os.makedirs(os.path.join(tmp, TABLE.rsplit("/", 1)[0]))
    with open(os.path.join(tmp, TABLE), "w") as f:
        f.write("# x\nMSG 48 28\n" + "".join(f"MSG.{k} {' '.join(map(str, v))}\n" for k, v in table.items()))
    differences, compared, unknown, uncompared = survey(tmp)
    assert compared == {"MSG"} and unknown == [("X", "crates/c/a.rs", 3)] and uncompared == [], (compared, unknown)
    assert differences == [], differences
    print("struct-offsets self-test: ok")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", default=ROOT)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--uncompared", action="store_true")
    parser.add_argument("--self-test", action="store_true")
    options = parser.parse_args()
    if options.self_test:
        self_test()
        return 0
    differences, compared, unknown, uncompared = survey(options.root)
    allowed = read_allowed(os.path.join(options.root, ALLOWED))
    if options.uncompared:
        print("\n".join(uncompared))
        return 0
    left = [d for d in differences if (d[0], d[2], d[3]) not in allowed]
    for name, structure, arch, field, text, path, line in left:
        print(f"{path}:{line}: {name} ({structure}) {arch} field {field} {text}")
    seen = {(d[0], d[2], d[3]) for d in differences}
    stale = [k for k in allowed if k not in seen]
    for key in stale:
        print(f"struct-offsets: {' '.join(key)} is allowed but no difference (take it out)")
    for key, reason in allowed.items():
        if not reason:
            print(f"struct-offsets: {' '.join(key)} is allowed without a reason")
    if not options.check:
        print(f"struct-offsets: {len(compared)} structures compared with OTW's layouts, "
              f"{len(uncompared)} read by literal offsets only (--uncompared), "
              f"{len(unknown)} layouts the metadata has no structure for: "
              + ", ".join(n for n, _, _ in unknown))
    if options.check:
        if left or stale or any(not r for r in allowed.values()):
            return 1
        print(f"struct-offsets: {len(compared)} structures as the metadata has them")
    return 0


if __name__ == "__main__":
    sys.exit(main())
