#!/usr/bin/env python3
"""A map of the Rust code, printed on demand (#1136): find code in one lookup.

usage:
  scripts/code-map.py PATH_OR_CRATE [--items] [--limit N]
  scripts/code-map.py --find NAME [--limit N]      (NAME or Type::method)
  scripts/code-map.py --issue N [--limit N]
  scripts/code-map.py --self-test

A file: its line count, its items (fn, struct, enum, trait, impl, mod, big
const/static tables, macro_rules, with the methods of impl/trait blocks
indented) as `START-END kind name`, and where its tests are. A range starts
at the item's first attribute or doc comment and ends at its closing brace
or semicolon. A folder or a crate name (otw-win32-comctl): its files with
line counts and the first line of each one's `//!` doc; --items lists their
items too. --find: where NAME is defined (`file:START-END kind`) and the
test functions whose body names it. --issue: the files the commits whose
message mentions #N changed. Output stops after --limit lines (default
150; 0 for all) and says how many lines were cut.

No compiler: strings, chars and comments are blanked out, then items are
found by bracket depth. Python standard library only.
"""

import argparse
import bisect
import os
import re
import subprocess
import sys
import unittest

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SKIP_DIRS = {"target", "vendor", ".git", "node_modules", "binaries"}
CRATE_DIRS = ("src", "tests", "benches", "examples")

# ---------------------------------------------------------------- lexing

_LEX = re.compile(r'/\*|//|"|\'|(?<![A-Za-z0-9_])(?:br|cr|r)#*"')
_STR = re.compile(r'"(?:[^"\\]|\\.)*"', re.S)
_BLOCK = re.compile(r"/\*|\*/")


def _blank(s):
    return re.sub(r"[^\n]", " ", s)


def mask(text):
    """The text with strings, chars and comments blanked (newlines kept),
    lifetimes kept, and each outer doc comment (`///`, `/** */`) turned
    into an `@` followed by blanks, so items can be found by brackets."""
    out = []
    pos = 0
    n = len(text)
    while True:
        m = _LEX.search(text, pos)
        if not m:
            break
        i = m.start()
        tok = m.group()
        if tok == "//":
            j = text.find("\n", i)
            j = n if j < 0 else j
            seg = text[i:j]
            doc = seg.startswith("///") and not seg.startswith("////")
            out.append(text[pos:i])
            out.append(("@" + " " * (len(seg) - 1)) if doc else " " * len(seg))
            pos = j
        elif tok == "/*":
            depth = 0
            j = i
            for b in _BLOCK.finditer(text, i):
                depth += 1 if b.group() == "/*" else -1
                if depth == 0:
                    j = b.end()
                    break
            else:
                j = n
            seg = text[i:j]
            doc = seg.startswith("/**") and not seg.startswith("/***") and seg != "/**/"
            out.append(text[pos:i])
            b = _blank(seg)
            out.append("@" + b[1:] if doc else b)
            pos = j
        elif tok == '"':
            s = _STR.match(text, i)
            j = s.end() if s else n
            out.append(text[pos:i + 1])
            out.append(_blank(text[i + 1:j - 1]) + '"')
            pos = j
        elif tok == "'":
            if i + 1 < n and text[i + 1] == "\\":
                k = text.find("'", i + 3)
                j = n if k < 0 else k + 1
            elif i + 2 < n and text[i + 2] == "'":
                j = i + 3
            else:  # a lifetime or a label
                out.append(text[pos:i + 1])
                pos = i + 1
                continue
            out.append(text[pos:i] + "'" + " " * (j - i - 2) + "'")
            pos = j
        else:  # a raw string
            hashes = tok.count("#")
            close = '"' + "#" * hashes
            k = text.find(close, m.end())
            j = n if k < 0 else k + len(close)
            out.append(text[pos:m.end()])
            out.append(_blank(text[m.end():j - len(close)]) + close)
            pos = j
    out.append(text[pos:])
    return "".join(out)


# ---------------------------------------------------------------- items

_HEAD = re.compile(
    r'(?:pub\s*(?:\([^)]*\))?\s*)?((?:(?:unsafe|async|const|default|auto|safe)\s+|extern(?:\s*"[^"]*"\s*|\s+))*)'
    r"(fn|struct|enum|union|trait|impl|mod|const|static|type|use|macro_rules\s*!|extern\s+crate|extern)(?![A-Za-z0-9_])"
)
_NAME = re.compile(r"\s*(?:mut\s+)?(?:r#)?([A-Za-z_][A-Za-z0-9_]*)")
_MACRO = re.compile(r"((?:[A-Za-z_][A-Za-z0-9_]*\s*::\s*)*[A-Za-z_][A-Za-z0-9_]*)\s*!")
_TESTATTR = re.compile(r"#\[\s*(?:[A-Za-z_]\w*\s*::\s*)*test\s*\]")
SEMI_KINDS = {"const", "static", "use", "type", "extern crate"}
NEST_KINDS = {"impl", "trait", "mod", "extern"}


class Item:
    __slots__ = ("start", "head", "end", "kind", "name", "body", "attrs", "children", "test", "parent")

    def __init__(self, start, head, end, kind, name, body, attrs):
        self.start, self.head, self.end, self.kind, self.name = start, head, end, kind, name
        self.body, self.attrs = body, attrs
        self.children = []
        self.parent = None
        self.test = bool(_TESTATTR.search(attrs)) or (
            kind == "mod" and re.search(r"cfg\s*\(\s*test\s*\)", attrs) is not None
        )


def _impl_name(head):
    head = re.split(r"(?<![A-Za-z0-9_])where(?![A-Za-z0-9_])", head)[0].strip()
    if head.startswith("<"):
        depth = 0
        for k, c in enumerate(head):
            if c == "<":
                depth += 1
            elif c == ">" and head[k - 1] != "-":
                depth -= 1
                if depth == 0:
                    head = head[k + 1:]
                    break
    head = " ".join(head.split())
    return head if len(head) <= 70 else head[:67] + "..."


class Source:
    """One Rust file, parsed into its items."""

    def __init__(self, text, path=""):
        self.path = path
        self.text = text
        self.masked = mask(text)
        self.nl = [m.start() for m in re.finditer("\n", text)]
        self.lines = len(self.nl) + (0 if text.endswith("\n") or not text else 1)
        self._brackets()
        self.items = self._parse(0, len(self.masked), None)

    def line(self, pos):
        return bisect.bisect_left(self.nl, pos) + 1

    def _brackets(self):
        self.bpos, self.bch = [], []
        for m in re.finditer(r"[{}()\[\];]", self.masked):
            self.bpos.append(m.start())
            self.bch.append(m.group())
        self.bmatch = {}
        stack = []
        for k, c in enumerate(self.bch):
            if c in "{([":
                stack.append(k)
            elif c in "})]":
                if stack:
                    self.bmatch[stack.pop()] = k

    def _end_of(self, pos, limit, semi_only):
        """(end position, body (open, close) or None) of the item whose
        header starts at pos."""
        k = bisect.bisect_left(self.bpos, pos)
        while k < len(self.bpos) and self.bpos[k] < limit:
            c = self.bch[k]
            if c == ";":
                return self.bpos[k], None
            if c in "})]":
                return self.bpos[k] - 1, None
            close = self.bmatch.get(k)
            if close is None:
                return limit - 1, None
            if c == "{" and not semi_only:
                return self.bpos[close], (self.bpos[k], self.bpos[close])
            k = close + 1
        return limit - 1, None

    def _parse(self, pos, limit, parent):
        m_, items = self.masked, []
        ws = re.compile(r"\S")
        while True:
            w = ws.search(m_, pos, limit)
            if not w:
                break
            seg = w.start()
            p = seg
            while True:  # attributes and doc comments
                if m_.startswith("@", p):
                    p += 1
                elif m_.startswith("#!", p) or m_.startswith("#[", p):
                    k = bisect.bisect_left(self.bpos, p)
                    if k < len(self.bpos) and self.bch[k] == "[" and k in self.bmatch:
                        inner = m_.startswith("#!", p)
                        p = self.bpos[self.bmatch[k]] + 1
                        if inner:
                            w2 = ws.search(m_, p, limit)
                            seg = w2.start() if w2 else limit
                    else:
                        p += 1
                else:
                    break
                w2 = ws.search(m_, p, limit)
                if not w2:
                    p = limit
                    break
                p = w2.start()
            if p >= limit or m_[p] == "}":
                break
            attrs = m_[seg:p]
            h = _HEAD.match(m_, p)
            name = ""
            if h:
                kind = " ".join(h.group(2).replace("!", "").split())
                after = h.end()
                if kind == "macro_rules":
                    kind = "macro"
                if kind not in ("impl", "use", "extern", "extern crate"):
                    nm = _NAME.match(m_, after)
                    name = nm.group(1) if nm else ""
            else:
                mm = _MACRO.match(m_, p)
                kind = "macro!" if mm else None
                name = "".join(mm.group(1).split()) + "!" if mm else ""
            end, body = self._end_of(p, limit, kind in SEMI_KINDS)
            if kind == "impl" and body:
                name = _impl_name(m_[h.end():body[0]])
            if kind:
                it = Item(self.line(seg), self.line(p), self.line(end), kind, name, body, attrs)
                it.parent = parent
                if kind in NEST_KINDS and body and not it.test:
                    it.children = self._parse(body[0] + 1, body[1], it)
                items.append(it)
            pos = end + 1
            if pos <= p:
                pos = p + 1
        return items

    def walk(self, items=None):
        for it in self.items if items is None else items:
            yield it
            yield from self.walk(it.children)


def shown(it):
    """Whether a file map lists the item (small consts, uses, type
    aliases and short macro calls are left out)."""
    if it.kind in ("use", "extern crate", "type"):
        return False
    if it.kind in ("const", "static", "macro!"):
        return it.end - it.head >= 3
    if it.kind == "mod" and it.test:  # on the file's `tests:` line
        return False
    return True


def label(it):
    if it.kind == "mod" and it.body is None:
        return "mod %s;" % it.name
    return ("%s %s" % (it.kind, it.name)).rstrip()


def map_items(src, items, indent="  "):
    out = []
    for it in items:
        if not shown(it):
            continue
        tag = " [test]" if it.test and it.kind != "fn" else ""
        out.append("%s%d-%d %s%s" % (indent, it.start, it.end, label(it), tag))
        if it.children and not it.test:
            out.extend(map_items(src, it.children, indent + "  "))
    return out


def tests_of(src, path):
    """Where the file's tests are: inline test modules, test modules in
    other files, sibling *_tests.rs / tests.rs files (paths relative to
    the file's folder)."""
    found = []
    d = os.path.dirname(path)

    def add(f):
        r = os.path.relpath(f, d) if d else f
        if r not in found:
            found.append(r)

    base = os.path.basename(path)
    stem = base[:-3]
    own_dir = d if base in ("mod.rs", "lib.rs", "main.rs") else os.path.join(d, stem)
    for it in src.items:
        if it.kind != "mod" or not it.test:
            continue
        if it.body:
            found.append("%d-%d mod %s" % (it.start, it.end, it.name))
            continue
        raw = src.text[sum_pos(src, it.start):sum_pos(src, it.end + 1)]
        pm = re.search(r'#\[\s*path\s*=\s*"([^"]+)"', raw)
        if pm:
            f = os.path.normpath(os.path.join(d, pm.group(1)))
        else:
            f = os.path.join(own_dir, it.name + ".rs")
            if not os.path.exists(f) and os.path.exists(os.path.join(own_dir, it.name, "mod.rs")):
                f = os.path.join(own_dir, it.name, "mod.rs")
        add(f)
    for f in (os.path.join(d, stem + "_tests.rs"), os.path.join(own_dir, "tests.rs")):
        if os.path.exists(f) and os.path.abspath(f) != os.path.abspath(path):
            add(f)
    return found


def sum_pos(src, line):
    """The position line LINE (1-based) starts at."""
    if line <= 1:
        return 0
    if line - 2 >= len(src.nl):
        return len(src.text)
    return src.nl[line - 2] + 1


# ---------------------------------------------------------------- files

def rel(p):
    r = os.path.relpath(p)
    return p if r.startswith("../..") else r


def read(path):
    with open(path, encoding="utf-8", errors="replace") as fh:
        return fh.read()


def rust_files(folder):
    out = []
    for dp, dns, fns in os.walk(folder):
        dns[:] = sorted(x for x in dns if x not in SKIP_DIRS and not x.startswith("."))
        out.extend(os.path.join(dp, f) for f in sorted(fns) if f.endswith(".rs"))
    return out


def crate_dirs(name):
    """The folders of the workspace crate called NAME."""
    found = []
    for dp, dns, fns in os.walk(ROOT):
        dns[:] = [x for x in dns if x not in SKIP_DIRS and not x.startswith(".")]
        if "Cargo.toml" in fns:
            t = read(os.path.join(dp, "Cargo.toml"))
            if re.search(r'(?m)^\[package\][^\[]*?^name\s*=\s*"%s"' % re.escape(name), t):
                found.append(dp)
        if dp.count(os.sep) - ROOT.count(os.sep) >= 3:
            dns[:] = []
    return found


def summary(text):
    for ln in text.splitlines():
        s = ln.strip()
        if s.startswith("//!"):
            s = s[3:].strip()
            if s:
                return s if len(s) <= 80 else s[:77] + "..."
        elif s and not s.startswith("#!") and not s.startswith("//"):
            return ""
    return ""


def map_file(path):
    src = Source(read(path), path)
    out = ["%s %d lines" % (rel(path), src.lines)]
    t = tests_of(src, path)
    if t:
        out.append("  tests: " + ", ".join(t))
    out.extend(map_items(src, src.items))
    return out


def map_folder(folders, items):
    out = []
    for folder in folders:
        files = []
        for sub in CRATE_DIRS if os.path.exists(os.path.join(folder, "Cargo.toml")) else ("",):
            sd = os.path.join(folder, sub)
            if os.path.isdir(sd):
                files.extend(rust_files(sd))
        build = os.path.join(folder, "build.rs")
        if os.path.exists(os.path.join(folder, "Cargo.toml")) and os.path.exists(build):
            files.insert(0, build)
        texts = [(f, read(f)) for f in files]
        total = sum(t.count("\n") for _, t in texts)
        out.append("%s/ %d files, %d lines" % (rel(folder).rstrip("/"), len(files), total))
        for f, t in texts:
            r = os.path.relpath(f, folder)
            if items:
                out.extend(("  " + ln) if k else ("%s %d lines" % (r, t.count("\n")))
                           for k, ln in enumerate(map_file(f)))
            else:
                s = summary(t)
                out.append("%s %d%s" % (r, t.count("\n"), "  " + s if s else ""))
    return out


def all_rust_files():
    try:
        r = subprocess.run(["git", "-C", ROOT, "ls-files", "--cached", "--others", "--exclude-standard", "*.rs"], capture_output=True, text=True, check=True)
        files = [os.path.join(ROOT, f) for f in r.stdout.splitlines()
                 if f.split("/", 1)[0] not in SKIP_DIRS]
        return [f for f in files if os.path.exists(f)]
    except (OSError, subprocess.CalledProcessError):
        return rust_files(ROOT)


# ---------------------------------------------------------------- find

def find(name, files=None):
    """(definitions, tests): `file:START-END kind` lines, `file:LINE name`."""
    owner = None
    if "::" in name:
        owner, name = name.rsplit("::", 1)
    defre = re.compile(r"(?<![A-Za-z0-9_])(?:fn|struct|enum|union|trait|type|mod|const|static|macro_rules\s*!)\s+(?:mut\s+)?(?:r#)?%s(?![A-Za-z0-9_])" % re.escape(name))
    word = re.compile(r"(?<![A-Za-z0-9_])%s(?![A-Za-z0-9_])" % re.escape(name))
    defs, tests = [], []
    for f in files if files is not None else all_rust_files():
        text = read(f)
        if name not in text:
            continue
        hasdef = defre.search(text) is not None
        hastest = "test" in text and (not owner or owner in text) and word.search(text) is not None
        if not hasdef and not hastest:
            continue
        src = Source(text, f)
        if hasdef:
            seen = set()
            for it in src.walk():
                if it.name == name and it.kind not in ("impl", "macro!", "use"):
                    ctx = it.parent.kind + " " + it.parent.name if it.parent else ""
                    if owner and owner not in ctx:
                        continue
                    seen.add(it.start)
                    defs.append("%s:%d-%d %s%s" % (rel(f), it.start, it.end, it.kind, "  (in %s)" % ctx if ctx else ""))
            if not owner:  # definitions nested in function bodies
                for m in defre.finditer(src.masked):
                    ln = src.line(m.start())
                    inner = [it for it in src.walk() if it.start <= ln <= it.end and not it.children]
                    if all(it.name != name for it in inner) and ln not in seen:
                        kind = m.group().split()[0]
                        host = inner[0].name if inner else "?"
                        defs.append("%s:%d %s  (inside %s)" % (rel(f), ln, kind, host))
        if hastest:
            for it in src.walk():
                if it.kind == "fn" and it.test and it.body:
                    body = src.masked[it.body[0]:it.body[1]]
                    if word.search(body):
                        tests.append("%s:%d %s" % (rel(f), it.start, it.name))
    return defs, tests


# ---------------------------------------------------------------- issue

def issue(n):
    r = subprocess.run(
        ["git", "-C", ROOT, "log", "-E", "--grep=#%d([^0-9]|$)" % n, "--format=@@%h %s", "--name-only"],
        capture_output=True, text=True, check=True)
    out = []
    for ln in r.stdout.splitlines():
        if ln.startswith("@@"):
            out.append(ln[2:])
        elif ln.strip():
            out.append("  " + ln)
    return out or ["no commit mentions #%d" % n]


# ---------------------------------------------------------------- main

def capped(lines, limit, more):
    if limit and len(lines) > limit:
        cut = len(lines) - limit
        lines = lines[:limit] + ["... %d more lines cut (%s)" % (cut, more)]
    return lines


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("target", nargs="?", help="a .rs file, a folder or a crate name")
    ap.add_argument("--items", action="store_true", help="a folder's items, not only its files")
    ap.add_argument("--find", metavar="NAME")
    ap.add_argument("--issue", type=int, metavar="N")
    ap.add_argument("--limit", type=int, default=150, help="lines to print, 0 for all")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args(argv)
    if a.self_test:
        unittest.main(module=__name__, argv=[sys.argv[0]], exit=True)
    more = "--limit 0 shows all"
    if a.find:
        defs, tests = find(a.find)
        out = defs or ["%s: no definition found" % a.find]
        if tests:
            out = out + ["tests naming it (%d):" % len(tests)] + capped(tests, 30 if a.limit == 150 else a.limit, more)
        lines = out
    elif a.issue is not None:
        lines = issue(a.issue)
    elif a.target:
        t = a.target
        if os.path.isfile(t):
            lines = map_file(t)
        elif os.path.isdir(t):
            lines = map_folder([t], a.items)
            if not a.items:
                more = more + "; --items lists items"
        else:
            dirs = crate_dirs(t)
            if not dirs:
                ap.error("%s: no such file, folder or crate" % t)
            lines = map_folder(dirs, a.items)
            if not a.items:
                more = more + "; --items lists items"
    else:
        ap.error("give a path or crate, --find, --issue or --self-test")
    print("\n".join(capped(lines, a.limit, more)))


# ---------------------------------------------------------------- self-test

def _items(text):
    return [(it.start, it.end, it.kind, it.name) for it in Source(text).walk()]


class SelfTest(unittest.TestCase):
    def test_nested_braces_and_doc_and_attrs(self):
        text = (
            "//! A module.\n"          # 1
            "use std::fmt;\n"          # 2
            "\n"                       # 3
            "/// Adds.\n"              # 4
            "#[inline]\n"              # 5
            "pub fn add(a: u8) -> u8 {\n"  # 6
            "    if a > 0 { { a } } else { 0 }\n"  # 7
            "}\n"                      # 8
            "// plain comment\n"       # 9
            "struct Unit;\n"           # 10
        )
        self.assertEqual(_items(text), [
            (2, 2, "use", ""), (4, 8, "fn", "add"), (10, 10, "struct", "Unit")])

    def test_braces_in_strings_chars_comments(self):
        text = (
            "fn a() {\n"
            "    let s = \"}{ \\\" }\";\n"
            "    let c = '}'; let d = '\\'';\n"
            "    let e = '{'; // }\n"
            "    /* } /* nested } */ { */\n"
            "}\n"
            "fn b() {}\n"
        )
        self.assertEqual(_items(text), [(1, 6, "fn", "a"), (7, 7, "fn", "b")])

    def test_raw_strings(self):
        text = 'fn a() {\n    let s = r#"}" "{"#;\n    let t = br"}";\n}\nfn b() {}\n'
        self.assertEqual(_items(text), [(1, 4, "fn", "a"), (5, 5, "fn", "b")])

    def test_lifetimes_are_not_chars(self):
        text = (
            "fn a<'a, 'b>(x: &'a str, y: &'b str) -> &'a str {\n"
            "    'outer: loop { break 'outer; }\n"
            "    let q = '\"';\n"
            "    x\n"
            "}\n"
            "fn b() { let c = 'x'; }\n"
        )
        self.assertEqual(_items(text), [(1, 5, "fn", "a"), (6, 6, "fn", "b")])

    def test_impl_with_generics_and_methods(self):
        text = (
            "impl<'a, T: Fn() -> u8> fmt::Display for Wrap<'a, T>\n"  # 1
            "where\n"                                                 # 2
            "    T: Clone,\n"                                         # 3
            "{\n"                                                     # 4
            "    /// Shows it.\n"                                     # 5
            "    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {\n"  # 6
            "        write!(f, \"{}\", 1)\n"                          # 7
            "    }\n"                                                 # 8
            "    const N: usize = 3;\n"                               # 9
            "}\n"                                                     # 10
            "unsafe impl Send for X {}\n"                             # 11
        )
        self.assertEqual(_items(text), [
            (1, 10, "impl", "fmt::Display for Wrap<'a, T>"),
            (5, 8, "fn", "fmt"), (9, 9, "const", "N"),
            (11, 11, "impl", "Send for X")])

    def test_cfg_test_mod_and_test_fns(self):
        text = (
            "fn f() {}\n"            # 1
            "#[cfg(test)]\n"         # 2
            "mod tests {\n"          # 3
            "    use super::*;\n"    # 4
            "    #[test]\n"          # 5
            "    fn f_works() { f(); }\n"  # 6
            "}\n"                    # 7
            "#[cfg(test)]\n"         # 8
            "mod more_tests;\n"      # 9
        )
        src = Source(text)
        mods = [it for it in src.items if it.kind == "mod"]
        self.assertEqual([(m.start, m.end, m.test) for m in mods], [(2, 7, True), (8, 9, True)])
        self.assertEqual(mods[0].children, [])  # not listed, only its range
        self.assertEqual(tests_of(src, "/nowhere/x.rs"), ["2-7 mod tests", "x/more_tests.rs"])

    def test_tables_consts_and_macros(self):
        text = (
            "#![allow(dead_code)]\n"        # 1
            "const SMALL: u8 = 1;\n"        # 2
            "static TABLE: &[S] = &[\n"     # 3
            "    S { a: 1 },\n"             # 4
            "    S { a: 2 },\n"             # 5
            "];\n"                          # 6
            "macro_rules! m {\n"            # 7
            "    () => { {} };\n"           # 8
            "}\n"                           # 9
            "const fn k() -> u8 { 1 }\n"    # 10
            "extern \"C\" fn cb() {}\n"     # 11
            "pub(crate) enum E { A { x: u8 }, B }\n"  # 12
        )
        self.assertEqual(_items(text), [
            (2, 2, "const", "SMALL"), (3, 6, "static", "TABLE"), (7, 9, "macro", "m"),
            (10, 10, "fn", "k"), (11, 11, "fn", "cb"), (12, 12, "enum", "E")])
        src = Source(text)
        self.assertEqual([label(it) for it in src.items if shown(it)],
                         ["static TABLE", "macro m", "fn k", "fn cb", "enum E"])

    def test_block_doc_comment_and_trait(self):
        text = (
            "/**\n"                   # 1
            " * Doc.\n"               # 2
            " */\n"                   # 3
            "pub trait T {\n"         # 4
            "    fn req(&self);\n"    # 5
            "    fn def(&self) {}\n"  # 6
            "}\n"                     # 7
        )
        self.assertEqual(_items(text), [(1, 7, "trait", "T"), (5, 5, "fn", "req"), (6, 6, "fn", "def")])

    def test_find(self):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            p = os.path.join(d, "a.rs")
            with open(p, "w") as fh:
                fh.write(
                    "struct W;\n"
                    "impl W {\n"
                    "    /// Doc.\n"
                    "    fn go(&self) {}\n"
                    "}\n"
                    "fn other() { fn go() {} }\n"
                    "#[test]\n"
                    "fn go_runs() { W.go(); }\n"
                    "#[test]\n"
                    "fn unrelated() { let s = \"go\"; }\n")
            defs, tests = find("go", [p])
            self.assertEqual([x.split(":", 1)[1] for x in defs],
                             ["3-4 fn  (in impl W)", "6 fn  (inside other)"])
            self.assertEqual([x.split(":", 1)[1] for x in tests], ["7 go_runs"])
            defs, _ = find("W::go", [p])
            self.assertEqual(len(defs), 1)


if __name__ == "__main__":
    main()
