#!/usr/bin/env python3
"""The Windows functions OTW implements and lacks (#1598).

OTW keeps no list of its functions: a built-in DLL's import binds to a
thunk whatever its name, and a call is served by the first of many
`match name { "CreateFileW" => ... }` chains that knows it. Whether a
call can be served at all is decided earlier, by the argument count: the
CPU hook asks `arg_count` (x64: `win32::x64::arg_count`, 32-bit:
`SystemCalls::arg_count`), and `None` there is "unimplemented import"
(or a stub, `win32::stubs`); GetProcAddress asks the same
(`kernel32::dynamic_thunk`). This script reads those answers from the
sources, statically (`arms`, `classify`):

* an arm `"A" | "B" => 3` in a counting function (`arg_count`,
  `*_args`, OpenGL's `signature`s, `unicode::plan`) is "counted", as are
  `("A", 3)` rows of a count table and an alias (`"A" => "B"`);
* an arm `"A" => <code or a number>` anywhere else, and `name == "A"`,
  is "dispatched";
* `=> true/false/None/&[..]/"text"` outside a counting function is
  neither (predicates, x64's `code_args`, MIME tables, ...);
* a file that matches names without their A or W (`strip_suffix('W')`)
  has the A and W names of each arm too; OpenGL's `glColor3f` family is
  read from `family_signature`'s tables; MSVCRT's data imports, the
  printf tables and the kernel's exit calls are both (`WHOLE`);
* a counting function counts without an arm too (`counted_apart`):
  `matches!(name, "A" | "B").then_some(2)`, `NAMES.contains(&name)`,
  `("crypt32.dll", "A") => Some(5)`, and another function of its file
  asked with the name (`via_wide(name)`); names read by their parts
  (`_wspawnvpe`, `VarI4FromR8`) are `FAMILIES`' patterns.

A name is implemented when it is counted AND dispatched; a name with one
of the two only is doubtful and listed by `implemented --doubtful` (a
counted name without an arm is mostly a catch-all's, `ole`'s E_NOTIMPL).
`own-exports` takes every counted name: that is all GetProcAddress asks.
The answer is per name, not per DLL: most of the core's chains do not
look at the DLL (`nt::arg_count` answers `NtClose` whichever DLL it is
imported from), so neither does this, but for the files OTW asks for some
DLLs alone (`OWNERS`: the C runtimes', the registry's, GDI's, ...), and a
function Windows exports from a second DLL is its owner's there
(`also_exported`: the tables of win32/also_exported.rs, #2486).
src/leaves/system_exports_tests.rs holds system_exports.txt to what OTW
answers at run time, both ways (#2476).

Commands:

  api-inventory.py implemented [--doubtful]
        the implemented names (and the doubtful ones)
  api-inventory.py has DLL!NAME...
        whether OTW implements each
  api-inventory.py builtin-dlls
        the DLLs OTW serves (`kernel32::system_module_name`, WINDOWS_DLLS)
  api-inventory.py scan PATH... [--exclude FOLDER] [--top N] [--json]
        what the PE files under PATH import (import table, delay imports;
        ordinals as #N, named from Windows' lists) and name by string
        (weaker), and what OTW lacks, ranked by the number of programs
        that want it
  api-inventory.py windows [DLL...] [--arch x64|x86] [--missing]
        per DLL: Windows exports N, OTW implements M, the missing names
  api-inventory.py own-exports [--check]
        crates/otw-win32-core/src/win32/system_exports.txt: what OTW's
        own file of each system DLL exports (#2406)
  api-inventory.py dump-exports --out DIR SYSTEMDIR
        (on Windows: the exports1598 workflow) each served DLL's exports
  api-inventory.py import-exports --run RUN ARTIFACT
        the committed lists (scripts/api-inventory/exports) from it
  api-inventory.py api-set-hosts --run RUN APISET2129_OUTPUT
        crates/otw-win32-core/src/win32/api_set_hosts.rs from the API set
        map scripts/windows-oracle/apiset2129.c printed (#2138)
  api-inventory.py --self-test

Windows' export lists are read from scripts/api-inventory/exports
(`--exports DIR` for others). Python standard library only; runs anywhere (nothing is compiled).
docs/api-inventory.md says what the columns mean and the limits.
"""

import argparse
import bisect
import collections
import json
import os
import re
import struct
import sys
import unittest
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

# ---------------------------------------------------------------------------
# The sources: which names OTW counts and dispatches.

# One arm's patterns: string literals joined by `|`, an optional guard, `=>`.
# (A pattern may be a constant too: `"WinHttpCloseHandle" | CALLBACK_THREAD`.)
ALT = r'(?:"[^"\\\n]*"|[A-Z][A-Z0-9_]{2,})'
ARM = re.compile(
    r'(?<![\w"])((?:' + ALT + r'\s*\|\s*)*' + ALT + r')\s*(?:if\b[^\n=]*(?:=[^>][^\n=]*)*)?=>\s*')
LITERAL = re.compile(r'"([^"\\\n]*)"')
FN = re.compile(r'\bfn\s+([A-Za-z_]\w*)')
# A function name as a DLL exports it: C names, C++ decorated names
# (`??2@YAPAXI@Z`), stdcall decoration (`_Foo@8`).
API_NAME = re.compile(r'^[A-Za-z_?][\w@?$]*$')
# `unicode::plan`'s `"CreateDCW" => Wrap("CreateDCA", ...)`.
WRAPS = re.compile(r'((?:"\w+"\s*\|\s*)*"\w+")\s*=>\s*\{?\s*Wrap\(\s*"(\w+)"')


def strip_comments(text):
    """The source with comments blanked (strings kept; line breaks kept)."""
    out = []
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if c == '/' and text.startswith('//', i):
            j = text.find('\n', i)
            j = n if j < 0 else j
            out.append(' ' * (j - i))
            i = j
        elif c == '/' and text.startswith('/*', i):
            j = text.find('*/', i + 2)
            j = n if j < 0 else j + 2
            out.append(re.sub(r'[^\n]', ' ', text[i:j]))
            i = j
        elif c == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == '\\' else 1
            out.append(text[i:j + 1])
            i = j + 1
        elif c == "'" and re.match(r"'(\\.|[^\\'])'", text[i:i + 4]):
            m = re.match(r"'(\\.|[^\\'])'", text[i:i + 4])
            out.append(m.group(0))
            i += len(m.group(0))
        else:
            out.append(c)
            i += 1
    return ''.join(out)


def without_tests(text):
    """The source without its `#[cfg(test)] mod`s (test code names
    functions it calls, not ones it serves)."""
    out = []
    pos = 0
    for m in re.finditer(r'#\[cfg\(test\)\]\s*(pub(\([^)]*\))?\s+)?mod\s+\w+\s*\{', text):
        if m.start() < pos:
            continue
        depth, i = 1, m.end()
        while i < len(text) and depth:
            c = text[i]
            if c == '"':  # (comments are blanked already)
                j = i + 1
                while j < len(text) and text[j] != '"':
                    j += 2 if text[j] == '\\' else 1
                i = j
            elif c == "'" and re.match(r"'(\\.|[^\\'])'", text[i:i + 4]):
                i += len(re.match(r"'(\\.|[^\\'])'", text[i:i + 4]).group(0)) - 1
            elif c == '{':
                depth += 1
            elif c == '}':
                depth -= 1
            i += 1
        out.append(text[pos:m.start()])
        pos = i
    out.append(text[pos:])
    return ''.join(out)


def counting(function):
    """Whether a function is an argument-count table: `arg_count`,
    `video_arg_count`, `ole32_args`, OpenGL's `signature`s, `unicode::plan`,
    `ntdll_crt::serves64`."""
    return 'count' in function or function.endswith('args') or 'signature' in function \
        or function in ('plan', 'x64_only', 'serves32', 'serves64')


# Functions whose arms each serve an import whole, count and call: MSVCRT's
# data imports (`msvcrt::data_import`, `variable`), the x64 printf
# family's table (`msvcrt64::formatted`) and its `_l` functions'
# (`ucrt::runtime::locale_printf`), the calls that end a thread or the
# process (`terminate::exit_call`). Not the machine code run in place of a
# call (`native::kernel_native`): it is asked for counted names only.
WHOLE = {'data_import', 'variable', 'formatted', 'locale_printf', 'exit_call'}
# Functions whose arms refuse calls before they are served (the sandbox's
# `mitigation::gate`): no evidence that the function is there.
NOT_SERVING = {'gate'}


def classify(rhs, function):
    """What an arm is, from what follows its `=>` and the function it is
    in: a tuple of 'count' and/or 'dispatch' (empty: neither).

    In a counting function every arm but a refusal counts. Elsewhere an
    arm whose value is code, or a number (`"DebugBreak" => 0` in a
    dispatch is the value returned), dispatches; one whose value is a
    string, a bool, a slice or None is a table of something else (MIME
    types, predicates, x64's `code_args`). An alias (`aliased`) is both:
    the name is counted and called as the other."""
    if rhs.startswith(('None', 'return None', 'true', 'false', '&[')):
        return ()
    if rhs.startswith(('Wrap(', 'Native(')):
        # `unicode::plan`: a W function's wrapper of its A function, or
        # one implemented there with its count.
        return ('count', 'dispatch')
    if function in ('alias', 'aliased') and rhs.startswith('"'):
        return ('count', 'dispatch')
    if function in WHOLE:
        return ('count', 'dispatch')
    if function in NOT_SERVING:
        return ()
    if 'ordinal' in function and rhs[:1].isdigit():
        # `ole::oleaut32_ordinal`: a name served as the ordinal's function
        # (counted and dispatched by ordinal).
        return ('count', 'dispatch')
    if counting(function):
        return ('count',)
    if re.match(r'\(\s*\d', rhs):
        # `msvcrt::variadic`: (fixed arguments, how it formats), the
        # count and the call of the printf family.
        return ('count', 'dispatch')
    if rhs.startswith(('"', 'true', 'false', '&[', '&\'static', '[]', 'b\'', 'Some("')):
        return ()
    return ('dispatch',)


# A function that matches the name without its A or W (`registry::api`:
# `"RegOpenKeyEx" => 5` serves RegOpenKeyExA and RegOpenKeyExW).
STRIPS_AW = re.compile(r"""strip_suffix\(\s*['"][AW]['"]\s*\)|strip_suffix\(\s*\[\s*'A'\s*,\s*'W'\s*\]\s*\)|trim_end_matches\(\s*\[\s*'A'\s*,\s*'W'\s*\]\s*\)""")


def arms(text):
    """(name, kind, function) of each string-literal match arm."""
    text = without_tests(strip_comments(text))
    # (The file's other matches are asked with the stripped name too: the
    # registry's `call` gets "RegOpenKeyEx".)
    strips = STRIPS_AW.search(text) is not None
    fns = [(m.start(), m.group(1)) for m in FN.finditer(text)]
    starts = [p for p, _ in fns]
    for m in ARM.finditer(text):
        if '"' not in m.group(1):
            continue
        # `"a" => x` inside a macro's text or a format string is no arm:
        # an arm's patterns start a line or follow `{`, `,` or `|`.
        before = text[:m.start()].rstrip(' \t')
        if before and before[-1] not in '\n{,|(':
            continue
        i = bisect.bisect_right(starts, m.start()) - 1
        function = fns[i][1] if i >= 0 else ''
        kinds = classify(text[m.end():m.end() + 40], function)
        if not kinds:
            continue
        for name in LITERAL.findall(m.group(1)):
            if not API_NAME.match(name):
                continue
            for kind in kinds:
                yield name, kind, function
                if strips and not name.endswith(('A', 'W')):
                    yield name + 'A', kind, function
                    yield name + 'W', kind, function
    # `if name == "select" { ... }`: a call (or a count) by comparison.
    for m in NAME_IS.finditer(text):
        if API_NAME.match(m.group(1)):
            i = bisect.bisect_right(starts, m.start()) - 1
            function = fns[i][1] if i >= 0 else ''
            yield m.group(1), 'count' if counting(function) else 'dispatch', function
    for name in opengl_families(text):
        yield name, 'count', 'family_signature'
        yield name, 'dispatch', 'family_signature'
    for name, function in counted_apart(text, fns):
        yield name, 'count', function
        if strips and not name.endswith(('A', 'W')):
            yield name + 'A', 'count', function
            yield name + 'W', 'count', function
    # Count tables as data:`const FUNCTIONS: &[(&str, usize)] = &[("WNetAddConnection2W", 4), ...]`.
    for m in COUNT_TABLE.finditer(text):
        for name in re.findall(r'\(\s*"([^"\\\n]+)"\s*,\s*\d+\s*\)', m.group(2)):
            if API_NAME.match(name):
                yield name, 'count', m.group(1)


NAME_IS = re.compile(r'\b(?:name|text|function)\s*==\s*"([^"\\\n]+)"')

# What a counting function says other than by an arm with a number (#2476):
# `matches!(name, "A" | "B")`, `NAMES.contains(&name)` of a list of names,
# `("crypt32.dll", "A") => Some(5)`, and a call of another function of its
# file with the name (`via_wide(name)`, a table of the A functions).
MATCHES = re.compile(r'(!?)\bmatches!\(\s*(?:name|text|base|function)\s*,((?:[^()"]|"[^"\n]*")*)\)')
IN_LIST = re.compile(r'(!?)\b([A-Z][A-Z0-9_]*)\.(?:contains|binary_search)\(&(?:name|text|base)\b[^()]*(?:\(\))?\)')
NAME_LIST = re.compile(r'\b(?:const|static)\s+([A-Z][A-Z0-9_]*)\s*:\s*(?:&(?:\'static\s+)?)?\[&(?:\'static\s+)?str(?:;\s*\d+)?\]\s*=\s*&?\[(.*?)\];', re.S)
DLL_ARM = re.compile(r'\(\s*"[\w.]+\.(?:dll|drv)"\s*,\s*((?:"[^"\\\n]*"\s*\|\s*)*"[^"\\\n]*")\s*\)\s*=>(?!\s*None)')
ASKS = re.compile(r'\b(?:Self::)?(?<!::)([a-z_]\w*)\(\s*(?:name|text|base)\b')
# After the condition: the names are refused, not counted.
REFUSES = re.compile(r'[^{};]*\{\s*return\s+(?:None|false)\b')
STRIPS_PREFIX = re.compile(r'strip_prefix\("(\w+)"\)\.unwrap_or\((?:name|text)\)')


def counted_apart(text, fns):
    """(name, function) of the names a file's counting functions count by
    something else than an arm with a number."""
    lists = {m.group(1): LITERAL.findall(m.group(2)) for m in NAME_LIST.finditer(text)}
    bodies = {}
    for i, (start, function) in enumerate(fns):
        bodies.setdefault(function, []).append(text[start:fns[i + 1][0] if i + 1 < len(fns) else len(text)])
    asked = set()
    for function, texts in bodies.items():
        if counting(function):
            for body in texts:
                asked.update(f for f in ASKS.findall(body) if f in bodies and not counting(f) and f not in NOT_SERVING)
    for function, texts in bodies.items():
        if not counting(function) and function not in asked:
            continue
        for body in texts:
            names = []
            for m in MATCHES.finditer(body):
                if not m.group(1) and not REFUSES.match(body, m.end()):
                    names += LITERAL.findall(m.group(2))
            for m in IN_LIST.finditer(body):
                if not m.group(1) and not REFUSES.match(body, m.end()):
                    names += lists.get(m.group(2), [])
            for m in DLL_ARM.finditer(body):
                names += LITERAL.findall(m.group(1))
            if function in asked:
                for m in ARM.finditer(body):
                    if not body.startswith(('None', 'return None', 'false', '&['), m.end()):
                        names += LITERAL.findall(m.group(1))
            for name in names:
                if API_NAME.match(name):
                    yield name, function
                    for prefix in STRIPS_PREFIX.findall(body):
                        yield prefix + name, function


# Names OTW reads by their parts, or not by a literal: (the file, its
# function, the DLLs, the names that function takes among those Windows
# exports). As `opengl_families`, but matched against Windows' names, not
# listed.
FAMILIES = [
    ('ucrt/complex.rs', 'parse', 'ucrtbase msvcrt', re.compile(
        r'(?:c(?:acosh?|asinh?|atanh?|cosh?|exp|log(?:10)?|proj|sinh?|sqrt|tanh?|abs|arg|imag|real|pow)|conj|norm)[fl]?|_[FL]?C(?:build|mulcc|mulcr)')),
    ('ucrt/process.rs', 'form', 'ucrtbase msvcrt', re.compile(r'_w?(?:exec|spawn)[lv]p?e?')),
    ('ucrt/stat.rs', 'kind', 'ucrtbase msvcrt', re.compile(
        r'(?:_w?find(?:first|next)|_[wf]?stat)(?:32|64|32i64|64i32)|_[wf]?utime(?:32|64)')),
    # MSVCRT's variables (`msvcrt::data_import` asks for their size).
    ('ucrt/crtdata.rs', 'size', 'msvcrt', re.compile(
        r'_iob|_w?ctype|_pw?ctype|_mbcasemap|_tzname|_HUGE|_aexit_rtn|_timezone|_daylight|_dstbias|_fileinfo'
        r'|__lc_(?:handle|codepage|collate_cp)|__(?:setlc|unguarded_readlc)_active')),
    # MSVCRT's printf and scanf functions with a form, a locale or both.
    ('ucrt/msvcrtio.rs', 'form', 'msvcrt', re.compile(
        r'_v?(?:[fs]?w?printf|sn?printf|snwprintf|sc?w?printf|cw?printf)_[spc](?:_l)?|_v?[fc]?w?printf_l|_v?cw?printf'
        r'|v?(?:f?w?|sw?)printf_s|(?:[fs]?w?)scanf_s|_(?:[fs]?w?|snw?)scanf(?:_s)?_l|_snw?scanf(?:_s)?')),
    ('ucrt/intrinsics.rs', 'sse2', 'ucrtbase msvcrt', re.compile(
        r'__libm_sse2_(?:(?:acos|asin|atan|cos|exp|log|log10|pow|sin|tan)f?|atan2)')),
    # The 32-bit runtimes' maths helpers for SSE2 code.
    ('ucrt/x86.rs', 'sse2_helper', 'ucrtbase msvcrt', re.compile(
        r'_libm_sse2_(?:acos|asin|atan|cos|exp|log|log10|pow|sin|sqrt|tan)_precise')),
    # MSVCRT's C++ classes' member functions.
    ('seh64/cxx_frame.rs', 'arg_count', 'msvcrt', re.compile(r'\?_is_exception_typeof@@YAHAEB.*')),  # (x64's alone)
    ('win32/version.rs', 'kernel32_own', 'kernel32', re.compile(r'VerLanguageName[AW]')),
    ('ucrt/cxx_classes.rs', 'method', 'msvcrt', re.compile(
        r'\?\?(?:[01489]|_[EFG])(?:exception|bad_cast|bad_typeid|__non_rtti_object|type_info)@@.*|\?(?:what|before|name|raw_name)@(?:exception|type_info)@@.*')),
    ('ucrt/cxx_classes.rs', 'exported_vtable', 'msvcrt', re.compile(
        r'\?\?_7(?:exception|bad_cast|bad_typeid|__non_rtti_object)@@6B@')),
    # OLEAUT32's conversions.
    ('win32/oleaut.rs', 'conversion', 'oleaut32', re.compile(
        r'Var(?:U?I[1248]|R[48]|Cy|Date|Bstr|Bool|Dec)From(?:U?I[1248]|R[48]|Cy|Date|Str|Bool|Dec|Disp)')),
    ('win32/wic.rs', 'arg_count', 'windowscodecs', re.compile(r'I\w*_Proxy|WIC_\w*')),
    # The COM entry points, of every DLL that has them on Windows (`*`:
    # any DLL; OTW asks the list made from this, #2488).
    ('nt6/classobj.rs', 'is_entry', '*', re.compile(r'Dll(?:GetClassObject|CanUnloadNow|RegisterServer|UnregisterServer)')),
]


ORDINAL_ARM = re.compile(r'(?m)^\s*((?:\d+(?:\s*\.\.=\s*\d+)?\s*\|\s*)*\d+(?:\s*\.\.=\s*\d+)?)\s*=>\s*("(\w+|#\d+ \w+)")?')


def ordinal_tables(text):
    """(dll stem, ordinal, name or None) of OTW's ordinal tables: a
    function named for ordinals (`ordinal_name`, `comctl32_ordinal`,
    `oleaut32_ordinal_name`) whose arms are `16 => "ILClone"`, its DLL
    the one its name or its first DLL literal says; and OLEAUT32's
    ordinals counted by `oleaut32_args` (served by the ordinal)."""
    text = without_tests(strip_comments(text))
    fns = [(m.start(), m.group(1)) for m in FN.finditer(text)]
    for i, (start, function) in enumerate(fns):
        if 'ordinal' not in function and function != 'oleaut32_args':
            continue
        body = text[start:fns[i + 1][0] if i + 1 < len(fns) else len(text)]
        by_ordinal = function == 'oleaut32_args'
        m = re.match(r'([a-z0-9]+?)_ordinal', function) or re.match(r'(oleaut32)_args$', function)
        dlls = [m.group(1)] if m else sorted({d.lower() for d in re.findall(r'"([\w.]+?)\.(?:dll|drv)"', body, re.I)})
        for arm in ORDINAL_ARM.finditer(body):
            name = arm.group(3)
            if not by_ordinal and not name:
                continue
            for part in arm.group(1).split('|'):
                lo, _, hi = part.strip().partition('..=')
                for o in range(int(lo), int(hi or lo) + 1):
                    for dll in dlls:
                        # (`"#104 Refresh..."`: a name for people, #2069.)
                        yield dll, o, None if by_ordinal or name.startswith('#') else name


def opengl_families(text):
    """The names OpenGL's `family_signature` (opengl/api/signature.rs)
    reads by their parts, family, count and kind (`glColor3f`,
    `glVertex2iv`, `glRectf`): read from its tables, not listed."""
    m = re.search(r'fn family_signature\b(.*?)\n\}', text, re.S)
    if not m:
        return []
    body = m.group(1)
    kinds = re.search(r'matches!\(\s*kind\s*,([^)]*)\)', body)
    counts = re.search(r'let counts[^=]*=\s*match family \{(.*?)\};', body, re.S)
    if not kinds or not counts:
        return []
    kinds = re.findall(r'"(\w+)"', kinds.group(1))
    names = []
    for families, numbers in re.findall(r'((?:"\w+"\s*\|?\s*)+)=>\s*&\[([\d,\s]*)\]', counts.group(1)):
        for family in re.findall(r'"(\w+)"', families):
            for n in re.findall(r'\d+', numbers):
                for kind in kinds:
                    for v in ('', 'v'):
                        names.append(family + (n if n != '0' else '') + kind + v)
    return names


COUNT_TABLE = re.compile(r'(?:const|static)\s+([A-Z_][A-Z0-9_]*)\s*:\s*&(?:\'static\s+)?\[\(&(?:\'static\s+)?str,\s*usize\)\]\s*=\s*&\[(.*?)\];', re.S)


def source_files(root):
    for top in ('crates', 'src'):
        for dirpath, dirnames, filenames in os.walk(os.path.join(root, top)):
            dirnames[:] = sorted(d for d in dirnames if d not in ('tests', 'target', 'testdata'))
            for f in sorted(filenames):
                if f.endswith('.rs') and f != 'tests.rs' and not f.endswith('_tests.rs'):
                    yield os.path.join(dirpath, f)


# The files whose names OTW counts only for DLLs of theirs (a chain asks
# them after a look at the DLL), and those DLLs, without their extension;
# `msvcrt` is every C runtime but ucrtbase. A file with none here: its
# names are a call's of whichever DLL imports them. The C runtimes ask no
# other files than those that name them here.
# `src/leaves/system_exports_tests.rs` holds this to what OTW serves.
OWNERS = [(re.compile(r'(?:^|/)' + path + '$'), frozenset(stems.split())) for path, stems in (
    (r'win32/ucrt(?:\.rs|/.*)', 'ucrtbase msvcrt'),
    (r'console/conio\.rs', 'ucrtbase msvcrt'),
    (r'win32/ntdll_crt(?:\.rs|/.*)', 'ntdll'),
    (r'win32/(?:crt|msvcrt(?:20|64)?|msvcrt/.*|seh64/cxx_frame)\.rs', 'msvcrt'),
    (r'otw-kernel/src/terminate\.rs', 'ntdll'),
    (r'win32/com\.rs', 'ole32'),
    (r'win32/oleaut\.rs', 'oleaut32'),
    (r'win32/rpcrt4\.rs', 'rpcrt4'),
    (r'win32/registry/(?:api|connect)\.rs', 'advapi32'),
    (r'win32/shell(?:32)?\.rs', 'shell32'),
    (r'win32/shelllink\.rs', 'shell32 windows.storage'),
    (r'win32/assocapi\.rs', 'shell32 shlwapi'),
    (r'win32/shlwapi\.rs', 'shlwapi'),
    (r'win32/version\.rs', 'version'),
    (r'win32/user/api\.rs', 'user32'),
    (r'win32/(?:emfdc|gdipath|wmf|gdi/api|ttfont/calls)\.rs', 'gdi32'),
    (r'win32/wmf/record\.rs', ''),  # a metafile's records, no exports
    (r'win32/dwrite/abi\.rs', 'dwrite'),
    (r'opengl/api/signature\.rs', 'opengl32 glu32 gdi32'),
    (r'win32/usp10\.rs', 'usp10'),
    (r'win32/cng_(?:agree|context|keys)\.rs', 'bcrypt'),
    (r'win32/cryptapi\.rs', 'bcrypt advapi32 crypt32'),
    (r'audio/dsound\.rs', 'dsound'),
    (r'win32/wic\.rs', 'windowscodecs'),
    (r'otw-win32-comctl/src/win32/helpers\.rs', 'comctl32'),
)]


def owners(path):
    """The DLLs a file's names are counted for; None: any but a C runtime."""
    for pattern, stems in OWNERS:
        if pattern.search(path):
            return stems
    return None


# The functions Windows exports from more DLLs than the one OTW has them
# in (#2486): `win32::also_exported`'s tables, which OTW asks before any
# count (`ApiContext::resolve`, `kernel32::dynamic_thunk`).
ALSO_EXPORTED = 'crates/otw-win32-core/src/win32/also_exported.rs'
ALSO_WHOLE = re.compile(r'const WHOLE\b[^=]*=\s*&\[(.*?)\];', re.S)
ALSO_ROWS = re.compile(r'const ALSO\b[^=]*=\s*&\[(.*?)\n\];', re.S)
ALSO_ROW = re.compile(r'\(\s*"([^"]+)"\s*,\s*"([^"]+)"\s*,\s*&\[(.*?)\]\s*,?\s*\)', re.S)
# Those of them OTW serves to programs of one width alone, by their
# owner's two dispatchers: {(DLL stem, name): 32 or 64}. Only that
# width's file lists them (src/leaves/system_exports_tests.rs holds this).
ALSO_ONE_WIDTH = {('ucrtbase', name): width for width, names in (
    (64, '__CxxFrameHandler2 __CxxFrameHandler3 __CxxFrameHandler4 __uncaught_exception __uncaught_exceptions setjmp'),
    (32, '_except_handler4_common'),
) for name in names.split()}


def also_exported(text):
    """({DLL stem: the DLL its every name is served as}, {(DLL stem, name):
    the DLL it is served as}) of also_exported.rs."""
    text = strip_comments(text)
    whole = ALSO_WHOLE.search(text)
    rows = ALSO_ROWS.search(text)
    return ({dll_stem(dll): owner for dll, owner in re.findall(r'\(\s*"([^"]+)"\s*,\s*"([^"]+)"\s*\)', whole.group(1) if whole else '')},
            {(dll_stem(dll), name): owner
             for dll, owner, names in ALSO_ROW.findall(rows.group(1) if rows else '') for name in LITERAL.findall(names)})


def in_width(dll, name, width):
    """Whether the `width`-bit file of `dll` may list `name`
    (`ALSO_ONE_WIDTH`)."""
    return ALSO_ONE_WIDTH.get((dll_stem(dll), name), width) == width


class Inventory:
    """The names OTW counts and dispatches, from the sources."""

    # [(names, DLLs, file)] of FAMILIES whose file has the function still.
    families = ()
    # `also_exported`'s two tables.
    also = ({}, {})
    # {W function: the A function it is a wrapper of} (`unicode::plan`).
    wraps = {}

    def __init__(self, entries=(), ordinals=()):
        # name -> {'count': set(files), 'dispatch': set(files)}
        self.names = collections.defaultdict(lambda: {'count': set(), 'dispatch': set()})
        for name, kind, path in entries:
            self.names[name][kind].add(path)
        # A counted `RegCreateKeyTransactedW` is called as its base name
        # where the base is dispatched (`registry::transactions` gets the
        # name without its A or W).
        for name, k in list(self.names.items()):
            base = self.names.get(name[:-1]) if name.endswith(('A', 'W')) else None
            if k['count'] and not k['dispatch'] and base and base['dispatch']:
                k['dispatch'] |= base['dispatch']
        # (dll stem, ordinal) -> the name OTW serves it as, or None: served
        # by the ordinal itself (`ole::oleaut32_args`).
        self.ordinals = {(dll, o): name for dll, o, name in ordinals}

    @classmethod
    def from_root(cls, root):
        entries, ordinals, families, wraps = [], [], [], {}
        for path in source_files(root):
            with open(path, encoding='utf-8', errors='replace') as fh:
                text = fh.read()
            rel = os.path.relpath(path, root).replace(os.sep, '/')
            entries.extend((name, kind, rel) for name, kind, _ in arms(text))
            ordinals.extend(ordinal_tables(text))
            families.extend((names, frozenset(stems.split()), rel) for file, function, stems, names in FAMILIES
                            if rel.endswith('/' + file) and re.search(r'\bfn %s\b' % function, text))
            wraps.update((name, a) for names, a in WRAPS.findall(text) for name in LITERAL.findall(names))
        inventory = cls(entries, ordinals)
        inventory.families, inventory.wraps = families, wraps
        try:
            with open(os.path.join(root, ALSO_EXPORTED), encoding='utf-8') as fh:
                inventory.also = also_exported(fh.read())
        except OSError:
            pass
        return inventory

    def owner(self, dll, name):
        """`also_exported::owner`: the DLL OTW serves `dll!name` as, where
        that is not `dll` (or its API set's host); None otherwise."""
        whole, rows = self.also
        stem = dll_stem(dll)
        if stem in whole:
            return rows.get((dll_stem(whole[stem]), name), whole[stem])
        if (stem, name) in rows:
            return rows[stem, name]
        if not stem.startswith(('api-ms-', 'ext-ms-')):
            return None
        host = dll_stem(api_set_host(dll) or '')
        return rows.get((host, name)) or (rows.get(('kernelbase', name)) if host == 'kernel32' else None)

    def implemented_names(self):
        return {n for n, k in self.names.items() if k['count'] and k['dispatch']}

    def doubtful(self):
        """(counted only, dispatched only)."""
        counted = {n for n, k in self.names.items() if k['count'] and not k['dispatch']}
        dispatched = {n for n, k in self.names.items() if k['dispatch'] and not k['count']}
        return counted, dispatched

    def doubtful_name(self, name):
        """Whether OTW has one half of the evidence for `name`."""
        k = self.names.get(name)
        return bool(k) and bool(k['count']) != bool(k['dispatch'])

    def implements_ordinal(self, dll, ordinal, name=None, asked=None):
        """Whether OTW serves `dll!#ordinal` (`name`: what Windows' list
        calls it): by the name OTW's ordinal table gives it, by the
        ordinal itself, or by Windows' name. `asked`: `implements` or
        `serves`."""
        asked = asked or self.implements
        key = (dll_stem(dll), ordinal)
        if key in self.ordinals:
            named = self.ordinals[key]
            return named is None or asked(dll, named)
        return name is not None and asked(dll, name)

    def counted_for(self, dll, name):
        """The files that count `name` for a program's import from `dll`,
        and those that dispatch it."""
        dll = self.owner(dll, name) or dll
        host = (api_set_host(dll) or dll).lower()
        crt = is_crt(host)
        if crt and name.startswith('_o_'):
            name = name[3:]
        k = self.names.get(name, {'count': set(), 'dispatch': set()})
        stems = {dll_stem(dll), dll_stem(host)}
        if crt and 'ucrtbase' not in stems:
            stems.add('msvcrt')
        family = {path for names, its, path in self.families if (its & stems or '*' in its) and names.fullmatch(name)}

        def asked(path):
            its = owners(path)
            if its is None and path.endswith('/unicode.rs') and name in self.wraps:
                # A wrapper has the count its A function has for the DLL.
                return self.serves(dll, self.wraps[name])
            return not crt if its is None else bool(its & stems)
        return {f for f in k['count'] if asked(f)} | family, k['dispatch'] | family

    def serves(self, dll, name):
        """Whether OTW answers an import of `dll!name` or a GetProcAddress
        of it: its argument count is all either asks."""
        if name.startswith('#') and name[1:].isdigit():
            return self.implements_ordinal(dll, int(name[1:]), asked=self.serves)
        return bool(self.counted_for(dll, name)[0])

    def implements(self, dll, name):
        """Whether OTW serves `dll!name` by name, with code of its own."""
        if name.startswith('#') and name[1:].isdigit():
            return self.implements_ordinal(dll, int(name[1:]))
        counted, dispatched = self.counted_for(dll, name)
        return bool(counted and dispatched)


def is_crt(dll):
    stem = dll_stem(dll)
    return stem in ('ucrtbase', 'msvcrt', 'msvcrt20', 'msvcrt40', 'crtdll') or \
        re.match(r'^msvcr\d+$', stem) is not None


def dll_stem(dll):
    name = re.split(r'[\\/]', dll)[-1].lower()
    for ext in ('.dll', '.drv'):
        if name.endswith(ext):
            return name[:-len(ext)]
    return name


API_SET_TABLE = 'crates/otw-win32-core/src/win32/api_set_hosts.rs'
_measured = {}


def measured_hosts(root=ROOT):
    """{set without its last version number: OTW's DLL} of the generated
    table (`api-set-hosts`), read once."""
    if root not in _measured:
        try:
            with open(os.path.join(root, API_SET_TABLE), encoding='utf-8') as fh:
                _measured[root] = dict(re.findall(r'\("([^"]+)", "([^"]+)"\)', fh.read()))
        except OSError:
            _measured[root] = {}
    return _measured[root]


def api_set_key(dll):
    """An API set's name as Windows matches it: lower case, without `.dll`
    and its last version number (None for a name with no `-`)."""
    stem = dll_stem(dll)
    return stem.rsplit('-', 1)[0] if '-' in stem else None


def api_set_host(dll, root=ROOT):
    """`win32::api_set_host`: the DLL whose functions serve an API set's
    (or KERNELBASE's, combase's) imports; None for any other DLL: the
    measured table first, then the prefix rules. Keep in step with
    crates/otw-win32-core/src/win32/mod.rs."""
    lower = dll_stem(dll)
    if lower.startswith(('api-ms-', 'ext-ms-')):
        host = measured_hosts(root).get(api_set_key(dll))
        if host:
            return host
    return prefix_host(dll)


def prefix_host(dll):
    """`win32::api_set_host` without the measured table: its other names
    and its prefix rules."""
    lower = dll.lower()
    if lower in ('combase.dll', 'combase'):
        return 'OLE32.dll'
    if lower in ('kernelbase.dll', 'kernelbase'):
        return 'KERNEL32.dll'
    if lower in ('shfolder.dll', 'shfolder'):
        return 'SHELL32.dll'
    if lower in ('ucrtbase.dll', 'ucrtbase', 'msvcp_win.dll'):
        return 'ucrtbase.dll'
    if not (lower.startswith('api-ms-win-') or lower.startswith('ext-ms-win-')):
        return None
    s = lower[11:]
    if s.startswith('downlevel-'):
        d = s[len('downlevel-'):].split('-')[0]
        return {'shell32': 'SHELL32.dll', 'shlwapi': 'SHLWAPI.dll', 'advapi32': 'ADVAPI32.dll',
                'user32': 'USER32.dll', 'ole32': 'OLE32.dll', 'version': 'VERSION.dll'}.get(d, 'KERNEL32.dll')
    if s.startswith('crt-'):
        return 'ucrtbase.dll'
    if s.startswith(('security-', 'eventing-', 'service-', 'core-registry-')):
        return 'ADVAPI32.dll'
    if s.startswith('core-version-'):
        return 'VERSION.dll'
    if s.startswith('core-com-'):
        return 'OLE32.dll'
    if s.startswith(('shcore-', 'shell-')):
        return 'SHELL32.dll'
    if s.startswith(('ntuser-', 'rtcore-ntuser')):
        return 'USER32.dll'
    if s.startswith('gdi-'):
        return 'GDI32.dll'
    return 'KERNEL32.dll'


def builtin_dlls(root):
    """The DLLs OTW serves: (with functions, loadable without functions)."""
    path = os.path.join(root, 'crates/otw-win32-core/src/win32/kernel32/modules.rs')
    with open(path, encoding='utf-8') as fh:
        text = strip_comments(fh.read())
    m = re.search(r'fn system_module_name\b.*?\n\}', text, re.S)
    served = set(re.findall(r'=>\s*"([^"]+)"', m.group(0))) if m else set()
    path = os.path.join(root, 'crates/otw-win32-core/src/win32/dlls/mod.rs')
    with open(path, encoding='utf-8') as fh:
        text = strip_comments(fh.read())
    m = re.search(r'const WINDOWS_DLLS[^=]*=\s*&\[(.*?)\];', text, re.S)
    present = {s + '.dll' for s in re.findall(r'"([^"]+)"', m.group(1))} if m else set()
    lower = {d.lower() for d in served}
    return sorted(served), sorted(d for d in present if d.lower() not in lower)


def subsystem_only(root):
    """The DLL stems only the subsystem provides (`module::subsystem_only`):
    a real copy on disk of any other is loaded instead."""
    path = os.path.join(root, 'crates/otw-win32-core/src/win32/module.rs')
    with open(path, encoding='utf-8') as fh:
        text = strip_comments(fh.read())
    m = re.search(r'fn subsystem_only\b.*?matches!\((.*?)\)', text, re.S)
    return set(re.findall(r'"([^"]+)"', m.group(1))) if m else set()


# ---------------------------------------------------------------------------
# PE files.

class PeError(Exception):
    pass


class Pe:
    """The parts of a PE image this needs: imports, delay imports,
    exports, and the bytes for the strings."""

    def __init__(self, data):
        self.data = data
        if len(data) < 0x40 or data[:2] != b'MZ':
            raise PeError('no MZ header')
        off = struct.unpack_from('<I', data, 0x3C)[0]
        if data[off:off + 4] != b'PE\0\0':
            raise PeError('no PE header')
        self.machine, nsect, _, _, _, opt_size, self.characteristics = struct.unpack_from('<HHIIIHH', data, off + 4)
        opt = off + 24
        magic = struct.unpack_from('<H', data, opt)[0]
        if magic == 0x20B:
            self.is64 = True
            self.image_base = struct.unpack_from('<Q', data, opt + 24)[0]
            ndirs = struct.unpack_from('<I', data, opt + 108)[0]
            dirs = opt + 112
        elif magic == 0x10B:
            self.is64 = False
            self.image_base = struct.unpack_from('<I', data, opt + 28)[0]
            ndirs = struct.unpack_from('<I', data, opt + 92)[0]
            dirs = opt + 96
        else:
            raise PeError('optional header magic %#x' % magic)
        self.dirs = [struct.unpack_from('<II', data, dirs + 8 * i) for i in range(min(ndirs, 16))]
        self.sections = []
        sect = opt + opt_size
        for i in range(nsect):
            name, vsize, va, rsize, raw = struct.unpack_from('<8sIIII', data, sect + 40 * i)
            self.sections.append((va, max(vsize, rsize), raw, rsize))

    @property
    def is_dll(self):
        return bool(self.characteristics & 0x2000)

    def offset(self, rva):
        for va, size, raw, rsize in self.sections:
            if va <= rva < va + size:
                if rva - va >= rsize:
                    return None
                return raw + rva - va
        if rva < len(self.data) and (not self.sections or rva < self.sections[0][0]):
            return rva  # in the headers
        return None

    def cstr(self, rva, limit=512):
        o = self.offset(rva)
        if o is None:
            return None
        end = self.data.find(b'\0', o, o + limit)
        if end < 0:
            return None
        return self.data[o:end].decode('latin-1')

    def u32(self, rva):
        o = self.offset(rva)
        return None if o is None or o + 4 > len(self.data) else struct.unpack_from('<I', self.data, o)[0]

    def thunk(self, rva):
        size = 8 if self.is64 else 4
        o = self.offset(rva)
        if o is None or o + size > len(self.data):
            return None
        return struct.unpack_from('<Q' if self.is64 else '<I', self.data, o)[0]

    def _names(self, table_rva):
        names = []
        flag = 1 << 63 if self.is64 else 1 << 31
        step = 8 if self.is64 else 4
        for i in range(65536):
            value = self.thunk(table_rva + i * step)
            if not value:
                break
            if value & flag:
                names.append('#%d' % (value & 0xFFFF))
            else:
                name = self.cstr((value & 0x7FFFFFFF) + 2)
                if name is None:
                    break
                names.append(name)
        return names

    def imports(self):
        """[(dll, [names])] of the import table."""
        rva, size = self.dirs[1] if len(self.dirs) > 1 else (0, 0)
        out = []
        if not rva:
            return out
        for i in range(4096):
            o = self.offset(rva + 20 * i)
            if o is None or o + 20 > len(self.data):
                break
            oft, _, _, name_rva, ft = struct.unpack_from('<IIIII', self.data, o)
            if not (oft or name_rva or ft):
                break
            dll = self.cstr(name_rva)
            if dll is None:
                break
            out.append((dll, self._names(oft or ft)))
        return out

    def delay_imports(self):
        """[(dll, [names])] of the delay-load table (old VC6 tables hold
        addresses, not RVAs: attribute bit 0 clear)."""
        rva, size = self.dirs[13] if len(self.dirs) > 13 else (0, 0)
        out = []
        if not rva:
            return out
        for i in range(4096):
            o = self.offset(rva + 32 * i)
            if o is None or o + 32 > len(self.data):
                break
            attrs, name, _, iat, int_, _, _, _ = struct.unpack_from('<8I', self.data, o)
            if not (name or iat or int_):
                break
            base = 0 if attrs & 1 else self.image_base
            dll = self.cstr(name - base)
            if dll is None:
                break
            names = []
            if int_:
                flag = 1 << 63 if self.is64 else 1 << 31
                step = 8 if self.is64 else 4
                for j in range(65536):
                    value = self.thunk(int_ - base + j * step)
                    if not value:
                        break
                    if value & flag:
                        names.append('#%d' % (value & 0xFFFF))
                    else:
                        n = self.cstr(((value - base) & 0x7FFFFFFF) + 2)
                        if n is None:
                            break
                        names.append(n)
            out.append((dll, names))
        return out

    def exports(self):
        """{ordinal: name or None} of the export table, and the DLL's own name."""
        rva, size = self.dirs[0] if self.dirs else (0, 0)
        if not rva:
            return {}, None
        o = self.offset(rva)
        if o is None:
            return {}, None
        (_, _, _, _, name_rva, base, nfuncs, nnames, funcs, names, ords) = struct.unpack_from('<IIHHIIIIIII', self.data, o)
        result = {base + i: None for i in range(min(nfuncs, 65536)) if self.u32(funcs + 4 * i)}
        for i in range(min(nnames, 65536)):
            nrva = self.u32(names + 4 * i)
            oo = self.offset(ords + 2 * i)
            if nrva is None or oo is None:
                break
            ordinal = base + struct.unpack_from('<H', self.data, oo)[0]
            result[ordinal] = self.cstr(nrva)
        return result, self.cstr(name_rva)


STRING = re.compile(rb'[A-Za-z_][A-Za-z0-9_]{3,79}(?=\0)')
DLL_ASCII = re.compile(rb'[A-Za-z0-9_.\-]{2,60}\.[dD][lL][lL](?=\0)')
DLL_WIDE = re.compile(rb'(?<![\x21-\x7e]\0)(?:[A-Za-z0-9_.\-]\0){2,60}\.\0[dD]\0[lL]\0[lL]\0(?=\0\0)')
NEAR = 4096


def name_strings(data):
    """(offset, string) of the zero-ended ASCII identifiers, and (offset,
    dll) of the DLL names, ASCII or UTF-16, in the bytes."""
    strings = [(m.start(), m.group(0).decode('ascii')) for m in STRING.finditer(data)]
    dlls = [(m.start(), m.group(0).decode('ascii')) for m in DLL_ASCII.finditer(data)]
    dlls += [(m.start(), m.group(0).decode('utf-16-le')) for m in DLL_WIDE.finditer(data)]
    dlls.sort()
    return strings, dlls


def looked_up(data, exports_of):
    """{dll: names} that the image names as strings near the DLL's name
    and that the DLL exports (`exports_of(dll)`: a set of names, or None
    for a DLL with no list): the GetProcAddress-style lookups. Weaker
    than an import: a string may be a function name for another use."""
    strings, dlls = name_strings(data)
    found = collections.defaultdict(set)
    if not dlls:
        return found
    starts = [p for p, _ in dlls]
    for pos, s in strings:
        i = bisect.bisect_left(starts, pos)
        for j in (i - 1, i):
            if 0 <= j < len(dlls) and abs(dlls[j][0] - pos) <= NEAR:
                dll = dlls[j][1].lower()
                names = exports_of(dll)
                if names and s in names:
                    found[dll].add(s)
    return found


# ---------------------------------------------------------------------------
# Windows' export lists (from `dump-exports`).

EXPORTS = os.path.join(ROOT, 'scripts', 'api-inventory', 'exports')


def read_export_list(lines):
    """{ordinal: name or None} of an export list: `ordinal name` lines,
    `ordinal` alone (or `ordinal -`, as `dump-exports` writes) for an
    export with no name; `#` starts a comment."""
    table = {}
    for line in lines:
        line = line.split('#', 1)[0].strip() if line.startswith('#') else line.strip()
        parts = line.split(' ', 1)
        if parts and parts[0].isdigit():
            name = parts[1].strip() if len(parts) == 2 else '-'
            table[int(parts[0])] = None if name == '-' else name
    return table


class Exports:
    """Windows' export names per DLL and architecture, read from DIR/ARCH/
    <dll>.txt (the committed lists, scripts/api-inventory/exports, or a
    `dump-exports` artifact). A DLL with no x86 file exports what its
    x64 file says (the lists keep an x86 file only where they differ)."""

    def __init__(self, directory=EXPORTS):
        self.by = {}  # (arch, dll lower) -> {ordinal: name}
        if not directory or not os.path.isdir(directory):
            return
        for arch in os.listdir(directory):
            sub = os.path.join(directory, arch)
            if not os.path.isdir(sub):
                continue
            for f in os.listdir(sub):
                if f.endswith('.txt'):
                    with open(os.path.join(sub, f), encoding='utf-8', errors='replace') as fh:
                        self.by[(arch, f[:-4].lower())] = read_export_list(fh)

    def archs(self):
        return sorted({a for a, _ in self.by})

    def table(self, arch, dll):
        dll = dll.lower()
        keys = [(arch, dll), (arch, dll + '.dll')]
        if arch == 'x86':
            keys += [('x64', dll), ('x64', dll + '.dll')]
        for key in keys:
            if key in self.by:
                return self.by[key]
        return None

    def dlls(self, arch):
        names = {d for a, d in self.by if a == arch}
        if arch == 'x86':
            names |= {d for a, d in self.by if a == 'x64'}
        return names

    def names(self, dll, arch=None):
        out = set()
        for a in ([arch] if arch else self.archs()):
            t = self.table(a, dll)
            if t:
                out.update(n for n in t.values() if n)
        return out or None

    def by_ordinal(self, arch, dll, ordinal):
        t = self.table(arch, dll)
        return t.get(ordinal) if t else None


EXPORT_HEADER = """\
# The export table of Microsoft's {dll} ({where}) on {windows}:
# each export's ordinal and name (an ordinal alone: exported by ordinal
# only){same}. Names only, as data for scripts/api-inventory.py (#1598);
# the DLLs and their names are Microsoft's.
# Generated by `scripts/api-inventory.py import-exports` from the artifact
# of the exports1598 workflow (scripts/windows-oracle/exports1598.yml),
# GitHub Actions run {run}; do not edit.
"""


def import_exports(artifact, out, run):
    """The committed lists from a `dump-exports` artifact (one runner's:
    ARTIFACT/x64, ARTIFACT/x86, ARTIFACT/windows.txt): x64 for every
    DLL, x86 where it differs. Returns {arch: (files, bytes)}."""
    with open(os.path.join(artifact, 'windows.txt'), encoding='utf-8-sig') as fh:
        windows = ' '.join(fh.read().split())
    raw = Exports(artifact)
    sizes = {}
    for arch, where in (('x64', 'x64, System32'), ('x86', 'x86, SysWOW64')):
        target = os.path.join(out, arch)
        os.makedirs(target, exist_ok=True)
        for f in os.listdir(target):
            if f.endswith('.txt'):
                os.remove(os.path.join(target, f))
        files = total = 0
        for dll in sorted(d for a, d in raw.by if a == arch):
            table = raw.by[(arch, dll)]
            other = raw.by.get(('x64', dll))
            if arch == 'x86' and other == table:
                continue
            same = ''
            if arch == 'x64' and raw.by.get(('x86', dll)) == table:
                same = ';\n# the 32-bit DLL (SysWOW64) exports the same'
            text = EXPORT_HEADER.format(dll=dll, where=where, windows=windows, same=same, run=run)
            text += ''.join('%d %s\n' % (o, table[o]) if table[o] else '%d\n' % o for o in sorted(table))
            with open(os.path.join(target, dll + '.txt'), 'w', encoding='utf-8', newline='\n') as fh:
                fh.write(text)
            files += 1
            total += len(text.encode())
        sizes[arch] = (files, total)
    return sizes


# ---------------------------------------------------------------------------
# Programs.

PE_SUFFIXES = ('.exe', '.dll', '.ocx', '.cpl', '.sys', '.drv', '.ax', '.tmp')


def pe_files(paths, exclude=()):
    """(top, file, member) of the PE files under each path, skipping the
    folders named in `exclude` (any case). A .zip's PE files are read in
    it (`member`, the name in the archive; nothing is unpacked): the zip
    is one program."""
    exclude = {e.lower() for e in exclude}
    for path in paths:
        walk = [(os.path.dirname(path), [], [os.path.basename(path)])] if os.path.isfile(path) else os.walk(path)
        for dirpath, dirnames, filenames in walk:
            dirnames[:] = sorted(d for d in dirnames if d.lower() not in exclude)
            for f in sorted(filenames):
                full = os.path.join(dirpath, f)
                top = full if os.path.isfile(path) else path
                if f.lower().endswith(PE_SUFFIXES):
                    yield top, full, None
                elif f.lower().endswith('.zip'):
                    try:
                        with zipfile.ZipFile(full) as z:
                            members = sorted(n for n in z.namelist() if n.lower().endswith(PE_SUFFIXES))
                    except (zipfile.BadZipFile, OSError):
                        continue
                    for member in members:
                        yield full, full, member


def read_pe(path, member):
    if member is None:
        with open(path, 'rb') as fh:
            return fh.read()
    with zipfile.ZipFile(path) as z:
        return z.read(member)


def program_of(top, path):
    """The program a file belongs to: the folder under TOP it is in (one
    level deeper under Program Files and Windows, where each folder is a
    program; a file of its own there is one too)."""
    if top == path:
        return os.path.basename(path)
    rel = os.path.relpath(path, top).replace(os.sep, '/').split('/')
    depth = 2 if rel[0].lower() in ('program files', 'program files (x86)', 'windows', 'winnt') else 1
    return '/'.join(rel[:min(depth, len(rel))]) if len(rel) > depth else '/'.join(rel)


def wants(pe, exports):
    """{(dll, name): (how, ordinal)} of a PE file, how 'import', 'delay'
    or 'string'; an import by ordinal is named as Windows' list names it
    (`#N` when it does not), its ordinal kept."""
    arch = 'x64' if pe.is64 else 'x86'
    out = {}
    for kind, table in (('import', pe.imports()), ('delay', pe.delay_imports())):
        for dll, names in table:
            for name in names:
                ordinal = None
                if name.startswith('#'):
                    ordinal = int(name[1:])
                    name = exports.by_ordinal(arch, dll, ordinal) or name
                out.setdefault((dll.lower(), name), (kind, ordinal))
    for dll, names in looked_up(pe.data, lambda d: exports.names(d, arch)).items():
        for name in names:
            out.setdefault((dll, name), ('string', None))
    return out


def scan(paths, inventory, exports, served, own=(), exclude=()):
    """{(dll, name): {'programs': set, 'how': set, 'files': set}} of what
    the programs want that OTW lacks, for the DLLs OTW serves. A DLL that
    is among the scanned files is loaded from its file (as OTW does),
    unless it is one only the subsystem provides (`own`)."""
    canon = {d.lower(): d for d in served}
    served = set(canon)
    files = list(pe_files(paths, exclude))
    on_disk = {os.path.basename(m or p).lower() for _, p, m in files} - {d + '.dll' for d in own}
    served -= on_disk
    missing = {}
    seen = set()
    for top, path, member in files:
        try:
            pe = Pe(read_pe(path, member))
        except (PeError, struct.error, OSError, ValueError, zipfile.BadZipFile):
            continue
        program = program_of(top, path)
        seen.add(program)
        for (dll, name), (how, ordinal) in wants(pe, exports).items():
            host = (api_set_host(dll) or dll).lower()
            if host not in served and dll not in served:
                continue  # the program's own DLLs, redistributables
            if inventory.implements_ordinal(dll, ordinal, name) if ordinal is not None else inventory.implements(dll, name):
                continue
            host = api_set_host(dll) or dll
            key = (canon.get(host.lower(), host), name)
            entry = missing.setdefault(key, {'programs': set(), 'how': set(), 'files': set()})
            entry['programs'].add(program)
            entry['how'].add(how)
            entry['files'].add(os.path.basename(member or path))
    return missing, seen


# ---------------------------------------------------------------------------
# Commands.

def cmd_implemented(args):
    inv = Inventory.from_root(args.root)
    names = inv.implemented_names()
    if args.doubtful:
        counted, dispatched = inv.doubtful()
        print('# counted, never dispatched (%d)' % len(counted))
        for n in sorted(counted):
            print('count-only %s  %s' % (n, ' '.join(sorted(inv.names[n]['count']))))
        print('# dispatched, never counted (%d)' % len(dispatched))
        for n in sorted(dispatched):
            print('dispatch-only %s  %s' % (n, ' '.join(sorted(inv.names[n]['dispatch']))))
        return
    for n in sorted(names):
        print(n)
    print('# %d implemented' % len(names), file=sys.stderr)


def cmd_has(args):
    inv = Inventory.from_root(args.root)
    status = 0
    for q in args.names:
        dll, _, name = q.rpartition('!')
        ok = inv.implements(dll, name) if dll else name in inv.implemented_names()
        print('%s %s' % ('yes' if ok else 'no ', q))
        status |= 0 if ok else 1
    return status


def cmd_builtin(args):
    served, present = builtin_dlls(args.root)
    for d in served:
        print(d)
    for d in present:
        print('%s  (loads; functions only where a leaf has them)' % d)


# Windows' hosts whose sets keep the prefix rules' answer (#2138): OTW has
# their functions in the DLLs the rules name, not in the host. KERNELBASE
# hosts the registry, security, eventing, version and downlevel sets,
# whose functions OTW serves as ADVAPI32's, VERSION's, SHLWAPI's,
# USER32's and SHELL32's (RegOpenKeyExW, GetFileVersionInfoW, StrStrIW,
# LoadStringW are not KERNEL32's in OTW); ntdll the Rtl and C runtime sets,
# whose RtlMoveMemory, RtlFillMemory and RtlZeroMemory OTW has as
# KERNEL32's.
KEEP_HOSTS = {'kernelbase.dll', 'ntdll.dll'}

# Windows' hosts whose functions OTW serves as another DLL's: Windows
# Storage's (the shell's namespace, ILCreateFromPathW, SHGetKnownFolderPath)
# are SHELL32's.
HOST_AS = {'windows.storage.dll': 'SHELL32.dll'}


def otw_dll(host, served):
    """The DLL OTW serves Windows' DLL `host` as (KERNELBASE's functions
    are KERNEL32's, combase's OLE32's, HOST_AS), or None."""
    if host.lower() in HOST_AS:
        return HOST_AS[host.lower()]
    alias = prefix_host(host)
    if alias:
        return alias
    canon = {d.lower(): d for d in served}
    return canon.get(host.lower())


def measured_rows(lines, served):
    """[(key, OTW's DLL)] for the generated table, sorted: each set of the
    map (`set NAME -> HOST ...` lines of apiset2129.c) whose default host
    OTW serves and the prefix rules do not already give, but those of
    KEEP_HOSTS."""
    rows = {}
    for line in lines:
        m = re.match(r'set (\S+) -> (\S+)', line.strip())
        if not m:
            continue
        name, host = m.groups()
        mine = otw_dll(host, served)
        if mine is None or host.lower() in KEEP_HOSTS or (prefix_host(name) or '').lower() == mine.lower():
            continue
        key = api_set_key(name)
        if rows.get(key, mine) != mine:
            raise SystemExit('two hosts for %s' % key)
        rows[key] = mine
    return sorted(rows.items())


def cmd_api_set_hosts(args):
    served, _ = builtin_dlls(args.root)
    with open(args.raw, encoding='utf-8', errors='replace') as fh:
        rows = measured_rows(fh, served)
    out = ['// Which DLL hosts each Windows API set, as Windows Server 2025 (10.0.26100)',
           '// reports it: read from the running system\'s own API set map by',
           '// scripts/windows-oracle/apiset2129.c on a GitHub Actions Windows runner',
           '// (run %s, #2129). Names of Microsoft Windows\' API sets and DLLs; a' % args.run,
           '// mapping only, no Microsoft file. Generated by `scripts/api-inventory.py',
           '// api-set-hosts` (#2138); do not edit.',
           '',
           '/// The sets whose DLL OTW serves and its prefix rules (`api_set_host`) do',
           '/// not give: each set\'s name in lower case without its last version',
           '/// number (as Windows matches it), sorted, and OTW\'s name of the DLL.',
           'pub(super) const MEASURED: &[(&str, &str)] = &[']
    out += ['    ("%s", "%s"),' % row for row in rows]
    out += ['];', '']
    with open(os.path.join(args.root, API_SET_TABLE), 'w', encoding='utf-8') as fh:
        fh.write('\n'.join(out))
    print('%d sets' % len(rows))


def cmd_scan(args):
    inv = Inventory.from_root(args.root)
    exports = Exports(args.exports)
    served, present = builtin_dlls(args.root)
    missing, programs = scan(args.paths, inv, exports, served + present, subsystem_only(args.root), args.exclude)
    ranked = sorted(missing.items(), key=lambda kv: (-len(kv[1]['programs']), kv[0][0].lower(), kv[0][1]))
    if args.json:
        print(json.dumps([{'dll': k[0], 'name': k[1], 'programs': sorted(v['programs']), 'how': sorted(v['how']),
                           'doubtful': inv.doubtful_name(k[1])} for k, v in ranked], indent=1))
        return
    print('# %d programs, %d missing functions (strong: imported; string: named near the DLL name only)'
          % (len(programs), len(missing)))
    print('# NAME? : OTW has half the evidence for it (implemented --doubtful): check before taking it for missing')
    print('%-5s %-6s %-48s %s' % ('progs', 'how', 'function', 'programs'))
    for (dll, name), v in ranked[:args.top]:
        how = 'import' if v['how'] & {'import', 'delay'} else 'string'
        if v['how'] == {'delay'}:
            how = 'delay'
        mark = '?' if inv.doubtful_name(name) else ''
        print('%-5d %-6s %-48s %s' % (len(v['programs']), how, '%s!%s%s' % (dll, name, mark), ', '.join(sorted(v['programs']))[:160]))


def cmd_windows(args):
    inv = Inventory.from_root(args.root)
    exports = Exports(args.exports)
    served, present = builtin_dlls(args.root)
    wanted = {d.lower() for d in args.dlls}
    print('%-28s %-4s %8s %8s %8s' % ('dll', 'arch', 'windows', 'otw', 'missing'))
    for arch in ([args.arch] if args.arch else exports.archs()):
        totals = [0, 0]
        for dll in served + present:
            if wanted and dll.lower() not in wanted:
                continue
            table = exports.table(arch, dll)
            names = {n for n in (table or {}).values() if n}
            if not names:
                continue
            # (By name, or by the ordinal as 32-bit programs import it.)
            have = {n for o, n in table.items() if n and (inv.implements(dll, n) or inv.implements_ordinal(dll, o))}
            totals[0] += len(names)
            totals[1] += len(have)
            mark = '' if dll in served else '  (loads only)'
            print('%-28s %-4s %8d %8d %8d%s' % (dll, arch, len(names), len(have), len(names) - len(have), mark))
            if args.missing:
                for n in sorted(names - have):
                    print('    %s' % n)
        print('%-28s %-4s %8d %8d %8d' % ('(all)', arch, totals[0], totals[1], totals[0] - totals[1]))


OWN_EXPORTS = 'crates/otw-win32-core/src/win32/system_exports.txt'
OWN_EXPORTS_HEADER = """\
# What OTW's own file of each system DLL it provides exports (#2406,
# `win32::system_files`): per DLL (`[name]`, every DLL OTW provides that
# Windows has in System32), the functions OTW serves of it, as
# `ordinal name` (`ordinal` alone: served by ordinal only). A third word
# is the function's ordinal in the 32-bit DLL where that is another
# (#2421; `-`: the 32-bit DLL has not the function; a first word `-`: the
# 64-bit one has not). The functions are OTW's (`Inventory.serves` of
# scripts/api-inventory.py); their names and ordinals are those of
# Windows' DLLs (scripts/api-inventory/exports/x64 and x86, OTW's own
# measurement, run 51298802261; the x64 list for a DLL with no x86 list).
# No Microsoft file or code.
# Generated by `scripts/api-inventory.py own-exports`; do not edit
# (`own-exports --check` says whether it is what the sources give).
"""


def own_exports(root, exports_dir):
    """The text of OWN_EXPORTS."""
    inv = Inventory.from_root(root)
    exports = Exports(exports_dir)
    served, present = builtin_dlls(root)
    out = [OWN_EXPORTS_HEADER.rstrip('\n')]
    for dll in sorted({d.lower() for d in served + present}):
        table = exports.table('x64', dll)
        if table is None:
            continue
        out.append('[%s]' % dll)
        # (The x64 list again for a DLL with no x86 list of its own.)
        x86 = {name: ordinal for ordinal, name in exports.table('x86', dll).items() if name and in_width(dll, name, 32)}
        table = {ordinal: name for ordinal, name in table.items() if not name or in_width(dll, name, 64)}
        for ordinal in sorted(table):
            name = table[ordinal]
            if name and inv.serves(dll, name):
                narrow = x86.get(name)
                out.append('%d %s' % (ordinal, name) if narrow == ordinal else '%d %s %s' % (ordinal, name, narrow or '-'))
            elif not name and inv.implements_ordinal(dll, ordinal, asked=inv.serves):
                out.append('%d' % ordinal)
        wide = {name for name in table.values() if name}
        for name in sorted(set(x86) - wide, key=lambda name: x86[name]):
            if inv.serves(dll, name):
                out.append('- %s %d' % (name, x86[name]))
    return '\n'.join(out) + '\n'


def cmd_own_exports(args):
    text = own_exports(args.root, args.exports)
    path = os.path.join(args.root, OWN_EXPORTS)
    if args.check:
        with open(path, encoding='utf-8') as fh:
            if fh.read() != text:
                print('%s is not what the sources give: run `scripts/api-inventory.py own-exports`' % OWN_EXPORTS)
                return 1
        print('whole')
        return 0
    with open(path, 'w', encoding='utf-8') as fh:
        fh.write(text)
    print('%d DLLs, %d exports' % (text.count('\n['), sum(1 for line in text.splitlines() if line[:1].isdigit())))


def cmd_import(args):
    for arch, (files, size) in sorted(import_exports(args.artifact, args.out, args.run).items()):
        print('%s: %d files, %d bytes' % (arch, files, size))


def cmd_dump(args):
    served, present = builtin_dlls(args.root)
    os.makedirs(args.out, exist_ok=True)
    files = {f.lower(): f for f in os.listdir(args.system)}
    for dll in served + present:
        if dll.lower() not in files:
            continue
        path = os.path.join(args.system, files[dll.lower()])
        try:
            with open(path, 'rb') as fh:
                table, _ = Pe(fh.read()).exports()
        except (PeError, struct.error, OSError) as e:
            print('%s: %s' % (dll, e), file=sys.stderr)
            continue
        with open(os.path.join(args.out, dll.lower() + '.txt'), 'w', encoding='utf-8', newline='\n') as out:
            for ordinal in sorted(table):
                out.write('%d %s\n' % (ordinal, table[ordinal] or '-'))


# ---------------------------------------------------------------------------
# Self-test.

def build_pe(is64=False, imports=(), delay=(), exports=(), extra=b'', dll_name='t.dll'):
    """A small PE image: one section at RVA 0x1000 holding the tables."""
    sec_rva, step = 0x1000, (8 if is64 else 4)
    body = bytearray(0x40)  # descriptors written later

    def put(b, align=2):
        while len(body) % align:
            body.append(0)
        off = len(body)
        body.extend(b)
        return sec_rva + off

    def names_table(names, base=0):
        rvas = []
        for n in names:
            rvas.append(1 << (63 if is64 else 31) | int(n[1:]) if n.startswith('#') else put(b'\0\0' + n.encode() + b'\0') + base)
        return put(b''.join(struct.pack('<Q' if is64 else '<I', r) for r in rvas + [0]), 8)

    descs = b''
    for dll, names in imports:
        t = names_table(names)
        descs += struct.pack('<IIIII', t, 0, 0, put(dll.encode() + b'\0'), t)
    imp = put(descs + b'\0' * 20, 4) if imports else 0
    ddescs = b''
    for dll, names in delay:
        t = names_table(names)
        ddescs += struct.pack('<8I', 1, put(dll.encode() + b'\0'), 0, t, t, 0, 0, 0)
    dly = put(ddescs + b'\0' * 32, 4) if delay else 0
    exp = 0
    if exports:
        funcs = put(b''.join(struct.pack('<I', 0x1000) for _ in exports), 4)
        nrvas = [put(n.encode() + b'\0') for n in exports]
        names = put(b''.join(struct.pack('<I', r) for r in nrvas), 4)
        ords = put(b''.join(struct.pack('<H', i) for i in range(len(exports))), 2)
        exp = put(struct.pack('<IIHHIIIIIII', 0, 0, 0, 0, put(dll_name.encode() + b'\0'), 1,
                              len(exports), len(exports), funcs, names, ords), 4)
    put(extra)
    while len(body) % 0x200:
        body.append(0)
    opt_size = 240 if is64 else 224
    hdr = bytearray(0x400)
    hdr[0:2] = b'MZ'
    struct.pack_into('<I', hdr, 0x3C, 0x80)
    hdr[0x80:0x84] = b'PE\0\0'
    struct.pack_into('<HHIIIHH', hdr, 0x84, 0x8664 if is64 else 0x14C, 1, 0, 0, 0, opt_size, 0x2102)
    opt = 0x98
    struct.pack_into('<H', hdr, opt, 0x20B if is64 else 0x10B)
    dirs = opt + (112 if is64 else 96)
    if is64:
        struct.pack_into('<Q', hdr, opt + 24, 0x140000000)
        struct.pack_into('<I', hdr, opt + 108, 16)
    else:
        struct.pack_into('<I', hdr, opt + 28, 0x400000)
        struct.pack_into('<I', hdr, opt + 92, 16)
    struct.pack_into('<II', hdr, dirs, exp, 40 if exp else 0)
    struct.pack_into('<II', hdr, dirs + 8, imp, len(descs) + 20 if imp else 0)
    struct.pack_into('<II', hdr, dirs + 13 * 8, dly, 32 if dly else 0)
    sect = opt + opt_size
    struct.pack_into('<8sIIII', hdr, sect, b'.data', len(body), sec_rva, len(body), 0x400)
    return bytes(hdr) + bytes(body)


class SourceTests(unittest.TestCase):
    RUST = '''
pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CreateFileW" | "CreateFileA" => 7,
        "OnlyCounted" => 2,
        "Alias" => "CreateFileW",
        _ => return None,
    })
}
pub fn call(ctx: &Ctx, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    match name {
        "CreateFileW"
        | "CreateFileA" => {
            open(ctx, a)
        }
        "Alias" if a.len() > 1 => helper(a),
        // "Commented" => gone(),
        "OnlyDispatched" => x(),
        "ReturnsZero" => 0,
        "Mime" => "text/plain",
        "has space" => y(),
        "WithConstant" | SOME_CONSTANT => z(),
        _ => None,
    }
}
fn code_args(name: &str) -> &'static [usize] {
    match name { "CodeArg" => &[1], _ => &[] }
}
fn is_x(name: &str) -> bool { match name { "Pred" => true, _ => false } }
fn text() -> bool { let s = "NotAnArm"; s == "NotAnArm" && x == y }
#[cfg(test)]
mod tests {
    fn t() { match n { "TestOnly" => 1, "TestOnly" => go(), _ => 0 }; let c = '}'; }
}
fn oleaut32_ordinal(name: &str) -> Option<u16> { Some(match name { "ByOrdinal" => 2, _ => return None }) }
fn after_tests(name: &str) { match name { "AfterTests" => go(), "Tabled" => go(), _ => {} } }
pub fn arg_count2(name: &str) -> Option<usize> { if name == "Compared" { return Some(5); } None }
fn call2(name: &str) { if name == "Compared" { go() } }
pub const FUNCTIONS: &[(&str, usize)] = &[("Tabled", 4), ("Other", 2)];
pub fn ordinal_name(dll: &str, ordinal: u16) -> Option<&'static str> {
    if !dll.eq_ignore_ascii_case("wsock32.dll") && !dll.eq_ignore_ascii_case("ws2_32.dll") { return None; }
    Some(match ordinal {
        3 => "Tabled",
        7 | 8 => "Missing",
        _ => return None,
    })
}
fn oleaut32_args(ordinal: u16) -> Option<usize> {
    Some(match ordinal {
        2 | 6 => 1,
        10..=12 => 2,
        _ => return None,
    })
}
'''

    def test_arms_are_told_apart(self):
        got = {}
        for name, kind, fn in arms(self.RUST):
            got.setdefault(name, set()).add(kind)
        self.assertEqual(got['CreateFileW'], {'count', 'dispatch'})
        self.assertEqual(got['CreateFileA'], {'count', 'dispatch'})
        self.assertEqual(got['Alias'], {'count', 'dispatch'})
        self.assertEqual(got['OnlyCounted'], {'count'})
        self.assertEqual(got['OnlyDispatched'], {'dispatch'})
        self.assertEqual(got['ReturnsZero'], {'dispatch'})
        self.assertEqual(got['ByOrdinal'], {'count', 'dispatch'})
        self.assertEqual(got['AfterTests'], {'dispatch'})
        self.assertEqual(got['Tabled'], {'count', 'dispatch'})
        self.assertEqual(got['WithConstant'], {'dispatch'})
        self.assertEqual(got['Compared'], {'count', 'dispatch'})
        for absent in ('Mime', 'Commented', 'has space', 'CodeArg', 'Pred', 'NotAnArm', 'TestOnly'):
            self.assertNotIn(absent, got)

    def test_implemented_needs_both(self):
        inv = Inventory((n, k, 'crates/x/src/a.rs') for n, k, _ in arms(self.RUST))
        self.assertEqual(inv.implemented_names(), {'CreateFileW', 'CreateFileA', 'Alias', 'ByOrdinal', 'Tabled', 'Compared'})
        counted, dispatched = inv.doubtful()
        self.assertEqual((counted, dispatched), ({'OnlyCounted', 'Other'}, {'OnlyDispatched', 'ReturnsZero', 'AfterTests', 'WithConstant'}))
        self.assertTrue(inv.implements('api-ms-win-core-file-l1-1-0.dll', 'CreateFileW'))
        inv = Inventory((n, k, 'a.rs') for n, k, _ in arms(self.RUST))
        inv.ordinals = {(d, o): n for d, o, n in ordinal_tables(self.RUST)}
        self.assertTrue(inv.implements('WS2_32.dll', '#3'))
        self.assertTrue(inv.implements_ordinal('wsock32.dll', 3, 'closesocket'))
        self.assertFalse(inv.implements('WS2_32.dll', '#7'))
        self.assertTrue(inv.implements('OLEAUT32.dll', '#11'))
        self.assertFalse(inv.implements('OLEAUT32.dll', '#13'))
        self.assertTrue(inv.implements_ordinal('ws2_32.dll', 99, 'CreateFileW'))  # Windows' name
        self.assertFalse(inv.implements_ordinal('ws2_32.dll', 99))
        self.assertFalse(inv.implements('KERNEL32.dll', 'OnlyCounted'))
        self.assertTrue(inv.doubtful_name('OnlyCounted'))
        self.assertFalse(inv.doubtful_name('CreateFileW'))
        self.assertFalse(inv.doubtful_name('Nowhere'))

    def test_a_counted_w_name_is_called_as_its_base(self):
        inv = Inventory([('RegOpenKeyTransactedW', 'count', 'registry/api.rs'),
                         ('RegOpenKeyTransacted', 'dispatch', 'registry/transactions.rs'),
                         ('LonelyW', 'count', 'a.rs')])
        self.assertTrue(inv.implements('advapi32.dll', 'RegOpenKeyTransactedW'))
        self.assertFalse(inv.implements('advapi32.dll', 'LonelyW'))

    def test_crt_names_are_the_crt_dlls(self):
        inv = Inventory([('strlen', 'count', 'crates/c/src/win32/ucrt.rs'),
                         ('strlen', 'dispatch', 'crates/c/src/win32/ucrt/string.rs'),
                         ('memcpy', 'count', 'crates/c/src/win32/ucrt.rs'),
                         ('memcpy', 'count', 'crates/c/src/win32/nt.rs'),
                         ('memcpy', 'dispatch', 'crates/c/src/win32/nt.rs')])
        self.assertTrue(inv.implements('api-ms-win-crt-string-l1-1-0.dll', 'strlen'))
        self.assertTrue(inv.implements('msvcrt.dll', '_o_strlen'))
        self.assertTrue(inv.implements('MSVCR120.dll', 'strlen'))
        self.assertFalse(inv.implements('ntdll.dll', 'strlen'))
        self.assertTrue(inv.implements('ntdll.dll', 'memcpy'))

    def counted(self, source):
        return {name for name, kind, _ in arms(source) if kind == 'count'}

    def test_a_table_the_count_is_read_through_counts(self):
        # `smallapi/shlwapi_path.rs` (#2476): the A functions by their W ones.
        self.assertEqual(self.counted('''
fn via_wide(name: &str) -> Option<(&'static str, &'static [Arg], bool)> {
    Some(match name {
        "PathAppendA" => ("PathAppendW", &[InOut, In], false),
        "PathGone" => return None,
        _ => return None,
    })
}
fn joined(name: &str) -> &'static [usize] { match name { "Joined" => &[1], _ => &[] } }
fn other(name: &str) -> bool { matches!(name, "NotAsked") }
pub fn arg_count(name: &str) -> Option<usize> {
    if let Some((_, kinds, _)) = via_wide(name) { return Some(kinds.len() + joined(name).len()); }
    if module::other(name) { return None; }
    None
}'''), {'PathAppendA'})

    def test_a_condition_in_a_counting_function_counts(self):
        self.assertEqual(self.counted('''
const NAMES: &[&str] = &["Listed", "Sorted"];
const ONLY_X64: &[&str] = &["Refused"];
const SIX: [&str; 1] = ["InArray"];
pub fn arg_count(name: &str) -> Option<usize> {
    if ONLY_X64.contains(&name) { return None; }
    if matches!(name, "RefusedToo") { return None; }
    if !matches!(name, "Negated") { return None; }
    if NAMES.binary_search(&name).is_ok() || SIX.contains(&name) { return Some(1); }
    matches!(name, "ReadFileEx" | "WriteFileEx").then_some(5)
}
fn call(name: &str) -> bool { matches!(name, "Predicate") }
'''), {'Listed', 'Sorted', 'InArray', 'ReadFileEx', 'WriteFileEx'})

    def test_an_arm_with_its_dll_counts(self):
        self.assertEqual(self.counted('''
pub fn arg_count(dll: &str, name: &str) -> Option<usize> {
    match (dll, name) {
        ("crypt32.dll", "CryptRegisterOIDFunction") => Some(5),
        ("wintrust.dll", "WintrustA" | "WintrustB") => Some(1),
        ("wintrust.dll", "Lacking") => None,
        _ => None,
    }
}'''), {'CryptRegisterOIDFunction', 'WintrustA', 'WintrustB'})

    def test_a_prefix_a_table_takes_off_is_a_name_too(self):
        self.assertEqual(self.counted('''
fn function(name: &str) -> Option<&'static str> {
    Some(match name.strip_prefix("Etw").unwrap_or(name) { "EventWrite" => "EventWrite", _ => return None })
}
pub fn arg_count(name: &str) -> Option<usize> { function(name).map(|_| 5) }
'''), {'EventWrite', 'EtwEventWrite'})

    def test_a_counted_name_is_served_and_only_for_its_files_dlls(self):
        inv = Inventory([('GetPriorityClass', 'count', 'crates/c/src/win32/procs/priority.rs'),
                         ('RegOpenKeyExW', 'count', 'crates/c/src/win32/registry/api.rs'),
                         ('RegOpenKeyExW', 'dispatch', 'crates/c/src/win32/registry/api.rs'),
                         ('TextOutA', 'count', 'crates/c/src/win32/gdi/api.rs'),
                         ('TextOutW', 'count', 'crates/c/src/win32/unicode.rs')])
        inv.wraps = {'TextOutW': 'TextOutA'}
        inv.families = [(re.compile('_w?spawn[lv]p?e?'), frozenset(['ucrtbase', 'msvcrt']), 'crates/c/src/win32/ucrt/process.rs')]
        self.assertTrue(inv.serves('KERNEL32.dll', 'GetPriorityClass'))
        self.assertFalse(inv.implements('KERNEL32.dll', 'GetPriorityClass'))
        self.assertTrue(inv.implements('ADVAPI32.dll', 'RegOpenKeyExW'))
        self.assertTrue(inv.implements('api-ms-win-core-registry-l1-1-0.dll', 'RegOpenKeyExW'))
        self.assertFalse(inv.serves('kernelbase.dll', 'RegOpenKeyExW'))
        self.assertTrue(inv.serves('gdi32.dll', 'TextOutW'))
        self.assertFalse(inv.serves('gdi32full.dll', 'TextOutW'))
        self.assertTrue(inv.serves('ucrtbase.dll', '_o__wspawnvpe'))
        self.assertFalse(inv.serves('ntdll.dll', '_wspawnvpe'))
        self.assertFalse(inv.serves('ucrtbase.dll', '_wspawnvx'))

    def test_a_function_exported_from_another_dll_too_is_served_there(self):
        inv = Inventory([('RegOpenKeyExW', 'count', 'crates/c/src/win32/registry/api.rs'),
                         ('RegCopyTreeW', 'count', 'crates/c/src/win32/registry/api.rs'),
                         ('CharNextA', 'count', 'crates/c/src/win32/user/api.rs'),
                         ('ScriptShape', 'count', 'crates/c/src/win32/usp10.rs'),
                         ('TextOutA', 'count', 'crates/c/src/win32/gdi/api.rs')])
        inv.also = also_exported('''
const WHOLE: &[(&str, &str)] = &[("gdi32full.dll", "GDI32.dll")];
const ALSO: &[(&str, &str, &[&str])] = &[
    // The registry's.
    ("kernel32.dll", "ADVAPI32.dll", &[
        "RegOpenKeyExW", "RegLacking",
    ]),
    ("kernelbase.dll", "USER32.dll", &["CharNextA"]),
    ("gdi32.dll", "USP10.dll", &["ScriptShape"]),
];
''')
        self.assertEqual(inv.also, ({'gdi32full': 'GDI32.dll'}, {
            ('kernel32', 'RegOpenKeyExW'): 'ADVAPI32.dll', ('kernel32', 'RegLacking'): 'ADVAPI32.dll',
            ('kernelbase', 'CharNextA'): 'USER32.dll', ('gdi32', 'ScriptShape'): 'USP10.dll'}))
        self.assertTrue(inv.serves('KERNEL32.DLL', 'RegOpenKeyExW'))
        self.assertFalse(inv.serves('kernel32.dll', 'RegLacking'), 'a row is no function')
        self.assertFalse(inv.serves('kernel32.dll', 'RegCopyTreeW'), "ADVAPI32's alone")
        self.assertFalse(inv.serves('kernelbase.dll', 'RegOpenKeyExW'), "KERNEL32's row is not KERNELBASE's")
        self.assertTrue(inv.serves('kernelbase.dll', 'CharNextA'))
        self.assertFalse(inv.serves('kernel32.dll', 'CharNextA'))
        self.assertTrue(inv.serves('api-ms-win-core-string-l2-1-0.dll', 'CharNextA'), "a core set is KERNELBASE's")
        self.assertTrue(inv.serves('gdi32.dll', 'ScriptShape'))
        self.assertTrue(inv.serves('gdi32full.dll', 'TextOutA'), "a whole DLL's names")
        self.assertTrue(inv.serves('gdi32full.dll', 'ScriptShape'), "and what its DLL has of another")
        self.assertFalse(inv.serves('gdi32full.dll', 'CharNextA'))

    def test_a_function_of_one_width_is_in_that_widths_file_alone(self):
        lines = own_exports(ROOT, EXPORTS).split('\n[ucrtbase.dll]\n')[1].split('\n[')[0].splitlines()
        rows = {words[1]: (words[0], words[2] if len(words) > 2 else words[0]) for words in map(str.split, lines) if len(words) > 1}
        for (_, name), width in ALSO_ONE_WIDTH.items():
            self.assertEqual([ordinal != '-' for ordinal in rows[name]], [width == 64, width == 32], name)
        self.assertNotIn('-', rows['_CxxThrowException'], 'of both widths')
        # Each is a row of also_exported.rs still.
        self.assertLessEqual(set(ALSO_ONE_WIDTH), set(Inventory.from_root(ROOT).also[1]))

    def test_an_ordinal_with_a_name_for_people_is_served_by_the_ordinal(self):
        self.assertEqual(list(ordinal_tables('''
fn ordinal_name(dll: &str, ordinal: u16) -> Option<&'static str> {
    if !dll.eq_ignore_ascii_case("uxtheme.dll") { return None; }
    Some(match ordinal {
        104 => "#104 RefreshImmersiveColorPolicyState",
        _ => return None,
    })
}''')), [('uxtheme', 104, None)])

    def test_every_family_is_in_the_sources(self):
        # A renamed function would take its names out of the list unseen.
        families = Inventory.from_root(ROOT).families
        self.assertEqual(sorted(names.pattern for names, _, _ in families), sorted(row[3].pattern for row in FAMILIES))

    def test_api_set_host_is_the_cores(self):
        # As crates/otw-win32-core/src/win32/mod.rs answers.
        self.assertEqual(api_set_host('api-ms-win-crt-runtime-l1-1-0.dll'), 'ucrtbase.dll')
        self.assertEqual(api_set_host('API-MS-WIN-CORE-SYNCH-L1-2-0.DLL'), 'KERNEL32.dll')
        self.assertEqual(api_set_host('api-ms-win-security-base-l1-1-0.dll'), 'ADVAPI32.dll')
        self.assertEqual(api_set_host('api-ms-win-downlevel-shlwapi-l1-1-0.dll'), 'SHLWAPI.dll')
        self.assertEqual(api_set_host('api-ms-win-downlevel-normaliz-l1-1-0.dll'), 'KERNEL32.dll')
        self.assertEqual(api_set_host('ext-ms-win-ntuser-window-l1-1-0.dll'), 'USER32.dll')
        # The measured hosts (#2138).
        self.assertEqual(api_set_host('api-ms-win-shcore-scaling-l1-1-1.dll'), 'SHCORE.dll')
        self.assertEqual(api_set_host('EXT-MS-WIN-UXTHEME-THEMES-L1-1-0'), 'UxTheme.dll')
        self.assertEqual(api_set_host('ext-ms-win-uxtheme-themes-l1-2-0.dll'), 'KERNEL32.dll')
        self.assertEqual(api_set_host('ext-ms-win-shell-comctl32-init-l1-1-0.dll'), 'COMCTL32.dll')
        self.assertEqual(prefix_host('ext-ms-win-shell-comctl32-init-l1-1-0.dll'), 'SHELL32.dll')
        self.assertEqual(api_set_host('kernelbase.dll'), 'KERNEL32.dll')
        self.assertEqual(api_set_host('combase.dll'), 'OLE32.dll')
        self.assertIsNone(api_set_host('user32.dll'))

    def test_measured_rows_skip_what_the_rules_give_and_kept_hosts(self):
        lines = ['apiset2129 x64 schema 6 count 4', 'set ext-ms-win-uxtheme-themes-l1-1-3 -> uxtheme.dll',
                 'set api-ms-win-core-registry-l1-1-2 -> kernelbase.dll', 'set ext-ms-win-ntuser-window-l1-1-4 -> user32.dll',
                 'set ext-ms-win-shell32-shellfolders-l1-1-1 -> windows.storage.dll', 'set ext-ms-win-foo-l1-1-0 -> foo.dll',
                 'set ext-ms-win-none-l1-1-0 -> (none)']
        self.assertEqual(measured_rows(lines, ['UxTheme.dll', 'USER32.dll']),
                         [('ext-ms-win-shell32-shellfolders-l1-1', 'SHELL32.dll'), ('ext-ms-win-uxtheme-themes-l1-1', 'UxTheme.dll')])

    def test_the_repository_is_read(self):
        inv = Inventory.from_root(ROOT)
        for name in ('CreateFileW', 'GetProcAddress', 'NtClose', 'RegOpenKeyExW', 'CreateWindowExW', 'GdipCreateBitmapFromScan0'):
            self.assertIn(name, inv.implemented_names(), name)
        served, present = builtin_dlls(ROOT)
        self.assertIn('KERNEL32.dll', served)
        self.assertIn('ntdll.dll', served)
        self.assertIn('ddraw.dll', present)
        self.assertIn('kernel32', subsystem_only(ROOT))
        self.assertNotIn('urlmon', subsystem_only(ROOT))
        # OpenGL's names read by their parts.
        self.assertIn('glColor3f', inv.implemented_names())
        self.assertNotIn('glColor2f', inv.implemented_names())


class PeTests(unittest.TestCase):
    def test_imports_32_and_64(self):
        for is64 in (False, True):
            pe = Pe(build_pe(is64, imports=[('KERNEL32.dll', ['CreateFileW', '#17']), ('USER32.dll', ['MessageBoxW'])]))
            self.assertEqual(pe.is64, is64)
            self.assertEqual(pe.imports(), [('KERNEL32.dll', ['CreateFileW', '#17']), ('USER32.dll', ['MessageBoxW'])])
            self.assertEqual(pe.delay_imports(), [])

    def test_delay_imports(self):
        pe = Pe(build_pe(True, delay=[('dwmapi.dll', ['DwmFlush', '#5'])]))
        self.assertEqual(pe.delay_imports(), [('dwmapi.dll', ['DwmFlush', '#5'])])

    def test_exports(self):
        pe = Pe(build_pe(False, exports=['Alpha', 'Beta'], dll_name='x.dll'))
        self.assertEqual(pe.exports(), ({1: 'Alpha', 2: 'Beta'}, 'x.dll'))
        self.assertTrue(pe.is_dll)

    def test_not_a_pe(self):
        with self.assertRaises(PeError):
            Pe(b'MZ' + b'\0' * 100)
        with self.assertRaises(PeError):
            Pe(b'\x7fELF' + b'\0' * 100)

    def test_strings_near_a_dll_name(self):
        extra = (b'\0kernel32.dll\0SetThreadDescription\0NotAnExport\0\0'
                 + 'dwmapi.dll'.encode('utf-16-le') + b'\0\0DwmFlush\0' + b'\0' * 5000 + b'FarAway\0')
        names = {'kernel32.dll': {'SetThreadDescription', 'FarAway'}, 'dwmapi.dll': {'DwmFlush'}}
        found = looked_up(Pe(build_pe(False, extra=extra)).data, names.get)
        self.assertEqual(dict(found), {'kernel32.dll': {'SetThreadDescription'}, 'dwmapi.dll': {'DwmFlush'}})

    def test_wants_resolves_ordinals_and_keeps_imports_first(self, tmp=None):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            os.makedirs(os.path.join(d, 'x86'))
            with open(os.path.join(d, 'x86', 'ws2_32.dll.txt'), 'w') as fh:
                fh.write('3 closesocket\n23 socket\n500 -\n')
            exports = Exports(d)
            self.assertEqual(exports.names('WS2_32.dll', 'x86'), {'closesocket', 'socket'})
            pe = Pe(build_pe(False, imports=[('WS2_32.dll', ['#23', '#999'])], extra=b'\0ws2_32.dll\0closesocket\0socket\0'))
            self.assertEqual(wants(pe, exports), {('ws2_32.dll', 'socket'): ('import', 23), ('ws2_32.dll', '#999'): ('import', 999),
                                                  ('ws2_32.dll', 'closesocket'): ('string', None)})

    def test_programs_are_folders(self):
        top = os.path.join('C')
        self.assertEqual(program_of(top, os.path.join(top, 'Program Files', 'Mozilla Firefox', 'a', 'x.dll')), 'Program Files/Mozilla Firefox')
        self.assertEqual(program_of(top, os.path.join(top, 'IrfanView', 'Plugins', 'p.dll')), 'IrfanView')
        self.assertEqual(program_of(top, os.path.join(top, 'WINDOWS', 'NOTEPAD.EXE')), 'WINDOWS/NOTEPAD.EXE')
        self.assertEqual(program_of(top, os.path.join(top, 'setup.exe')), 'setup.exe')
        self.assertEqual(program_of('x.exe', 'x.exe'), 'x.exe')

    def test_a_zip_is_read_in_place(self):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            os.makedirs(os.path.join(d, 'tree', 'App'))
            with open(os.path.join(d, 'tree', 'App', 'a.exe'), 'wb') as fh:
                fh.write(build_pe(True, imports=[('KERNEL32.dll', ['NoSuchFunctionAnywhere'])]))
            with zipfile.ZipFile(os.path.join(d, 'tree', 'pack.zip'), 'w') as z:
                z.writestr('bin/b.dll', build_pe(True, imports=[('kernel32.dll', ['NoSuchFunctionAnywhere', 'CreateFileW'])]))
                z.writestr('readme.txt', 'x')
            files = list(pe_files([os.path.join(d, 'tree')]))
            self.assertEqual([(os.path.basename(p), m) for _, p, m in files], [('pack.zip', 'bin/b.dll'), ('a.exe', None)])
            inv = Inventory([('CreateFileW', 'count', 'a.rs'), ('CreateFileW', 'dispatch', 'a.rs')])
            missing, programs = scan([os.path.join(d, 'tree')], inv, Exports(None), ['KERNEL32.dll'])
            self.assertEqual(programs, {'App', 'pack.zip'})
            self.assertEqual(list(missing), [('KERNEL32.dll', 'NoSuchFunctionAnywhere')])
            self.assertEqual(missing[('KERNEL32.dll', 'NoSuchFunctionAnywhere')]['programs'], {'App', 'pack.zip'})


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('--root', default=ROOT)
    ap.add_argument('--self-test', action='store_true')
    sub = ap.add_subparsers(dest='cmd')
    p = sub.add_parser('implemented')
    p.add_argument('--doubtful', action='store_true')
    p = sub.add_parser('has')
    p.add_argument('names', nargs='+')
    sub.add_parser('builtin-dlls')
    p = sub.add_parser('scan')
    p.add_argument('paths', nargs='+')
    p.add_argument('--exports', default=EXPORTS)
    p.add_argument('--top', type=int, default=100)
    p.add_argument('--exclude', action='append', default=[], metavar='FOLDER', help='skip folders of this name')
    p.add_argument('--json', action='store_true')
    p = sub.add_parser('windows')
    p.add_argument('dlls', nargs='*')
    p.add_argument('--exports', default=EXPORTS)
    p.add_argument('--arch', choices=('x64', 'x86'))
    p.add_argument('--missing', action='store_true')
    p = sub.add_parser('own-exports')
    p.add_argument('--exports', default=EXPORTS)
    p.add_argument('--check', action='store_true')
    p = sub.add_parser('dump-exports')
    p.add_argument('--out', required=True)
    p.add_argument('system')
    p = sub.add_parser('import-exports')
    p.add_argument('--run', required=True, help='the GitHub Actions run the artifact is from')
    p.add_argument('--out', default=EXPORTS)
    p.add_argument('artifact')
    p = sub.add_parser('api-set-hosts')
    p.add_argument('--run', required=True, help='the GitHub Actions run the output is from')
    p.add_argument('raw', help="apiset2129.c's output")
    args = ap.parse_args()
    if args.self_test:
        unittest.main(module=__name__, argv=[sys.argv[0], '-v'], exit=True)
    handler = {'implemented': cmd_implemented, 'has': cmd_has, 'builtin-dlls': cmd_builtin, 'scan': cmd_scan,
               'windows': cmd_windows, 'dump-exports': cmd_dump, 'import-exports': cmd_import,
               'api-set-hosts': cmd_api_set_hosts, 'own-exports': cmd_own_exports}.get(args.cmd)
    if handler is None:
        ap.print_help()
        return 2
    return handler(args) or 0


if __name__ == '__main__':
    sys.exit(main())
