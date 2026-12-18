#!/usr/bin/env python3
"""Record how real Windows converts text in the code pages OTW has tables
for (#781). Runs on Windows only (ctypes, no build), in the
windows-oracle workflow (windows-oracle.yml and README.md here):

    python scripts/windows-oracle/oemfit.py OUT_DIR [CODE_PAGE ...]

For each code page (default: 437 850 852 866) it writes OUT_DIR/cpNNN.txt:

    W uuuu bb u bb u   WideCharToMultiByte of the one UTF-16 unit uuuu
                       (every BMP code point but surrogates), with no
                       flags (best fit on) and with WC_NO_BEST_FIT_CHARS:
                       the bytes in hex (or "!" and the error) and
                       lpUsedDefaultChar (0/1)
    M bb uuuu uuuu e   MultiByteToWideChar of the one byte bb: no flags,
                       MB_USEGLYPHCHARS, and with MB_ERR_INVALID_CHARS
                       (the units, or "!" and the error)

then OUT_DIR/chartooem.txt (CharToOemA, OemToCharA and OemToCharW of each
byte and CharToOemW of each BMP unit, in the system's code pages) and OUT_DIR/console-cpNNN.txt (each unit written to a
console screen buffer with WriteConsoleOutputCharacterW and read back with
ReadConsoleOutputCharacterA after SetConsoleOutputCP(NNN)). OUT_DIR/meta.txt
says which Windows it was and where it ran; OUT_DIR/console-wide.txt has what
a double-width character takes of a console screen buffer (#827,
console_wide_file). The files are measurements to
generate OTW's tables from (scripts/gen-oem-bestfit.py); they are not kept
in the repository.
"""

import ctypes
import datetime
import os
import platform
import sys
import winreg
from ctypes import wintypes

kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
user32 = ctypes.WinDLL("user32", use_last_error=True)

WC_NO_BEST_FIT_CHARS = 0x400
MB_USEGLYPHCHARS = 0x4
MB_ERR_INVALID_CHARS = 0x8

kernel32.WideCharToMultiByte.argtypes = [wintypes.UINT, wintypes.DWORD, ctypes.c_void_p, ctypes.c_int,
                                         ctypes.c_void_p, ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p]
kernel32.WideCharToMultiByte.restype = ctypes.c_int
kernel32.MultiByteToWideChar.argtypes = [wintypes.UINT, wintypes.DWORD, ctypes.c_void_p, ctypes.c_int,
                                         ctypes.c_void_p, ctypes.c_int]
kernel32.MultiByteToWideChar.restype = ctypes.c_int
user32.CharToOemA.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
user32.OemToCharA.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
user32.CharToOemW.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
user32.OemToCharW.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
kernel32.CreateConsoleScreenBuffer.argtypes = [wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p]
kernel32.CreateConsoleScreenBuffer.restype = wintypes.HANDLE
kernel32.WriteConsoleOutputCharacterW.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]
kernel32.ReadConsoleOutputCharacterA.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]

UNIT = ctypes.c_uint16 * 1
BYTES = ctypes.c_uint8 * 16
WIDE = ctypes.c_uint16 * 16


def to_mb(code_page, flags, unit):
    source = UNIT(unit)
    out = BYTES()
    used = wintypes.BOOL(0)
    count = kernel32.WideCharToMultiByte(code_page, flags, source, 1, out, len(out), None, ctypes.byref(used))
    if count == 0:
        return f"!{ctypes.get_last_error()}", "-"
    return bytes(out[:count]).hex(), str(int(bool(used.value)))


def to_wide(code_page, flags, byte):
    source = BYTES(byte)
    out = WIDE()
    count = kernel32.MultiByteToWideChar(code_page, flags, source, 1, out, len(out))
    if count == 0:
        return f"!{ctypes.get_last_error()}"
    return ",".join(f"{u:04x}" for u in out[:count])


def code_page_file(out_dir, code_page):
    lines = [f"# WideCharToMultiByte / MultiByteToWideChar, code page {code_page}"]
    for unit in range(0x10000):
        if 0xD800 <= unit <= 0xDFFF:
            continue
        fit, fit_used = to_mb(code_page, 0, unit)
        exact, exact_used = to_mb(code_page, WC_NO_BEST_FIT_CHARS, unit)
        lines.append(f"W {unit:04x} {fit} {fit_used} {exact} {exact_used}")
    for byte in range(0x100):
        lines.append(f"M {byte:02x} {to_wide(code_page, 0, byte)} {to_wide(code_page, MB_USEGLYPHCHARS, byte)} "
                     f"{to_wide(code_page, MB_ERR_INVALID_CHARS, byte)}")
    with open(os.path.join(out_dir, f"cp{code_page}.txt"), "w", encoding="ascii", newline="\n") as f:
        f.write("\n".join(lines) + "\n")


def char_to_oem_file(out_dir):
    lines = ["# C byte CharToOemA OemToCharA OemToCharW; D unit CharToOemW (system ACP/OEMCP)"]
    for byte in range(1, 0x100):
        source = BYTES(byte, 0)
        oem = BYTES()
        ansi = BYTES()
        user32.CharToOemA(source, oem)
        user32.OemToCharA(source, ansi)
        wide = WIDE()
        user32.OemToCharW(source, wide)
        lines.append(f"C {byte:02x} {bytes(oem[:1]).hex()} {bytes(ansi[:1]).hex()} {wide[0]:04x}")
    for unit in range(1, 0x10000):
        if 0xD800 <= unit <= 0xDFFF:
            continue
        oem = BYTES()
        user32.CharToOemW((ctypes.c_uint16 * 2)(unit, 0), oem)
        lines.append(f"D {unit:04x} {bytes(oem[:1]).hex()}")
    with open(os.path.join(out_dir, "chartooem.txt"), "w", encoding="ascii", newline="\n") as f:
        f.write("\n".join(lines) + "\n")


def console_files(out_dir, code_pages):
    """Each unit through a console screen buffer: written W, read A."""
    if kernel32.GetConsoleOutputCP() == 0 and not kernel32.AllocConsole():
        return f"no console: AllocConsole failed ({ctypes.get_last_error()})"
    buffer = kernel32.CreateConsoleScreenBuffer(0xC0000000, 3, None, 1, None)
    if not buffer or buffer == wintypes.HANDLE(-1).value:
        return f"no console: CreateConsoleScreenBuffer failed ({ctypes.get_last_error()})"
    original = kernel32.GetConsoleOutputCP()
    notes = []
    for code_page in code_pages:
        if not kernel32.SetConsoleOutputCP(code_page):
            notes.append(f"SetConsoleOutputCP({code_page}) failed ({ctypes.get_last_error()})")
            continue
        lines = [f"# WriteConsoleOutputCharacterW then ReadConsoleOutputCharacterA, output code page {code_page}"]
        done = wintypes.DWORD()
        for unit in range(0x10000):
            if 0xD800 <= unit <= 0xDFFF:
                continue
            blank = (ctypes.c_uint16 * 2)(0x20, 0x20)
            kernel32.WriteConsoleOutputCharacterW(buffer, blank, 2, 0, ctypes.byref(done))
            kernel32.WriteConsoleOutputCharacterW(buffer, UNIT(unit), 1, 0, ctypes.byref(done))
            out = BYTES()
            ok = kernel32.ReadConsoleOutputCharacterA(buffer, out, 1, 0, ctypes.byref(done))
            got = bytes(out[:done.value]).hex() if ok else f"!{ctypes.get_last_error()}"
            lines.append(f"K {unit:04x} {got}")
        with open(os.path.join(out_dir, f"console-cp{code_page}.txt"), "w", encoding="ascii", newline="\n") as f:
            f.write("\n".join(lines) + "\n")
    kernel32.SetConsoleOutputCP(original)
    kernel32.CloseHandle(buffer)
    return "; ".join(notes) or "ok"


class COORD(ctypes.Structure):
    _fields_ = [("X", ctypes.c_short), ("Y", ctypes.c_short)]


class SMALL_RECT(ctypes.Structure):
    _fields_ = [("Left", ctypes.c_short), ("Top", ctypes.c_short), ("Right", ctypes.c_short), ("Bottom", ctypes.c_short)]


class SCREEN_INFO(ctypes.Structure):
    _fields_ = [("dwSize", COORD), ("dwCursorPosition", COORD), ("wAttributes", wintypes.WORD), ("srWindow", SMALL_RECT),
                ("dwMaximumWindowSize", COORD)]


# Narrow, wide (East Asian wide and fullwidth, an emoji), ambiguous ones.
WIDE_PROBES = [0x41, 0xE9, 0x263A, 0x2022, 0x20AC, 0x1100, 0x2705, 0x3042, 0x4E2D, 0xAC00, 0xFF02, 0xFF21, 0xFF61, 0xFFE6]


def console_wide_file(out_dir, code_pages):
    """What a double-width character takes of a console screen buffer
    (#827): console-wide.txt. For each output code page and probe unit U:

        P cp U                 the case
        woc n                  WriteConsoleOutputCharacterW of U 'A' 'B' at (0,0) over dots: units written
        rcw n : units          ReadConsoleOutputCharacterW of 6 cells at (0,0): count and units
        rca n : bytes          ReadConsoleOutputCharacterA of 6 cells
        rat n : attributes     ReadConsoleOutputAttribute of 6 cells
        row / roa              ReadConsoleOutputW / A of 6 cells: char:attributes of each
        rcw1 / rca1            the same two reads of 1 cell at (0,0); rcw@1 / rca@1 of 2 cells at (1,0)
        wc n x                 WriteConsoleW of U 'A' at the start of row 1: units written, the cursor's column after
        wcw / wca              row 1 read back, 5 cells, W and A
        fill n                 FillConsoleOutputCharacterW of U, 3 cells, row 2: cells written; fcw / fca: read back
        woa n                  WriteConsoleOutputCharacterW of U alone at (1,3) over dots; oaw / oaa: row 3 read back
    """
    k = kernel32
    k.FillConsoleOutputCharacterW.argtypes = [wintypes.HANDLE, ctypes.c_uint16, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]
    k.FillConsoleOutputAttribute.argtypes = [wintypes.HANDLE, wintypes.WORD, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]
    k.ReadConsoleOutputCharacterW.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]
    k.ReadConsoleOutputAttribute.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]
    k.ReadConsoleOutputW.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]
    k.ReadConsoleOutputA.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]
    k.WriteConsoleW.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p, ctypes.c_void_p]
    k.SetConsoleCursorPosition.argtypes = [wintypes.HANDLE, wintypes.DWORD]
    k.GetConsoleScreenBufferInfo.argtypes = [wintypes.HANDLE, ctypes.c_void_p]
    if k.GetConsoleOutputCP() == 0 and not k.AllocConsole():
        return f"no console: AllocConsole failed ({ctypes.get_last_error()})"
    buffer = k.CreateConsoleScreenBuffer(0xC0000000, 3, None, 1, None)
    if not buffer or buffer == wintypes.HANDLE(-1).value:
        return f"no console: CreateConsoleScreenBuffer failed ({ctypes.get_last_error()})"
    original = k.GetConsoleOutputCP()
    done = wintypes.DWORD()

    def at(x, y):
        return (y << 16) | x

    def dots(y):
        k.FillConsoleOutputCharacterW(buffer, 0x2E, 8, at(0, y), ctypes.byref(done))
        k.FillConsoleOutputAttribute(buffer, 7, 8, at(0, y), ctypes.byref(done))

    def read_w(x, y, count):
        out = (ctypes.c_uint16 * 16)()
        done.value = 0
        ok = k.ReadConsoleOutputCharacterW(buffer, out, count, at(x, y), ctypes.byref(done))
        return f"{done.value} : " + " ".join(f"{u:04x}" for u in out[:done.value]) if ok else f"!{ctypes.get_last_error()}"

    def read_a(x, y, count):
        out = (ctypes.c_uint8 * 64)()
        done.value = 0
        ok = k.ReadConsoleOutputCharacterA(buffer, out, count, at(x, y), ctypes.byref(done))
        return f"{done.value} : " + " ".join(f"{b:02x}" for b in out[:done.value]) if ok else f"!{ctypes.get_last_error()}"

    def read_attrs(x, y, count):
        out = (ctypes.c_uint16 * 16)()
        done.value = 0
        ok = k.ReadConsoleOutputAttribute(buffer, out, count, at(x, y), ctypes.byref(done))
        return f"{done.value} : " + " ".join(f"{u:04x}" for u in out[:done.value]) if ok else f"!{ctypes.get_last_error()}"

    def read_rect(wide, y, count):
        cells = (ctypes.c_uint16 * (2 * count))()
        region = SMALL_RECT(0, y, count - 1, y)
        ok = (k.ReadConsoleOutputW if wide else k.ReadConsoleOutputA)(buffer, cells, at(count, 1), 0, ctypes.byref(region))
        if not ok:
            return f"!{ctypes.get_last_error()}"
        mask = 0xFFFF if wide else 0xFF
        text = " ".join(f"{cells[2 * i] & mask:0{4 if wide else 2}x}:{cells[2 * i + 1]:04x}" for i in range(count))
        return f"{region.Left},{region.Top},{region.Right},{region.Bottom} : {text}"

    lines = ["# What a double-width character takes of a console screen buffer; see oemfit.py's console_wide_file"]
    for code_page in code_pages:
        if not k.SetConsoleOutputCP(code_page):
            lines.append(f"# SetConsoleOutputCP({code_page}) failed ({ctypes.get_last_error()})")
            continue
        for unit in WIDE_PROBES:
            lines.append(f"P {code_page} {unit:04x}")
            for y in range(4):
                dots(y)
            done.value = 0
            k.WriteConsoleOutputCharacterW(buffer, (ctypes.c_uint16 * 3)(unit, 0x41, 0x42), 3, at(0, 0), ctypes.byref(done))
            lines.append(f"woc {done.value}")
            lines.append(f"rcw {read_w(0, 0, 6)}")
            lines.append(f"rca {read_a(0, 0, 6)}")
            lines.append(f"rat {read_attrs(0, 0, 6)}")
            lines.append(f"row {read_rect(True, 0, 6)}")
            lines.append(f"roa {read_rect(False, 0, 6)}")
            lines.append(f"rcw1 {read_w(0, 0, 1)}")
            lines.append(f"rca1 {read_a(0, 0, 1)}")
            lines.append(f"rcw@1 {read_w(1, 0, 2)}")
            lines.append(f"rca@1 {read_a(1, 0, 2)}")
            k.SetConsoleCursorPosition(buffer, at(0, 1))
            done.value = 0
            k.WriteConsoleW(buffer, (ctypes.c_uint16 * 2)(unit, 0x41), 2, ctypes.byref(done), None)
            info = SCREEN_INFO()
            k.GetConsoleScreenBufferInfo(buffer, ctypes.byref(info))
            lines.append(f"wc {done.value} {info.dwCursorPosition.X}")
            lines.append(f"wcw {read_w(0, 1, 5)}")
            lines.append(f"wca {read_a(0, 1, 5)}")
            done.value = 0
            k.FillConsoleOutputCharacterW(buffer, unit, 3, at(0, 2), ctypes.byref(done))
            lines.append(f"fill {done.value}")
            lines.append(f"fcw {read_w(0, 2, 6)}")
            lines.append(f"fca {read_a(0, 2, 6)}")
            done.value = 0
            k.WriteConsoleOutputCharacterW(buffer, UNIT(unit), 1, at(1, 3), ctypes.byref(done))
            lines.append(f"woa {done.value}")
            lines.append(f"oaw {read_w(0, 3, 5)}")
            lines.append(f"oaa {read_a(0, 3, 5)}")
    # The edges of a double-width character (U+4E2D), code page 437: E lines.
    k.SetConsoleOutputCP(437)
    k.WriteConsoleOutputAttribute.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]
    k.WriteConsoleOutputW.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]
    wide_unit = 0x4E2D
    info = SCREEN_INFO()
    k.GetConsoleScreenBufferInfo(buffer, ctypes.byref(info))
    width = info.dwSize.X
    lines.append(f"E size {info.dwSize.X} {info.dwSize.Y}")
    for y in range(4, 16):
        dots(y)

    def cursor():
        k.GetConsoleScreenBufferInfo(buffer, ctypes.byref(info))
        return f"{info.dwCursorPosition.X},{info.dwCursorPosition.Y}"

    def pair(y):
        k.WriteConsoleOutputCharacterW(buffer, (ctypes.c_uint16 * 2)(wide_unit, 0x41), 2, at(0, y), ctypes.byref(done))

    # A narrow character written over the leading half, over the trailing one.
    pair(4)
    k.WriteConsoleOutputCharacterW(buffer, UNIT(0x78), 1, at(0, 4), ctypes.byref(done))
    lines.append(f"E over-lead rcw {read_w(0, 4, 5)} | rat {read_attrs(0, 4, 5)} | row {read_rect(True, 4, 5)}")
    pair(5)
    k.WriteConsoleOutputCharacterW(buffer, UNIT(0x78), 1, at(1, 5), ctypes.byref(done))
    lines.append(f"E over-trail rcw {read_w(0, 5, 5)} | rat {read_attrs(0, 5, 5)} | row {read_rect(True, 5, 5)}")
    # A wide character written over the trailing half of another.
    pair(6)
    k.WriteConsoleOutputCharacterW(buffer, UNIT(0x3042), 1, at(1, 6), ctypes.byref(done))
    lines.append(f"E wide-over-trail rcw {read_w(0, 6, 5)} | rat {read_attrs(0, 6, 5)} | row {read_rect(True, 6, 5)}")
    # WriteConsoleW with one column left in the row, then with two.
    k.SetConsoleCursorPosition(buffer, at(width - 1, 7))
    done.value = 0
    k.WriteConsoleW(buffer, (ctypes.c_uint16 * 2)(wide_unit, 0x42), 2, ctypes.byref(done), None)
    lines.append(f"E edge-write {done.value} cursor {cursor()} | end7 rcw {read_w(width - 3, 7, 3)} rat {read_attrs(width - 3, 7, 3)}"
                 f" | row8 rcw {read_w(0, 8, 4)} rat {read_attrs(0, 8, 4)}")
    k.SetConsoleCursorPosition(buffer, at(width - 2, 9))
    done.value = 0
    k.WriteConsoleW(buffer, (ctypes.c_uint16 * 2)(wide_unit, 0x42), 2, ctypes.byref(done), None)
    lines.append(f"E edge2-write {done.value} cursor {cursor()} | end9 rcw {read_w(width - 3, 9, 3)} rat {read_attrs(width - 3, 9, 3)}"
                 f" | row10 rcw {read_w(0, 10, 4)} rat {read_attrs(0, 10, 4)}")
    # WriteConsoleOutputCharacterW and FillConsoleOutputCharacterW at the last column.
    done.value = 0
    k.WriteConsoleOutputCharacterW(buffer, (ctypes.c_uint16 * 2)(wide_unit, 0x42), 2, at(width - 1, 11), ctypes.byref(done))
    lines.append(f"E edge-woc {done.value} | end11 rcw {read_w(width - 3, 11, 3)} rat {read_attrs(width - 3, 11, 3)}"
                 f" | row12 rcw {read_w(0, 12, 4)} rat {read_attrs(0, 12, 4)}")
    done.value = 0
    k.FillConsoleOutputCharacterW(buffer, wide_unit, 2, at(width - 3, 13), ctypes.byref(done))
    lines.append(f"E edge-fill {done.value} | end13 rcw {read_w(width - 4, 13, 4)} rat {read_attrs(width - 4, 13, 4)}"
                 f" | row14 rcw {read_w(0, 14, 4)} rat {read_attrs(0, 14, 4)}")
    # Attributes written over the pair: do the halves stay?
    pair(15)
    k.WriteConsoleOutputAttribute(buffer, (ctypes.c_uint16 * 3)(0x1E, 0x1E, 0x1E), 3, at(0, 15), ctypes.byref(done))
    lines.append(f"E attr-write rat {read_attrs(0, 15, 4)} | rcw {read_w(0, 15, 4)}")
    k.FillConsoleOutputAttribute(buffer, 0x2F, 3, at(0, 15), ctypes.byref(done))
    lines.append(f"E attr-fill rat {read_attrs(0, 15, 4)} | rcw {read_w(0, 15, 4)}")
    k.WriteConsoleOutputAttribute(buffer, (ctypes.c_uint16 * 3)(0x031E, 0x011E, 0x021E), 3, at(3, 15), ctypes.byref(done))
    lines.append(f"E attr-lvb rat {read_attrs(3, 15, 4)} | rcw {read_w(3, 15, 4)}")
    # WriteConsoleOutputW: a wide character in one cell without the halves'
    # attributes, then in two cells with them, then the halves' attributes
    # on narrow characters.
    for label, y, cells in (
        ("woutw-plain", 16, [(wide_unit, 7), (0x41, 7), (0x42, 7)]),
        ("woutw-halves", 17, [(wide_unit, 0x107), (wide_unit, 0x207), (0x42, 7)]),
        ("woutw-narrow", 18, [(0x41, 0x107), (0x42, 0x207), (0x43, 7)]),
    ):
        dots(y)
        data = (ctypes.c_uint16 * 6)(*[v for cell in cells for v in cell])
        region = SMALL_RECT(0, y, 2, y)
        ok = k.WriteConsoleOutputW(buffer, data, at(3, 1), 0, ctypes.byref(region))
        lines.append(f"E {label} {int(bool(ok))} {region.Left},{region.Top},{region.Right},{region.Bottom}"
                     f" | rcw {read_w(0, y, 5)} | rca {read_a(0, y, 5)} | row {read_rect(True, y, 5)}")
    k.SetConsoleOutputCP(original)
    k.CloseHandle(buffer)
    with open(os.path.join(out_dir, "console-wide.txt"), "w", encoding="ascii", newline="\n") as f:
        f.write("\n".join(lines) + "\n")
    return "ok"


def registry(name):
    try:
        with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion") as key:
            return str(winreg.QueryValueEx(key, name)[0])
    except OSError:
        return "-"


def main():
    out_dir = sys.argv[1]
    code_pages = [int(c) for c in sys.argv[2:]] or [437, 850, 852, 866]
    os.makedirs(out_dir, exist_ok=True)
    # OEMFIT_ONLY=console-wide: the double-width probe alone (the sweeps
    # of every code point take minutes).
    sweeps = os.environ.get("OEMFIT_ONLY") != "console-wide"
    console = "skipped"
    if sweeps:
        for code_page in code_pages:
            code_page_file(out_dir, code_page)
            print(f"cp{code_page}.txt", flush=True)
        char_to_oem_file(out_dir)
        try:
            console = console_files(out_dir, code_pages)
        except Exception as error:  # a console is a bonus: record why there is none
            console = f"error: {error!r}"
    print(f"console: {console}", flush=True)
    try:
        wide = console_wide_file(out_dir, [437, 65001])
    except Exception as error:
        wide = f"error: {error!r}"
    print(f"console-wide: {wide}", flush=True)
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
        "user_lcid": f"{kernel32.GetUserDefaultLCID():04x}",
        "system_lcid": f"{kernel32.GetSystemDefaultLCID():04x}",
        "code_pages": " ".join(map(str, code_pages)),
        "console": console,
        "console_wide": wide,
    }
    with open(os.path.join(out_dir, "meta.txt"), "w", encoding="utf-8", newline="\n") as f:
        f.writelines(f"{key}: {value}\n" for key, value in meta.items())
    print(open(os.path.join(out_dir, "meta.txt"), encoding="utf-8").read())


if __name__ == "__main__":
    main()
