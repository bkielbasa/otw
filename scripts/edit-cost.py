#!/usr/bin/env python3
"""What an edit costs: the check, the test build and the test run after a
one-line edit in a piece of OTW (#2821).

For each piece it puts one more line into a function of the piece (so the
code below it moves, as after a real edit), runs the usual cycle and writes
one line of JSON per step:

  check   scripts/cargo.sh check --workspace --tests
  build   scripts/cargo.sh test -p CRATE --lib --no-run
  run     scripts/cargo.sh test -p CRATE --lib

Each step's line has the wall time, the CPU time (user + system, of every
process below it), the largest process's memory, the whole step's peak
memory where the cgroup tells it, how many CPUs other work kept busy
meanwhile, and each rustc's own figures (this script is RUSTC_WRAPPER too).
Compare CPU times: the build hosts are shared.

usage (in a run folder on a build host; it edits the sources and puts them
back when it ends):
  scripts/edit-cost.py --out target/cost.jsonl [--piece NAME]... [--takes 2]
      [--steps check,build,run] [--label TEXT]
      [--test-crate CRATE] [-- CARGO ARGUMENTS]
  scripts/edit-cost.py --table target/cost.jsonl
  scripts/edit-cost.py --self-test
"""

import argparse
import glob
import json
import os
import re
import subprocess
import sys
import time

# Piece: the file edited (below the `src/win32` of the crate that has it),
# the function.
PIECES = {
    "smallapi": ("smallapi/shlwapi_path.rs", "root"),
    "dbghelp": ("dbghelp/sym.rs", "refresh"),
    "dialogs": ("filedlg.rs", "short_alias"),
    "apps": ("apps/notepad/mod.rs", "changed"),
    "console": ("console/screen.rs", "tab"),
    "cmd": ("cmd/files.rs", "type_files"),
    "controls": ("controls/combo.rs", "combo_drop"),
    "ucrt": ("ucrt/runtime.rs", "static_text"),
    "user": ("user/painting.rs", "text_width"),
    # A test alone: what every piece's test-only edit costs.
    "core-test": ("smallapi/shlwapi_path_tests.rs", ""),
    # Leaves that are crates already, small to large.
    "audio": ("audio/dsound.rs", "waveformatex"),
    "gdiplus": ("gdiplus/text.rs", "outline"),
    "net": ("ws2.rs", "info"),
    "comctl": ("tabs.rs", "invalidate"),
}


def place(piece, root="."):
    """The crate that has the piece now, its file, the function edited."""
    name, function = PIECES[piece]
    found = glob.glob(os.path.join(root, "crates/*/src/win32", name))
    if len(found) != 1:
        raise ValueError(f"{piece}: {name} is in {len(found)} crates")
    return os.path.relpath(found[0], root).split(os.sep)[1], found[0], function


def edited(text, function, number):
    """`text` with one more line at the start of `function`'s body (""
    for the file's first function)."""
    head = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?fn\s+" + (re.escape(function) if function else r"\w+") + r"\b")
    lines = text.split("\n")
    for i, line in enumerate(lines):
        if head.match(line):
            for j in range(i, len(lines)):
                if lines[j].rstrip().endswith("{"):
                    lines.insert(j + 1, f"    let _ = ::core::hint::black_box({number}u32);")
                    return "\n".join(lines)
            break
    raise ValueError(f"no function {function!r} with a body")


def rustc(argv):
    """As RUSTC_WRAPPER: run rustc, note what it took."""
    log = os.environ.get("EDIT_COST_LOG")
    if not log or "--crate-name" not in argv:
        os.execvp(argv[0], argv)
    began = time.monotonic()
    pid = os.fork()
    if pid == 0:
        os.execvp(argv[0], argv)
    _, status, used = os.wait4(pid, 0)
    emit = next((a for a in argv if a.startswith("--emit")), "")
    note = {
        "crate": argv[argv.index("--crate-name") + 1],
        "test": "--test" in argv,
        "check": "link" not in emit,
        "cpu": round(used.ru_utime + used.ru_stime, 2),
        "wall": round(time.monotonic() - began, 2),
        "mb": megabytes(used.ru_maxrss),
    }
    with open(log, "a", encoding="utf-8") as out:
        out.write(json.dumps(note) + "\n")
    return os.waitstatus_to_exitcode(status) & 0xFF


def megabytes(maxrss):
    # Bytes on macOS, KB on Linux.
    return round(maxrss / (1 << 20 if sys.platform == "darwin" else 1 << 10))


def busy_seconds():
    """The CPU seconds the whole host has spent working (None: not Linux)."""
    try:
        with open("/proc/stat", encoding="ascii") as f:
            v = [int(x) for x in f.readline().split()[1:9]]
    except OSError:
        return None
    return (sum(v) - v[3] - v[4]) / os.sysconf("SC_CLK_TCK")


class Peak:
    """The cgroup's peak memory since it was made (Linux 6.12 and later)."""

    def __init__(self):
        self.file = None
        try:
            with open("/proc/self/cgroup", encoding="ascii") as f:
                group = f.readline().strip().split("::", 1)[1]
            self.file = open(f"/sys/fs/cgroup{group}/memory.peak", "r+", encoding="ascii")
            self.file.write("r")
            self.file.flush()
        except (OSError, IndexError):
            self.file = None

    def mb(self):
        if self.file is None:
            return None
        self.file.seek(0)
        value = int(self.file.read())
        self.file.close()
        return round(value / (1 << 20))


def command(step, crate, cargo_args):
    base = ["scripts/cargo.sh"]
    if step == "check":
        return base + ["check", "--workspace", "--tests"] + cargo_args
    tail = ["--no-run"] if step == "build" else []
    return base + ["test", "-p", crate, "--lib"] + tail + cargo_args


def measure(step, crate, cargo_args, limit):
    log = os.path.abspath("target/edit-cost-units.jsonl")
    said = os.path.abspath("target/edit-cost-output.txt")
    os.makedirs("target", exist_ok=True)
    open(log, "w", encoding="utf-8").close()
    env = dict(os.environ, EDIT_COST_LOG=log, RUSTC_WRAPPER=os.path.abspath(__file__))
    peak, busy, began = Peak(), busy_seconds(), time.monotonic()
    with open(said, "w", encoding="utf-8") as out:
        child = subprocess.Popen(["timeout", str(limit)] + command(step, crate, cargo_args), stdout=out, stderr=out, env=env)
        _, status, used = os.wait4(child.pid, 0)
        child.returncode = os.waitstatus_to_exitcode(status)
    wall = time.monotonic() - began
    cpu = used.ru_utime + used.ru_stime
    now = busy_seconds()
    with open(said, encoding="utf-8", errors="replace") as f:
        output = f.read()
    with open(log, encoding="utf-8") as f:
        units = [json.loads(line) for line in f]
    row = {
        "step": step,
        "exit": child.returncode,
        "wall": round(wall, 1),
        "cpu": round(cpu, 1),
        "mb": megabytes(used.ru_maxrss),
        "peak_mb": peak.mb(),
        "others": None if busy is None else round(max(0.0, now - busy - cpu) / wall, 1),
        "tests": tests(output),
        "units": units,
    }
    if child.returncode:
        row["output"] = output[-1500:]
    return row


def tests(output):
    """[passed, failed] of a test run's output (None: no tests ran)."""
    found = re.findall(r"^test result: .*?(\d+) passed; (\d+) failed", output, re.M)
    return [sum(int(p) for p, _ in found), sum(int(f) for _, f in found)] if found else None


def run(options):
    steps = options.steps.split(",")
    pieces = options.piece or list(PIECES)
    kept = {}
    with open(options.out, "a", encoding="utf-8") as out:

        def note(row, **more):
            row = {"label": options.label, **more, **row}
            out.write(json.dumps(row) + "\n")
            out.flush()
            print(brief(row), flush=True)
            if row["exit"]:
                print(row.get("output", ""), flush=True)

        try:
            # What is there already is brought up to date, and not counted.
            for crate in sorted({options.test_crate or place(p)[0] for p in pieces}):
                for step in steps:
                    note(measure(step, crate, options.cargo, options.limit), piece="(warm-up)", take=0)
            for piece in pieces:
                crate, path, function = place(piece)
                crate = options.test_crate or crate
                for take in range(1, options.takes + 1):
                    with open(path, encoding="utf-8") as f:
                        text = f.read()
                    kept.setdefault(path, text)
                    with open(path, "w", encoding="utf-8") as f:
                        f.write(edited(text, function, take))
                    for step in steps:
                        note(measure(step, crate, options.cargo, options.limit), piece=piece, take=take)
        finally:
            for path, text in kept.items():
                with open(path, "w", encoding="utf-8") as f:
                    f.write(text)


def brief(row):
    units = sorted(row["units"], key=lambda u: -u["cpu"])
    shown = ", ".join(f"{u['crate']}{' (test)' if u['test'] else ''} {u['cpu']:.0f}s" for u in units[:4])
    return (
        f"{row['label']} {row['piece']} #{row['take']} {row['step']}: exit {row['exit']}, wall {row['wall']}, "
        f"cpu {row['cpu']}, {row['mb']} MB (all {row['peak_mb']}), others {row['others']}, tests {row['tests']}, "
        f"{len(units)} rustc: {shown}"
    )


def table(rows):
    """A Markdown table: a row for each label and piece, the takes side by side."""
    cells, order = {}, []
    for row in rows:
        if row["take"] == 0:
            continue
        key = (row["label"], row["piece"])
        if key not in order:
            order.append(key)
        cells.setdefault(key, {}).setdefault(row["step"], []).append(row)
    lines = ["| label | piece | check CPU s | build CPU s | run CPU s | wall s (check, build, run) | largest process MB | others' CPUs |", "|---|---|---|---|---|---|---|---|"]
    for key in order:
        steps = cells[key]

        def takes(step, field):
            return " / ".join(f"{r[field]:.0f}" if r[field] is not None else "-" for r in steps.get(step, [])) or "-"

        every = [r for rs in steps.values() for r in rs]
        others = [r["others"] for r in every if r["others"] is not None]
        lines.append(
            f"| {key[0]} | {key[1]} | {takes('check', 'cpu')} | {takes('build', 'cpu')} | {takes('run', 'cpu')} | "
            f"{takes('check', 'wall')}; {takes('build', 'wall')}; {takes('run', 'wall')} | {max(r['mb'] for r in every)} | "
            f"{f'{min(others)}-{max(others)}' if others else '-'} |"
        )
    return "\n".join(lines)


def self_test():
    text = "use a;\n\npub(crate) fn one(\n    x: u32,\n) -> u32 {\n    x\n}\nfn two() {\n}\n"
    once = edited(text, "one", 1)
    assert once == text.replace(") -> u32 {\n", ") -> u32 {\n    let _ = ::core::hint::black_box(1u32);\n"), once
    twice = edited(once, "one", 2)
    assert twice.count("black_box") == 2 and twice.index("2u32") < twice.index("1u32")
    assert "fn two() {\n    let _" in edited(text, "two", 1)
    assert edited(text, "", 1) == once
    try:
        edited(text, "tw", 1)
        raise AssertionError("part of a name is not the function")
    except ValueError:
        pass
    root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
    for piece in PIECES:
        crate, path, function = place(piece, root)
        assert crate.startswith("otw-win32-"), crate
        with open(path, encoding="utf-8") as f:
            assert "black_box(7u32)" in edited(f.read(), function, 7), piece
    assert tests("x\ntest result: ok. 12 passed; 0 failed; 1 ignored\ntest result: FAILED. 3 passed; 2 failed;\n") == [15, 2]
    assert tests("Compiling") is None
    assert command("build", "c", ["-q"]) == ["scripts/cargo.sh", "test", "-p", "c", "--lib", "--no-run", "-q"]
    row = {"label": "now", "piece": "p", "step": "check", "exit": 0, "mb": 10, "peak_mb": None, "others": 0.5, "tests": None, "units": []}
    shown = table([{**row, "take": 0, "wall": 99, "cpu": 99}, {**row, "take": 1, "wall": 4, "cpu": 8}, {**row, "take": 2, "wall": 5, "cpu": 9}])
    assert shown.split("\n")[2] == "| now | p | 8 / 9 | - | - | 4 / 5; -; - | 10 | 0.5-0.5 |", shown
    print("edit-cost self-test: ok")


def main():
    if os.environ.get("EDIT_COST_LOG") and len(sys.argv) > 1 and os.path.basename(sys.argv[1]).startswith("rustc"):
        sys.exit(rustc(sys.argv[1:]))
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--out")
    parser.add_argument("--piece", action="append", choices=list(PIECES))
    parser.add_argument("--takes", type=int, default=2)
    parser.add_argument("--steps", default="check,build,run")
    parser.add_argument("--label", default="now")
    parser.add_argument("--test-crate", help="test this crate instead of the piece's own (a leaf after an edit below it)")
    parser.add_argument("--limit", type=int, default=1200, help="seconds a step may take")
    parser.add_argument("--table")
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("cargo", nargs="*", help="after --: more arguments for cargo")
    options = parser.parse_args()
    if options.self_test:
        self_test()
    elif options.table:
        with open(options.table, encoding="utf-8") as f:
            print(table([json.loads(line) for line in f]))
    elif options.out:
        run(options)
    else:
        parser.error("--out, --table or --self-test")


if __name__ == "__main__":
    main()
