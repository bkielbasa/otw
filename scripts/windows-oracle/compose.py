#!/usr/bin/env python3
"""Record what real Windows composes and decomposes when it converts text
(#838): WideCharToMultiByte's WC_COMPOSITECHECK and MultiByteToWideChar's
MB_COMPOSITE. Runs on Windows only (ctypes, no build), in the
windows-oracle workflow (windows-oracle.yml and README.md here):

    python scripts/windows-oracle/compose.py OUT_DIR

It writes OUT_DIR/compose.txt:

    N mmmm                 a unit WC_COMPOSITECHECK | WC_DISCARDNS drops
                           after '1', after 'a' and after U+3042 (a
                           nonspacing mark); "N mmmm 1 a k" with 0/1 each
                           where the three differ
    C bbbb mmmm uuuu cps   the base bbbb and the mark mmmm (every BMP base
                           with every N mark) become one character with
                           WC_COMPOSITECHECK: uuuu, as read back from the
                           code pages that have it ("----" when none of
                           CODE_PAGES has it)
    P cp count             how many pairs code page cp composed, and
    P cp +bbbb mmmm / -bbbb mmmm   those it composed and 1252 did not, or
                           the other way round
    D uuuu : units cps     MultiByteToWideChar with MB_COMPOSITE of the
                           character uuuu (in the code pages that have it)
                           gives units, not uuuu
    U count                how many BMP characters UTF-8 with MB_COMPOSITE
                           gives differently, then "U uuuu : units" each
    B base mark fit/exact...  each C pair in the code pages OTW has
                           (OTW_CODE_PAGES, in that order): the bytes with
                           best fits and with WC_NO_BEST_FIT_CHARS, "!"
                           after them when the default character was used
    T name : units         a text of the F lines; M name cp : bytes
    F wc-name[-nobestfit] cp flags : bytes used=   WideCharToMultiByte of
                           T's text with those flags (hex), '#' the
                           default character
    F mb-name cp flags : units   MultiByteToWideChar of M's bytes; -size
                           with no buffer, -roomN with room for N units
                           (what it returned, the error, the buffer),
                           -nul through a terminator (length -1),
                           -plainroomN with room for N units, too few,
                           and no MB_COMPOSITE (flags 0 and 8; the buffer
                           CCCC before the call; #935)
    G bbbb mmmm : units    FoldStringW(MAP_PRECOMPOSED) of each C pair,
                           and "G text units : units | composite units"
                           (MAP_COMPOSITE) of a few texts (#935: it
                           composes by another table than
                           WC_COMPOSITECHECK, so it does not tell what the
                           "----" pairs become)

and OUT_DIR/compose-meta.txt (which Windows, which run).
"""

import array
import ctypes
import datetime
import os
import platform
import sys
import winreg
from ctypes import wintypes

kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
kernel32.WideCharToMultiByte.argtypes = [wintypes.UINT, wintypes.DWORD, ctypes.c_void_p, ctypes.c_int,
                                         ctypes.c_void_p, ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p]
kernel32.WideCharToMultiByte.restype = ctypes.c_int
kernel32.MultiByteToWideChar.argtypes = [wintypes.UINT, wintypes.DWORD, ctypes.c_void_p, ctypes.c_int,
                                         ctypes.c_void_p, ctypes.c_int]
kernel32.MultiByteToWideChar.restype = ctypes.c_int

WC_DISCARDNS = 0x10
WC_SEPCHARS = 0x20
WC_DEFAULTCHAR = 0x40
WC_COMPOSITECHECK = 0x200
WC_NO_BEST_FIT_CHARS = 0x400
MB_PRECOMPOSED = 1
MB_COMPOSITE = 2
MB_USEGLYPHCHARS = 4
MB_ERR_INVALID_CHARS = 8
CP_UTF8 = 65001

# The code pages a composed character is looked for in, and decomposed from.
CODE_PAGES = [1252, 1250, 1251, 1253, 1254, 1255, 1256, 1257, 1258, 874, 437, 850, 852, 866, 737, 775, 855, 857, 860, 861,
              862, 863, 864, 865, 869, 932, 936, 949, 950, 1361, 28591, 28592, 28595, 28597, 10000, 10006, 10007, 10029]
SEPARATOR = 1
OTW_CODE_PAGES = [1250, 1251, 1252, 437, 850, 852, 866]
BMP = [u for u in range(2, 0x10000) if not 0xD800 <= u <= 0xDFFF]


def to_mb(code_page, flags, units, default=b"#"):
    """(bytes, used) or (None, error)."""
    source = (ctypes.c_uint16 * len(units))(*units)
    out = (ctypes.c_uint8 * (4 * len(units) + 16))()
    used = wintypes.BOOL(7)
    count = kernel32.WideCharToMultiByte(code_page, flags, source, len(units), out, len(out), default,
                                         ctypes.byref(used) if default is not None else None)
    if count == 0:
        return None, ctypes.get_last_error()
    return bytes(out[:count]), used.value


def to_wide(code_page, flags, data, room=None):
    """The units, or the error (an int); with `room` 0 the size asked for."""
    out = (ctypes.c_uint16 * (4 * len(data) + 16))()
    count = kernel32.MultiByteToWideChar(code_page, flags, data, len(data), out, len(out) if room is None else room)
    if count == 0:
        return f"error {ctypes.get_last_error()}" if room == 0 else ctypes.get_last_error()
    return count if room == 0 else list(out[:count])


def hexes(units):
    return " ".join(f"{u:04x}" for u in units) if isinstance(units, list) else f"!{units}"


def show(result):
    data, used = result
    return f"!{used}" if data is None else f"{data.hex() or '-'} used={used}"


ALONE = {}


def alone(code_page, unit):
    """The unit's bytes there on its own (no best fits)."""
    key = (code_page, unit)
    if key not in ALONE:
        ALONE[key] = to_mb(code_page, WC_NO_BEST_FIT_CHARS, [unit])[0]
    return ALONE[key]


TRIPLES = array.array("H", [v for base in BMP for v in (base, 0, SEPARATOR)])


def composed_bases(code_page, mark):
    """The BMP bases that with `mark` after them do not convert as the
    two on their own in `code_page` (WC_COMPOSITECHECK, no best fits):
    one call for all of them, a control character between; None if the
    answer cannot be taken apart."""
    TRIPLES[1::3] = array.array("H", [mark]) * len(BMP)
    source = (ctypes.c_uint16 * len(TRIPLES)).from_buffer(TRIPLES)
    out = (ctypes.c_uint8 * (4 * len(TRIPLES)))()
    used = wintypes.BOOL(0)
    count = kernel32.WideCharToMultiByte(code_page, WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS, source, len(TRIPLES), out, len(out),
                                         b"#", ctypes.byref(used))
    del source
    if count == 0:
        return None
    # A double-byte character's second byte is never 0x01.
    parts = bytes(out[:count]).split(bytes([SEPARATOR]))
    if len(parts) != len(BMP) + 1 or parts[-1]:
        return None
    mark_alone = alone(code_page, mark)
    return {base for base, part in zip(BMP, parts) if part != alone(code_page, base) + mark_alone}


def composed_one(code_page, base, mark):
    """The same of one base, asked alone."""
    both, _ = to_mb(code_page, WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS, [base, mark])
    return both is not None and both != alone(code_page, base) + alone(code_page, mark)


def registry(name):
    try:
        with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion") as key:
            return str(winreg.QueryValueEx(key, name)[0])
    except OSError:
        return "-"


def main():
    out_dir = sys.argv[1]
    os.makedirs(out_dir, exist_ok=True)
    lines = ["# What Windows composes (WC_COMPOSITECHECK) and decomposes (MB_COMPOSITE); see compose.py"]
    code_pages = [cp for cp in CODE_PAGES if kernel32.IsValidCodePage(cp)]
    lines.append("# code pages: " + " ".join(map(str, code_pages)))

    # N: the nonspacing marks.
    drop = WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS | WC_DISCARDNS
    marks = []
    for unit in BMP:
        got = []
        for base in (0x31, 0x61, 0x3042):
            data, _ = to_mb(1252, drop, [base, unit, 0x78])
            got.append(int(data == alone(1252, base) + b"x"))
        if any(got):
            marks.append(unit)
            lines.append(f"N {unit:04x}" if all(got) else f"N {unit:04x} {got[0]} {got[1]} {got[2]}")
    print(f"marks: {len(marks)}", flush=True)

    # C: what composes, in 1252; then which character.
    pairs = []
    failed = []
    for mark in marks:
        bases = composed_bases(1252, mark)
        if bases is None:
            failed.append(mark)
            bases = {base for base in BMP if composed_one(1252, base, mark)}
        # Each one asked again on its own.
        for base in sorted(bases):
            if composed_one(1252, base, mark):
                pairs.append((base, mark))
            else:
                lines.append(f"# C {base:04x} {mark:04x}: composed in the long call only")
    lines.append("# marks asked base by base: " + (" ".join(f"{m:04x}" for m in failed) or "none"))
    print(f"pairs: {len(pairs)}", flush=True)
    for base, mark in pairs:
        found = {}
        for cp in code_pages:
            data, used = to_mb(cp, WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS, [base, mark])
            if data is None or used:
                continue
            back = to_wide(cp, 0, data)
            if isinstance(back, list) and len(back) == 1:
                found.setdefault(back[0], []).append(cp)
        if found:
            text = " ; ".join(f"{unit:04x} {','.join(map(str, cps))}" for unit, cps in sorted(found.items()))
        else:
            text = "----"
        lines.append(f"C {base:04x} {mark:04x} {text}")

    # G: FoldStringW(MAP_PRECOMPOSED) of each pair (#935): the character
    # of a pair no code page has, if it composes from the same table.
    kernel32.FoldStringW.argtypes = [wintypes.DWORD, ctypes.c_void_p, ctypes.c_int, ctypes.c_void_p, ctypes.c_int]
    kernel32.FoldStringW.restype = ctypes.c_int

    def fold(units, flags=0x20):
        source = (ctypes.c_uint16 * len(units))(*units)
        out = (ctypes.c_uint16 * (4 * len(units) + 16))()
        count = kernel32.FoldStringW(flags, source, len(units), out, len(out))
        return list(out[:count]) if count else ctypes.get_last_error()

    for base, mark in pairs:
        lines.append(f"G {base:04x} {mark:04x} : {hexes(fold([base, mark]))}")
    # A second mark, and three characters that compose in turn.
    for units in ([0x61, 0x302, 0x301], [0x61, 0x301, 0x302], [0x65, 0x331, 0x301], [0x41, 0x30A], [0x212B], [0x6F, 0x338], [0x3B1, 0x301],
                  [0x304B, 0x3099], [0xFF76, 0xFF9E], [0x301, 0x65], [0x47, 0x335], [0x1100, 0x1161], [0x1100, 0x1161, 0x11A8]):
        lines.append(f"G text {hexes(units)} : {hexes(fold(units))} | composite {hexes(fold(units, 0x40))}")

    # B: each pair in the code pages OTW has, with best fits and without.
    for base, mark in pairs:
        got = []
        for cp in OTW_CODE_PAGES:
            fit, fit_used = to_mb(cp, WC_COMPOSITECHECK, [base, mark])
            exact, exact_used = to_mb(cp, WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS, [base, mark])
            got.append(f"{fit.hex()}{'!' if fit_used else ''}/{exact.hex()}{'!' if exact_used else ''}")
        lines.append(f"B {base:04x} {mark:04x} " + " ".join(got))
    # X: code pages that have every character, if they take the flag.
    for cp in (54936, 65000, 20127, 50220, 51932, 52936, 1200, 1201, 12000):
        for units in ([0x47, 0x335], [0x65, 0x301], [0x61, 0x323], [0xC2, 0x323]):
            lines.append(f"X {cp} {hexes(units)} : {show(to_mb(cp, WC_COMPOSITECHECK, units, None))}")

    # P: the same pairs in other code pages.
    known = set(pairs)
    for cp in (1251, 1258, 437, 932):
        if cp not in code_pages:
            continue
        there = set()
        unknown = 0
        for mark in marks:
            bases = composed_bases(cp, mark)
            if bases is None:
                unknown += 1
                continue
            there |= {(base, mark) for base in bases if composed_one(cp, base, mark)}
        lines.append(f"P {cp} {len(there)} marks-not-told {unknown}")
        for base, mark in sorted(there - known):
            lines.append(f"P {cp} +{base:04x} {mark:04x}")
        for base, mark in sorted(known - there):
            if unknown == 0:
                lines.append(f"P {cp} -{base:04x} {mark:04x}")
        print(f"P {cp}", flush=True)

    # D: MB_COMPOSITE of every character of each code page.
    decomposed = {}
    for cp in code_pages:
        for unit in BMP:
            data, used = to_mb(cp, WC_NO_BEST_FIT_CHARS, [unit])
            if data is None or used:
                continue
            plain = to_wide(cp, 0, data)
            if plain != [unit]:
                continue
            got = to_wide(cp, MB_COMPOSITE, data)
            if got != plain:
                decomposed.setdefault(unit, {}).setdefault(hexes(got), []).append(cp)
        print(f"D {cp}", flush=True)
    for unit in sorted(decomposed):
        text = " ; ".join(f"{units} {','.join(map(str, cps))}" for units, cps in sorted(decomposed[unit].items()))
        lines.append(f"D {unit:04x} : {text}")

    # U: UTF-8 with MB_COMPOSITE.
    different = []
    for unit in BMP:
        data = chr(unit).encode("utf-8")
        got = to_wide(CP_UTF8, MB_COMPOSITE, data)
        if got != [unit]:
            different.append(f"U {unit:04x} : {hexes(got)}")
    lines.append(f"U {len(different)}")
    lines += different[:2000]

    # F: single calls.
    cc, nbf = WC_COMPOSITECHECK, WC_NO_BEST_FIT_CHARS
    texts = {
        "qacute": [0x71, 0x301, 0x78], "eacute": [0x65, 0x301, 0x78], "ibreve": [0x438, 0x306, 0x78], "zdot": [0x7A, 0x307, 0x78],
        "two": [0x65, 0x301, 0x302, 0x78], "lone": [0x301, 0x78],
        "pair-mark": [0xD83D, 0xDE00, 0x301, 0x78], "high-mark": [0xD83D, 0x301, 0x78], "low-mark": [0xDE00, 0x301, 0x78],
        "pair-two": [0xD83D, 0xDE00, 0x301, 0x302, 0x78], "pair": [0xD83D, 0xDE00, 0x78],
        "ka-voiced": [0x304B, 0x3099, 0x78], "ha-semi": [0x306F, 0x309A, 0x78], "a-voiced": [0x61, 0x3099, 0x78],
        "alef-madda": [0x627, 0x653, 0x78], "bet-dagesh": [0x5D1, 0x5BC, 0x78], "a-ring-enclosing": [0x61, 0x20DD, 0x78],
        "a-arrow": [0x61, 0x20D7, 0x78], "deva": [0x928, 0x93C, 0x78], "o-horn": [0x6F, 0x31B, 0x78], "a-below": [0x61, 0x323, 0x302, 0x78],
        "greek": [0x3B1, 0x301, 0x78], "greek-tonos": [0x3B1, 0x384, 0x78], "spacing-acute": [0x65, 0xB4, 0x78],
        "kelvin": [0x41, 0x30A, 0x78], "angstrom-sign": [0x212B, 0x78], "mark-ctl": [0x1, 0x301, 0x78], "space-mark": [0x20, 0x301, 0x78],
        "nbsp-mark": [0xA0, 0x308, 0x78],
        # A mark that composes after one that does not, and the other way; three that compose in turn.
        "skip": [0x65, 0x331, 0x301, 0x78], "skip-enclosing": [0x65, 0x20DD, 0x301, 0x78], "then-skip": [0x65, 0x301, 0x331, 0x78],
        "chain": [0x61, 0x302, 0x323, 0x78], "o-slash": [0x6F, 0x338, 0x78], "o-slash-acute": [0x6F, 0x338, 0x301, 0x78],
        "mark-mark": [0x301, 0x65, 0x301, 0x78], "end": [0x65, 0x301], "end-lone": [0x65, 0x331], "nul-mark": [0x0, 0x301, 0x78],
    }
    for name, units in texts.items():
        lines.append(f"T {name} : {hexes(units)}")
        for fit_name, fit in (("-nobestfit", nbf), ("", 0)):
            for sep in (0, WC_SEPCHARS):
                for discard in (0, WC_DISCARDNS):
                    for default in (0, WC_DEFAULTCHAR):
                        flags = cc | fit | sep | discard | default
                        lines.append(f"F wc-{name}{fit_name} 1252 {flags:03x} : {show(to_mb(1252, flags, units))}")
        lines.append(f"F wc-{name}-plain 1252 000 : {show(to_mb(1252, 0, units))}")
    for name, cp, units in (("ka-voiced", 932, [0x304B, 0x3099, 0x78]), ("ha-semi", 932, [0x306F, 0x309A, 0x78]),
                            ("ka-voiced", 936, [0x304B, 0x3099, 0x78]), ("katakana", 932, [0x30AB, 0x3099, 0x78]),
                            ("halfwidth", 932, [0xFF76, 0xFF9E, 0x78]), ("alef-madda", 1256, [0x627, 0x653, 0x78]),
                            ("bet-dagesh", 1255, [0x5D1, 0x5BC, 0x78]), ("greek", 1253, [0x3B1, 0x301, 0x78]),
                            ("o-horn", 1258, [0x6F, 0x31B, 0x78]), ("a-below", 1258, [0x61, 0x323, 0x302, 0x78]),
                            ("a-below-plain", 1258, [0x61, 0x323, 0x78]), ("ibreve", 1251, [0x438, 0x306, 0x78]),
                            ("pair-mark", 1250, [0xD83D, 0xDE00, 0x301, 0x78]), ("pair-voiced", 932, [0xD83D, 0xDE00, 0x3099, 0x78])):
        if cp not in code_pages:
            continue
        if texts.setdefault(name, units) != units:
            raise ValueError(name)
        lines.append(f"T {name} : {hexes(units)}")
        for mode in (0, WC_SEPCHARS, WC_DISCARDNS, WC_DEFAULTCHAR):
            lines.append(f"F wc-{name}-nobestfit {cp} {cc | nbf | mode:03x} : {show(to_mb(cp, cc | nbf | mode, units))}")
            lines.append(f"F wc-{name} {cp} {cc | mode:03x} : {show(to_mb(cp, cc | mode, units))}")
    # MB_COMPOSITE: sizes, other flags with it, text of several bytes.
    for name, cp, data in (("eacute", 1252, b"\xe9"), ("caf", 1252, b"caf\xe9!"), ("two", 1252, b"\xe9\xe0"), ("spacing", 1252, b"e\xb4"),
                           ("ascii", 1252, b"abc"), ("oem", 437, b"\x82\x8e\x01"), ("oem-850", 850, b"\x82\xb5"),
                           ("cyr", 1251, b"\xe9\xb8"), ("cyr-866", 866, b"\xa9\xf1"), ("ee", 1250, b"\xbf\xb9\xea"),
                           ("viet", 1258, b"\xe2\xf2\xd5"), ("kana", 932, b"\x82\xaa\x83\x70"), ("utf8", CP_UTF8, b"\xc3\xa9"),
                           ("utf8-viet", CP_UTF8, "ấ".encode("utf-8")), ("nul", 1252, b"\xe9\x00"), ("angstrom", 1252, b"\xc5"),
                           ("then-plain", 1252, b"\xe9!"), ("twice", 1252, b"\xe9\xe9"), ("thrice", 1252, b"\xe9\xe9\xe9!"),
                           ("viet-plain", 1258, b"\xe2\xf2!"), ("kana-long", 932, b"A\x82\xa0\x82\xaaB"),
                           ("hangul", 949, b"\xb0\xa1\xb0\xa2"), ("han", 936, b"\xd6\xd0A"), ("big5", 950, b"\xa4\xa4A"),
                           ("lone-lead", 932, b"A\x82"), ("utf8-long", CP_UTF8, "aé中😀b".encode("utf-8"))):
        lines.append(f"M {name} {cp} : {data.hex()}")
        for flags in (0, MB_PRECOMPOSED, MB_COMPOSITE, MB_COMPOSITE | MB_USEGLYPHCHARS, MB_COMPOSITE | MB_ERR_INVALID_CHARS,
                      MB_COMPOSITE | MB_PRECOMPOSED):
            lines.append(f"F mb-{name} {cp} {flags:x} : {hexes(to_wide(cp, flags, data))}")
        size = to_wide(cp, MB_COMPOSITE, data, 0)
        lines.append(f"F mb-{name}-size {cp} 2 : {size}")
        if isinstance(size, int) and size > 1:
            ctypes.set_last_error(0)
            out = (ctypes.c_uint16 * 16)()
            count = kernel32.MultiByteToWideChar(cp, MB_COMPOSITE, data, len(data), out, size - 1)
            error = ctypes.get_last_error()
            lines.append(f"F mb-{name}-small {cp} 2 : ret {count} error {error} : {hexes(list(out[:size]))}")
        for room in range(1, size if isinstance(size, int) else 0):
            out = (ctypes.c_uint16 * 16)()
            ctypes.set_last_error(0)
            count = kernel32.MultiByteToWideChar(cp, MB_COMPOSITE, data, len(data), out, room)
            error = ctypes.get_last_error()
            lines.append(f"F mb-{name}-room{room} {cp} 2 : ret {count} error {error} : {hexes(list(out[:size]))}")
        # A buffer too small without MB_COMPOSITE (#935): what is written.
        plain = to_wide(cp, 0, data)
        for flags in (0, MB_ERR_INVALID_CHARS):
            for room in range(1, len(plain) if isinstance(plain, list) else 0):
                out = (ctypes.c_uint16 * 16)(*([0xCCCC] * 16))
                ctypes.set_last_error(0)
                count = kernel32.MultiByteToWideChar(cp, flags, data, len(data), out, room)
                error = ctypes.get_last_error()
                lines.append(f"F mb-{name}-plainroom{room} {cp} {flags:x} : ret {count} error {error} : {hexes(list(out[:len(plain) + 1]))}")
        # Through the terminator (-1).
        out = (ctypes.c_uint16 * 32)()
        count = kernel32.MultiByteToWideChar(cp, MB_COMPOSITE, data + b"\x00", -1, out, 32)
        lines.append(f"F mb-{name}-nul {cp} 2 : {count} : {hexes(list(out[:count]))}")

    with open(os.path.join(out_dir, "compose.txt"), "w", encoding="ascii", newline="\n") as f:
        f.write("\n".join(lines) + "\n")
    version = sys.getwindowsversion()
    env = os.environ.get
    run = f"{env('GITHUB_SERVER_URL', '')}/{env('GITHUB_REPOSITORY', '')}/actions/runs/{env('GITHUB_RUN_ID', '')}"
    meta = {
        "windows_product": registry("ProductName"),
        "windows_display_version": registry("DisplayVersion"),
        "windows_build": f"{version.major}.{version.minor}.{registry('CurrentBuildNumber')}.{registry('UBR')}",
        "platform": platform.platform(),
        "runner_image": f"{env('ImageOS', '-')} {env('ImageVersion', '-')}",
        "measured_at": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%d %H:%M UTC"),
        "run_url": run if env("GITHUB_RUN_ID") else "-",
        "commit": env("GITHUB_SHA", "-"),
        "python": platform.python_version(),
        "acp": kernel32.GetACP(),
        "oemcp": kernel32.GetOEMCP(),
        "marks": len(marks),
        "pairs": len(pairs),
    }
    with open(os.path.join(out_dir, "compose-meta.txt"), "w", encoding="utf-8", newline="\n") as f:
        f.writelines(f"{key}: {value}\n" for key, value in meta.items())
    print(open(os.path.join(out_dir, "compose-meta.txt"), encoding="utf-8").read())


if __name__ == "__main__":
    main()
