#!/usr/bin/env python3
"""The implemented functions with a pointer argument that are not guarded
yet, from Microsoft's Win32 metadata (#2123).

scripts/high-pointer-guard.py finds a cut pointer (`args[N]` used as an
address) where its patterns see one, function by function (#2028). This
asks the other way round: scripts/win32-metadata/x64-args.txt (generated
by scripts/win32-pointers.py) says which arguments of each function are
pointers on x64; every function OTW implements (scripts/api-inventory.py)
with such an argument that is not in high-pointer-guard's GUARDED (or
x64.rs's `split_args`) is listed, with the match arms a 64-bit program's
call reaches where an address argument is read cut (`args[N]`, `p(N)`,
`a[N] as u32`, `arg(N) as u32`, N one of the metadata's pointers).

Usage:
  scripts/pointer-args.py [--root DIR] [--imports FILE] [--top N]
        the unguarded functions with a cut address argument, ranked by how
        many programs import them (with --imports) and counted by file
  scripts/pointer-args.py --names
        every unguarded function with an address argument, one per line
  scripts/pointer-args.py count-imports PATH... --out FILE
        count, per function, the 64-bit programs under PATH (folders, PE
        files, zips; scripts/api-inventory.py's `scan` rules) importing it
        into FILE, the --imports input (names only; not kept in the repo)
  scripts/pointer-args.py --self-test

Kinds (x64-args.txt's letters): p o b (a pointer read, written, both) and
s (a structure x64 passes by its address) are addresses; h and z
(handles, pointer-sized integers) are pointer-sized values; q a 64-bit
integer, which on x64 is one argument but two of the 32-bit handlers'
unless x64.rs's `split_args` splits it (#2094): `--disagree` lists the
implemented ones with such an argument that `split_args` does not split
and no 64-bit handler answers first.
"""

import argparse
import importlib.util
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TABLE = "scripts/win32-metadata/x64-args.txt"
ADDRESS = set("pobs")
# A cut argument's position: `args[N]`, `p(N)`, `a[N] as u32`, `arg(N) as u32`.
# (`a.p(N)` is a method, gdiplus's whole argument: not one.)
CUT_AT = re.compile(r"(?<![.\w])args\[(\d+)\]|(?<![.\w])p\((\d+)\)|\ba\[(\d+)\]\s+as\s+u32\b|\barg\((\d+)\)\s+as\s+u32\b")
SURVEYED = re.compile(r"^[^:]+:\d+: (\S+) ")


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, file))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def by_name(table):
    """{name: kinds} from {(dll, name): (kinds, ret)}; a name more than one
    DLL exports keeps the kinds with the most addresses."""
    found = {}
    for (_, name), (kinds, _) in sorted(table.items()):
        if name not in found or sum(k in ADDRESS for k in kinds) > sum(k in ADDRESS for k in found[name]):
            found[name] = kinds
    return found


def addresses(kinds):
    return {i for i, k in enumerate(kinds) if k in ADDRESS}


def cut_positions(lines, p_cut=True, args_cut=True):
    """The argument positions read cut in an arm's lines (comments left
    out); `p(N)` / `args[N]` count only when `p_cut` / `args_cut`."""
    found = set()
    for line in lines:
        for m in CUT_AT.finditer(line.split("//", 1)[0]):
            if (m.group(2) and not p_cut) or (m.group(1) and not args_cut):
                continue
            found.add(int(next(g for g in m.groups() if g is not None)))
    return found


FN_LINE = re.compile(r"^(\s*)(?:pub(?:\([\w:]+\))?\s+)?fn\s")
LET_P = re.compile(r"\blet\s+p\s*=\s*([^;]*);")
ARGS_TYPE = re.compile(r"\bargs\s*:\s*&?(?:mut\s+)?\[\s*(u32|u64)\b")


def scope(lines, first):
    """Whether `p(N)` and `args[N]` are cut in the arm at `lines[first]`:
    from its function's lines before it, `p` is cut unless a `let p =`
    there is whole (no `as u32`: dsound's `let p = arg`), `args` unless
    it is declared `&[u64]` there."""
    depth = len(lines[first]) - len(lines[first].lstrip(" "))
    start = first
    while start > 0:
        start -= 1
        m = FN_LINE.match(lines[start])
        if m and len(m.group(1)) < depth:
            break
    span = "\n".join(line.split("//", 1)[0] for line in lines[start:first])
    lets = LET_P.findall(span)
    types = ARGS_TYPE.findall(span)
    p_cut = not lets or "as u32" in lets[-1]
    args_cut = not types or types[-1] == "u32"
    return p_cut, args_cut


def arm_cuts(guard, files, shadowed, first64):
    """{name: [(path, line, cut positions)]} of the arms a 64-bit program's
    call reaches."""
    found = {}
    for path, text in files:
        lines = text.splitlines()
        for names, first, body in guard.arms(lines):
            if guard.x86_only(path, names, shadowed, first64) is not None:
                continue
            cuts = cut_positions(body, *scope(lines, first))
            if not cuts:
                continue
            for name in names:
                found.setdefault(name, []).append((path, first + 1, cuts))
    return found


# x64.rs's table of the code addresses a 64-bit program hands over (window
# procedures, hooks, timers, enumerations' callbacks): a high one reaches
# the 32-bit handler as a thunk below 4 GiB (`x64::code`), so its low
# half is the whole of it.
CODE_TABLE = ("crates/otw-win32-core/src/win32/x64.rs", "code_args")
CODE_ARM = re.compile(r'((?:\|?\s*"[A-Za-z0-9_]+"\s*)+)=>\s*&\[([^\]]*)\]')


def code_positions(guard, root):
    """{name: the argument positions x64.rs's `code_args` makes a thunk of
    whatever the other arguments are}; an arm with an `if` (SetWindowLongPtr's
    GWLP_WNDPROC) is left out: its position is code only sometimes."""
    path, function = CODE_TABLE
    try:
        with open(os.path.join(root, path), encoding="utf-8") as f:
            lines = guard.strip_comments(f.read()).splitlines()
    except OSError:
        return {}
    return code_in(guard.function_bodies(lines, function))


def code_in(bodies):
    found = {}
    for body in bodies:
        for m in CODE_ARM.finditer("\n".join(body)):
            positions = {int(n) for n in re.findall(r"\d+", m.group(2))}
            for name in re.findall(r'"([A-Za-z0-9_]+)"', m.group(1)):
                found.setdefault(name, set()).update(positions)
    return found


def findings(kinds_of, implemented, guarded, cuts, code=None):
    """(every unguarded implemented name with an address argument,
    {name: [(path, line, the address positions read cut)]} of those with
    an arm reading one cut). A position in `code` ({name: positions},
    `code_positions`) is a thunk, no address above 4 GiB."""
    code = code or {}

    def wanted_of(name):
        return addresses(kinds_of.get(name, "")) - code.get(name, set())

    open_names = sorted(n for n in implemented if n not in guarded and wanted_of(n))
    cut = {}
    for name in open_names:
        wanted = wanted_of(name)
        for path, line, positions in cuts.get(name, []):
            hit = sorted(wanted & positions)
            if hit:
                cut.setdefault(name, []).append((path, line, hit))
    return open_names, cut


# A NULL check on a cut argument: `args[N] != 0`, `p(N) == 0`.
NULL_CHECK = re.compile(r"(?<![.\w])(?:args\[(\d+)\]|p\((\d+)\))\s*(?:!=|==)\s*0\b")


def null_checks(lines, first, body, kinds, p_cut=True, args_cut=True):
    """The lines of an arm that check an address argument for NULL cut
    while it reads it whole (`arg(N)`, `whole_arg(.., N)`): an address
    with a low half of 0 (0x8_0000_0000) is taken for NULL (#2123)."""
    wanted = addresses(kinds)
    code = [line.split("//", 1)[0] for line in body]
    text = "\n".join(code)
    found = []
    for offset, line in enumerate(code):
        for m in NULL_CHECK.finditer(line):
            if (m.group(1) and not args_cut) or (m.group(2) and not p_cut):
                continue
            n = int(m.group(1) or m.group(2))
            whole = re.search(r"\barg\(\s*%d\s*\)(?!\s*as\s+u32)|whole_arg\([^)]*,\s*%d\s*\)" % (n, n), text)
            if n in wanted and whole:
                found.append((first + offset + 1, n))
    return found


def guarded_null_checks(guard, files, guarded, kinds_of, shadowed, first64):
    """[(path, line, names, position)] of [`null_checks`] in the guarded
    functions' arms a 64-bit program's call reaches."""
    found = []
    for path, text in files:
        lines = text.splitlines()
        for names, first, body in guard.arms(lines):
            hit = [n for n in names if n in guarded]
            if not hit or guard.x86_only(path, names, shadowed, first64) is not None:
                continue
            for line, n in null_checks(lines, first, body, kinds_of.get(hit[0], ""), *scope(lines, first)):
                found.append((path, line, "/".join(names), n))
    return found


def surveyed_names(problems):
    """The names in high-pointer-guard --all's problems."""
    names = set()
    for problem in problems:
        m = SURVEYED.match(problem)
        if m:
            names |= set(m.group(1).split("/"))
    return names


def splits_missing(kinds_of, implemented, split, shadowed):
    """The implemented names with a 64-bit integer by value that x64.rs's
    `split_args` does not split and no 64-bit handler answers first."""
    return sorted(n for n in implemented if "q" in kinds_of.get(n, "") and n not in split and n not in shadowed)


def count_imports(paths, out):
    inventory = load("api_inventory", "api-inventory.py")
    exports = inventory.Exports(inventory.EXPORTS)
    programs, counts = set(), {}
    for top, path, member in inventory.pe_files(paths):
        try:
            pe = inventory.Pe(inventory.read_pe(path, member))
        except Exception:  # noqa: BLE001 (any file that is not a PE)
            continue
        if not pe.is64:
            continue
        program = inventory.program_of(top, path)
        programs.add(program)
        for (_, name), (how, _) in inventory.wants(pe, exports).items():
            if how in ("import", "delay"):
                counts.setdefault(name, set()).add(program)
    with open(out, "w", encoding="utf-8") as f:
        json.dump({"programs": sorted(programs), "imports": {n: len(p) for n, p in sorted(counts.items())}}, f, indent=0)
    print(f"pointer-args: {len(counts)} functions imported by {len(programs)} 64-bit programs -> {out}")


def survey(root, table_path):
    """What `main` reports: (open names, cut, guarded, surveyed names,
    names x64 splits too few, implemented names with an address argument)."""
    guard = load("high_pointer_guard", "high-pointer-guard.py")
    gen = load("win32_pointers", "win32-pointers.py")
    inventory = load("api_inventory", "api-inventory.py")
    kinds_of = by_name(gen.read_table(table_path))
    implemented = inventory.Inventory.from_root(root).implemented_names()
    split = guard.split_names(root)
    guarded = guard.GUARDED | split
    shadowed, first64 = guard.first64_names(root)
    files = list(guard.sources(root))
    cuts = arm_cuts(guard, files, shadowed, first64)
    code = code_positions(guard, root)
    open_names, cut = findings(kinds_of, implemented, guarded, cuts, code)
    # The guarded ones read the same way: an address argument read cut
    # where high-pointer-guard's patterns do not see it used as one.
    _, guarded_cut = findings(kinds_of, implemented & guarded, set(), cuts, code)
    reached = [problem for problem, why in guard.survey_tree(root) if why is None]
    with_address = {n for n in implemented if addresses(kinds_of.get(n, "")) - code.get(n, set())}
    unsplit = splits_missing(kinds_of, implemented, split, shadowed)
    nulls = guarded_null_checks(guard, files, guarded, kinds_of, shadowed, first64)
    return open_names, cut, guarded, surveyed_names(reached), unsplit, with_address, guarded_cut, nulls


def self_test():
    kinds_of = by_name({("a.dll", "Read"): ("hoi", "i"), ("b.dll", "Read"): ("hii", "i"),
                        ("a.dll", "Close"): ("h", "i"), ("a.dll", "Seek"): ("hqo", "i"),
                        ("a.dll", "Done"): ("p", "-")})
    assert kinds_of["Read"] == "hoi" and addresses("hoi") == {1} and addresses("pzbs") == {0, 2, 3}
    lines = ['        "Read" => {', "            let n = args[2]; // args[9]", "            write(p(1), arg(3) as u32)",
             "            a[4] as u32 + a[5] + a.p(6) + self.args[7]", "        }"]
    assert cut_positions(lines) == {1, 2, 3, 4}
    assert cut_positions(lines, p_cut=False) == {2, 3, 4} and cut_positions(lines, args_cut=False) == {1, 3, 4}
    source = ["pub fn call(ctx: &C, args: &[u64]) -> u32 {", "    let arg = |i: usize| args[i];", "    let p = arg;",
              "    match name {", '        "A" => f(p(0), args[1]),', "    }", "}",
              "fn narrow(args: &[u32]) {", "    let p = |i: usize| arg(i) as u32;", "    match name {", '        "B" => 0,']
    assert scope(source, 4) == (False, False) and scope(source, 10) == (True, True)
    assert scope(['    "C" => 0,'], 0) == (True, True)
    # GetUpdateRect's (#2123): the RECT checked cut, written whole; a BOOL
    # checked cut is no address; a check of one read cut too is not this.
    arm = ['"GetUpdateRect" => {', "    if args[1] != 0 {", "        write_rect_at(memory, arg(1), r);", "    }",
           "    if args[2] != 0 && p(0) == 0 { erase(arg(2)) }", "    if args[0] == 0 { f(args[0]) }", "}"]
    assert null_checks(arm, 10, arm, "hob") == [(12, 1), (15, 2)]
    assert null_checks(arm, 10, arm, "hoi") == [(12, 1)], "an integer is no address"
    assert null_checks(arm, 10, arm, "pob", args_cut=False) == []
    cuts = {"Read": [("x.rs", 10, {1, 2})], "Close": [("x.rs", 20, {0})], "Seek": [("y.rs", 3, {0})]}
    open_names, cut = findings(kinds_of, {"Read", "Close", "Seek", "Done", "Other"}, {"Done"}, cuts)
    # Close has no address; Done is guarded; Seek's address (2) is not read cut.
    assert open_names == ["Read", "Seek"] and cut == {"Read": [("x.rs", 10, [1])]}, (open_names, cut)
    # A code address x64.rs makes a thunk of is no cut address (#2028):
    # EnumWindows' callback; SetWindowLongPtr's only with GWLP_WNDPROC.
    table = ["pub fn code_args(name: &str, args: &[u64]) -> &'static [usize] {", "    match name {",
             '        "Enum" | "EnumEx"', '        | "Hook" => &[0],', '        "Timer" => &[1, 3],',
             '        "SetLong" if index(1) == -4 => &[2],', "        _ => &[],", "    }", "}"]
    code = code_in([table])
    assert code == {"Enum": {0}, "EnumEx": {0}, "Hook": {0}, "Timer": {1, 3}}, code
    kinds_of.update({"Enum": "pz", "Hook": "pp", "Timer": "hipp"})
    cuts = {"Enum": [("u.rs", 1, {0})], "Hook": [("u.rs", 2, {0, 1})], "Timer": [("u.rs", 3, {2, 3})]}
    open_names, cut = findings(kinds_of, {"Enum", "Hook", "Timer"}, set(), cuts, code)
    assert open_names == ["Hook", "Timer"] and cut == {"Hook": [("u.rs", 2, [1])], "Timer": [("u.rs", 3, [2])]}, (open_names, cut)
    assert surveyed_names(["a/b.rs:12: Read/ReadEx uses a cut argument as an address: x",
                           "c.rs:3: Seek hands a cut argument on: y"]) == {"Read", "ReadEx", "Seek"}
    assert splits_missing(kinds_of, {"Read", "Seek"}, set(), {}) == ["Seek"]
    assert splits_missing(kinds_of, {"Seek"}, {"Seek"}, {}) == [] and splits_missing(kinds_of, {"Seek"}, set(), {"Seek": "nt"}) == []

    class Guard:
        @staticmethod
        def arms(lines):
            yield ["Read"], 0, lines[:2]
            yield ["Close"], 2, lines[2:]

        @staticmethod
        def x86_only(path, names, shadowed, first64):
            return "x86" if names == ["Close"] else None

    assert arm_cuts(Guard, [("x.rs", '"Read" => f(args[1]),\n\n"Close" => g(args[0]),')], {}, set()) == {"Read": [("x.rs", 1, {1})]}
    print("pointer-args self-test: ok")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", nargs="*", help="count-imports PATH...")
    parser.add_argument("--root", default=".")
    parser.add_argument("--table")
    parser.add_argument("--imports", help="count-imports' output, to rank by")
    parser.add_argument("--out", help="with count-imports, the file to write")
    parser.add_argument("--top", type=int, default=30)
    parser.add_argument("--names", action="store_true", help="list every unguarded function with an address argument")
    parser.add_argument("--disagree", action="store_true", help="list the 64-bit integers x64.rs does not split")
    parser.add_argument("--self-test", action="store_true")
    options = parser.parse_args()
    if options.self_test:
        self_test()
        return 0
    if options.command:
        if options.command[0] != "count-imports" or not options.out or len(options.command) < 2:
            parser.error("count-imports PATH... --out FILE")
        count_imports(options.command[1:], options.out)
        return 0
    table = options.table or os.path.join(options.root, TABLE)
    open_names, cut, guarded, surveyed, unsplit, with_address, guarded_cut, nulls = survey(options.root, table)
    if options.names:
        for name in open_names:
            print(name)
        return 0
    if options.disagree:
        for name in unsplit:
            print(f"unsplit {name}")
        for path, line, names, n in nulls:
            print(f"null    {path}:{line}: {names} checks its argument {n} for NULL cut, reads it whole")
        for name in sorted(guarded_cut):
            where = "; ".join(f"{path}:{line} args {','.join(map(str, hit))}" for path, line, hit in guarded_cut[name][:3])
            print(f"guarded {name:40} {where}")
        print(f"pointer-args: {len(unsplit)} implemented function(s) with a 64-bit integer x64.rs does not split; "
              f"{len(nulls)} NULL check(s) of a cut address in guarded arms; "
              f"{len(guarded_cut)} guarded one(s) with an address argument read cut in an arm (check by hand)")
        return 0
    imports = {}
    if options.imports:
        with open(options.imports, encoding="utf-8") as f:
            imports = json.load(f)["imports"]
    ranked = sorted(cut, key=lambda n: (-imports.get(n, 0), cut[n][0][0], n))
    by_file = {}
    for name in cut:
        for path, _, _ in cut[name]:
            by_file.setdefault(path, set()).add(name)
    print(f"# top {options.top} (programs importing it, function, new: not in high-pointer-guard --all, where)")
    for name in ranked[:options.top]:
        where = "; ".join(f"{path}:{line} args {','.join(map(str, hit))}" for path, line, hit in cut[name][:3])
        print(f"{imports.get(name, 0):3} {name:40} {'new' if name not in surveyed else '   '} {where}")
    print("# by file (functions)")
    for path, names in sorted(by_file.items(), key=lambda item: (-len(item[1]), item[0])):
        print(f"{len(names):5} {path}")
    new = sorted(n for n in cut if n not in surveyed)
    print(f"pointer-args: {len(with_address)} implemented functions have an address argument, "
          f"{len(with_address) - len(open_names)} of them guarded; {len(open_names)} unguarded, "
          f"{len(cut)} with an arm a 64-bit program reaches reading one cut, "
          f"{len(new)} of those not in high-pointer-guard --all; "
          f"{len(unsplit)} with a 64-bit integer x64.rs does not split (--disagree)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
