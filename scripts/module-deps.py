#!/usr/bin/env python3
"""The module dependency graph inside the otw-vm crate (#399).

Reads src/ (no compiler) and finds, for every module, which other modules
it refers to:

* paths: `crate::a::b`, `$crate::` (macros), `super::` (any depth),
  `self::`, grouped imports (`use crate::{a::{b, c}, d}`);
* names a module brought in with `use` (`use super::gdi;` then `gdi::f`,
  `use crate::win32::gdi::DcState;` then `DcState`), counted where they are
  used;
* a child module's name (`gdi::f` in win32/mod.rs), and names a glob import
  (`use super::*`) brings in: the glob target's child modules and imports.

Trait impls, statics and re-exports are paths too, so they are counted the
same way. A reference inside `#[cfg(test)]` code (a `mod tests { }` or a
test-only file) is a *test* reference, kept apart: a dev-dependency can
point anywhere, a normal one can't.

Units: each top-level module of src/ (`platform`, `vm`, `shell`, ...),
and one level down for `kernel` and `win32` (`win32::gdi` includes
`win32/gdi.rs` and everything under `win32/gdi/`); `win32` alone is
win32/mod.rs itself (ApiContext, the dispatch). Integration tests
(tests/*.rs) are units `tests/NAME`, resolving `otw_vm::` paths.

usage:
  scripts/module-deps.py [--root DIR] [--json FILE] [--crates] [--tests]
  scripts/module-deps.py --check     # exit 1 on a wrong-way reference (tests/layering.rs)
  scripts/module-deps.py --self-test

Default output: one line per edge `FROM -> TO refs=N items=N files=N`
(normal references), then the strongly connected components of the win32
units, the leaves, and with --crates the edges between the proposed crates
(see CRATES below) that point the wrong way.
"""

import argparse
import json
import os
import bisect
import re
import sys
import unittest
from collections import defaultdict

# --------------------------------------------------------------------------
# Lexing: blank out comments and string/char literals (keeping newlines), so
# that a path in a doc comment or a string is not a reference.


CLEAN_START = re.compile(r"//|/\*|[\"']|(?<!\w)(?:br|r)#*\"|(?<!\w)b\"")
NOT_NEWLINE = re.compile(r"[^\n]")


def clean(text):
    out = []
    i, n = 0, len(text)

    def blank(s):
        return NOT_NEWLINE.sub(" ", s)

    while i < n:
        # Straight to the next character that can start a comment or a
        # literal: looking at every character was most of the script's
        # time (#937).
        m = CLEAN_START.search(text, i)
        j = m.start() if m else n
        if j > i:
            out.append(text[i:j])
            i = j
            if i >= n:
                break
        c = text[i]
        if text.startswith("//", i):
            j = text.find("\n", i)
            j = n if j < 0 else j
            out.append(blank(text[i:j]))
            i = j
        elif text.startswith("/*", i):
            depth, j = 1, i + 2
            while j < n and depth:
                if text.startswith("/*", j):
                    depth, j = depth + 1, j + 2
                elif text.startswith("*/", j):
                    depth, j = depth - 1, j + 2
                else:
                    j += 1
            out.append(blank(text[i:j]))
            i = j
        elif c in "rb" and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")) and re.match(r"(br|r)#*\"", text[i:i + 300]):
            m = re.match(r"(br|r)(#*)\"", text[i:])
            end = '"' + m.group(2)
            j = text.find(end, i + m.end())
            j = n if j < 0 else j + len(end)
            out.append('""' + blank(text[i + 2:j]))
            i = j
        elif c == '"' or (c == "b" and text.startswith('b"', i) and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_"))):
            j = i + (2 if c == "b" else 1)
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            j += 1
            out.append('""' + blank(text[i + 2:j]) if j - i >= 2 else text[i:j])
            i = j
        elif c == "'":
            # A char literal ('a', '\n', '\u{..}', b'x') or a lifetime ('a).
            if text.startswith("'\\", i):
                j = text.find("'", i + 2)
                if text[i + 2] == "'":  # '\''
                    j = i + 3
                j = n if j < 0 else j + 1
                out.append(blank(text[i:j]))
                i = j
            elif i + 2 < n and text[i + 2] == "'":
                out.append("   ")
                i += 3
            else:
                out.append(c)
                i += 1
        else:
            out.append(c)
            i += 1
    return "".join(out)


# --------------------------------------------------------------------------
# Paths


IDENT = r"[A-Za-z_][A-Za-z0-9_]*"
KEYWORDS = {
    "as", "break", "const", "continue", "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in",
    "let", "loop", "match", "move", "mut", "pub", "ref", "return", "static", "struct", "trait", "true", "type",
    "unsafe", "use", "where", "while", "dyn", "async", "await", "mod",
}


def parse_path(text, i):
    """Parse a path at text[i:] (`a::b::{c, d::e as f, *}`). Returns
    (list of (segments, alias), end). A segment `*` is a glob; `self`
    in a group means the group's prefix itself."""
    segs = []
    j = i
    n = len(text)
    while True:
        m = re.compile(r"\s*(\$crate|" + IDENT + r"|\*)").match(text, j)
        if not m:
            break
        segs.append(m.group(1))
        j = m.end()
        m2 = re.compile(r"\s*::\s*").match(text, j)
        if not m2:
            break
        k = m2.end()
        if k < n and text[k] == "{":
            items, j = parse_group(text, k + 1)
            out = []
            for sub, alias in items:
                if sub == ["self"]:
                    out.append((segs, alias))
                else:
                    out.append((segs + sub, alias))
            return out, j
        if k < n and text[k] == "<":  # turbofish
            break
        j = k
    alias = None
    m = re.compile(r"\s+as\s+(" + IDENT + r")").match(text, j)
    if m:
        alias = m.group(1)
        j = m.end()
    return [(segs, alias)], j


def parse_group(text, i):
    items = []
    n = len(text)
    j = i
    while j < n:
        m = re.compile(r"[\s,]*").match(text, j)
        j = m.end()
        if j < n and text[j] == "}":
            return items, j + 1
        if j < n and text[j] == "{":
            sub, j = parse_group(text, j + 1)
            items.extend(sub)
            continue
        sub, k = parse_path(text, j)
        if k == j:
            j += 1
            continue
        items.extend(sub)
        j = k
    return items, j


# --------------------------------------------------------------------------
# The module tree


# Workspace crates (directory under the root) and the module of otw-vm
# that re-exports each (as a path of src/).
MOUNTS = [
    ("crates/otw-platform/src", "platform"),
    ("crates/otw-kernel/src", "kernel"),
    ("crates/otw-fs/src/acpi", "acpi"),
    ("crates/otw-fs/src/archive", "archive"),
    ("crates/otw-fs/src/audio", "audio"),
    ("crates/otw-fs/src/fat32", "fat32"),
    ("crates/otw-fs/src/ntfs", "ntfs"),
    ("crates/otw-fs/src/update", "update"),
    ("crates/otw-fs/src/install", "install"),
    ("crates/otw-shader/src/dxbc", "win32/d3d11/dxbc"),
    ("crates/otw-shader/src/bc", "win32/d3d11/bc"),
    ("crates/otw-shader/src/tessellator", "win32/d3d11/tessellator"),
    ("crates/otw-shader/src/glsl", "win32/opengl/glsl"),
    ("crates/otw-shader/src/raster", "win32/raster"),
    # The DLL families that are crates of their own (#405): their modules
    # sit in `win32` (their `win32` is an inline module of lib.rs).
    ("crates/otw-win32-d3dcompiler/src/win32", "win32"),
    ("crates/otw-win32-dwrite/src/win32", "win32"),
    ("crates/otw-win32-gdiplus/src/win32", "win32"),
    ("crates/otw-win32-gfx3d/src/win32", "win32"),
    ("crates/otw-win32-audio/src/win32", "win32"),
    ("crates/otw-win32-net/src/win32", "win32"),
    ("crates/otw-win32-crypto/src/win32", "win32"),
    ("crates/otw-win32-msi/src/win32", "win32"),
    ("crates/otw-win32-comctl/src/win32", "win32"),
    ("crates/otw-win32-com/src/win32", "win32"),
    ("crates/otw-win32-console/src/win32", "win32"),
    ("crates/otw-win32-controls/src/win32", "win32"),
    ("crates/otw-win32-crt/src/win32", "win32"),
    ("crates/otw-win32-dialogs/src/win32", "win32"),
    ("crates/otw-win32-shell/src/win32", "win32"),
    # The Win32 core (#405), read last: its `win32/mod.rs` and
    # `win32/nt6/mod.rs` stand where otw-vm's re-export them (otw-vm's
    # own are a glob re-export and the leaves' `mod` lines). Its `crate::`
    # paths are otw-vm's (its root re-exports the same modules).
    ("crates/otw-win32-core/src/win32", "win32"),
]
# Crates whose root is a module of otw-vm (#404): their `crate::` paths
# are read as that module's (otw-kernel's `crate::pe` is `kernel::pe`).
# otw-fs's modules sit at the root of both, so its paths need nothing.
CRATE_ROOT_AT = {"crates/otw-kernel/src": "kernel"}
# Single files of the workspace crates, as above.
MOUNT_FILES = [
    ("crates/otw-fs/src/fat32.rs", "fat32.rs"),
    ("crates/otw-fs/src/ntfs.rs", "ntfs.rs"),
    ("crates/otw-fs/src/filesystem.rs", "filesystem.rs"),
    ("crates/otw-shader/src/bc.rs", "win32/d3d11/bc.rs"),
    ("crates/otw-shader/src/format.rs", "win32/d3d11/format.rs"),
    ("crates/otw-shader/src/tessellator.rs", "win32/d3d11/tessellator.rs"),
]


class Crate:
    def __init__(self, src, prefix="crate"):
        self.src = src
        self.files = {}  # rel path -> (modpath tuple, cleaned text, raw)
        self.modules = set()  # all module paths (tuples), file and inline
        self.children = defaultdict(set)
        self.test_files = set()
        self.spans = {}  # rel path -> [(start, end, modpath, is_test)]
        self.test_spans = {}  # rel path -> [(start, end)]: other #[cfg(test)] items and statements
        self.prefix = prefix
        self.root_items = set()
        self.file_modules = set()

    @staticmethod
    def modpath_of(rel):
        parts = rel[:-3].split("/")
        if parts[-1] in ("mod", "lib"):
            parts = parts[:-1]
        if parts == ["main"]:
            return None
        return tuple(parts)

    def add_file(self, rel, raw, text=None):
        mp = self.modpath_of(rel)
        if mp is None:
            return
        if text is None:
            text = clean(raw)
        self.files[rel] = (mp, text, raw)
        self.file_modules.add(mp)
        for k in range(len(mp) + 1):
            self.modules.add(mp[:k])
            if k:
                self.children[mp[:k - 1]].add(mp[k - 1])

    def load(self, skip=("bin",)):
        # Read every file first, then clean them on several processes
        # (#937), then add them in the order they were read.
        self.pending = []
        self.load_dir(self.src, "", skip)
        # The workspace's crates (#402), read where otw-vm re-exports them,
        # so the graph stays that of the whole system. Their few
        # `crate::` paths of their own (`crate::sized` in otw-platform,
        # `crate::dxbc` in otw-shader) are not resolved.
        root = os.path.dirname(os.path.abspath(self.src))
        for src, at in MOUNTS:
            if os.path.isdir(os.path.join(root, src)):
                self.load_dir(os.path.join(root, src), at, (), CRATE_ROOT_AT.get(src))
        for src, at in MOUNT_FILES:
            if os.path.isfile(os.path.join(root, src)):
                with open(os.path.join(root, src), encoding="utf-8", errors="replace") as fh:
                    self.pending.append((at, fh.read()))
        pending, self.pending = self.pending, None
        cleaned = _on_processes(clean, [raw for _, raw in pending])
        for (rel, raw), text in zip(pending, cleaned):
            self.add_file(rel, raw, text)
        self.analyse_structure()

    def load_dir(self, top, at, skip, root_at=None):
        for dirpath, dirnames, filenames in os.walk(top):
            dirnames[:] = sorted(d for d in dirnames if not (dirpath == top and d in skip) and d != "testdata")
            for f in sorted(filenames):
                if f.endswith(".rs"):
                    full = os.path.join(dirpath, f)
                    rel = os.path.relpath(full, top).replace(os.sep, "/")
                    if rel == "main.rs" and not at:
                        continue
                    if at:
                        rel = at + "/" + ("mod.rs" if rel == "lib.rs" else rel)
                    with open(full, encoding="utf-8", errors="replace") as fh:
                        raw = fh.read()
                    if root_at:
                        raw = re.sub(r"\bcrate::(?!platform\b)", "crate::" + root_at + "::", raw)
                    if getattr(self, "pending", None) is not None:
                        self.pending.append((rel, raw))
                    else:
                        self.add_file(rel, raw)

    def analyse_structure(self):
        # Inline modules and test-only file modules.
        test_mods = set()
        for rel, (mp, text, raw) in self.files.items():
            spans = []
            braces = match_braces(text)
            for m in re.finditer(r"\bmod\s+(" + IDENT + r")\s*([;{])", text):
                name = m.group(1)
                is_test = cfg_test_before(text, m.start())
                if m.group(2) == ";":
                    if is_test:
                        test_mods.add(mp + (name,))
                    continue
                open_at = m.end() - 1
                close = braces.get(open_at, len(text))
                spans.append([open_at, close, name, is_test])
            # Nest the spans into module paths.
            spans.sort()
            resolved = []
            for s in spans:
                parents = [r for r in resolved if r[0] < s[0] and s[1] <= r[1]]
                parent = max(parents, key=lambda r: r[0]) if parents else None
                base = parent[2] if parent else mp
                is_test = s[3] or (parent[3] if parent else False)
                path = base + (s[2],)
                resolved.append((s[0], s[1], path, is_test))
                self.modules.add(path)
                self.children[base].add(s[2])
            self.spans[rel] = resolved
            self.test_spans[rel] = cfg_test_spans(text)
        for rel, (mp, _, _) in self.files.items():
            if any(mp[:k] in test_mods for k in range(1, len(mp) + 1)):
                self.test_files.add(rel)

    def scope_at(self, rel, pos):
        mp = self.files[rel][0]
        is_test = rel in self.test_files or any(s <= pos < e for s, e in self.test_spans.get(rel, []))
        best = None
        for s in self.spans.get(rel, []):
            if s[0] < pos < s[1] and (best is None or s[0] > best[0]):
                best = s
        if best:
            return best[2], is_test or best[3]
        return mp, is_test


BRACE = re.compile(r"[{}]")


def match_braces(text):
    stack, pairs = [], {}
    for m in BRACE.finditer(text):
        if m.group() == "{":
            stack.append(m.start())
        elif stack:
            pairs[stack.pop()] = m.start()
    return pairs


def is_cfg_test(attr):
    """Whether an attribute's text (inside `#[...]`) is a cfg that holds
    only in tests (not `not(test)`)."""
    return bool(re.match(r"\s*cfg\s*\(", attr) and re.search(r"\btest\b", attr) and not re.search(r"not\s*\(\s*test\s*\)", attr))


def cfg_test_spans(text):
    """The items and statements other than modules that a #[cfg(test)]
    attribute keeps out of the normal build (`#[cfg(test)] fn helper()
    {..}`, `#[cfg(test)] crate::leaves::register();`, a field): from the
    attribute to the `;` or `,` that ends them, or the block that does."""
    spans = []
    for m in re.finditer(r"#\s*\[", text):
        close = text.find("]", m.end())
        if close < 0 or not is_cfg_test(text[m.end():close]):
            continue
        i = close + 1
        # Further attributes.
        while True:
            a = re.match(r"\s*#\s*\[[^\]]*\]", text[i:])
            if not a:
                break
            i += a.end()
        if re.match(r"\s*(pub(\s*\([^)]*\))?\s*)?mod\b", text[i:]):
            continue  # a module: its span says so
        stack, j = [], i
        while j < len(text):
            c = text[j]
            if c in "([{":
                stack.append(c)
            elif c in ")]}":
                if not stack:
                    break  # the end of the block around it
                stack.pop()
                if c == "}" and not stack:
                    j += 1
                    break
            elif c in ";," and not stack:
                j += 1
                break
            j += 1
        spans.append((m.start(), j))
    return spans


def cfg_test_before(text, at):
    """Whether the item starting at `at` has a #[cfg(...test...)]
    attribute (not `not(test)`)."""
    j = at
    # Skip a visibility.
    head = text[max(0, j - 40):j]
    m = re.search(r"pub(\s*\([^)]*\))?\s*$", head)
    if m:
        j -= len(m.group(0))
    while True:
        k = j
        while k > 0 and text[k - 1].isspace():
            k -= 1
        if k == 0 or text[k - 1] != "]":
            return False
        # Find the attribute's start.
        depth, s = 0, k - 1
        while s >= 0:
            if text[s] == "]":
                depth += 1
            elif text[s] == "[":
                depth -= 1
                if depth == 0:
                    break
            s -= 1
        if s <= 0 or text[s - 1] != "#":
            return False
        if is_cfg_test(text[s + 1:k - 1]):
            return True
        j = s - 1


# --------------------------------------------------------------------------
# Units


SPLIT = ("kernel", "win32")
# win32 modules looked at one level further down: grab-bags whose files
# belong to different DLL families (nt6: WinHTTP, WinTrust, display...),
# and the shader/texture code d3d11, opengl and d3dcompiler share.
DEEPER = ("nt6", "d3d11", "opengl")


def unit_of(crate, path):
    """The unit a module path (or an item path) belongs to, or None when
    it is outside the crate."""
    if not path:
        return "crate"
    if path[0] not in crate.children[()]:
        return "crate" if (path[0],) in crate.modules or path[0] in crate.root_items else None
    if path[0] in SPLIT and len(path) >= 2 and path[1] in crate.children[(path[0],)]:
        if path[0] == "win32" and path[1] in DEEPER and len(path) >= 3 and path[2] in crate.children[path[:2]] \
                and path[:3] in crate.file_modules:
            return "::".join(path[:3])
        return path[0] + "::" + path[1]
    return path[0]


def longest_module(crate, path):
    """The module part of a path: its longest prefix that is a module."""
    for k in range(len(path), -1, -1):
        if path[:k] in crate.modules:
            return k
    return 0


class Ref:
    __slots__ = ("src_unit", "dst_unit", "item", "rel", "line", "test", "kind")

    def __init__(self, src_unit, dst_unit, item, rel, line, test, kind):
        self.src_unit, self.dst_unit, self.item = src_unit, dst_unit, item
        self.rel, self.line, self.test, self.kind = rel, line, test, kind


def resolve_head(crate, scope, segs, aliases, globs, depth=0):
    """Resolve path segments written in module `scope` to an absolute path
    (tuple) inside the crate, or None."""
    if not segs:
        return None
    head = segs[0]
    if head in ("crate", "$crate", crate.prefix):
        return tuple(segs[1:])
    if head == "super" or head == "self":
        base = list(scope)
        k = 0
        while k < len(segs) and segs[k] in ("super", "self"):
            if segs[k] == "super":
                if not base:
                    return None
                base.pop()
            k += 1
        return tuple(base) + tuple(segs[k:])
    if head in crate.children[scope]:
        return tuple(scope) + tuple(segs)
    if head in aliases.get(scope, {}):
        target = aliases[scope][head]
        return target + tuple(segs[1:])
    if depth < 3:
        for g in globs.get(scope, []):
            if head in crate.children[g]:
                return tuple(g) + tuple(segs)
            if head in aliases.get(g, {}):
                return aliases[g][head] + tuple(segs[1:])
            if g == () and head in crate.root_items:
                return tuple(segs)
            for gg in globs.get(g, []):
                if gg != g and head in crate.children[gg]:
                    return tuple(gg) + tuple(segs)
    if scope == () and head in crate.root_items:
        return tuple(segs)
    return None


def scan(crate, normal_only=False):
    """All references, as Ref objects; with normal_only, only those of
    normal code (what --check looks at): test code is not resolved."""
    crate.root_items = set()
    lib = crate.files.get("lib.rs")
    if lib:
        for m in re.finditer(r"(?m)^\s*(?:pub(?:\([^)]*\))?\s+)?(?:fn|struct|static|const|enum|trait|type)\s+(" + IDENT + ")", lib[1]):
            crate.root_items.add(m.group(1))
    # Pass 1: use declarations -> aliases and globs per scope.
    aliases = defaultdict(dict)  # scope -> name -> absolute path
    globs = defaultdict(list)
    uses = []  # (rel, start, end)
    use_re = re.compile(r"\buse\s+")
    files = {rel: f for rel, f in crate.files.items() if not (normal_only and rel in crate.test_files)}
    for _ in range(2):  # twice: a use can name an alias of another
        for rel, (mp, text, _) in files.items():
            for m in use_re.finditer(text):
                scope, _t = crate.scope_at(rel, m.start())
                items, end = parse_path(text, m.end())
                if _ == 0:
                    uses.append((rel, m.start(), end))
                for segs, alias in items:
                    if not segs:
                        continue
                    if segs[-1] == "*":
                        target = resolve_head(crate, scope, segs[:-1], aliases, globs) if segs[:-1] else None
                        if target is not None and target in crate.modules and target not in globs[scope]:
                            globs[scope].append(target)
                        continue
                    target = resolve_head(crate, scope, segs, aliases, globs)
                    if target is None or unit_of(crate, target) is None:
                        continue
                    name = alias or segs[-1]
                    if name == "self":
                        continue
                    aliases[scope][name] = target
    use_spans = defaultdict(list)
    for rel, s, e in uses:
        use_spans[rel].append((s, e))

    # The names an import can have brought in anywhere: every other bare
    # name is nothing, whatever its scope (most are; asking each one's
    # scope was a third of the script's time, #937).
    imported = set(crate.root_items)
    for names in aliases.values():
        imported.update(names)
    # Pass 2, a file at a time: on several processes when there are many
    # (#937: one process took 4-5 s for the whole tree).
    global _SCAN
    _SCAN = (crate, aliases, globs, use_spans, imported, normal_only)
    try:
        chunks = _on_processes(_refs_of_file, list(files))
    finally:
        _SCAN = None
    return [r for chunk in chunks for r in chunk]


_SCAN = None
NEWLINE_RE = re.compile(r"\n")
PATH_START = re.compile(r"(?<![A-Za-z0-9_$.:])(\$crate|" + IDENT + r")\s*::")
IDENT_RE = re.compile(r"(?<![A-Za-z0-9_$.:])(" + IDENT + r")\b(?!\s*::)(?!\s*!)")


def _on_processes(function, items):
    """[function(item) for item in items], on forked processes when there
    are enough items to be worth it (the results in the same order)."""
    if len(items) >= 64 and (os.cpu_count() or 1) > 1:
        try:
            import multiprocessing
            context = multiprocessing.get_context("fork")
        except (ImportError, ValueError):
            context = None
        # (The processes are given the function by its module's name: a
        # module loaded from its path and not registered has none, and
        # it scans here.)
        if context is not None and sys.modules.get(function.__module__) is not None:
            with context.Pool(min(8, os.cpu_count())) as pool:
                return pool.map(function, items, chunksize=4)
    return [function(item) for item in items]


def _refs_of_file(rel):
    """The references of one file of the crate scan() is scanning."""
    crate, aliases, globs, use_spans, imported, normal_only = _SCAN
    refs = []
    mp, text, _ = crate.files[rel]

    def add(pos, scope, is_test, target, kind):
        if normal_only and is_test:
            return
        src = unit_of(crate, scope)
        dst = unit_of(crate, target)
        if dst is None or src is None or dst == src:
            return
        k = longest_module(crate, target)
        item = target[k] if k < len(target) else "::".join(target[:k]) or "crate"
        # The unit's own module path when the target is a module.
        refs.append(Ref(src, dst, item, rel, bisect.bisect_right(lines, pos), is_test, kind))

    spans = use_spans[rel]
    # Where each line starts, for a reference's line number.
    lines = [0] + [m.end() for m in NEWLINE_RE.finditer(text)]
    # Paths (use declarations included: each imported item counts once there).
    pos = 0
    while True:
        m = PATH_START.search(text, pos)
        if not m:
            break
        if m.group(1) in KEYWORDS:
            pos = m.end()
            continue
        scope, is_test = crate.scope_at(rel, m.start())
        if normal_only and is_test:
            pos = m.end()
            continue
        in_use = any(s <= m.start() < e for s, e in spans)
        items, end = parse_path(text, m.start())
        for segs, _alias in items:
            if not segs or segs[-1] == "*" and len(segs) == 1:
                continue
            segs = [s for s in segs if s != "*"]
            target = resolve_head(crate, scope, segs, aliases if not in_use else {}, globs if not in_use else {})
            if target is None and in_use:
                target = resolve_head(crate, scope, segs, aliases, globs)
            if target is not None:
                add(m.start(), scope, is_test, target, "use" if in_use else "path")
        pos = max(end, m.end())
    # Bare names an import or a glob brought in (`DcState`, `foo(..)`).
    for m in IDENT_RE.finditer(text):
        name = m.group(1)
        if name not in imported or name in KEYWORDS:
            continue
        scope, is_test = crate.scope_at(rel, m.start())
        if normal_only and is_test:
            continue
        target = aliases.get(scope, {}).get(name)
        if target is None:
            for g in globs.get(scope, []):
                target = aliases.get(g, {}).get(name)
                if target is not None:
                    break
                if g == () and name in crate.root_items:
                    target = (name,)
                    break
        if target is None or target in crate.modules:
            continue
        if any(s <= m.start() < e for s, e in spans):
            continue
        add(m.start(), scope, is_test, target, "name")
    return refs


# --------------------------------------------------------------------------
# Graphs


# What a registry replaces: the dispatch vocabulary (a DLL's functions,
# argument counts, ordinals, COM methods and classes, window procedures)
# and the per-process state the core keeps for a module (`SharedState`,
# `GuiState` fields: a CamelCase type named in win32/mod.rs).
DISPATCH_ITEM = re.compile(
    r"^(arg_count\w*|dispatch\w*|call\w*|handles|ordinal_name|\w*_ordinal|entry_names|methods|\w*METHODS|serves|"
    r"create|is_class|is_\w+_class|is_web_browser|is_gdiplus|class_of_progid|CLSID_\w+|\w+_proc|intercept|x64_only)$")


def is_registry_ref(r):
    if DISPATCH_ITEM.match(r.item):
        return True
    return r.src_unit == "win32" and r.item[:1].isupper() and not r.item.isupper()


def edges_of(refs, test=False, residual=False):
    """Edges between units. residual: only the references a registry
    would not replace."""
    e = defaultdict(lambda: {"refs": 0, "items": set(), "files": set(), "sites": []})
    for r in refs:
        if r.test != test:
            continue
        if residual and is_registry_ref(r):
            continue
        d = e[(r.src_unit, r.dst_unit)]
        d["refs"] += 1
        d["items"].add(r.item)
        d["files"].add(r.rel)
        d["sites"].append("%s:%d %s" % (r.rel, r.line, r.item))
    return e


def sccs(nodes, edges):
    """Tarjan's strongly connected components (iterative)."""
    adj = defaultdict(list)
    for (a, b) in edges:
        adj[a].append(b)
    index, low, on, stack, out = {}, {}, set(), [], []
    counter = [0]
    for root in sorted(nodes):
        if root in index:
            continue
        work = [(root, iter(sorted(adj[root])))]
        index[root] = low[root] = counter[0]
        counter[0] += 1
        stack.append(root)
        on.add(root)
        while work:
            v, it = work[-1]
            pushed = False
            for w in it:
                if w not in index:
                    index[w] = low[w] = counter[0]
                    counter[0] += 1
                    stack.append(w)
                    on.add(w)
                    work.append((w, iter(sorted(adj[w]))))
                    pushed = True
                    break
                elif w in on:
                    low[v] = min(low[v], index[w])
            if pushed:
                continue
            work.pop()
            if work:
                low[work[-1][0]] = min(low[work[-1][0]], low[v])
            if low[v] == index[v]:
                comp = []
                while True:
                    w = stack.pop()
                    on.discard(w)
                    comp.append(w)
                    if w == v:
                        break
                out.append(sorted(comp))
    return out


def feedback_arcs(comp, edges, weight="items"):
    """A small set of edges whose removal leaves `comp` acyclic (greedy:
    Eades-Lin-Smyth ordering, weighted by items), with their weights."""
    nodes = set(comp)
    w = {k: (len(v["items"]) if weight == "items" else v["refs"]) for k, v in edges.items() if k[0] in nodes and k[1] in nodes}
    remaining = set(nodes)
    left, right = [], []

    def ins(v):
        return sum(c for (a, b), c in w.items() if b == v and a in remaining and a != v)

    def outs(v):
        return sum(c for (a, b), c in w.items() if a == v and b in remaining and b != v)

    while remaining:
        changed = True
        while changed:
            changed = False
            for v in sorted(remaining):
                if outs(v) == 0:
                    right.insert(0, v)
                    remaining.discard(v)
                    changed = True
                elif ins(v) == 0:
                    left.append(v)
                    remaining.discard(v)
                    changed = True
        if remaining:
            v = max(sorted(remaining), key=lambda x: outs(x) - ins(x))
            left.append(v)
            remaining.discard(v)
    order = {v: i for i, v in enumerate(left + right)}
    # Sources come first: the edges that point back to an earlier node
    # are the ones to cut.
    return sorted(((a, b, c) for (a, b), c in w.items() if order[a] > order[b]), key=lambda x: -x[2]), left + right


# --------------------------------------------------------------------------
# The proposed crates (docs/crate-split.md). A unit not listed goes to
# `otw-win32-core` (win32::*) or stays in `otw` (the rest).

CRATES = [
    ("otw-platform", ["platform", "crate"]),
    ("otw-kernel", ["kernel", "kernel::*"]),
    ("otw-fs", ["fat32", "ntfs", "filesystem", "archive", "acpi", "audio", "update"]),
    # Pure libraries (platform only): shader bytecode and its interpreter,
    # texture formats, the GLSL front end, the rasterizer.
    ("otw-shader", ["win32::d3d11::dxbc", "win32::d3d11::bc", "win32::d3d11::format", "win32::d3d11::tessellator",
                    "win32::opengl::glsl", "win32::raster"]),
    ("otw-win32-d3dcompiler", ["win32::d3dcompiler"]),
    ("otw-win32-gfx3d", ["win32::d3d11", "win32::d3d11::*", "win32::opengl", "win32::opengl::*"]),
    ("otw-win32-dwrite", ["win32::dwrite", "win32::colr", "win32::usp10", "win32::icu"]),
    ("otw-win32-gdiplus", ["win32::gdiplus", "win32::wic", "win32::nt6::gdiplus"]),
    ("otw-win32-audio", ["win32::audio"]),
    ("otw-win32-msi", ["win32::msi", "win32::cab", "win32::quantum", "win32::fdi", "win32::advpack", "win32::inf",
                       "win32::compression", "win32::compression_tests", "win32::msdelta", "win32::msdelta_tests"]),
    ("otw-win32-net", ["win32::inet", "win32::pac", "win32::smb", "win32::winsock", "win32::ws2", "win32::firewall", "win32::nt6::winhttp", "win32::nt6::winhttp_requests",
                       "win32::nt6::inet", "win32::nt6::iphlp", "win32::nt6::ipif", "win32::nt6::dhcpcsvc", "win32::nt6::net", "win32::nt6::urlmon",
                       "win32::nt6::route", "win32::nt6::ipaddr", "win32::nt6::ipstats"]),
    ("otw-win32-crypto", ["win32::cryptapi", "win32::cng_agree", "win32::cng_agree_tests", "win32::cng_context", "win32::cng_context_tests", "win32::cng_curve", "win32::cng_dsa", "win32::cng_cipher", "win32::cng_crypt", "win32::cng_hmac", "win32::cng_kdf", "win32::cng_keys", "win32::cng_cipher_tests", "win32::cng_crypt_tests", "win32::cng_hmac_tests", "win32::cng_kdf_tests", "win32::cng_keys_tests", "win32::crypt32_oid", "win32::crypt32_oidfunc", "win32::crypt32_private", "win32::cryptkey", "win32::trust", "win32::nt6::wintrust", "win32::nt6::crypt",
                          "win32::nt6::dpapi", "win32::nt6::credman", "win32::nt6::certstore", "win32::nt6::chain", "win32::nt6::chain_tests",
                          "win32::nt6::catadmin", "win32::nt6::schannel", "win32::nt6::schannel_tests", "win32::nt6::certprops", "win32::nt6::certprops_tests",
                          "win32::nt6::certusage", "win32::nt6::certusage_tests", "win32::nt6::certreg", "win32::nt6::certreg_tests",
                          "win32::nt6::certfind", "win32::nt6::certfind_tests", "win32::nt6::certkeys", "win32::nt6::certkeys_tests",
                          "win32::nt6::cryptmsg", "win32::nt6::cryptmsg_tests", "win32::nt6::chain_policy_tests",
                          "win32::nt6::schannel_r1654_tests", "win32::nt6::schannel_unique", "win32::nt6::schannel_unique_tests",
                          "win32::nt6::certctl", "win32::nt6::certctl_tests", "win32::nt6::certctl_2220_tests", "win32::nt6::certprov",
                          # The high tests of #2157.
                          "win32::cng_context_high_tests", "win32::crypt32_oid_high_tests", "win32::crypt32_string_high_tests",
                          "win32::register_high_tests", "win32::nt6::certstore_high_tests", "win32::nt6::certprops_high_tests",
                          "win32::nt6::chain_high_tests", "win32::nt6::wintrust_high_tests", "win32::nt6::dpapi_high_tests",
                          "win32::nt6::schannel_high_tests",
                          # VS Code's certificate calls (#2197).
                          "win32::nt6::certverify", "win32::nt6::certverify_tests",
                          "win32::nt6::pfx", "win32::nt6::pfx_tests",
                          # WinSCard with no reader (#2954).
                          "win32::nt6::scard", "win32::nt6::scard_tests"]),
    ("otw-win32-console", ["win32::console", "win32::cmd", "win32::spawn_std_tests", "win32::std_close_tests", "win32::no_handle_tests"]),
    ("otw-win32-controls", ["win32::controls", "win32::menu", "win32::uxtheme"]),
    ("otw-win32-crt", ["win32::ucrt", "win32::msvcrt", "win32::msvcrt_iob_tests", "win32::msvcrt64", "win32::msvcrt20",
                       "win32::ntdll_crt", "win32::ntdll_crt_tests", "win32::cxx",
                       "win32::crt_getc", "win32::crt_getc_tests",
                       "win32::crt_heap64", "win32::crt_heap64_tests",
                       "win32::crt_math64", "win32::crt_math64_tests",
                       "win32::crt_pool_tests"]),
    ("otw-win32-comctl", ["win32::browsefolder", "win32::browsefolder_tests", "win32::comctl32", "win32::listsort", "win32::listselect", "win32::commctrl", "win32::flatsb", "win32::flatsb_tests", "win32::treeview", "win32::rebar", "win32::tabs", "win32::imagelist_stream", "win32::header", "win32::datetime", "win32::monthcal", "win32::updown", "win32::trackbar", "win32::tooltips", "win32::taskdialog", "win32::syslink", "win32::pager", "win32::forward_notify", "win32::helpers"]),
    ("otw-win32-dialogs", ["win32::apps", "win32::comdlg32", "win32::comdlg32_high_tests",
                           "win32::filedlg", "win32::filedlg_bars", "win32::filedlg_bars_tests", "win32::filedlg_combo_tests",
                           "win32::filedlg_ext", "win32::filedlg_ext_tests", "win32::filedlg_first_tests", "win32::filedlg_folder_tests",
                           "win32::filedlg_high_tests", "win32::filedlg_item_tests", "win32::filedlg_kept", "win32::filedlg_kept_tests",
                           "win32::filedlg_layout_tests", "win32::filedlg_listview_tests", "win32::filedlg_look", "win32::filedlg_look_in_tests",
                           "win32::filedlg_look_tests", "win32::filedlg_owner_tests", "win32::filedlg_place", "win32::filedlg_place_tests",
                           "win32::filedlg_placed_tests", "win32::filedlg_rename", "win32::filedlg_rename_tests", "win32::filedlg_seen",
                           "win32::filedlg_shell", "win32::filedlg_shell_tests", "win32::filedlg_sized", "win32::filedlg_sized_tests",
                           "win32::filedlg_small", "win32::filedlg_small_tests", "win32::filedlg_tests", "win32::filedlg_toolbar_tests",
                           "win32::filedlg_view", "win32::filedlg_view_tests",
                           "win32::fontdlg", "win32::fontdlg_build", "win32::fontdlg_high_tests", "win32::fontdlg_layout_tests",
                           "win32::fontdlg_lists", "win32::fontdlg_lists_tests", "win32::fontdlg_tests",
                           "win32::finddlg", "win32::finddlg_tests", "win32::pagesetup", "win32::pagesetup_tests",
                           "win32::printdlg", "win32::printdlg_testing", "win32::printdlg_tests", "win32::printdlg_ui"]),
    ("otw-win32-shell", ["win32::shelllink", "win32::filedialog", "win32::commdlg", "win32::webbrowser",
                         "win32::appassoc", "win32::itemlist", "win32::itemlist_tests",
                         "win32::itemarray", "win32::itemarray_tests",
                         "win32::progressdlg", "win32::progressdlg_tests"]),
    ("otw-win32-com", ["win32::msxml", "win32::xml", "win32::taskschd", "win32::winrt", "win32::devenum", "win32::dinput8", "win32::toast", "win32::catmgr", "win32::netlistmgr", "win32::bindctx",
                       "win32::picture", "win32::storage", "win32::quartz", "win32::propsys", "win32::streams", "win32::xmllite"]),
    ("otw-win32-core", ["win32", "win32::*"]),
    ("otw", ["vm", "session", "machine", "shell"]),
]


def crate_of(unit):
    for name, units in CRATES:
        for u in units:
            if u == unit or (u.endswith("::*") and unit.startswith(u[:-1])):
                return name
    return "otw"


def crate_order():
    """Lower crates first: a crate may use only crates before it, except
    leaves, which all sit on otw-win32-core."""
    return [name for name, _ in CRATES]


LEAF_CRATES = [n for n, _ in CRATES if n.startswith("otw-win32-") and n != "otw-win32-core"]


def allowed(a, b):
    """Whether crate a may depend on crate b in the proposed layout."""
    order = ["otw-platform", "otw-kernel", "otw-fs", "otw-shader", "otw-win32-core"]
    if a == b:
        return True
    if a == "otw":
        return True
    if a in LEAF_CRATES:
        # A leaf may use the core and below, and the leaves listed here.
        below = {"otw-win32-gfx3d": ["otw-win32-d3dcompiler", "otw-win32-dwrite"],
                 "otw-win32-gdiplus": ["otw-win32-dwrite"],
                 "otw-win32-comctl": ["otw-win32-controls"],
                 "otw-win32-dialogs": ["otw-win32-controls"],
                 "otw-win32-shell": ["otw-win32-comctl", "otw-win32-com", "otw-win32-controls", "otw-win32-dialogs"],
                 "otw-win32-net": ["otw-win32-controls"],
                 "otw-win32-crypto": ["otw-win32-net"],
                 "otw-win32-msi": ["otw-win32-controls", "otw-win32-crypto"]}
        return b in order or b in below.get(a, [])
    if a in order and b in order:
        return order.index(b) < order.index(a)
    if a == "otw-shader":
        return b == "otw-platform"
    return False


def layout_violations(refs):
    """What keeps the proposed layout from building, in normal code:
    references between crates that point the wrong way (the registry's
    dispatch and state aside), by (from, to) crate: [refs, items, why];
    and every reference from the core up to a leaf, by leaf: [refs,
    registry refs, items]."""
    residual = edges_of(refs, residual=True)
    bad = defaultdict(lambda: [0, set(), []])
    for (a, b), d in residual.items():
        ca, cb = crate_of(a), crate_of(b)
        if not allowed(ca, cb):
            k = (ca, cb)
            bad[k][0] += d["refs"]
            bad[k][1] |= {b + "::" + i for i in d["items"]}
            bad[k][2].append("%s -> %s (%d refs, %d items)" % (a, b, d["refs"], len(d["items"])))
    up = defaultdict(lambda: [0, 0, set()])
    for r in refs:
        if r.test or crate_of(r.src_unit) != "otw-win32-core":
            continue
        cb = crate_of(r.dst_unit)
        if cb in LEAF_CRATES:
            up[cb][0] += 1
            up[cb][1] += is_registry_ref(r)
            up[cb][2].add(r.dst_unit + "::" + r.item)
    return bad, up


def check_layout(refs, out=sys.stdout):
    """--check: whether nothing points the wrong way (no WRONG edge, and
    CORE-LEAF is 0); what does, on `out`. tests/layering.rs runs it."""
    bad, up = layout_violations(refs)
    for (ca, cb), (n, items, why) in sorted(bad.items()):
        print("WRONG %s -> %s refs=%d: %s" % (ca, cb, n, "; ".join(sorted(why))), file=out)
    for cb, (n, _reg, items) in sorted(up.items()):
        print("CORE-LEAF %s refs=%d: %s" % (cb, n, ", ".join(sorted(items))), file=out)
    return not bad and not up


# --------------------------------------------------------------------------
# Real-program tests -> crates (scripts/test-dlls.sh's output)

# DLLs that are a leaf crate's as a whole; any other DLL's functions go by
# where the function's name is (below), else to the core.
DLL_CRATES = {
    "d3d11.dll": "otw-win32-gfx3d", "dxgi.dll": "otw-win32-gfx3d", "dcomp.dll": "otw-win32-gfx3d",
    "opengl32.dll": "otw-win32-gfx3d", "glu32.dll": "otw-win32-gfx3d",
    "d3dcompiler_47.dll": "otw-win32-d3dcompiler", "d3dcompiler_43.dll": "otw-win32-d3dcompiler",
    "dwrite.dll": "otw-win32-dwrite", "usp10.dll": "otw-win32-dwrite", "gdiplus.dll": "otw-win32-gdiplus",
    "icuuc.dll": "otw-win32-dwrite", "icuin.dll": "otw-win32-dwrite", "icu.dll": "otw-win32-dwrite",
    "windowscodecs.dll": "otw-win32-gdiplus",
    "dsound.dll": "otw-win32-audio", "msi.dll": "otw-win32-msi", "cabinet.dll": "otw-win32-msi",
    "msdelta.dll": "otw-win32-msi",
    "advpack.dll": "otw-win32-msi", "wininet.dll": "otw-win32-net", "winhttp.dll": "otw-win32-net",
    "ws2_32.dll": "otw-win32-net", "wsock32.dll": "otw-win32-net", "winsock.dll": "otw-win32-net",
    "crypt32.dll": "otw-win32-crypto", "wintrust.dll": "otw-win32-crypto", "winscard.dll": "otw-win32-crypto",
    "taskschd.dll": "otw-win32-com",
    "msxml3.dll": "otw-win32-com", "msxml6.dll": "otw-win32-com",
    "ucrtbase.dll": "otw-win32-crt", "msvcrt.dll": "otw-win32-crt",
    "msvcrt20.dll": "otw-win32-crt", "msvcrt40.dll": "otw-win32-crt", "crtdll.dll": "otw-win32-crt",
}


def name_index(crate):
    """Function and COM method name -> the crates whose dispatch matches
    it: a string literal in a match arm (`"Name" =>`, `"Name" |`), or, for
    a COM method (`Interface_Method`), in a method table."""
    arms, tables = defaultdict(set), defaultdict(set)
    arm = re.compile(r'"([A-Za-z_][A-Za-z0-9_]{2,})"\s*(?:=>|\|)')
    lit = re.compile(r'"([A-Za-z][A-Za-z0-9]*_[A-Za-z0-9_]+)"')
    for rel, (mp, text, raw) in crate.files.items():
        if rel in crate.test_files:
            continue
        unit = unit_of(crate, mp)
        if unit in ("win32", "win32::x64", "win32::x86"):  # the dispatch names everything
            continue
        for m in arm.finditer(raw):
            arms[m.group(1)].add(crate_of(unit))
        for m in lit.finditer(raw):
            tables[m.group(1)].add(crate_of(unit))
    return {"arms": arms, "tables": tables}


def crate_of_call(index, dll, name):
    """The crate that serves DLL!name: the DLL's crate when the DLL is a
    leaf's as a whole, else the one crate whose dispatch names the
    function (the core when the core does too, or nobody does)."""
    if dll.lower() in DLL_CRATES:
        return DLL_CRATES[dll.lower()]
    named = index["arms"].get(name) or index["tables"].get(name) or set()
    named = {c for c in named if c.startswith("otw-win32-")}
    if len(named) == 1:
        return next(iter(named))
    return "otw-win32-core"


def test_dlls(crate, directory):
    index = name_index(crate)
    rows = []
    for f in sorted(os.listdir(directory)):
        if not f.endswith(".calls"):
            continue
        key = f[:-6]
        status = ""
        sp = os.path.join(directory, key + ".status")
        if os.path.exists(sp):
            status = open(sp).read().strip()
        dlls, crates = defaultdict(int), defaultdict(lambda: [0, set()])
        for line in open(os.path.join(directory, f)):
            parts = line.split()
            if len(parts) != 2 or "!" not in parts[1]:
                continue
            count, call = int(parts[0]), parts[1]
            dll, name = call.split("!", 1)
            dlls[dll.lower()] += count
            c = crate_of_call(index, dll, name)
            crates[c][0] += count
            crates[c][1].add(call)
        rows.append((key, status, dict(dlls), {c: (n, len(fs)) for c, (n, fs) in crates.items()}))
    return rows


# --------------------------------------------------------------------------
# Report


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--root", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
    ap.add_argument("--json", help="write the edges (with sites) as JSON")
    ap.add_argument("--crates", action="store_true", help="the proposed crates' wrong-way references")
    ap.add_argument("--tests", action="store_true", help="the units each tests/*.rs and the lib's unit tests use")
    ap.add_argument("--sites", type=int, default=0, help="list up to N reference sites per edge")
    ap.add_argument("--test-dlls", metavar="DIR", help="scripts/test-dlls.sh's output: each test's DLLs and crates")
    ap.add_argument("--check", action="store_true",
                    help="exit 1 if a reference points the wrong way between the proposed crates (core -> leaf included)")
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args()
    if args.self_test:
        sys.argv = sys.argv[:1]
        unittest.main(module=__name__, argv=[sys.argv[0], "-v"], exit=True)
    crate = Crate(os.path.join(args.root, "src"))
    crate.load()
    if args.test_dlls:
        print("# test\tstatus\tleaf crates (calls/functions)\tDLLs called")
        for key, status, dlls, crates in test_dlls(crate, args.test_dlls):
            leaves = ", ".join("%s %d/%d" % (c.replace("otw-win32-", ""), n, k) for c, (n, k) in sorted(crates.items()) if c != "otw-win32-core")
            print("%s\t%s\t%s\t%s" % (key, status, leaves or "-", " ".join(sorted(dlls))))
        return
    refs = scan(crate, normal_only=args.check)
    if args.check:
        ok = check_layout(refs)
        print("layout: %s" % ("ok" if ok else "references point the wrong way (docs/crate-split.md, section 2)"))
        sys.exit(0 if ok else 1)
    normal = edges_of(refs)
    tests = edges_of(refs, test=True)
    units = sorted({unit_of(crate, mp) for mp, _, _ in crate.files.values()} - {None})
    lines = {}
    for rel, (mp, text, raw) in crate.files.items():
        u = unit_of(crate, mp)
        lines[u] = lines.get(u, 0) + raw.count("\n")

    print("# units: %d, files: %d, references: %d (%d in test code)" % (len(units), len(crate.files), len(refs), sum(r.test for r in refs)))
    print("# edges (normal code): FROM -> TO refs items files")
    for (a, b), d in sorted(normal.items()):
        print("%s -> %s refs=%d items=%d files=%d" % (a, b, d["refs"], len(d["items"]), len(d["files"])))
        for s in d["sites"][:args.sites]:
            print("    " + s)

    win = [u for u in units if u.startswith("win32")]
    wedges = {k: v for k, v in normal.items() if k[0] in win and k[1] in win}
    comps = sccs(win, wedges)
    print("\n# win32 strongly connected components (normal code)")
    for c in sorted(comps, key=len, reverse=True):
        if len(c) > 1:
            print("SCC %d units, %d lines: %s" % (len(c), sum(lines.get(u, 0) for u in c), " ".join(c)))
    residual = edges_of(refs, residual=True)
    redges = {k: v for k, v in residual.items() if k[0] in win and k[1] in win}
    rcomps = sccs(win, redges)
    print("\n# win32 SCCs once dispatch, COM classes, window procedures and state are a registry")
    for c in sorted(rcomps, key=len, reverse=True):
        if len(c) > 1:
            print("SCC %d units, %d lines: %s" % (len(c), sum(lines.get(u, 0) for u in c), " ".join(c)))
            cut, _order = feedback_arcs(c, redges)
            print("  to break: %d edges, %d items: %s" % (len(cut), sum(x[2] for x in cut), ", ".join("%s->%s(%d)" % x for x in cut[:40]) + (" ..." if len(cut) > 40 else "")))
    # A unit's family: win32::d3d11::api is in win32::d3d11.
    family = lambda u: "::".join(u.split("::")[:2])
    test_only = {u for u in units if all(rel in crate.test_files for rel, (mp, _, _) in crate.files.items() if unit_of(crate, mp) == u)}
    print("\n# win32 module families and who uses them from outside the family (normal code)")
    print("# LEAF: nothing outside uses it but through what a registry replaces (dispatch, COM classes, window procedures, state)")
    fam_users, fam_res_users, fam_lines = defaultdict(set), defaultdict(set), defaultdict(int)
    for (a, b) in normal:
        if b.startswith("win32") and family(a) != family(b):
            fam_users[family(b)].add(a)
    for (a, b) in residual:
        if b.startswith("win32") and family(a) != family(b):
            fam_res_users[family(b)].add(a)
    for u in win:
        if u not in test_only:
            fam_lines[family(u)] += lines.get(u, 0)
    for f in sorted(fam_lines, key=lambda f: -fam_lines[f]):
        if f == "win32":
            continue
        res = fam_res_users[f]
        print("%s lines=%d users=%d residual_users=%s%s" % (f, fam_lines[f], len(fam_users[f]), ",".join(sorted(res)) or "-",
                                                         "  LEAF" if not res else ""))

    if args.crates:
        print("\n# proposed crates: lines, and references (other than dispatch/state, which a registry replaces) that point the wrong way")
        size, ntests, nfiles = defaultdict(int), defaultdict(int), defaultdict(int)
        for u, n in lines.items():
            size[crate_of(u)] += n
        for rel, (mp, text, raw) in crate.files.items():
            c = crate_of(unit_of(crate, mp))
            ntests[c] += len(re.findall(r"#\[test\]", text))
            nfiles[c] += 1
        for name, _ in CRATES:
            print("crate %s lines=%d files=%d unit_tests=%d" % (name, size[name], nfiles[name], ntests[name]))
        bad, up = layout_violations(refs)
        for (ca, cb), (n, items, why) in sorted(bad.items(), key=lambda x: -x[1][0]):
            print("WRONG %s -> %s refs=%d items=%d" % (ca, cb, n, len(items)))
            for w in sorted(why):
                print("    " + w)
        # What the registry (#401) is taking out, leaf by leaf: every
        # reference from the core up to a leaf, the dispatch's and the
        # state's included.
        print("\n# core -> leaf: all references (normal code); registry = dispatch/state/COM/window-class ones")
        for cb in LEAF_CRATES:
            n, reg, items = up[cb]
            print("CORE-LEAF %s refs=%d registry=%d items=%d" % (cb, n, reg, len(items)))
        print("CORE-LEAF total refs=%d registry=%d" % (sum(v[0] for v in up.values()), sum(v[1] for v in up.values())))

    if args.tests:
        print("\n# unit tests (#[test] in src) per unit")
        counts = defaultdict(int)
        for rel, (mp, text, raw) in crate.files.items():
            counts[unit_of(crate, mp)] += len(re.findall(r"#\[test\]", text))
        for u in sorted(counts):
            if counts[u]:
                print("%s tests=%d" % (u, counts[u]))
        print("\n# integration tests (tests/*.rs): units they name through otw_vm::")
        tdir = os.path.join(args.root, "tests")
        for f in sorted(os.listdir(tdir)):
            if not f.endswith(".rs"):
                continue
            with open(os.path.join(tdir, f), encoding="utf-8") as fh:
                text = clean(fh.read())
            used = set()
            for m in re.finditer(r"\botw_vm\s*::", text):
                items, _ = parse_path(text, m.start())
                for segs, _a in items:
                    t = unit_of(crate, tuple(s for s in segs[1:] if s != "*"))
                    if t:
                        used.add(t)
            ign = len(re.findall(r"#\[ignore", text))
            print("tests/%s ignored=%d tests=%d uses=%s" % (f, ign, len(re.findall(r"#\[test\]", text)), ",".join(sorted(used)) or "-"))

    if args.json:
        with open(args.json, "w") as fh:
            json.dump({
                "units": {u: {"lines": lines.get(u, 0), "crate": crate_of(u)} for u in units},
                "edges": [{"from": a, "to": b, "refs": d["refs"], "items": sorted(d["items"]), "sites": d["sites"]} for (a, b), d in sorted(normal.items())],
                "test_edges": [{"from": a, "to": b, "refs": d["refs"], "items": sorted(d["items"])} for (a, b), d in sorted(tests.items())],
                "sccs": [c for c in comps if len(c) > 1],
            }, fh, indent=1)


# --------------------------------------------------------------------------
# Self check


class SelfTest(unittest.TestCase):
    def crate(self, files):
        c = Crate("/nonexistent")
        for rel, text in files.items():
            c.add_file(rel, text)
        c.analyse_structure()
        return c

    def edges(self, files, test=False):
        c = self.crate(files)
        return {k: v["refs"] for k, v in edges_of(scan(c), test).items()}

    def test_clean_strips_comments_and_strings(self):
        text = 'a // crate::x\n/* crate::y /* nested */ */ "crate::z" r#"crate::w"# \'c\' \'a b'
        out = clean(text)
        self.assertNotIn("crate::", out)
        self.assertEqual(out.count("\n"), text.count("\n"))
        self.assertIn("'a b", out)  # a lifetime stays

    def test_parse_grouped_use(self):
        items, _ = parse_path("crate::{a::{b, c as d}, e::*, self}", 0)
        self.assertEqual(items, [(["crate", "a", "b"], None), (["crate", "a", "c"], "d"), (["crate", "e", "*"], None), (["crate"], None)])

    def test_crate_paths_and_groups(self):
        e = self.edges({
            "lib.rs": "pub mod win32; pub mod kernel;",
            "win32/mod.rs": "pub mod gdi; pub mod user;",
            "win32/gdi.rs": "pub fn f() {}",
            "win32/user.rs": "use crate::{win32::gdi::f, kernel::k};\nfn g() { f(); f(); crate::win32::gdi::f(); }",
            "kernel/mod.rs": "pub fn k() {}",
        })
        # The use (1), two calls by the imported name, one path.
        self.assertEqual(e[("win32::user", "win32::gdi")], 4)
        self.assertEqual(e[("win32::user", "kernel")], 1)

    def test_super_child_and_alias(self):
        e = self.edges({
            "lib.rs": "pub mod win32;",
            "win32/mod.rs": "pub mod gdi; pub mod user; fn dispatch() { gdi::f(); user::g(); }",
            "win32/gdi.rs": "use super::user;\npub fn f() { user::g(); super::user::g(); }",
            "win32/user.rs": "pub fn g() {}",
        })
        self.assertEqual(e[("win32", "win32::gdi")], 1)
        self.assertEqual(e[("win32", "win32::user")], 1)
        self.assertEqual(e[("win32::gdi", "win32::user")], 3)

    def test_glob_import_and_nested_super(self):
        e = self.edges({
            "lib.rs": "pub mod win32;",
            "win32/mod.rs": "pub mod d3d11; pub mod gpu;",
            "win32/gpu.rs": "pub struct Gpu;",
            "win32/d3d11/mod.rs": "pub mod api;",
            "win32/d3d11/api.rs": "use super::super::*;\nfn f() -> gpu::Gpu { super::super::gpu::Gpu }",
        })
        self.assertEqual(e[("win32::d3d11::api", "win32::gpu")], 2)

    def test_cfg_test_references_are_apart(self):
        files = {
            "lib.rs": "pub mod win32;",
            "win32/mod.rs": "pub mod gdi; pub mod user;\n#[cfg(test)]\nmod tests_file;",
            "win32/tests_file.rs": "fn t() { crate::win32::user::g(); }",
            "win32/gdi.rs": "#[cfg(test)]\n#[allow(x)]\nmod tests { use super::*; #[test] fn t() { crate::win32::user::g(); } }\n#[cfg(not(test))]\nmod real { fn r() { crate::win32::user::g(); } }",
            "win32/user.rs": "pub fn g() {}",
        }
        self.assertEqual(self.edges(files), {("win32::gdi", "win32::user"): 1})
        t = self.edges(files, test=True)
        self.assertEqual(t[("win32::gdi", "win32::user")], 1)
        self.assertEqual(t[("win32::tests_file", "win32::user")], 1)

    def test_macro_crate_paths(self):
        e = self.edges({
            "lib.rs": "pub mod platform; pub mod win32;\nmacro_rules! p { () => { $crate::platform::_print() } }",
            "platform/mod.rs": "pub fn _print() {}",
            "win32/mod.rs": "fn f() { crate::platform::_print(); }",
        })
        self.assertEqual(e[("crate", "platform")], 1)
        self.assertEqual(e[("win32", "platform")], 1)

    def test_tarjan(self):
        c = sccs(["a", "b", "c", "d"], {("a", "b"): 1, ("b", "a"): 1, ("b", "c"): 1, ("c", "d"): 1, ("d", "c"): 1})
        self.assertEqual(sorted(c), [["a", "b"], ["c", "d"]])

    def test_feedback_arcs_break_the_cycle(self):
        edges = {("a", "b"): {"items": {1, 2, 3}, "refs": 3}, ("b", "a"): {"items": {1}, "refs": 1}}
        cut, _ = feedback_arcs(["a", "b"], edges)
        self.assertEqual([(a, b) for a, b, _ in cut], [("b", "a")])

    def test_registry_references(self):
        mk = lambda src, item: Ref(src, "win32::d3d11", item, "x.rs", 1, False, "path")
        self.assertTrue(is_registry_ref(mk("win32::x64", "arg_count32")))
        self.assertTrue(is_registry_ref(mk("win32", "State")))
        self.assertTrue(is_registry_ref(mk("win32::user", "listview_proc")))
        self.assertFalse(is_registry_ref(mk("win32::user", "State")))
        self.assertFalse(is_registry_ref(mk("win32::nt", "DEVICE_ID")))

    def test_calls_go_to_the_crate_whose_dispatch_names_them(self):
        index = {"arms": {"timeGetTime": {"otw-win32-core"}, "CreateFileW": {"otw-win32-core", "otw-win32-net"},
                          "CryptCreateHash": {"otw-win32-crypto"}},
                 "tables": {"ShellLinkW_SetPath": {"otw-win32-shell"}}}
        self.assertEqual(crate_of_call(index, "OLE32.dll", "ShellLinkW_SetPath"), "otw-win32-shell")
        self.assertEqual(crate_of_call(index, "winmm.dll", "timeGetTime"), "otw-win32-core")
        self.assertEqual(crate_of_call(index, "KERNEL32.dll", "CreateFileW"), "otw-win32-core")
        self.assertEqual(crate_of_call(index, "d3d11.dll", "D3D11CreateDevice"), "otw-win32-gfx3d")
        self.assertEqual(crate_of_call(index, "ADVAPI32.dll", "CryptCreateHash"), "otw-win32-crypto")

    def test_crate_of(self):
        self.assertEqual(crate_of("win32::d3d11"), "otw-win32-gfx3d")
        self.assertEqual(crate_of("win32::d3d11::dxbc"), "otw-shader")
        self.assertEqual(crate_of("win32::d3d11::api"), "otw-win32-gfx3d")
        self.assertEqual(crate_of("win32::user"), "otw-win32-core")
        self.assertEqual(crate_of("kernel::cpu"), "otw-kernel")
        self.assertFalse(allowed("otw-win32-core", "otw-win32-gfx3d"))
        self.assertTrue(allowed("otw-win32-gfx3d", "otw-win32-core"))

    def test_cfg_test_statements_and_items_are_test_code(self):
        files = {
            "lib.rs": "pub mod win32; pub mod leaves;",
            "leaves.rs": "pub fn register() {}",
            "win32/mod.rs": "pub mod gdi; pub mod user;",
            "win32/gdi.rs": "fn f() {\n    #[cfg(test)]\n    crate::leaves::register();\n    crate::win32::user::g();\n}\n"
                            "#[cfg(test)]\nfn helper() { crate::win32::user::g(); }\n"
                            "#[cfg(not(test))]\nfn real() { crate::leaves::register(); }",
            "win32/user.rs": "pub fn g() {}",
        }
        self.assertEqual(self.edges(files), {("win32::gdi", "win32::user"): 1, ("win32::gdi", "leaves"): 1})
        t = self.edges(files, test=True)
        self.assertEqual(t, {("win32::gdi", "win32::user"): 1, ("win32::gdi", "leaves"): 1})

    def test_check_finds_the_core_using_a_leaf(self):
        import io
        files = {
            "lib.rs": "pub mod win32;",
            "win32/mod.rs": "pub mod user; pub mod dwrite; pub mod ttfont;",
            "win32/dwrite.rs": "pub fn outline() {} fn d() { crate::win32::ttfont::glyph(); }",
            "win32/ttfont.rs": "pub fn glyph() {}",
            "win32/user.rs": "fn u() { crate::win32::ttfont::glyph(); }",
        }
        out = io.StringIO()
        self.assertTrue(check_layout(scan(self.crate(files)), out), out.getvalue())
        files["win32/user.rs"] += " fn v() { crate::win32::dwrite::outline(); }"
        out = io.StringIO()
        self.assertFalse(check_layout(scan(self.crate(files)), out))
        self.assertIn("CORE-LEAF otw-win32-dwrite refs=1: win32::dwrite::outline", out.getvalue())
        self.assertIn("WRONG otw-win32-core -> otw-win32-dwrite", out.getvalue())
        # --check reads only normal code: a test's reference up is no fault.
        files["win32/user.rs"] = "#[cfg(test)]\nmod tests { fn v() { crate::win32::dwrite::outline(); } }"
        out = io.StringIO()
        self.assertTrue(check_layout(scan(self.crate(files), normal_only=True), out), out.getvalue())

    def test_normal_only_gives_the_normal_references(self):
        files = {
            "lib.rs": "pub mod win32;",
            "win32/mod.rs": "pub mod gdi; pub mod user;\n#[cfg(test)]\nmod tests_file;",
            "win32/tests_file.rs": "use crate::win32::user::g;\nfn t() { g(); crate::win32::gdi::f(); }",
            "win32/gdi.rs": "pub fn f() {}\n#[cfg(test)]\nmod tests { use crate::win32::user::g; fn t() { g(); } }\n"
                            "use crate::win32::user::g;\nfn r() { g(); }",
            "win32/user.rs": "pub fn g() {}",
        }
        key = lambda r: (r.src_unit, r.dst_unit, r.item, r.rel, r.line, r.kind)
        everything = scan(self.crate(files))
        self.assertTrue(any(r.test for r in everything))
        normal = scan(self.crate(files), normal_only=True)
        self.assertEqual(sorted(map(key, normal)), sorted(key(r) for r in everything if not r.test))

    def test_many_files_scan_on_processes_the_same(self):
        # 70 files: enough for scan() and clean() to use several processes.
        files = {"lib.rs": "pub mod win32;", "win32/user.rs": "pub fn g() {}"}
        files["win32/mod.rs"] = "pub mod user; " + " ".join("pub mod m%d;" % i for i in range(70))
        for i in range(70):
            files["win32/m%d.rs" % i] = "// crate::win32::m0::no\nuse crate::win32::user::g;\nfn f() { g(); crate::win32::user::g(); }"
        refs = scan(self.crate(files))
        self.assertEqual(len(refs), 70 * 3)
        self.assertEqual([r.rel for r in refs[:3]], ["win32/m0.rs"] * 3)
        self.assertEqual(_on_processes(clean, ['"a" // b', "c"] * 40), [clean('"a" // b'), "c"] * 40)
        # A module loaded from its path and not registered scans here.
        import types
        loose = types.FunctionType(clean.__code__, clean.__globals__, "clean")
        loose.__module__ = "module_deps_not_registered"
        self.assertEqual(_on_processes(loose, ["c"] * 70), ["c"] * 70)


if __name__ == "__main__":
    main()
