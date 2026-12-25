#!/usr/bin/env python3
"""Compare a probe's output three ways (#2222): Windows, OTW with its own
DLLs, and OTW in the local native DLL diagnosis (docs/native-dll-overrides.md).

    threeway.py WINDOWS.txt OTW.txt [NATIVE.txt] [--log NATIVE.err]
    threeway.py --dirs WINDIR OTWDIR [NATIVEDIR]   (files of the same name)
    threeway.py --self-test

--ignore-le compares the lines without their "le=N" (the last error,
which no program reads after these messages); --equal lists the equal
lines too.

Each OTW output is aligned with Windows' (difflib, line by line), and each
line of Windows' that OTW does not print, and each line OTW prints that
Windows does not, is put in one class:

- equal: OTW prints it where Windows does (counted, listed with --equal);
- control: OTW differs, OTW with the native DLL prints what Windows does:
  the bug is in OTW's version of the control;
- lower: both OTW runs differ from Windows: the bug is in OTW's lower
  layers (user32, gdi32, ...), or the native DLL needs something OTW
  lacks; the native run's report (--log, or NAME.err next to the native
  output) says which functions it called that OTW lacks;
- native-only: OTW prints what Windows does and the native run does not;
- unclassified: OTW differs and there is no native run (version 6, whose
  native DLL does not run on OTW, #2215).

The native run tells the layer only: the truth is Windows' output.
"""
import difflib
import os
import re
import sys

CLASSES = ("control", "lower", "unclassified", "native-only")


LAST_ERROR = re.compile(r" le=\d+")
IGNORE_LE = False


def read_lines(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        lines = [line.rstrip("\r\n").rstrip() for line in f]
    return [LAST_ERROR.sub("", line) for line in lines] if IGNORE_LE else lines


def matched(a, b):
    """Which lines of a have a partner in b, which of b one in a, and the
    differing blocks as (a_from, a_to, b_from, b_to)."""
    sm = difflib.SequenceMatcher(None, a, b, autojunk=False)
    in_a = [False] * len(a)
    in_b = [False] * len(b)
    blocks = []
    for tag, i1, i2, j1, j2 in sm.get_opcodes():
        if tag == "equal":
            for k in range(i2 - i1):
                in_a[i1 + k] = True
                in_b[j1 + k] = True
        else:
            blocks.append((i1, i2, j1, j2))
    return in_a, in_b, blocks


def classify(windows, otw, native=None):
    """The comparison: a dict with the counts and the hunks. Each hunk is
    (section, [(class, 'W'|'O', line)...])."""
    w_ok, o_ok, blocks = matched(windows, otw)
    if native is not None:
        wn_ok, n_ok, _ = matched(windows, native)
        native_extra = {}
        for k, line in enumerate(native):
            if not n_ok[k]:
                native_extra[line] = native_extra.get(line, 0) + 1
    sections = []
    current = ""
    for line in windows:
        if line and not line.startswith(" "):
            current = line
        sections.append(current)
    counts = {c: 0 for c in CLASSES}
    counts["equal"] = sum(1 for k in range(len(windows)) if w_ok[k] and (native is None or wn_ok[k]))
    hunks = []
    for i1, i2, j1, j2 in blocks:
        rows = []
        for i in range(i1, i2):
            if native is None:
                c = "unclassified"
            else:
                c = "control" if wn_ok[i] else "lower"
            counts[c] += 1
            rows.append((c, "W", windows[i]))
        for j in range(j1, j2):
            line = otw[j]
            if native is None:
                c = "unclassified"
            elif native_extra.get(line, 0) > 0:
                native_extra[line] -= 1
                c = "lower"
            else:
                c = "control"
            counts[c] += 1
            rows.append((c, "O", line))
        section = sections[i1] if i1 < len(sections) else (sections[-1] if sections else "")
        hunks.append((section, i1 + 1, j1 + 1, rows))
    if native is not None:
        for k in range(len(windows)):
            if w_ok[k] and not wn_ok[k]:
                counts["native-only"] += 1
    return {"counts": counts, "hunks": hunks, "equal_lines": [windows[k] for k in range(len(windows)) if w_ok[k]]}


NATIVE_REPORT = re.compile(r"^\[native\] .*(called .*which OTW lacks|summary:|diagnostic mode)")


def native_report(path):
    if not path or not os.path.exists(path):
        return []
    return [line for line in read_lines(path) if NATIVE_REPORT.search(line)]


def report(name, windows, otw, native=None, log_lines=(), show_equal=False, out=sys.stdout):
    result = classify(windows, otw, native)
    c = result["counts"]
    print(f"== {name}: Windows {len(windows)} lines, OTW {len(otw)}" + (f", OTW+native {len(native)}" if native is not None else ", no native run"),
          file=out)
    print(f"   equal everywhere {c['equal']}; OTW's control {c['control']}; lower layers {c['lower']}; "
          f"unclassified {c['unclassified']}; native only {c['native-only']}", file=out)
    for line in log_lines:
        print(f"   {line}", file=out)
    for section, wline, oline, rows in result["hunks"]:
        print(f"@@ {section} (Windows line {wline}, OTW line {oline})", file=out)
        for cls, who, line in rows:
            print(f"  {cls:<12} {who} {line}", file=out)
    if show_equal:
        for line in result["equal_lines"]:
            print(f"  equal        = {line}", file=out)
    return result


def run_dirs(windir, otwdir, nativedir, show_equal):
    names = sorted(n for n in os.listdir(windir) if n.endswith(".txt"))
    total = {c: 0 for c in CLASSES + ("equal",)}
    for n in names:
        o = os.path.join(otwdir, n)
        if not os.path.exists(o):
            print(f"== {n}: no OTW output")
            continue
        nat = os.path.join(nativedir, n) if nativedir else None
        native = read_lines(nat) if nat and os.path.exists(nat) else None
        log = native_report(nat[:-4] + ".err") if native is not None else []
        r = report(n[:-4], read_lines(os.path.join(windir, n)), read_lines(o), native, log, show_equal)
        for k, v in r["counts"].items():
            total[k] += v
    print(f"== all: equal {total['equal']}; OTW's control {total['control']}; lower layers {total['lower']}; "
          f"unclassified {total['unclassified']}; native only {total['native-only']}")


def self_test():
    import io
    windows = ["probe", "report:", "  a 1", "  b 2", "  c 3", "  d 4", "done"]
    # OTW gets b and d wrong and prints an extra line; the native gets b
    # right (OTW's control) and d wrong in the same way (lower), and
    # prints the extra line too (lower).
    otw = ["probe", "report:", "  a 1", "  b 9", "  c 3", "  extra", "  d 5", "done"]
    native = ["probe", "report:", "  a 1", "  b 2", "  c 3", "  extra", "  d 5", "done"]
    r = classify(windows, otw, native)
    c = r["counts"]
    assert c["equal"] == 5, c
    assert c["control"] == 2, c  # W "b 2" and O "b 9"
    assert c["lower"] == 3, c  # W "d 4", O "extra", O "d 5"
    assert c["native-only"] == 0, c
    classes = sorted((cls, who, line) for _, _, _, rows in r["hunks"] for cls, who, line in rows)
    assert ("control", "W", "  b 2") in classes and ("control", "O", "  b 9") in classes, classes
    assert ("lower", "W", "  d 4") in classes and ("lower", "O", "  extra") in classes, classes
    assert all(section == "report:" for section, _, _, _ in r["hunks"]), r["hunks"]
    # Without a native run every difference is unclassified.
    c = classify(windows, otw)["counts"]
    assert c["unclassified"] == 5 and c["control"] == 0 and c["equal"] == 5, c
    # A line only the native run gets wrong.
    c = classify(windows, windows, ["probe", "report:", "  a 0", "  b 2", "  c 3", "  d 4", "done"])["counts"]
    assert c["native-only"] == 1 and c["equal"] == 6 and c["control"] == 0, c
    # The report prints the counts and tags each line.
    buf = io.StringIO()
    report("t", windows, otw, native, ["[native] summary: loaded comctl32.dll (x64)"], out=buf)
    text = buf.getvalue()
    assert "OTW's control 2; lower layers 3" in text, text
    assert "  control      W   b 2" in text and "  lower        O   extra" in text, text
    assert "[native] summary" in text, text
    assert NATIVE_REPORT.search("[native] comctl32.dll called USER32.dll!Foo, which OTW lacks")
    assert not NATIVE_REPORT.search("[native]   comctl32.dll needs KERNEL32.dll!Bar")
    assert LAST_ERROR.sub("", "  list LVM_INSERTITEMA 0 ptr -> 0 le=6") == "  list LVM_INSERTITEMA 0 ptr -> 0"
    print("threeway.py self-test: ok")


def main(argv):
    global IGNORE_LE
    args = [a for a in argv if not a.startswith("--")]
    show_equal = "--equal" in argv
    IGNORE_LE = "--ignore-le" in argv
    if "--self-test" in argv:
        self_test()
        return 0
    if "--dirs" in argv:
        if len(args) not in (2, 3):
            print(__doc__, file=sys.stderr)
            return 2
        run_dirs(args[0], args[1], args[2] if len(args) == 3 else None, show_equal)
        return 0
    log = None
    if "--log" in argv:
        k = argv.index("--log")
        log = argv[k + 1]
        args = [a for a in args if a != log]
    if len(args) not in (2, 3):
        print(__doc__, file=sys.stderr)
        return 2
    native = read_lines(args[2]) if len(args) == 3 else None
    if log is None and len(args) == 3:
        log = args[2][:-4] + ".err" if args[2].endswith(".txt") else None
    report(os.path.basename(args[0]), read_lines(args[0]), read_lines(args[1]), native, native_report(log), show_equal)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
