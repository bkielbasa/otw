#!/usr/bin/env python3
"""Which tests a change can affect (#406, step 7 of #399).

From the files a git range changes, finds:

* the workspace crates they belong to (`cargo metadata`: a file belongs to
  the package whose directory holds it, the deepest one), and the crates
  that depend on those, directly or not (normal, build and dev
  dependencies): the `cargo test -p ...` set;
* the real-program tests (tests/*.rs with #[ignore] tests) to run: those
  whose programs call a DLL family a changed crate implements, from the
  table tests/real-test-dlls.tsv (recorded from real runs by
  scripts/test-dlls.sh). A change to a crate that is neither a leaf of
  that table nor the top crate (the kernel, the Win32 core, the platform,
  ...) can reach every program: all of them run.

While the DLL families still live in the top crate (src/win32/<family>,
before #405), a file there is placed in the crate it is proposed for by
scripts/module-deps.py, and that crate's users are found in the module
graph the same script reads from the sources (references in normal code).

Everything runs when the change touches Cargo.toml or Cargo.lock, a
build.rs, .cargo/, vendor/, baremetal/, .github/, scripts/cargo.sh, a
script or test file that non-test code uses, tests/common/, or a path it
cannot place. Documentation (*.md, docs/, blog/) runs nothing. A script or
a data file under tests/ that only some tests/*.rs name runs those tests.

usage:
  scripts/affected-tests.py [RANGE] [--commit SHA] [--files F...]
                            [--format text|json|cargo|real]
  scripts/affected-tests.py --update-table DIR   (scripts/test-dlls.sh's output)
  scripts/affected-tests.py --self-test

RANGE defaults to origin/master..HEAD (compared from where the two
diverge). --format cargo prints the arguments for `cargo test` (`--workspace`,
`-p A -p B`, or nothing when no crate needs testing); --format real prints
`ALL` or the real-program test files to run, one per line.
"""

import argparse
import importlib.util
import json
import os
import re
import subprocess
import sys
import unittest
from collections import defaultdict

# Loading module-deps.py would leave a scripts/__pycache__ in the checkout.
sys.dont_write_bytecode = True

ROOT = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
TABLE = "tests/real-test-dlls.tsv"

# Paths (prefixes, or exact files) that change no test: documentation.
DOC_PREFIXES = ("blog/", "docs/")
DOC_FILES = ("LICENSE", ".gitignore", ".gitattributes")
# Paths of the App Center workspace and its catalogue (#1026, #1804).
APP_CENTER_PREFIXES = ("apps/app-center/", "catalogue/")
APP_CENTER_FILES = ("scripts/catalogue.py", "scripts/test-app-center.sh")
# What every build or test depends on: a change runs everything.
ALL_PREFIXES = (".cargo/", "vendor/", "baremetal/", ".github/", "tests/common/")
ALL_FILES = ("Cargo.lock", "scripts/cargo.sh", "scripts/toolchain.sh")
ALL_NAMES = ("Cargo.toml", "build.rs", "rust-toolchain", "rust-toolchain.toml")
# The top crate's directories that hold its code and tests.
TOP_DIRS = ("src/", "tests/", "benches/", "examples/")


# --------------------------------------------------------------------------
# The workspace (cargo metadata)


class Workspace:
    """Packages by name: their directory relative to the root and the
    workspace packages each depends on. `top` is the package at the root
    (otw-vm), the one with the real-program tests."""

    def __init__(self, packages, top):
        self.dirs = {n: d for n, (d, _) in packages.items()}
        self.deps = {n: set(ds) for n, (_, ds) in packages.items()}
        self.top = top
        self.users = defaultdict(set)
        for n, ds in self.deps.items():
            for d in ds:
                self.users[d].add(n)

    @classmethod
    def from_metadata(cls, meta):
        root = os.path.normpath(meta["workspace_root"])
        members = set(meta["workspace_members"])
        by_dir, packages, top = {}, {}, None
        for p in meta["packages"]:
            if p["id"] not in members:
                continue
            d = os.path.relpath(os.path.dirname(os.path.normpath(p["manifest_path"])), root).replace(os.sep, "/")
            by_dir[os.path.normpath(os.path.join(root, d))] = p["name"]
            packages[p["name"]] = ("" if d == "." else d, [])
            if d == ".":
                top = p["name"]
        for p in meta["packages"]:
            if p["id"] not in members:
                continue
            for dep in p["dependencies"]:
                name = by_dir.get(os.path.normpath(dep["path"])) if dep.get("path") else None
                if name and name != p["name"]:
                    packages[p["name"]][1].append(name)
        return cls(packages, top)

    def package_of(self, path):
        """The package a file belongs to, or None: the deepest package
        directory that holds it (the top crate's only through src/,
        tests/, benches/, examples/)."""
        best = None
        for n, d in self.dirs.items():
            if not d:
                continue
            if path.startswith(d + "/") and (best is None or len(d) > len(self.dirs[best])):
                best = n
        if best:
            return best
        if self.top and path.startswith(TOP_DIRS):
            return self.top
        return None

    def reverse_deps(self, names):
        """The packages and all that depend on them, transitively."""
        out, todo = set(), list(names)
        while todo:
            n = todo.pop()
            if n in out:
                continue
            out.add(n)
            todo.extend(self.users.get(n, ()))
        return out


def cargo_metadata(root, cargo):
    out = subprocess.run([cargo, "metadata", "--no-deps", "--format-version", "1", "--offline"], cwd=root,
                         check=True, stdout=subprocess.PIPE).stdout
    return json.loads(out)


# --------------------------------------------------------------------------
# The real-program tests and their DLLs


class Table:
    """tests/real-test-dlls.tsv: test file -> leaf crates it calls (an
    empty set: the core only), and the leaf crates."""

    def __init__(self, text):
        self.tests, self.info, self.leaves = {}, {}, set()
        for line in text.splitlines():
            if line.startswith("# leaves:") and "," in line:
                self.leaves |= {x.strip() for x in line.split(":", 1)[1].split(",") if x.strip()}
                continue
            if not line.strip() or line.startswith("#"):
                continue
            cols = line.split("\t")
            leaves = set() if cols[1].strip() in ("", "-") else {x.strip() for x in cols[1].split(",")}
            self.tests[cols[0].strip()] = leaves
            self.info[cols[0].strip()] = cols[2].strip() if len(cols) > 2 else ""
            self.leaves |= leaves

    def format(self):
        lines = HEADER.splitlines()
        lines.append("# leaves: " + ",".join(sorted(self.leaves)))
        lines.append("#")
        lines.append("# test file\tleaf crates (\"-\": the core only)\tcalls/functions per leaf (from the trace)")
        for t in sorted(self.tests):
            lines.append("%s\t%s\t%s" % (t, ",".join(sorted(self.tests[t])) or "-", self.info.get(t, "")))
        return "\n".join(lines) + "\n"


HEADER = """\
# Real-program tests (tests/*.rs with #[ignore] tests) and the DLL families
# outside the Win32 core that their programs call (#399, #406): read by
# scripts/affected-tests.py to pick the real-program tests a change can
# affect. Regenerated from real runs by scripts/test-dlls.sh (OTW_TRACE_API=1,
# calls mapped to crates by scripts/module-deps.py: a DLL that is a leaf's
# as a whole, or the one leaf whose dispatch names the function); a test
# file that is not listed here always runs. docs/crate-split.md section 4.
#
# leaves: the leaf crates (a change in one reruns only the tests that call it)"""


def real_tests(root):
    """tests/*.rs files with #[ignore] tests -> how many."""
    out = {}
    tdir = os.path.join(root, "tests")
    for f in sorted(os.listdir(tdir)):
        if f.endswith(".rs"):
            with open(os.path.join(tdir, f), encoding="utf-8", errors="replace") as fh:
                n = len(re.findall(r"#\[ignore\b", fh.read()))
            if n:
                out[f[:-3]] = n
    return out


# --------------------------------------------------------------------------
# Scripts and test data: who uses them


REF = re.compile(r"(?:scripts|tests|binaries)/[A-Za-z0-9_./-]*[A-Za-z0-9_]")


def support_users(corpus, path):
    """The source files that use a support file (under scripts/, or a
    non-.rs file under tests/), directly or through other support files:
    a file names it by its path (`scripts/x.py`, or a directory above it,
    `scripts/guests`), or a support file of the same directory by its
    name (`$ROOT/scripts/x` style calls, `include_str!("x.txt")`). A
    directory named by a script does not count (it writes there)."""

    def users_of(p):
        found = set()
        base, d = os.path.basename(p), os.path.dirname(p)
        for f, text in corpus.items():
            if f == p:
                continue
            for r in REF.findall(text):
                # A directory counts only from code: a script that names
                # one writes there (binaries/guests) more often than reads.
                if r == p or (not is_support(f) and p.startswith(r.rstrip("/") + "/")):
                    found.add(f)
                    break
            else:
                if os.path.dirname(f) == d and re.search(r"(?<![A-Za-z0-9_.-])" + re.escape(base) + r"(?![A-Za-z0-9_-])", text):
                    found.add(f)
        return found

    seen, out, todo = {path}, set(), [path]
    while todo:
        p = todo.pop()
        for u in users_of(p):
            if is_support(u):
                if u not in seen:
                    seen.add(u)
                    todo.append(u)
            elif p == path or u.startswith("tests/") or os.path.basename(u) == "build.rs":
                # Through a script, only what runs it (a test, a build
                # script) counts: code that includes a script's text
                # (otw-platform's include_str! of build-os-image.sh) does
                # not depend on what that script runs.
                out.add(u)
    return out


def is_support(path):
    return path.startswith(("scripts/", "binaries/")) or (path.startswith("tests/") and not re.fullmatch(r"tests/[^/]+\.rs", path)
                                           and not path.startswith("tests/common/"))


SELF_CHECK_MARK = "# Self check" + " (no cargo"


def load_corpus(root):
    """The text of the files that can use a script or test data: tests/,
    scripts/, src/, crates/ and build scripts."""
    corpus = {}
    for top in ("tests", "scripts", "src", "crates"):
        for dirpath, dirnames, filenames in os.walk(os.path.join(root, top)):
            dirnames[:] = [d for d in dirnames if d not in ("target", "__pycache__")]
            for f in filenames:
                full = os.path.join(dirpath, f)
                rel = os.path.relpath(full, root).replace(os.sep, "/")
                if os.path.getsize(full) > 2_000_000:
                    continue
                try:
                    with open(full, encoding="utf-8") as fh:
                        text = fh.read()
                    if rel == "scripts/affected-tests.py":
                        # Its self-test's made-up paths are not uses.
                        text = text.split(SELF_CHECK_MARK)[0]
                    corpus[rel] = text
                except (UnicodeDecodeError, OSError):
                    pass
    return corpus


# --------------------------------------------------------------------------
# The proposed crates inside the top crate (scripts/module-deps.py)


def load_module_deps(root):
    spec = importlib.util.spec_from_file_location("module_deps", os.path.join(root, "scripts", "module-deps.py"))
    md = importlib.util.module_from_spec(spec)
    # Registered, as `import` does: module-deps scans on forked processes,
    # which find its functions by their module's name.
    sys.modules[spec.name] = md
    spec.loader.exec_module(md)
    return md


class ModuleGraph:
    """The DLL families still inside the top crate: a source file -> the
    crate module-deps.py proposes for it, and who uses that crate
    (references in normal code, transitively)."""

    def __init__(self, root):
        self.root = root
        self.md = load_module_deps(root)
        self.crate = self.md.Crate(os.path.join(root, "src"))
        self.crate.load()
        self.top = "otw"  # module-deps' name for the top crate
        self._users = None

    def crate_of_path(self, path):
        if not path.startswith("src/") or not path.endswith(".rs"):
            return None
        mp = self.md.Crate.modpath_of(path[4:])
        if mp is None or mp[:1] == ("bin",):
            return None
        unit = self.md.unit_of(self.crate, mp)
        return self.md.crate_of(unit) if unit else None

    def closure(self, name):
        """The crate and those that use it, transitively; not past the
        top crate, which is above everything (the core's one reference
        to it, win32::dlls -> leaves, is the registration hook)."""
        if self._users is None:
            self._users = defaultdict(set)
            for (a, b) in self.md.edges_of(self.md.scan(self.crate)):
                ca, cb = self.md.crate_of(a), self.md.crate_of(b)
                if ca != cb:
                    self._users[cb].add(ca)
        out, todo = set(), [name]
        while todo:
            n = todo.pop()
            if n not in out:
                out.add(n)
                if n != self.top:
                    todo.extend(self._users.get(n, ()))
        return out


# --------------------------------------------------------------------------
# The selection


class Selection:
    def __init__(self):
        self.everything = False
        self.all_real = False
        self.app_center = False
        self.packages = set()
        self.changed = set()  # packages (or proposed crates) a file is in
        self.real = set()
        self.why = []  # (path, what it selects)

    def run_everything(self, path, why):
        self.everything = True
        self.all_real = True
        self.app_center = True
        self.why.append((path, "EVERYTHING: " + why))


def select(files, ws, table, real, users_of, graph=None):
    """files: changed paths (relative to the root); ws: Workspace; table:
    Table; real: the real-program test files; users_of(path): the source
    files that use a support file; graph: a ModuleGraph or None."""
    s = Selection()

    def by_leaves(crates):
        return {t for t in real if t not in table.tests or table.tests[t] & crates}

    def real_for(path, crates, top_name, what):
        """crates: what the change reaches. Leaves select their tests;
        anything else that is not the top crate selects them all."""
        under = sorted(c for c in crates if c not in table.leaves and c != top_name)
        if under:
            s.all_real = True
            s.why.append((path, "%s; all real-program tests (%s is not a leaf)" % (what, ", ".join(under))))
        else:
            picked = by_leaves(crates)
            s.real |= picked
            s.why.append((path, "%s; real-program tests of %s: %d" % (what, ", ".join(sorted(crates & table.leaves)) or "-",
                                                                     len(picked))))

    for path in files:
        name = os.path.basename(path)
        if path.endswith(".md") or path.startswith(DOC_PREFIXES) or path in DOC_FILES:
            s.why.append((path, "documentation: nothing"))
            continue
        if path.startswith(APP_CENTER_PREFIXES):
            s.app_center = True
            s.why.append((path, "App Center or catalogue"))
            continue
        if path in APP_CENTER_FILES:
            s.app_center = True
        if path in ALL_FILES or name in ALL_NAMES or path.startswith(ALL_PREFIXES):
            s.run_everything(path, "the build or every test depends on it")
            continue
        if is_support(path):
            users = users_of(path)
            if not users and path.startswith("scripts/"):
                s.why.append((path, "used by no test or crate: nothing"))
                continue
            if not users:
                s.run_everything(path, "cannot place it (no source names it)")
                continue
            other = sorted(u for u in users if not re.fullmatch(r"tests/[^/]+\.rs", u))
            if other:
                s.run_everything(path, "used by %s" % ", ".join(other[:3]) + (" ..." if len(other) > 3 else ""))
                continue
            tests = {u[6:-3] for u in users}
            if ws.top:
                s.packages |= ws.reverse_deps({ws.top})
            s.real |= tests & set(real)
            s.why.append((path, "used by tests %s" % ", ".join(sorted(tests))))
            continue
        if re.fullmatch(r"tests/[^/]+\.rs", path) and ws.top:
            t = path[6:-3]
            s.packages |= ws.reverse_deps({ws.top})
            s.changed.add(ws.top)
            if t in real:
                s.real.add(t)
            s.why.append((path, "the test itself" + (" (real-program)" if t in real else "")))
            continue
        pkg = ws.package_of(path)
        if pkg is None:
            s.run_everything(path, "cannot place it")
            continue
        s.changed.add(pkg)
        rdeps = ws.reverse_deps({pkg})
        s.packages |= rdeps
        if pkg == "installed-programs":
            s.app_center = True
        if pkg == ws.top:
            proposed = graph.crate_of_path(path) if graph else None
            if proposed and proposed in table.leaves:
                crates = graph.closure(proposed)
                real_for(path, crates, graph.top, "%s (in %s); used by %s" % (proposed, pkg, ", ".join(sorted(crates))))
            else:
                s.all_real = True
                s.why.append((path, "%s (%s): all real-program tests" % (pkg, proposed or "top crate")))
            continue
        real_for(path, rdeps, ws.top, "%s; reverse dependencies %s" % (pkg, ", ".join(sorted(rdeps))))

    if s.everything:
        s.packages = set(ws.dirs)
    if s.all_real:
        s.real = set(real)
    return s


# --------------------------------------------------------------------------
# Output


def report(s, ws, real, out):
    p = lambda *a: print(*a, file=out)
    total = sum(real.values())
    run = sum(real[t] for t in s.real)
    p("# files")
    for path, why in s.why:
        p("  %s: %s" % (path, why))
    p("# changed crates: %s" % (", ".join(sorted(s.changed)) or "-"))
    p("# cargo test: %s" % (cargo_args(s, ws) or "(nothing)"))
    p("# real-program tests: %s, %d of %d tests in %d of %d files (%d skipped)" % (
        "ALL" if s.all_real else "selected", run, total, len(s.real), len(real), total - run))
    for t in sorted(s.real):
        p("  %s (%d)" % (t, real[t]))


def cargo_args(s, ws):
    if s.everything or (s.packages and s.packages == set(ws.dirs)):
        return "--workspace"
    return " ".join("-p " + n for n in sorted(s.packages))


def changed_files(root, rng):
    if ".." in rng and "..." not in rng:
        rng = rng.replace("..", "...", 1)
    out = subprocess.run(["git", "diff", "--name-only", "--no-renames", rng], cwd=root, check=True,
                         stdout=subprocess.PIPE, text=True).stdout
    return [l for l in out.splitlines() if l]


def update_table(root, directory, path):
    """Merge scripts/test-dlls.sh's output (DIR) into the table: the
    tests traced there replace their rows, the others stay."""
    md = load_module_deps(root)
    crate = md.Crate(os.path.join(root, "src"))
    crate.load()
    real = real_tests(root)
    with open(path, encoding="utf-8") as fh:
        table = Table(fh.read())
    table.leaves |= set(md.LEAF_CRATES)
    traced = defaultdict(lambda: defaultdict(lambda: [0, 0]))
    for key, _status, _dlls, crates in md.test_dlls(crate, directory):
        f = test_file_of(key, real)
        if f is None:
            print("not a real-program test: %s" % key, file=sys.stderr)
            continue
        for c, (n, k) in crates.items():
            traced[f][c][0] += n
            traced[f][c][1] += k
        traced[f]  # a test that called only the core
    for f, crates in traced.items():
        leaves = {c for c in crates if c in table.leaves}
        table.tests[f] = leaves
        table.info[f] = ", ".join("%s %d/%d" % (c.replace("otw-win32-", ""), n, k)
                                  for c, (n, k) in sorted(crates.items()) if c in leaves) or "core only"
    with open(path, "w", encoding="utf-8") as fh:
        fh.write(table.format())
    print("%s: %d tests (%d traced now)" % (path, len(table.tests), len(traced)))


def test_file_of(key, real):
    """test-dlls.sh's key -> the test file: `FILE__TEST`, or `log__NAME`
    for the log of an otw-vm the test started (named after the test file:
    firefox_start, firefox32_start; FILE_<tag> counts as FILE's too)."""
    if key.startswith("log__"):
        name = key[5:]
        cands = [t for t in real if name == t or name.startswith(t + "_")]
        return max(cands, key=len) if cands else None
    f = key.split("__", 1)[0]
    return f if f in real else None


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("range", nargs="?", default="origin/master..HEAD")
    ap.add_argument("--commit", help="the changes of one commit (SHA^..SHA)")
    ap.add_argument("--files", nargs="+", help="these paths instead of a git range")
    ap.add_argument("--format", choices=("text", "json", "cargo", "real", "app-center"), default="text")
    ap.add_argument("--root", default=ROOT)
    ap.add_argument("--cargo", default=os.environ.get("CARGO", "cargo"))
    ap.add_argument("--metadata", help="cargo metadata's JSON from a file")
    ap.add_argument("--no-module-graph", action="store_true", help="don't place src/win32 files in proposed crates")
    ap.add_argument("--update-table", metavar="DIR", help="merge scripts/test-dlls.sh's output into " + TABLE)
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args()
    if args.self_test:
        unittest.main(module=__name__, argv=[sys.argv[0], "-v"], exit=True)
    root = os.path.abspath(args.root)
    if args.update_table:
        update_table(root, args.update_table, os.path.join(root, TABLE))
        return
    if args.files:
        files = args.files
    else:
        files = changed_files(root, "%s^..%s" % (args.commit, args.commit) if args.commit else args.range)
    if args.metadata:
        with open(args.metadata) as fh:
            meta = json.load(fh)
    else:
        meta = cargo_metadata(root, args.cargo)
    ws = Workspace.from_metadata(meta)
    with open(os.path.join(root, TABLE), encoding="utf-8") as fh:
        table = Table(fh.read())
    real = real_tests(root)
    corpus = None

    def users_of(path):
        nonlocal corpus
        if corpus is None:
            corpus = load_corpus(root)
        return support_users(corpus, path)

    graph = None
    if not args.no_module_graph and any(ws.package_of(f) == ws.top and f.startswith("src/win32/") for f in files):
        try:
            graph = ModuleGraph(root)
        except Exception as e:  # noqa: BLE001 - without it, the top crate runs everything
            print("module graph unavailable (%s): the top crate's files run all real-program tests" % e, file=sys.stderr)
    s = select(files, ws, table, real, users_of, graph)
    if args.format == "cargo":
        print(cargo_args(s, ws))
    elif args.format == "app-center":
        print("true" if s.app_center else "false")
    elif args.format == "real":
        print("ALL" if s.all_real else "\n".join(sorted(s.real)))
    elif args.format == "json":
        json.dump({"everything": s.everything, "app_center": s.app_center, "changed": sorted(s.changed),
                   "packages": sorted(s.packages), "cargo": cargo_args(s, ws), "all_real": s.all_real,
                   "real": sorted(s.real), "real_tests": sum(real[t] for t in s.real),
                   "real_total": sum(real.values()),
                   "files": [{"path": p, "why": w} for p, w in s.why]}, sys.stdout, indent=1)
        print()
    else:
        report(s, ws, real, sys.stdout)


# --------------------------------------------------------------------------
# Self check (no cargo, no git: a made-up workspace)


def fake_workspace():
    # platform <- kernel, fs, shader <- core <- gfx3d, dwrite <- gdiplus; top uses all.
    return Workspace({
        "otw-platform": ("crates/otw-platform", []),
        "otw-kernel": ("crates/otw-kernel", ["otw-platform"]),
        "otw-fs": ("crates/otw-fs", ["otw-platform"]),
        "otw-shader": ("crates/otw-shader", ["otw-platform"]),
        "otw-win32-core": ("crates/otw-win32-core", ["otw-kernel", "otw-fs"]),
        "otw-win32-gfx3d": ("crates/otw-win32-gfx3d", ["otw-win32-core", "otw-shader", "otw-win32-dwrite"]),
        "otw-win32-dwrite": ("crates/otw-win32-dwrite", ["otw-win32-core"]),
        "otw-win32-gdiplus": ("crates/otw-win32-gdiplus", ["otw-win32-core", "otw-win32-dwrite"]),
        "otw-vm": ("", ["otw-win32-core", "otw-win32-gfx3d", "otw-win32-gdiplus", "otw-win32-dwrite", "otw-kernel"]),
    }, "otw-vm")


FAKE_TABLE = """# leaves: otw-win32-gfx3d,otw-win32-dwrite,otw-win32-gdiplus,otw-win32-msi
firefox_start\totw-win32-gfx3d,otw-win32-dwrite\tgfx3d 1/1
dotnet_winforms\totw-win32-gdiplus\tgdiplus 2/2
core_only_real\t-\tcore only
"""
FAKE_REAL = {"firefox_start": 1, "dotnet_winforms": 2, "core_only_real": 1, "new_real": 1}


class FakeGraph:
    top = "otw"

    def __init__(self, units, users):
        self.units, self.users = units, users

    def crate_of_path(self, path):
        for prefix, c in self.units.items():
            if path.startswith(prefix):
                return c
        return None

    def closure(self, name):
        out, todo = set(), [name]
        while todo:
            n = todo.pop()
            if n not in out:
                out.add(n)
                if n != self.top:
                    todo.extend(self.users.get(n, ()))
        return out


class SelfTest(unittest.TestCase):
    def sel(self, files, users=None, graph=None):
        users = users or {}
        return select(files, fake_workspace(), Table(FAKE_TABLE), FAKE_REAL, lambda p: users.get(p, set()), graph)

    def test_docs_run_nothing(self):
        s = self.sel(["blog/2026-12-14-x.md", "docs/crate-split.md", "README.md", "crates/otw-kernel/README.md", "LICENSE"])
        self.assertFalse(s.everything or s.all_real)
        self.assertEqual((s.packages, s.real), (set(), set()))
        self.assertEqual(cargo_args(s, fake_workspace()), "")

    def test_build_files_run_everything(self):
        for f in ("Cargo.toml", "Cargo.lock", "crates/otw-fs/Cargo.toml", "crates/otw-fs/build.rs", "build.rs",
                  "vendor/x/lib.c", "baremetal/src/main.rs", ".cargo/config.toml", ".github/workflows/ci.yml",
                  "scripts/cargo.sh", "tests/common/mod.rs", "rust-toolchain.toml"):
            s = self.sel([f])
            self.assertTrue(s.everything and s.all_real, f)
            self.assertEqual(cargo_args(s, fake_workspace()), "--workspace", f)
            self.assertEqual(s.real, set(FAKE_REAL), f)

    def test_unplaceable_paths_run_everything(self):
        for f in ("fonts/DejaVuSans.ttf", "Makefile", "apps/x/src/main.rs", "binaries/x"):
            self.assertTrue(self.sel([f]).everything, f)

    def test_a_crate_everything_depends_on(self):
        s = self.sel(["crates/otw-platform/src/lib.rs"])
        self.assertFalse(s.everything)
        self.assertEqual(s.packages, set(fake_workspace().dirs))
        self.assertTrue(s.all_real)
        self.assertEqual(cargo_args(s, fake_workspace()), "--workspace")

    def test_kernel_runs_its_users_and_all_real_tests(self):
        s = self.sel(["crates/otw-kernel/src/cpu.rs"])
        self.assertEqual(s.packages, {"otw-kernel", "otw-win32-core", "otw-win32-gfx3d", "otw-win32-dwrite",
                                      "otw-win32-gdiplus", "otw-vm"})
        self.assertNotIn("otw-fs", s.packages)
        self.assertTrue(s.all_real)

    def test_a_leaf_runs_its_tests_only(self):
        s = self.sel(["crates/otw-win32-gdiplus/src/region.rs"])
        self.assertEqual(s.packages, {"otw-win32-gdiplus", "otw-vm"})
        self.assertFalse(s.all_real)
        # new_real is not in the table: it always runs.
        self.assertEqual(s.real, {"dotnet_winforms", "new_real"})
        self.assertEqual(cargo_args(s, fake_workspace()), "-p otw-vm -p otw-win32-gdiplus")

    def test_a_leaf_other_leaves_use(self):
        s = self.sel(["crates/otw-win32-dwrite/src/lib.rs"])
        self.assertEqual(s.packages, {"otw-win32-dwrite", "otw-win32-gfx3d", "otw-win32-gdiplus", "otw-vm"})
        self.assertEqual(s.real, {"firefox_start", "dotnet_winforms", "new_real"})

    def test_a_library_below_the_core_runs_all_real_tests(self):
        # otw-shader is no leaf of the table: it may sit under anything.
        s = self.sel(["crates/otw-shader/src/dxbc/mod.rs"])
        self.assertEqual(s.packages, {"otw-shader", "otw-win32-gfx3d", "otw-vm"})
        self.assertTrue(s.all_real)

    def test_a_new_crate_needs_no_edit(self):
        ws = fake_workspace()
        ws2 = Workspace(dict({n: (d, sorted(ws.deps[n])) for n, d in ws.dirs.items()},
                             **{"otw-win32-msi": ("crates/otw-win32-msi", ["otw-win32-core"])}), "otw-vm")
        ws2.users["otw-win32-msi"].add("otw-vm")
        s = select(["crates/otw-win32-msi/src/cab.rs"], ws2, Table(FAKE_TABLE), FAKE_REAL, lambda p: set())
        self.assertEqual(s.packages, {"otw-win32-msi", "otw-vm"})
        self.assertEqual(s.real, {"new_real"})

    def test_a_test_file_runs_itself(self):
        s = self.sel(["tests/dotnet_winforms.rs", "tests/d3d11_vm.rs"])
        self.assertEqual(s.packages, {"otw-vm"})
        self.assertEqual(s.real, {"dotnet_winforms"})

    def test_support_files_follow_their_users(self):
        users = {"scripts/guests/dotnet/winforms/Program.cs": {"tests/dotnet_winforms.rs"},
                 "scripts/build-font.py": {"crates/otw-fs/build.rs"},
                 "scripts/run-os.sh": set()}
        s = self.sel(["scripts/guests/dotnet/winforms/Program.cs"], users)
        self.assertEqual((s.packages, s.real, s.everything), ({"otw-vm"}, {"dotnet_winforms"}, False))
        self.assertTrue(self.sel(["scripts/build-font.py"], users).everything)
        s = self.sel(["scripts/run-os.sh"], users)
        self.assertEqual((s.packages, s.real, s.everything), (set(), set(), False))
        # A guest program a test includes runs that test; test data or a
        # binary nothing names runs everything.
        users["binaries/guests/THREADS32.EXE"] = {"tests/threads32_vm.rs"}
        s = self.sel(["binaries/guests/THREADS32.EXE"], users)
        self.assertEqual((s.packages, s.real, s.everything), ({"otw-vm"}, set(), False))
        self.assertTrue(self.sel(["binaries/fonts/x.ttf"], users).everything)
        self.assertTrue(self.sel(["tests/media/x.mp4"], users).everything)

    def test_top_crate_file_in_a_leaf_module(self):
        g = FakeGraph({"src/win32/gdiplus/": "otw-win32-gdiplus", "src/win32/dwrite.rs": "otw-win32-dwrite",
                       "src/win32/gdi.rs": "otw-win32-core", "src/win32/d3d11/": "otw-win32-gfx3d"},
                      {"otw-win32-gdiplus": {"otw"}, "otw-win32-dwrite": {"otw-win32-core", "otw-win32-gdiplus"},
                       "otw-win32-gfx3d": {"otw"},
                       # The core's registration hook names the top crate: no way back down.
                       "otw": {"otw-win32-core"}})
        s = self.sel(["src/win32/gdiplus/region.rs"], graph=g)
        self.assertEqual((s.packages, s.real, s.all_real), ({"otw-vm"}, {"dotnet_winforms", "new_real"}, False))
        s = self.sel(["src/win32/d3d11/api.rs"], graph=g)
        self.assertEqual(s.real, {"firefox_start", "new_real"})
        # The core uses dwrite: all of them.
        self.assertTrue(self.sel(["src/win32/dwrite.rs"], graph=g).all_real)
        self.assertTrue(self.sel(["src/win32/gdi.rs"], graph=g).all_real)
        self.assertTrue(self.sel(["src/vm/mod.rs"], graph=g).all_real)
        # Without the module graph, a top-crate file runs them all.
        self.assertTrue(self.sel(["src/win32/gdiplus/region.rs"]).all_real)

    def test_union_of_several_files(self):
        s = self.sel(["crates/otw-win32-gdiplus/src/a.rs", "blog/x.md", "tests/core_only_real.rs"])
        self.assertEqual(s.real, {"dotnet_winforms", "new_real", "core_only_real"})

    def test_support_users_through_scripts(self):
        corpus = {
            "tests/d3d11_vm.rs": 'build("scripts/build-graphics-guests.sh")',
            "scripts/build-graphics-guests.sh": 'cc "$ROOT/scripts/guests/d3d11tri.c"; python3 helper.py',
            "scripts/helper.py": "",
            "scripts/guests/d3d11tri.c": "",
            "tests/opengl_vm.rs": 'Command::new("scripts/guests")',
            "scripts/build-gdi-guests.sh": 'cp x.exe "$ROOT/binaries/guests"',
            "crates/otw-fs/build.rs": 'Command::new("python3").arg("../../scripts/fetch-fonts.py")',
            "scripts/fetch-fonts.py": 'open("scripts/fonts.manifest")',
            "scripts/fonts.manifest": "",
            "scripts/build-os-image.sh": 'scripts/build-graphics-guests.sh',
            "crates/otw-platform/src/kernel_target.rs": 'include_str!("../../scripts/build-os-image.sh")',
            "tests/stubs.rs": 'include_str!("stubs-allowed.txt")',
            "tests/stubs-allowed.txt": "",
            "tests/threads32_vm.rs": 'include_bytes!("../binaries/guests/THREADS32.EXE")',
            "tests/vlc_play.rs": 'join("tests/media/clip.mp4")',
        }
        self.assertEqual(support_users(corpus, "scripts/guests/d3d11tri.c"), {"tests/d3d11_vm.rs", "tests/opengl_vm.rs"})
        self.assertEqual(support_users(corpus, "scripts/helper.py"), {"tests/d3d11_vm.rs"})
        self.assertEqual(support_users(corpus, "scripts/build-os-image.sh"), {"crates/otw-platform/src/kernel_target.rs"})
        self.assertEqual(support_users(corpus, "scripts/fonts.manifest"), {"crates/otw-fs/build.rs"})
        self.assertEqual(support_users(corpus, "tests/stubs-allowed.txt"), {"tests/stubs.rs"})
        self.assertEqual(support_users(corpus, "scripts/run-os.sh"), set())
        self.assertEqual(support_users(corpus, "binaries/guests/THREADS32.EXE"), {"tests/threads32_vm.rs"})
        self.assertEqual(support_users(corpus, "tests/media/clip.mp4"), {"tests/vlc_play.rs"})

    def test_metadata(self):
        meta = {"workspace_root": "/w", "workspace_members": ["a", "b", "top"],
                "packages": [
                    {"id": "a", "name": "otw-platform", "manifest_path": "/w/crates/otw-platform/Cargo.toml", "dependencies": []},
                    {"id": "b", "name": "otw-kernel", "manifest_path": "/w/crates/otw-kernel/Cargo.toml",
                     "dependencies": [{"name": "otw-platform", "path": "/w/crates/otw-platform"}, {"name": "libc"}]},
                    {"id": "top", "name": "otw-vm", "manifest_path": "/w/Cargo.toml",
                     "dependencies": [{"name": "otw-kernel", "path": "/w/crates/otw-kernel"},
                                      {"name": "otw-kernel", "path": "/w/crates/otw-kernel", "kind": "dev"}]},
                ]}
        ws = Workspace.from_metadata(meta)
        self.assertEqual(ws.top, "otw-vm")
        self.assertEqual(ws.package_of("crates/otw-kernel/src/cpu.rs"), "otw-kernel")
        self.assertEqual(ws.package_of("src/lib.rs"), "otw-vm")
        self.assertIsNone(ws.package_of("fonts/x.ttf"))
        self.assertEqual(ws.reverse_deps({"otw-platform"}), {"otw-platform", "otw-kernel", "otw-vm"})

    def test_table_round_trip(self):
        t = Table(FAKE_TABLE)
        self.assertEqual(t.tests["core_only_real"], set())
        self.assertIn("otw-win32-msi", t.leaves)
        t2 = Table(t.format())
        self.assertEqual((t2.tests, t2.leaves, t2.info), (t.tests, t.leaves, t.info))

    def test_test_file_of(self):
        real = {"vlc_play": 2, "firefox_setup": 1, "firefox_start": 1, "firefox32_start": 1}
        self.assertEqual(test_file_of("vlc_play__vlc_plays_a_1080p_clip", real), "vlc_play")
        self.assertEqual(test_file_of("log__firefox_start", real), "firefox_start")
        self.assertEqual(test_file_of("log__firefox_setup_silent", real), "firefox_setup")
        self.assertEqual(test_file_of("log__firefox32_start", real), "firefox32_start")
        self.assertIsNone(test_file_of("log__vlc_1080", real))
        self.assertIsNone(test_file_of("d3d11_vm__x", real))

    def test_committed_table_names_real_tests_and_leaves(self):
        with open(os.path.join(ROOT, TABLE), encoding="utf-8") as fh:
            t = Table(fh.read())
        real = real_tests(ROOT)
        self.assertEqual(sorted(set(t.tests) - set(real)), [], "rows for tests that are gone")
        self.assertEqual(sorted(set(real) - set(t.tests)), [], "real-program tests missing from " + TABLE)
        for leaves in t.tests.values():
            self.assertLessEqual(leaves, t.leaves)
        md = load_module_deps(ROOT)
        self.assertEqual(t.leaves, set(md.LEAF_CRATES), "the table's leaves are module-deps.py's")

    def test_module_deps_scans_on_processes_when_loaded(self):
        # Its forked processes find its functions by its module's name
        # (#937: unregistered, scan() failed to pickle them).
        md = load_module_deps(ROOT)
        self.assertIs(sys.modules["module_deps"], md)
        self.assertEqual(md._on_processes(md.clean, ['"a" // b'] * 70), [md.clean('"a" // b')] * 70)

    def test_app_center_selection(self):
        for f in ("apps/app-center/src/lib.rs", "apps/app-center/Cargo.toml", "apps/app-center/Cargo.lock", "catalogue/programs/7zip.toml"):
            s = self.sel([f])
            self.assertTrue(s.app_center, f)
            self.assertFalse(s.everything, f)
            self.assertEqual(s.packages, set(), f)
        for f in ("scripts/catalogue.py", "scripts/test-app-center.sh", ".github/workflows/ci.yml", "rust-toolchain.toml"):
            self.assertTrue(self.sel([f]).app_center, f)
        for f in ("crates/otw-win32-gdiplus/src/region.rs", "blog/2026-12-14-x.md", "src/vm/mod.rs"):
            self.assertFalse(self.sel([f]).app_center, f)
        ws = Workspace({"installed-programs": ("crates/installed-programs", []), "otw-vm": ("", ["installed-programs"])}, "otw-vm")
        s = select(["crates/installed-programs/src/lib.rs"], ws, Table(FAKE_TABLE), FAKE_REAL, lambda p: set())
        self.assertTrue(s.app_center)
        self.assertEqual(s.packages, {"installed-programs", "otw-vm"})


if __name__ == "__main__":
    main()
