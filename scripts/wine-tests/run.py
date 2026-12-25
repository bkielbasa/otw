#!/usr/bin/env python3
"""Run Wine's conformance test executables under OTW's runner (#2229).

Wine's tests (built by scripts/wine-tests/build.sh, kept outside every OTW
checkout; see docs/wine-tests.md) pass on Windows. Run under
`otw-vm --run` they show where OTW's DLLs behave differently. This script
holds none of Wine's code: it starts each test executable's each test
file, with a time limit and a fresh drive C: of its own, and sums up what
the runner printed.

usage:
  run.py TESTS --otw-vm PATH [--out SUMMARY.tsv] [--work DIR] [--jobs N]
         [--timeout S] [--arch x64,x86] [--dlls kernel32,ntdll,...]
         [--tests-only FILE,...] [--all]
      TESTS: a folder with x64/ and x86/ folders of *_test.exe files.
      --dlls: the DLLs to run, in that order (default: the priority list
      below; --all: every executable found, the priority list first).
      Writes SUMMARY.tsv (default WORK/summary.tsv) and, per run, the whole
      output under WORK/logs/ARCH/DLL/TEST.txt; WORK/missing.tsv lists the
      functions the runner reported missing, with how many test files
      import (and called) each.
  run.py --totals SUMMARY.tsv           per DLL and arch: the outcome counts
  run.py --compare OLD.tsv NEW.tsv      what changed, and the totals
  run.py --self-test

The summary files quote Wine's test file names and messages: they stay on
the build host, never in the repository.
"""

import argparse
import collections
import concurrent.futures
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest

# The DLLs real programs use most, in triage order (#2229).
PRIORITY = [
    "kernel32", "kernelbase", "ntdll", "user32", "gdi32", "advapi32",
    "comctl32", "shell32", "shlwapi", "ole32", "oleaut32", "msvcrt",
    "ucrtbase", "ws2_32",
]

# Test files not run, with why: they reach outside the machine (network,
# real hosts) or need hardware the runner does not have. "*" is every test
# file of the DLL.
SKIP = {
    ("wininet", "*"): "reaches real web and FTP servers",
    ("winhttp", "*"): "reaches real web servers",
    ("urlmon", "*"): "reaches real web servers",
    ("mshtml", "*"): "reaches real web servers",
    ("msxml3", "httpreq"): "reaches real web servers",
    ("cryptnet", "*"): "fetches certificates and revocation lists over the network",
    ("dnsapi", "*"): "asks real DNS servers",
    ("ws2_32", "protocol"): "resolves real host names",
    ("iphlpapi", "*"): "pings real hosts",
    ("wsdapi", "*"): "multicasts on the real network",
    ("dinput", "*"): "needs input hardware",
    ("dinput8", "*"): "needs input hardware",
    ("hid", "*"): "needs HID hardware",
    ("hidclass.sys", "*"): "needs HID hardware",
    ("xinput1_3", "*"): "needs a game controller",
    ("winusb", "*"): "needs USB hardware",
    ("bluetoothapis", "*"): "needs Bluetooth hardware",
    ("dsound", "*"): "needs sound hardware",
    ("mmdevapi", "*"): "needs sound hardware",
    ("winmm", "capture"): "needs a sound input device",
    ("winmm", "wave"): "needs sound hardware",
    ("winmm", "midi"): "needs MIDI hardware",
    ("d3d8", "*"): "needs a 3D adapter",
    ("d3d9", "*"): "needs a 3D adapter",
    ("d3d10core", "*"): "needs a 3D adapter",
    ("d3d11", "*"): "needs a 3D adapter",
    ("d3d12", "*"): "needs a 3D adapter",
    ("dxgi", "*"): "needs a 3D adapter",
    ("ddraw", "*"): "needs a display adapter",
    ("opengl32", "*"): "needs a 3D adapter",
    ("ntoskrnl.exe", "*"): "loads a kernel driver",
    ("netio.sys", "*"): "loads a kernel driver",
}

ARCHES = ("x64", "x86")
FIELDS = ["dll", "test", "arch", "outcome", "reason", "executed", "failures", "todo", "skipped", "seconds", "first_failures"]

SUMMARY_RE = re.compile(
    r"(\d+) tests executed \((\d+) marked as todo, (?:(\d+) as flaky, )?(\d+) failures?\), (\d+) skipped\."
)
FAILED_RE = re.compile(r": Test (?:failed|succeeded inside todo block)")
NOT_FOUND_RE = re.compile(r"because (\S+) was not found")
ENTRY_RE = re.compile(r"procedure entry point (\S+) could not be located in the dynamic link library (\S+)\.")
UNIMPLEMENTED_RE = re.compile(r"unimplemented import (\S+)")
UNHANDLED_RE = re.compile(r"unhandled exception (0x[0-9a-fA-F]+)")
FAILED_RUN_RE = re.compile(r"guest execution failed: (.*)")
MISSING_RE = re.compile(r"^missing implementations: (.*)$", re.M)
# OTW_TRACE_MODULES: a name GetProcAddress did not find.
NOT_FOUND_PROC_RE = re.compile(r"^\[module\] GetProcAddress\((0x[0-9a-fA-F]+), ([^)]+)\) not found", re.M)
NULL_CALL_RE = re.compile(r"access violation executing 0x0+ at 0x0+ ")


def parse_list(output):
    """The test file names an executable's `--list` printed."""
    names = []
    seen = False
    for line in output.splitlines():
        if line.strip().startswith("Valid test names"):
            seen = True
            continue
        if seen and line[:1] in (" ", "\t") and line.strip():
            names.append(line.strip())
        elif seen and line.strip() and names:
            break
    return names


def missing_functions(output):
    """The DLL!Function names the runner reported it lacks."""
    found = []
    for match in MISSING_RE.finditer(output):
        found += [name.strip() for name in match.group(1).split(",") if name.strip()]
    return found


def unfound_procs(output):
    """The names GetProcAddress did not find (the module handle is not
    named: a test asks for one name from one DLL mostly)."""
    return [match.group(2).strip() for match in NOT_FOUND_PROC_RE.finditer(output)]


def classify(output, timed_out, seconds=0.0):
    """One run's row (without dll, test, arch) from what it printed."""
    row = {"outcome": "", "reason": "", "executed": 0, "failures": 0, "todo": 0, "skipped": 0,
           "seconds": f"{seconds:.1f}", "first_failures": ""}
    summaries = SUMMARY_RE.findall(output)
    for executed, todo, _flaky, failures, skipped in summaries:
        row["executed"] += int(executed)
        row["todo"] += int(todo)
        row["failures"] += int(failures)
        row["skipped"] += int(skipped)
    failing = [line.strip()[:200] for line in output.splitlines() if FAILED_RE.search(line)]
    row["first_failures"] = " | ".join(failing[:3]).replace("\t", " ")
    missing_dll = NOT_FOUND_RE.search(output)
    missing_entry = ENTRY_RE.search(output)
    unimplemented = UNIMPLEMENTED_RE.search(output)
    unhandled = UNHANDLED_RE.search(output)
    failed_run = FAILED_RUN_RE.search(output)
    exited = "guest exited with status" in output
    if missing_dll and not summaries:
        row["outcome"], row["reason"] = "not started", f"missing DLL {missing_dll.group(1)}"
    elif missing_entry and not summaries:
        row["outcome"], row["reason"] = "not started", f"missing {missing_entry.group(2)}!{missing_entry.group(1)}"
    elif timed_out:
        row["outcome"], row["reason"] = "hang", "time limit reached"
        if unimplemented:
            row["reason"] += f"; unimplemented {unimplemented.group(1)}"
    elif summaries and exited and not unhandled and not unimplemented and not failed_run:
        row["outcome"] = "failures" if row["failures"] else "ok"
    else:
        row["outcome"] = "crash"
        if unimplemented:
            row["reason"] = f"unimplemented {unimplemented.group(1)}"
        elif unhandled:
            row["reason"] = f"unhandled exception {unhandled.group(1)}"
            procs = unfound_procs(output)
            if NULL_CALL_RE.search(output) and procs:
                row["reason"] += f"; called NULL, GetProcAddress missed {', '.join(dict.fromkeys(procs))}"[:400]
        elif failed_run:
            row["reason"] = failed_run.group(1).strip()[:160]
        elif not summaries:
            row["reason"] = "no summary line"
        else:
            row["reason"] = "runner did not report the end"
    row["reason"] = row["reason"].replace("\t", " ")
    return row


def run_guest(otw_vm, exe, args, root, timeout):
    """Run `exe ARGS` under the runner with a fresh drive C: under `root`:
    (output, timed out, seconds)."""
    drive = os.path.join(root, "C")
    home = os.path.join(root, "home")
    tmp = os.path.join(root, "tmp")
    shutil.rmtree(root, ignore_errors=True)
    for folder in (drive, home, tmp):
        os.makedirs(folder)
    os.makedirs(os.path.join(drive, "winetest"))
    guest_exe = os.path.join(drive, "winetest", os.path.basename(exe))
    shutil.copyfile(exe, guest_exe)
    env = dict(os.environ)
    for name in ("OTW_IDLE_EXIT", "OTW_INPUT", "WINETEST_INTERACTIVE", "OTW_TRACE_API"):
        env.pop(name, None)
    env.update({"OTW_DRIVE_C": drive, "OTW_HOST_CLIPBOARD": "0", "HOME": home, "TMPDIR": tmp, "OTW_TRACE_MODULES": "1",
                "WINETEST_REPORT_SUCCESS": "0"})
    command = [otw_vm, "--run", guest_exe] + (["--args", args] if args else [])
    started = time.monotonic()
    # The output goes to a file, not a pipe: a process the test left
    # behind (a child in a session of its own) would hold a pipe open and
    # the run would wait for it for ever (#2261).
    out_path = root + ".out"
    timed_out = False
    with open(out_path, "wb") as out:
        process = subprocess.Popen(command, stdout=out, stderr=subprocess.STDOUT, env=env,
                                   cwd=root, start_new_session=True)
        # A test that prints without end (a loop OTW never lets finish)
        # is stopped at OUTPUT_LIMIT, before its output and the runner's
        # memory fill the host: a hang, like the time limit.
        deadline = started + timeout
        while process.poll() is None:
            if time.monotonic() >= deadline or os.path.getsize(out_path) > OUTPUT_LIMIT or resident(process.pid) > MEMORY_LIMIT:
                timed_out = True
                break
            time.sleep(0.2)
        if timed_out:
            # Only this run's own process group.
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            process.wait()
    for pid in left_behind(drive):
        try:
            os.kill(pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass
    with open(out_path, "rb") as out:
        output = out.read()
    os.remove(out_path)
    return output.decode("utf-8", "replace"), timed_out, time.monotonic() - started


OUTPUT_LIMIT = 96 << 20
# A runner that grows past this is stopped as a hang (OTW looping on
# something it keeps allocating for), before the host runs out.
MEMORY_LIMIT = 3 << 30


def resident(pid):
    """The memory a process holds, in bytes (0: gone, or no /proc)."""
    try:
        with open(f"/proc/{pid}/statm", encoding="ascii") as statm:
            return int(statm.read().split()[1]) * os.sysconf("SC_PAGE_SIZE")
    except (OSError, ValueError, IndexError):
        return 0


def left_behind(drive):
    """The processes still running with this run's own drive C: (its
    path is in their environment): what a test started and did not end."""
    marker = ("OTW_DRIVE_C=" + drive).encode() + b"\0"
    found = []
    for name in os.listdir("/proc") if os.path.isdir("/proc") else []:
        if not name.isdigit() or int(name) == os.getpid():
            continue
        try:
            with open(f"/proc/{name}/environ", "rb") as environ:
                if marker in environ.read() + b"\0":
                    found.append(int(name))
        except OSError:
            continue
    return found


def skip_reason(dll, test):
    return SKIP.get((dll, test)) or SKIP.get((dll, "*"))


def executables(tests, arches):
    """{arch: {dll: exe path}}"""
    found = {}
    for arch in arches:
        folder = os.path.join(tests, arch)
        found[arch] = {}
        if not os.path.isdir(folder):
            continue
        for name in sorted(os.listdir(folder)):
            if name.endswith("_test.exe"):
                found[arch][name[: -len("_test.exe")]] = os.path.join(folder, name)
    return found


def write_tsv(path, rows):
    with open(path, "w", encoding="utf-8") as out:
        out.write("\t".join(FIELDS) + "\n")
        for row in rows:
            out.write("\t".join(str(row.get(field, "")) for field in FIELDS) + "\n")


def read_tsv(path):
    with open(path, encoding="utf-8") as tsv:
        lines = tsv.read().splitlines()
    header = lines[0].split("\t")
    return [dict(zip(header, line.split("\t"))) for line in lines[1:] if line]


def totals(rows):
    """{(dll, arch): Counter of outcomes, plus 'tests'}"""
    table = collections.OrderedDict()
    for row in rows:
        counts = table.setdefault((row["dll"], row["arch"]), collections.Counter())
        counts["tests"] += 1
        counts[row["outcome"]] += 1
        counts["checks failed"] += int(row.get("failures") or 0)
    return table


TOTAL_COLUMNS = ["tests", "ok", "failures", "crash", "hang", "not started", "skipped", "checks failed"]


def format_totals(table, before=None):
    lines = ["| dll | arch | " + " | ".join(TOTAL_COLUMNS) + " |", "|" + "---|" * (len(TOTAL_COLUMNS) + 2)]
    keys = list(table) + [key for key in (before or {}) if key not in table]
    for key in keys:
        now = table.get(key, collections.Counter())
        cells = []
        for column in TOTAL_COLUMNS:
            if before is not None:
                old = before.get(key, collections.Counter())[column]
                cells.append(str(now[column]) if old == now[column] else f"{old} → {now[column]}")
            else:
                cells.append(str(now[column]))
        lines.append(f"| {key[0]} | {key[1]} | " + " | ".join(cells) + " |")
    return "\n".join(lines)


def compare(old_rows, new_rows):
    """Lines naming each test file whose outcome or failure count changed."""
    old = {(r["dll"], r["test"], r["arch"]): r for r in old_rows}
    lines = []
    for row in new_rows:
        key = (row["dll"], row["test"], row["arch"])
        before = old.get(key)
        if before is None:
            lines.append(f"new   {key[1]:>8} {key[0]}:{key[2]} {row['outcome']} ({row['failures']} failures)")
        elif (before["outcome"], before["failures"]) != (row["outcome"], row["failures"]):
            lines.append(f"{key[2]:>5} {key[0]}:{key[1]} {before['outcome']} ({before['failures']}) → "
                         f"{row['outcome']} ({row['failures']}) {row['reason']}")
    return lines


def run(args):
    otw_vm = os.path.abspath(args.otw_vm)
    work = os.path.abspath(args.work)
    os.makedirs(work, exist_ok=True)
    arches = args.arch.split(",")
    found = executables(args.tests, arches)
    wanted_dlls = args.dlls.split(",") if args.dlls else PRIORITY
    only_tests = set(args.tests_only.split(",")) if args.tests_only else None
    jobs = []
    for arch in arches:
        dlls = [d for d in wanted_dlls if d in found[arch]]
        if args.all:
            dlls += [d for d in found[arch] if d not in dlls]
        for dll in dlls:
            jobs.append((arch, dll, found[arch][dll]))
    rows = []
    missing = collections.Counter()

    def list_tests(job):
        arch, dll, exe = job
        output, timed_out, _ = run_guest(otw_vm, exe, "--list", os.path.join(work, "runs", f"{arch}-{dll}-list"), 60)
        return job, parse_list(output), output, timed_out

    plan = []
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        for (arch, dll, exe), names, output, timed_out in pool.map(list_tests, jobs):
            if not names:
                row = classify(output, timed_out)
                if row["outcome"] in ("ok", "failures"):
                    row["outcome"], row["reason"] = "crash", "no test names listed"
                row.update(dll=dll, test="(list)", arch=arch)
                rows.append(row)
                save_log(work, arch, dll, "(list)", output)
                continue
            for test in names:
                if only_tests and test not in only_tests:
                    continue
                plan.append((arch, dll, exe, test))

    def one(item):
        arch, dll, exe, test = item
        reason = skip_reason(dll, test)
        if reason:
            return item, {"outcome": "skipped", "reason": reason}, ""
        root = os.path.join(work, "runs", f"{arch}-{dll}-{test}".replace("/", "_"))
        output, timed_out, seconds = run_guest(otw_vm, exe, test, root, args.timeout)
        shutil.rmtree(root, ignore_errors=True)
        return item, classify(output, timed_out, seconds), output

    done = 0
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        for (arch, dll, exe, test), row, output in pool.map(one, plan):
            row.update(dll=dll, test=test, arch=arch)
            rows.append(row)
            if output:
                save_log(work, arch, dll, test, output)
                for name in set(missing_functions(output)):
                    missing[(arch, name)] += 1
                for name in set(unfound_procs(output)):
                    missing[(arch, f"GetProcAddress:{name}")] += 1
            done += 1
            print(f"[{done}/{len(plan)}] {arch} {dll}:{test} {row['outcome']} {row['reason']}", flush=True)
    out = args.out or os.path.join(work, "summary.tsv")
    write_tsv(out, rows)
    with open(os.path.join(work, "missing.tsv"), "w", encoding="utf-8") as tsv:
        tsv.write("arch\tfunction\ttest_files\n")
        for (arch, name), count in sorted(missing.items(), key=lambda item: (-item[1], item[0])):
            tsv.write(f"{arch}\t{name}\t{count}\n")
    print(format_totals(totals(rows)))
    print(f"summary: {out}")
    return 0


def save_log(work, arch, dll, test, output):
    folder = os.path.join(work, "logs", arch, dll)
    os.makedirs(folder, exist_ok=True)
    with open(os.path.join(folder, test.replace("/", "_") + ".txt"), "w", encoding="utf-8") as log:
        log.write(output)


class SelfTest(unittest.TestCase):
    # Synthetic lines in the shape the test executables print; none taken
    # from Wine.
    def test_a_clean_run_is_ok(self):
        out = "target: x\n0a1c:alpha: 120 tests executed (2 marked as todo, 0 failures), 3 skipped.\nguest exited with status 0x00000000 after 9 API calls\n"
        row = classify(out, False)
        self.assertEqual((row["outcome"], row["executed"], row["todo"], row["skipped"]), ("ok", 120, 2, 3))

    def test_failures_are_counted_over_every_process(self):
        out = ("x.c:10: Test failed: wrong\n0b00:alpha: 5 tests executed (0 marked as todo, 1 failure), 0 skipped.\n"
               "x.c:20: Test failed: also wrong\n0a00:alpha: 7 tests executed (0 marked as todo, 0 as flaky, 2 failures), 1 skipped.\n"
               "guest exited with status 0x00000002 after 9 API calls\n")
        row = classify(out, False)
        self.assertEqual((row["outcome"], row["executed"], row["failures"]), ("failures", 12, 3))
        self.assertEqual(row["first_failures"], "x.c:10: Test failed: wrong | x.c:20: Test failed: also wrong")

    def test_a_missing_dll_or_function_did_not_start(self):
        out = "x - System Error: The code execution cannot proceed because foo.dll was not found. Reinstalling the program may fix this problem.\n"
        self.assertEqual(classify(out, False)["reason"], "missing DLL foo.dll")
        out = "x: The procedure entry point Bar could not be located in the dynamic link library foo.dll.\n"
        row = classify(out, False)
        self.assertEqual((row["outcome"], row["reason"]), ("not started", "missing foo.dll!Bar"))

    def test_crashes_and_hangs(self):
        row = classify("guest execution failed: unimplemented import kernel32.dll!Foo\n", False)
        self.assertEqual((row["outcome"], row["reason"]), ("crash", "unimplemented kernel32.dll!Foo"))
        row = classify("[eh] unhandled exception 0xc0000005 at 0x401000; this program\n", False)
        self.assertEqual(row["reason"], "unhandled exception 0xc0000005")
        out = ("[module] GetProcAddress(0x7ffe0000, RtlFoo) not found\n"
               "[eh] access violation executing 0x00000000 at 0x00000000 (main)\n"
               "[eh] unhandled exception 0xc0000005 at 0x0; this program\n")
        self.assertEqual(classify(out, False)["reason"], "unhandled exception 0xc0000005; called NULL, GetProcAddress missed RtlFoo")
        self.assertEqual(unfound_procs(out), ["RtlFoo"])
        self.assertEqual(classify("target: x\n", False)["reason"], "no summary line")
        self.assertEqual(classify("target: x\n", True)["outcome"], "hang")
        row = classify("1 tests executed (0 marked as todo, 0 failures), 0 skipped.\n", False)
        self.assertEqual((row["outcome"], row["reason"]), ("crash", "runner did not report the end"))

    def test_the_listed_names_and_missing_functions_are_read(self):
        out = "target: x\nUsage: x test_name\n\nValid test names:\n    alpha\n    beta\nguest exited with status 0x1\n"
        self.assertEqual(parse_list(out), ["alpha", "beta"])
        out = "missing implementations: a.dll!F, b.dll!G\nrest\n"
        self.assertEqual(missing_functions(out), ["a.dll!F", "b.dll!G"])

    def test_skips_name_a_dll_or_one_test(self):
        self.assertTrue(skip_reason("wininet", "http"))
        self.assertTrue(skip_reason("ws2_32", "protocol"))
        self.assertIsNone(skip_reason("ws2_32", "sock"))

    def test_totals_and_compare(self):
        def row(test, outcome, failures=0):
            return {"dll": "k", "test": test, "arch": "x64", "outcome": outcome, "failures": str(failures), "reason": ""}
        old = [row("a", "crash"), row("b", "failures", 4), row("c", "ok")]
        new = [row("a", "failures", 1), row("b", "failures", 4), row("c", "ok")]
        table = totals(new)
        self.assertEqual(table[("k", "x64")]["failures"], 2)
        self.assertEqual(table[("k", "x64")]["checks failed"], 5)
        self.assertEqual(len(compare(old, new)), 1)
        text = format_totals(table, totals(old))
        self.assertIn("1 → 0", text)  # crashes
        with tempfile.TemporaryDirectory() as folder:
            path = os.path.join(folder, "s.tsv")
            write_tsv(path, new)
            self.assertEqual([r["outcome"] for r in read_tsv(path)], ["failures", "failures", "ok"])


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("tests", nargs="?")
    parser.add_argument("--otw-vm")
    parser.add_argument("--out")
    parser.add_argument("--work", default="wine-test-run")
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--timeout", type=float, default=120)
    parser.add_argument("--arch", default="x64,x86")
    parser.add_argument("--dlls")
    parser.add_argument("--tests-only", dest="tests_only")
    parser.add_argument("--all", action="store_true")
    parser.add_argument("--totals")
    parser.add_argument("--compare", nargs=2)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        result = unittest.TextTestRunner(verbosity=1).run(unittest.defaultTestLoader.loadTestsFromTestCase(SelfTest))
        return 0 if result.wasSuccessful() else 1
    if args.totals:
        print(format_totals(totals(read_tsv(args.totals))))
        return 0
    if args.compare:
        old, new = read_tsv(args.compare[0]), read_tsv(args.compare[1])
        print("\n".join(compare(old, new)))
        print(format_totals(totals(new), totals(old)))
        return 0
    if not args.tests or not args.otw_vm:
        parser.error("TESTS and --otw-vm are needed")
    return run(args)


if __name__ == "__main__":
    sys.exit(main())
