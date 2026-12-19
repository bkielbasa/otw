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

Each cpNNN.txt ends with GetCPInfoExW's "I" line and, for a double-byte
code page (932, 936, 949, 950; #934), the "P" and "Z" lines of every lead
byte with every second byte (double_byte_lines);
scripts/gen-dbcs.py generates unicode/dbcs_tables.rs from them.
OEMFIT_ONLY=planes writes OUT_DIR/console-planes.txt instead: how many
cells each character of planes 2 and 3 takes (planes, #935).
"""

import ctypes
import datetime
import faulthandler
import os
import platform
import sys
import threading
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
    lines += double_byte_lines(code_page)
    with open(os.path.join(out_dir, f"cp{code_page}.txt"), "w", encoding="ascii", newline="\n") as f:
        f.write("\n".join(lines) + "\n")


class CPINFOEXW(ctypes.Structure):
    _fields_ = [("MaxCharSize", wintypes.UINT), ("DefaultChar", ctypes.c_ubyte * 2), ("LeadByte", ctypes.c_ubyte * 12),
                ("UnicodeDefaultChar", ctypes.c_uint16), ("CodePage", wintypes.UINT), ("CodePageName", ctypes.c_uint16 * 260)]


def double_byte_lines(code_page):
    """For any code page, GetCPInfoExW:

        I max default-char lead-byte-ranges unicode-default

    and for a double-byte one (#934), each lead byte ll with each second
    byte tt, as MultiByteToWideChar gives the two with no flags, with
    MB_ERR_INVALID_CHARS and with MB_COMPOSITE (the units, or "!" and the
    error):

        P ll tt units units units
        Z ll units e          the lead byte and a NUL (2 bytes); the lead byte as the last of "A ll"
    """
    info = CPINFOEXW()
    kernel32.GetCPInfoExW.argtypes = [wintypes.UINT, wintypes.DWORD, ctypes.c_void_p]
    if not kernel32.GetCPInfoExW(code_page, 0, ctypes.byref(info)):
        return [f"I !{ctypes.get_last_error()}"]
    leads = bytes(info.LeadByte)
    lines = [f"I {info.MaxCharSize} {bytes(info.DefaultChar).hex()} {leads.hex()} {info.UnicodeDefaultChar:04x}"]
    if info.MaxCharSize != 2:
        return lines

    def pair(flags, data):
        out = WIDE()
        count = kernel32.MultiByteToWideChar(code_page, flags, data, len(data), out, len(out))
        if count == 0:
            return f"!{ctypes.get_last_error()}"
        return ",".join(f"{u:04x}" for u in out[:count])

    for index in range(0, 12, 2):
        first, last = leads[index], leads[index + 1]
        if first == 0:
            break
        for lead in range(first, last + 1):
            for trail in range(0x100):
                data = bytes([lead, trail])
                lines.append(f"P {lead:02x} {trail:02x} {pair(0, data)} {pair(MB_ERR_INVALID_CHARS, data)} {pair(2, data)}")
            lines.append(f"Z {lead:02x} {pair(0, bytes([lead, 0]))} {pair(0, bytes([0x41, lead]))} {pair(MB_ERR_INVALID_CHARS, bytes([0x41, lead]))}")
    return lines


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

    Then, in a console of the program's own (AllocConsole) and each on a
    row of dots of its own (#836, #837; "rows" below is "rcw ... | rat ...
    | row ..." of the cells named, as above):

        X mode m size w h      the output mode and the buffer's size
        H name ...             WriteConsoleOutputW of cells whose halves' attributes do not pair up (a lone
                               leading or trailing cell, in the buffer's last column, with a colour of its
                               own); pad-write / pad-woc: the cell left when a double-width character goes
                               to the next row
        V first last           the characters outside the Basic Multilingual Plane that took two cells (of
                               those asked, the "V asked" line; runs of ones asked one after the other)
        S cp name ...          a surrogate pair (emoji, deseret, han-b), a lone surrogate (lone-high,
                               lone-low) and a pair the wrong way round, followed by 'A' 'B': woc
                               (WriteConsoleOutputCharacterW), the reads, wc (WriteConsoleW and the cursor
                               after), wout (WriteConsoleOutputW), fill (FillConsoleOutputCharacterW); the
                               pair at the end of a row and written over
        C name n cursor x,y    output mode 7: an escape sequence (ICH, DCH, ECH, EL) or a character written
                               at half of a double-width character of the row U+4E2D A U+4E2D B U+4E2D C;
                               a character pushed to the end of the row; the delayed wrap
        R name ok              ScrollConsoleScreenBufferW of part of that row (cutting a character, onto
                               one, a double-width fill, a clip rectangle between the halves)
        A cp name ...          the A functions with bytes outside ASCII, in code pages 65001 and 437:
                               woca (WriteConsoleOutputCharacterA), wca (WriteConsoleA), fill-BYTE
                               (FillConsoleOutputCharacterA), wouta (WriteConsoleOutputA), read-NAME
                               (ReadConsoleOutputCharacterA "x+count" beside a character outside ASCII)
        D cp ...               a double-byte code page (932, 936, 949, 950) as the console's: the same
                               writes and reads of a character's two bytes
        W mode name ...        without ENABLE_WRAP_AT_EOL_OUTPUT (mode 1; with the terminal's processing,
                               mode 5): characters written at the end of a row
        K cp name ...          more of the double-byte code pages (#934): a character's two bytes in two
                               calls of WriteConsoleA, a lead byte with no second byte, WriteFile, the end
                               of a row, reads that end inside a character, characters the code page
                               lacks, FillConsoleOutputCharacterA's and ScrollConsoleScreenBufferA's byte,
                               WriteConsoleOutputA's lone bytes
        L name ...             what #837 left (#935): ICH, DCH and ECH at a character in the row's last
                               two columns (mode 7), ScrollConsoleScreenBufferW to the buffer's last column
                               and with clip rectangles between the halves, ScrollConsoleScreenBufferA's
                               fill byte by code page, a surrogate pair in two calls of WriteConsoleW
        N cp name ...          WriteConsoleInputA's bytes by input code page (SetConsoleCP), peeked at as
                               W and as A; WriteConsoleInputW's units peeked at as A
        M cp name ...          (#951) ReadConsoleInputA and PeekConsoleInputA with room for part of a
                               character's bytes (ra1, pa1, ra3: room for 1 or 3 records; the events left
                               in brackets), and ReadConsoleA / ReadFile of typed characters (U+4E2D A
                               U+4E2D Enter in line mode 7, U+4E2D A in mode 0) with room for 64, 1 or 2
                               bytes a call ("N> count : bytes"; "waited" when a read gave nothing for two
                               seconds and a Z and Enter were typed for it)

    Not asked: WriteConsoleW of a double-width character in the last
    column in mode 1. That call did not return: not in the 90 and 60
    seconds the watchdog below gave it (runs 50469959640, 50470889578),
    nor in the ten minutes before the two runs without one were
    cancelled. In run 50469959640 the step went on to its five-minute
    limit although the watchdog had called os._exit; in 50470889578 it
    ended with the watchdog.
    Each line goes to console-wide-progress.txt as it is made, and after
    OEMFIT_LIMIT seconds (60) the program gives up with what it has.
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
    # A console of its own: one that stops answering (see `stuck`) then
    # takes no other program with it.
    had = k.GetConsoleOutputCP() != 0
    k.FreeConsole()
    if not k.AllocConsole():
        return f"no console: AllocConsole failed ({ctypes.get_last_error()})"
    buffer = k.CreateConsoleScreenBuffer(0xC0000000, 3, None, 1, None)
    if not buffer or buffer == wintypes.HANDLE(-1).value:
        return f"no console: CreateConsoleScreenBuffer failed ({ctypes.get_last_error()})"
    original = k.GetConsoleOutputCP()
    done = wintypes.DWORD()
    progress = open(os.path.join(out_dir, "console-wide-progress.txt"), "w", encoding="ascii", newline="\n")

    class Lines(list):
        """The lines, each one in the progress file as soon as it is there."""

        def append(self, line):
            super().append(line)
            progress.write(line + "\n")
            progress.flush()

    def at(x, y):
        return (y << 16) | x

    def dots(y):
        k.FillConsoleOutputCharacterW(buffer, 0x2E, 8, at(0, y), ctypes.byref(done))
        k.FillConsoleOutputAttribute(buffer, 7, 8, at(0, y), ctypes.byref(done))

    def read_w(x, y, count):
        out = (ctypes.c_uint16 * max(16, count))()
        done.value = 0
        ok = k.ReadConsoleOutputCharacterW(buffer, out, count, at(x, y), ctypes.byref(done))
        return f"{done.value} : " + " ".join(f"{u:04x}" for u in out[:done.value]) if ok else f"!{ctypes.get_last_error()}"

    def read_a(x, y, count):
        out = (ctypes.c_uint8 * 64)()
        done.value = 0
        ok = k.ReadConsoleOutputCharacterA(buffer, out, count, at(x, y), ctypes.byref(done))
        return f"{done.value} : " + " ".join(f"{b:02x}" for b in out[:done.value]) if ok else f"!{ctypes.get_last_error()}"

    def read_attrs(x, y, count):
        out = (ctypes.c_uint16 * max(16, count))()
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

    lines = Lines()
    lines.append("# What a double-width character takes of a console screen buffer; see oemfit.py's console_wide_file")
    lines.append(f"# a console of its own (one before: {int(had)}), output code page {original}")

    def stuck():
        # A console call that never returns: keep what there is, say where.
        with open(os.path.join(out_dir, "console-wide.txt"), "w", encoding="ascii", newline="\n") as f:
            f.write("\n".join(lines) + "\n# stuck here:\n")
            faulthandler.dump_traceback(file=f)
        os._exit(3)

    watchdog = threading.Timer(int(os.environ.get("OEMFIT_LIMIT", "60")), stuck)
    watchdog.daemon = True
    watchdog.start()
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
    # #836 and #837: what #827 left. Each group on its own (a failure is a
    # line, not the end of the file); see console_more's lines below.
    height = info.dwSize.Y
    k.WriteConsoleOutputCharacterA.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]
    k.FillConsoleOutputCharacterA.argtypes = [wintypes.HANDLE, ctypes.c_ubyte, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]
    k.WriteConsoleOutputA.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]
    k.WriteConsoleA.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p, ctypes.c_void_p]
    k.ScrollConsoleScreenBufferW.argtypes = [wintypes.HANDLE, ctypes.c_void_p, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p]
    k.SetConsoleMode.argtypes = [wintypes.HANDLE, wintypes.DWORD]
    k.GetConsoleMode.argtypes = [wintypes.HANDLE, ctypes.c_void_p]
    next_row = [20]

    def fresh():
        """A row of dots of its own (the rows from 20 on, again from 20
        when the buffer ends)."""
        y = next_row[0]
        next_row[0] = y + 1 if y + 3 < height else 20
        k.FillConsoleOutputCharacterW(buffer, 0x2E, 2 * width, at(0, y), ctypes.byref(done))
        k.FillConsoleOutputAttribute(buffer, 7, 2 * width, at(0, y), ctypes.byref(done))
        return y

    def rows(y, count=12, x=0):
        cells = (ctypes.c_uint16 * (2 * count))()
        region = SMALL_RECT(x, y, x + count - 1, y)
        ok = k.ReadConsoleOutputW(buffer, cells, at(count, 1), 0, ctypes.byref(region))
        rect = " ".join(f"{cells[2 * i]:04x}:{cells[2 * i + 1]:04x}" for i in range(count)) if ok else f"!{ctypes.get_last_error()}"
        return f"rcw {read_w(x, y, count)} | rat {read_attrs(x, y, count)} | row {rect}"

    def write_w(units, x, y):
        done.value = 0
        ok = k.WriteConsoleOutputCharacterW(buffer, (ctypes.c_uint16 * len(units))(*units), len(units), at(x, y), ctypes.byref(done))
        return done.value if ok else f"!{ctypes.get_last_error()}"

    def console_w(units, x, y):
        """WriteConsoleW at (x, y): units written and the cursor after."""
        k.SetConsoleCursorPosition(buffer, at(x, y))
        done.value = 0
        ok = k.WriteConsoleW(buffer, (ctypes.c_uint16 * len(units))(*units), len(units), ctypes.byref(done), None)
        return f"{done.value if ok else '!' + str(ctypes.get_last_error())} cursor {cursor()}"

    def rect_w(cells, y, wide=True):
        data = (ctypes.c_uint16 * (2 * len(cells)))(*[v for cell in cells for v in cell])
        region = SMALL_RECT(0, y, len(cells) - 1, y)
        ok = (k.WriteConsoleOutputW if wide else k.WriteConsoleOutputA)(buffer, data, at(len(cells), 1), 0, ctypes.byref(region))
        return f"{int(bool(ok))} {region.Left},{region.Top},{region.Right},{region.Bottom}"

    def group(name, body):
        lines.append(f"# {name}")
        try:
            body()
        except Exception as error:
            lines.append(f"# {name}: {error!r}")

    mode = wintypes.DWORD()
    k.GetConsoleMode(buffer, ctypes.byref(mode))
    lines.append(f"X mode {mode.value:x} size {width} {height}")

    def surrogates():
        # S: a surrogate pair (an emoji, a narrow letter, a Han character),
        # lone surrogates and a pair the wrong way round.
        for code_page in (437, 65001):
            k.SetConsoleOutputCP(code_page)
            for name, units in (("emoji", [0xD83D, 0xDE00]), ("deseret", [0xD801, 0xDC00]), ("han-b", [0xD840, 0xDC00]),
                                ("lone-high", [0xD83D]), ("lone-low", [0xDE00]), ("swapped", [0xDE00, 0xD83D])):
                y = fresh()
                lines.append(f"S {code_page} {name} woc {write_w(units + [0x41, 0x42], 0, y)} | {rows(y, 8)}")
                lines.append(f"S {code_page} {name} rca {read_a(0, y, 8)} | roa {read_rect(False, y, 8)}")
                lines.append(f"S {code_page} {name} rcw1 {read_w(0, y, 1)} | rcw@1 {read_w(1, y, 2)} | rcw2 {read_w(0, y, 2)} | rcw3 {read_w(0, y, 3)}")
                y = fresh()
                lines.append(f"S {code_page} {name} wc {console_w(units + [0x41], 0, y)} | {rows(y, 8)}")
                y = fresh()
                lines.append(f"S {code_page} {name} wout {rect_w([(u, 7) for u in units] + [(0x41, 7)], y)} | {rows(y, 8)}")
                y = fresh()
                done.value = 0
                k.FillConsoleOutputCharacterW(buffer, units[0], 3, at(0, y), ctypes.byref(done))
                lines.append(f"S {code_page} {name} fill {done.value} | {rows(y, 8)}")
            # The pair over the end of a row, and a narrow character over half of one.
            y = fresh()
            fresh()
            lines.append(f"S {code_page} edge-woc {write_w([0xD83D, 0xDE00, 0x42], width - 1, y)} | end {rows(y, 4, width - 4)} | next {rows(y + 1, 4)}")
            y = fresh()
            fresh()
            lines.append(f"S {code_page} edge-wc {console_w([0xD83D, 0xDE00, 0x42], width - 1, y)} | end {rows(y, 4, width - 4)} | next {rows(y + 1, 4)}")
            y = fresh()
            write_w([0xD83D, 0xDE00, 0x41], 0, y)
            lines.append(f"S {code_page} over-lead {write_w([0x78], 0, y)} | {rows(y, 6)}")
            y = fresh()
            write_w([0xD83D, 0xDE00, 0x41], 0, y)
            lines.append(f"S {code_page} over-trail {write_w([0x78], 1, y)} | {rows(y, 6)}")
        k.SetConsoleOutputCP(437)

    def cuts():
        # C: escape sequences at half of a double-width character. The row:
        # U+4E2D A U+4E2D B U+4E2D C (cells 0-1, 2, 3-4, 5, 6-7, 8).
        lines.append(f"C setmode {k.SetConsoleMode(buffer, 7)}")
        esc = 0x1B
        for name, x, text in (("ich-trail", 1, "[1@"), ("ich-lead", 0, "[1@"), ("ich2-lead", 0, "[2@"), ("ich-mid", 2, "[1@"),
                              ("dch-trail", 1, "[1P"), ("dch-lead", 0, "[1P"), ("dch-mid", 2, "[2P"), ("dch2-lead", 0, "[2P"),
                              ("ech-trail", 1, "[1X"), ("ech-lead", 0, "[1X"), ("ech-mid", 2, "[2X"), ("ech2-lead", 0, "[2X"),
                              ("el0-trail", 4, "[K"), ("el0-lead", 3, "[K"), ("el1-lead", 3, "[1K"), ("el1-trail", 4, "[1K"),
                              ("print-trail", 1, "x"), ("print-lead", 0, "x"), ("wide-trail", 1, "あ"), ("wide-before", 2, "あ")):
            y = fresh()
            write_w([0x4E2D, 0x41, 0x4E2D, 0x42, 0x4E2D, 0x43], 0, y)
            units = ([esc] if text[0] == "[" else []) + [ord(c) for c in text]
            lines.append(f"C {name} {console_w(units, x, y)} | {rows(y, 12)}")
        # A character pushed over the end of the row by an insertion.
        y = fresh()
        write_w([0x4E2D], width - 2, y)
        lines.append(f"C ich-end {console_w([esc, 0x5B, 0x31, 0x40], 0, y)} | end {rows(y, 4, width - 4)}")
        y = fresh()
        write_w([0x4E2D], width - 3, y)
        lines.append(f"C ich-end3 {console_w([esc, 0x5B, 0x31, 0x40], 0, y)} | end {rows(y, 4, width - 4)}")
        # Writing with the terminal's delayed wrap: a wide character with one column left, with two.
        y = fresh()
        fresh()
        lines.append(f"C vt-edge1 {console_w([0x4E2D, 0x42], width - 1, y)} | end {rows(y, 4, width - 4)} | next {rows(y + 1, 4)}")
        y = fresh()
        fresh()
        lines.append(f"C vt-edge2 {console_w([0x4E2D], width - 2, y)} | end {rows(y, 4, width - 4)}")
        k.WriteConsoleW(buffer, UNIT(0x42), 1, ctypes.byref(done), None)
        lines.append(f"C vt-edge2-then cursor {cursor()} | end {rows(y, 4, width - 4)} | next {rows(y + 1, 4)}")
        lines.append(f"C setmode-back {k.SetConsoleMode(buffer, mode.value)}")

    def scrolls():
        # R: ScrollConsoleScreenBufferW over the same row.
        for name, source, dest, fill in (("cut", (1, 3), 12, (0x23, 7)), ("onto-trail", (2, 2), 4, (0x23, 7)),
                                         ("onto-lead", (2, 2), 3, (0x23, 7)), ("pair", (0, 1), 12, (0x23, 7)),
                                         ("lead-alone", (0, 0), 12, (0x23, 7)), ("trail-alone", (1, 1), 12, (0x23, 7)),
                                         ("fill-wide", (2, 4), 12, (0x3042, 7)), ("fill-wide1", (2, 2), 12, (0x3042, 7)),
                                         ("fill-lvb", (2, 2), 12, (0x23, 0x107)), ("left", (1, 8), 0, (0x23, 7)),
                                         ("right", (0, 7), 1, (0x23, 7))):
            y = fresh()
            write_w([0x4E2D, 0x41, 0x4E2D, 0x42, 0x4E2D, 0x43], 0, y)
            rect = SMALL_RECT(source[0], y, source[1], y)
            ok = k.ScrollConsoleScreenBufferW(buffer, ctypes.byref(rect), None, at(dest, y), (ctypes.c_uint16 * 2)(*fill))
            lines.append(f"R {name} {int(bool(ok))} | {rows(y, 16)}")
        # With a clip rectangle that ends between the halves.
        y = fresh()
        write_w([0x4E2D, 0x41, 0x4E2D, 0x42, 0x4E2D, 0x43], 0, y)
        rect = SMALL_RECT(0, y, 8, y)
        clip = SMALL_RECT(0, y, 12, y)
        ok = k.ScrollConsoleScreenBufferW(buffer, ctypes.byref(rect), ctypes.byref(clip), at(6, y), (ctypes.c_uint16 * 2)(0x23, 7))
        lines.append(f"R clip {int(bool(ok))} | {rows(y, 16)}")

    def no_wrap():
        # W: without ENABLE_WRAP_AT_EOL_OUTPUT (mode 1), and with the
        # terminal's processing too (mode 5).
        cases = (("wide-two", width - 2, [0x4E2D, 0x42]), ("wide-three", width - 3, [0x4E2D, 0x3042]),
                 ("narrow-last", width - 1, [0x41, 0x42]), ("narrow-two", width - 2, [0x41, 0x42, 0x43]),
                 ("wide-four", width - 4, [0x4E2D, 0x3042, 0x42]))
        for new_mode in (1, 5):
            lines.append(f"W {new_mode} setmode {k.SetConsoleMode(buffer, new_mode)}")
            for name, x, units in cases:
                y = fresh()
                fresh()
                lines.append(f"W {new_mode} {name} {console_w(units, x, y)} | end {rows(y, 4, width - 4)} | next {rows(y + 1, 4)}")
        # A double-width character with one column left: with the
        # terminal's processing only. Without it (mode 1) WriteConsoleW
        # of U+4E2D in the last column did not return (runs 50469959640
        # and 50470889578; see console_wide_file), so that is not asked
        # again.
        k.SetConsoleMode(buffer, 5)
        for name, x, units in (("wide-last-alone", width - 1, [0x4E2D]), ("wide-last", width - 1, [0x4E2D, 0x42]),
                               ("wide-wide", width - 2, [0x4E2D, 0x3042])):
            y = fresh()
            fresh()
            lines.append(f"W 5 {name} {console_w(units, x, y)} | end {rows(y, 4, width - 4)} | next {rows(y + 1, 4)}")
        # Mode 1: where the cursor goes back to at the end of the row.
        k.SetConsoleMode(buffer, 1)
        y = fresh()
        fresh()
        lines.append(f"W 1 long {console_w([0x30 + i for i in range(10)], width - 6, y)} | end {rows(y, 8, width - 8)} | next {rows(y + 1, 4)}")
        y = fresh()
        fresh()
        first = console_w([0x41, 0x42], width - 3, y)
        done.value = 0
        k.WriteConsoleW(buffer, (ctypes.c_uint16 * 3)(0x43, 0x44, 0x45), 3, ctypes.byref(done), None)
        lines.append(f"W 1 two-calls {first} then {done.value} cursor {cursor()} | end {rows(y, 8, width - 8)} | next {rows(y + 1, 4)}")
        y = fresh()
        fresh()
        lines.append(f"W 1 return {console_w([0x41, 0x42, 0x0D, 0x43, 0x44, 0x45], width - 2, y)} | start {rows(y, 4)} | end {rows(y, 8, width - 8)}")
        y = fresh()
        fresh()
        lines.append(f"W 1 backspace {console_w([0x41, 0x42, 0x08, 0x08, 0x08, 0x43, 0x44, 0x45, 0x46, 0x47], width - 3, y)} | end {rows(y, 8, width - 8)}")
        lines.append(f"W setmode-back {k.SetConsoleMode(buffer, mode.value)}")

    def halves():
        # H: WriteConsoleOutputW with halves' attributes that do not pair up.
        w, o = 0x4E2D, 0x3042
        for name, cells in (("lone-lead", [(w, 0x107), (0x41, 7), (0x42, 7)]), ("lone-trail", [(0x41, 7), (w, 0x207), (0x42, 7)]),
                            ("lead-last", [(0x41, 7), (0x42, 7), (w, 0x107)]), ("trail-first", [(w, 0x207), (0x41, 7), (0x42, 7)]),
                            ("mismatch", [(w, 0x107), (o, 0x207), (0x42, 7)]), ("lead-lead", [(w, 0x107), (w, 0x107), (0x42, 7)]),
                            ("trail-trail", [(w, 0x207), (w, 0x207), (0x42, 7)]), ("both-bits", [(w, 0x307), (0x41, 7), (0x42, 7)]),
                            ("plain-plain", [(w, 7), (w, 7), (0x42, 7)]), ("trail-lead", [(w, 0x207), (w, 0x107), (0x42, 7)]),
                            ("lead-narrow-trail", [(0x41, 0x107), (w, 0x207), (0x42, 7)]), ("wide-last", [(0x41, 7), (0x42, 7), (w, 7)]),
                            ("lead-plain", [(w, 0x107), (w, 7), (0x42, 7)]), ("plain-trail", [(w, 7), (w, 0x207), (0x42, 7)])):
            y = fresh()
            lines.append(f"H {name} {rect_w(cells, y)} | {rows(y, 6)} | rca {read_a(0, y, 6)}")
        # A lone half written over half of a character already there.
        y = fresh()
        write_w([w, 0x41], 0, y)
        lines.append(f"H over-pair {rect_w([(0x41, 7), (o, 0x107)], y)} | {rows(y, 6)}")

    def ansi():
        # A: the A functions with bytes outside ASCII, in UTF-8 and in 437.
        for code_page in (65001, 437):
            k.SetConsoleOutputCP(code_page)
            for name, data in (("e-acute", b"\xc3\xa9AB"), ("euro", b"\xe2\x82\xacAB"), ("han", b"\xe4\xb8\xadAB"),
                               ("emoji", b"\xf0\x9f\x98\x80AB"), ("lone-lead", b"\xc3" b"AB"), ("lone-cont", b"\xa9AB"),
                               ("cut-short", b"AB\xe4\xb8"), ("ascii", b"ABC"), ("cp437", b"\x82\xe9" b"B")):
                y = fresh()
                done.value = 0
                ok = k.WriteConsoleOutputCharacterA(buffer, data, len(data), at(0, y), ctypes.byref(done))
                lines.append(f"A {code_page} {name} woca {done.value if ok else '!' + str(ctypes.get_last_error())} | {rows(y, 8)} | rca {read_a(0, y, 8)}")
                y = fresh()
                fresh()
                k.SetConsoleCursorPosition(buffer, at(0, y))
                done.value = 0
                ok = k.WriteConsoleA(buffer, data, len(data), ctypes.byref(done), None)
                lines.append(f"A {code_page} {name} wca {done.value if ok else '!' + str(ctypes.get_last_error())} cursor {cursor()} | {rows(y, 8)}")
                k.WriteConsoleA(buffer, b"\r\n", 2, ctypes.byref(done), None)
            for byte in (0x41, 0xE9, 0xC3, 0x80, 0x82, 0x01):
                y = fresh()
                done.value = 0
                ok = k.FillConsoleOutputCharacterA(buffer, byte, 3, at(0, y), ctypes.byref(done))
                lines.append(f"A {code_page} fill-{byte:02x} {done.value if ok else '!' + str(ctypes.get_last_error())} | {rows(y, 6)}")
            for name, cells in (("utf8", [(0xC3, 7), (0xA9, 7), (0x41, 7)]), ("high", [(0xE9, 7), (0x41, 7), (0x42, 7)]),
                                ("high-word", [(0x4E2D, 7), (0x1141, 7), (0x42, 7)]), ("oem", [(0x82, 7), (0x01, 7), (0x42, 7)])):
                y = fresh()
                lines.append(f"A {code_page} wouta-{name} {rect_w(cells, y, False)} | {rows(y, 6)} | roa {read_rect(False, y, 6)}")
            # Reads beside a character outside ASCII: A B e-acute C D, then with a wide one.
            for name, text in (("narrow", [0x41, 0x42, 0xE9, 0x43, 0x44]), ("wide", [0x41, 0x42, 0x4E2D, 0x43, 0x44]),
                               ("box", [0x41, 0x42, 0x2554, 0x43, 0x44]), ("ctl", [0x41, 0x42, 0x263A, 0x43, 0x44])):
                y = fresh()
                write_w(text, 0, y)
                lines.append(f"A {code_page} read-{name} 0+2 {read_a(0, y, 2)} | 0+3 {read_a(0, y, 3)} | 2+1 {read_a(2, y, 1)} | 2+2 {read_a(2, y, 2)}"
                             f" | 3+2 {read_a(3, y, 2)} | 3+4 {read_a(3, y, 4)} | 0+8 {read_a(0, y, 8)} | roa {read_rect(False, y, 8)}")
        k.SetConsoleOutputCP(437)

    def double_byte():
        # D: the double-byte code pages as the console's.
        for code_page in (932, 936, 949, 950):
            ok = k.SetConsoleOutputCP(code_page)
            error = ctypes.get_last_error()
            lines.append(f"D {code_page} set {int(bool(ok))} error {error} now {k.GetConsoleOutputCP()} valid {int(bool(k.IsValidCodePage(code_page)))}")
            if not ok:
                continue
            for unit in (0x3042, 0x4E2D, 0xAC00, 0xFF71, 0xE9):
                source = (ctypes.c_uint16 * 1)(unit)
                out = (ctypes.c_uint8 * 8)()
                count = kernel32.WideCharToMultiByte(code_page, 0, source, 1, out, 8, None, None)
                data = bytes(out[:count])
                y = fresh()
                lines.append(f"D {code_page} {unit:04x} bytes {data.hex()} woc {write_w([unit, 0x41, 0x42], 0, y)} | {rows(y, 6)}")
                lines.append(f"D {code_page} {unit:04x} rca {read_a(0, y, 6)} | rca1 {read_a(0, y, 1)} | rca@1 {read_a(1, y, 2)} | rca2 {read_a(0, y, 2)} | roa {read_rect(False, y, 6)}")
                y = fresh()
                done.value = 0
                ok = k.WriteConsoleOutputCharacterA(buffer, data + b"AB", len(data) + 2, at(0, y), ctypes.byref(done))
                lines.append(f"D {code_page} {unit:04x} woca {done.value if ok else '!' + str(ctypes.get_last_error())} | {rows(y, 6)}")
                y = fresh()
                done.value = 0
                ok = k.WriteConsoleOutputCharacterA(buffer, data[:1] + b"AB", 3, at(0, y), ctypes.byref(done))
                lines.append(f"D {code_page} {unit:04x} woca-lead {done.value if ok else '!' + str(ctypes.get_last_error())} | {rows(y, 6)}")
                y = fresh()
                k.SetConsoleCursorPosition(buffer, at(0, y))
                done.value = 0
                ok = k.WriteConsoleA(buffer, data + b"A", len(data) + 1, ctypes.byref(done), None)
                lines.append(f"D {code_page} {unit:04x} wca {done.value if ok else '!' + str(ctypes.get_last_error())} cursor {cursor()} | {rows(y, 6)}")
                y = fresh()
                done.value = 0
                ok = k.FillConsoleOutputCharacterA(buffer, data[0], 3, at(0, y), ctypes.byref(done))
                lines.append(f"D {code_page} {unit:04x} filla {done.value if ok else '!' + str(ctypes.get_last_error())} | {rows(y, 6)}")
                y = fresh()
                cells = [(b, 0x107 if len(data) == 2 and i == 0 else 0x207 if len(data) == 2 else 7) for i, b in enumerate(data)] + [(0x41, 7)]
                lines.append(f"D {code_page} {unit:04x} wouta {rect_w(cells, y, False)} | {rows(y, 6)} | roa {read_rect(False, y, 6)}")
                y = fresh()
                lines.append(f"D {code_page} {unit:04x} wouta-plain {rect_w([(b, 7) for b in data] + [(0x41, 7)], y, False)} | {rows(y, 6)} | roa {read_rect(False, y, 6)}")
        k.SetConsoleOutputCP(437)

    def more():
        # H: a trailing half first in a rectangle that does not start in
        # column 0; a leading half in the buffer's last column.
        w = 0x4E2D
        k.SetConsoleOutputCP(437)
        for name, x, cells in (("trail-first-at3", 3, [(w, 0x207), (0x41, 7), (0x42, 7)]),
                               ("lead-at-end", width - 1, [(w, 0x107)]), ("pair-at-end", width - 1, [(w, 0x107), (w, 0x207)]),
                               ("trail-both-bits", 3, [(0x41, 7), (w, 0x307), (0x42, 7)]),
                               ("lead-colour", 3, [(w, 0x12E), (0x41, 0x3F), (0x42, 7)])):
            y = fresh()
            fresh()
            data = (ctypes.c_uint16 * (2 * len(cells)))(*[v for cell in cells for v in cell])
            region = SMALL_RECT(x, y, x + len(cells) - 1, y)
            ok = k.WriteConsoleOutputW(buffer, data, at(len(cells), 1), 0, ctypes.byref(region))
            lines.append(f"H {name} {int(bool(ok))} {region.Left},{region.Top},{region.Right},{region.Bottom}"
                         f" | {rows(y, 8, 0 if x == 3 else width - 8)} | next {rows(y + 1, 4)}")
        # The attribute of the cell left when a double-width character goes to the next row.
        k.SetConsoleTextAttribute.argtypes = [wintypes.HANDLE, wintypes.WORD]
        y = fresh()
        fresh()
        k.SetConsoleTextAttribute(buffer, 0x1E)
        lines.append(f"H pad-write {console_w([w, 0x42], width - 1, y)} | end {rows(y, 4, width - 4)} | next {rows(y + 1, 4)}")
        k.SetConsoleTextAttribute(buffer, 7)
        y = fresh()
        fresh()
        k.FillConsoleOutputAttribute(buffer, 0x2F, 2 * width, at(0, y), ctypes.byref(done))
        lines.append(f"H pad-woc {write_w([w, 0x42], width - 1, y)} | end {rows(y, 4, width - 4)} | next {rows(y + 1, 4)}")
        # V: which characters outside the Basic Multilingual Plane take two cells.
        y = fresh()
        fresh()
        attrs = (ctypes.c_uint16 * 2)()
        wide = []

        def is_wide(code):
            k.WriteConsoleOutputCharacterW(buffer, (ctypes.c_uint16 * 3)(0x2E, 0x2E, 0x2E), 3, at(0, y), ctypes.byref(done))
            v = code - 0x10000
            k.WriteConsoleOutputCharacterW(buffer, (ctypes.c_uint16 * 2)(0xD800 + (v >> 10), 0xDC00 + (v & 0x3FF)), 2, at(0, y), ctypes.byref(done))
            k.ReadConsoleOutputAttribute(buffer, attrs, 2, at(0, y), ctypes.byref(done))
            return attrs[0] & 0x100 != 0

        codes = list(range(0x10000, 0x20000)) + list(range(0x20000, 0x40000, 0x40)) + list(range(0x40000, 0x110000, 0x400))
        codes += [0x2FFFD, 0x2FFFE, 0x2FFFF, 0x3FFFD, 0x3FFFE, 0x3FFFF, 0x2A6DF, 0x2A6E0, 0x2FA1D, 0x2FA1E, 0x3134A, 0x3134B, 0xE0001, 0xE0100]
        # (Runs of those asked one after the other: "V first last".)
        previous = False
        for code in sorted(set(codes)):
            now = is_wide(code)
            if now and previous:
                wide[-1][1] = code
            elif now:
                wide.append([code, code])
            previous = now
        lines.append(f"V asked {len(set(codes))}: every one of 10000-1ffff, every 0x40th of 20000-3ffff, every 0x400th above")
        for first, last in wide:
            lines.append(f"V {first:x} {last:x}")

    def read_rect_at(wide, x, y, count):
        cells = (ctypes.c_uint16 * (2 * count))()
        region = SMALL_RECT(x, y, x + count - 1, y)
        ok = (k.ReadConsoleOutputW if wide else k.ReadConsoleOutputA)(buffer, cells, at(count, 1), 0, ctypes.byref(region))
        if not ok:
            return f"!{ctypes.get_last_error()}"
        mask = 0xFFFF if wide else 0xFF
        text = " ".join(f"{cells[2 * i] & mask:0{4 if wide else 2}x}:{cells[2 * i + 1]:04x}" for i in range(count))
        return f"{region.Left},{region.Top},{region.Right},{region.Bottom} : {text}"

    def said(ok):
        return done.value if ok else "!" + str(ctypes.get_last_error())

    def double_byte_more():
        # K: more of the double-byte code pages (#934): a character's two
        # bytes in two calls, a lead byte with nothing after it, the end
        # of a row, reads that end inside a character.
        k.WriteFile.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p, ctypes.c_void_p]
        k.ScrollConsoleScreenBufferA.argtypes = [wintypes.HANDLE, ctypes.c_void_p, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p]
        for code_page, unit, other in ((932, 0x3042, 0x4E2D), (936, 0x4E2D, 0x3042), (949, 0xAC00, 0x4E2D), (950, 0x4E2D, 0x3042)):
            if not k.SetConsoleOutputCP(code_page):
                lines.append(f"K {code_page} set 0")
                continue
            out = (ctypes.c_uint8 * 8)()
            count = kernel32.WideCharToMultiByte(code_page, 0, (ctypes.c_uint16 * 1)(unit), 1, out, 8, None, None)
            data = bytes(out[:count])
            lead, trail = data[:1], data[1:]
            tag = f"K {code_page}"
            lines.append(f"{tag} bytes {data.hex()}")
            # The two bytes in two calls of WriteConsoleA.
            y = fresh()
            fresh()
            k.SetConsoleCursorPosition(buffer, at(0, y))
            done.value = 0
            ok = k.WriteConsoleA(buffer, lead, 1, ctypes.byref(done), None)
            first = f"{said(ok)} cursor {cursor()}"
            done.value = 0
            ok = k.WriteConsoleA(buffer, trail + b"A", 2, ctypes.byref(done), None)
            lines.append(f"{tag} wca-split {first} then {said(ok)} cursor {cursor()} | {rows(y, 6)}")
            # A lead byte, then a write that is no second byte: a new line, a letter.
            y = fresh()
            fresh()
            fresh()
            k.SetConsoleCursorPosition(buffer, at(0, y))
            done.value = 0
            ok = k.WriteConsoleA(buffer, b"A" + lead, 2, ctypes.byref(done), None)
            first = f"{said(ok)} cursor {cursor()}"
            done.value = 0
            ok = k.WriteConsoleA(buffer, b"\r\nB", 3, ctypes.byref(done), None)
            lines.append(f"{tag} wca-lead-newline {first} then {said(ok)} cursor {cursor()} | {rows(y, 6)} | next {rows(y + 1, 4)}")
            y = fresh()
            fresh()
            k.SetConsoleCursorPosition(buffer, at(0, y))
            done.value = 0
            ok = k.WriteConsoleA(buffer, lead, 1, ctypes.byref(done), None)
            first = f"{said(ok)}"
            done.value = 0
            ok = k.WriteConsoleW(buffer, (ctypes.c_uint16 * 1)(0x42), 1, ctypes.byref(done), None)
            second = f"{said(ok)} cursor {cursor()}"
            done.value = 0
            ok = k.WriteConsoleA(buffer, trail + b"A", 2, ctypes.byref(done), None)
            lines.append(f"{tag} wca-lead-w {first} then {second} then {said(ok)} cursor {cursor()} | {rows(y, 6)}")
            # A lead byte and a letter in one call; a lead byte at the end of the call, then nothing.
            y = fresh()
            fresh()
            k.SetConsoleCursorPosition(buffer, at(0, y))
            done.value = 0
            ok = k.WriteConsoleA(buffer, lead + b"AB", 3, ctypes.byref(done), None)
            lines.append(f"{tag} wca-lone-lead {said(ok)} cursor {cursor()} | {rows(y, 6)}")
            # WriteFile on the screen buffer.
            y = fresh()
            fresh()
            k.SetConsoleCursorPosition(buffer, at(0, y))
            done.value = 0
            ok = k.WriteFile(buffer, data + b"A", 3, ctypes.byref(done), None)
            lines.append(f"{tag} writefile {said(ok)} cursor {cursor()} | {rows(y, 6)}")
            # WriteConsoleA at the end of a row.
            y = fresh()
            fresh()
            k.SetConsoleCursorPosition(buffer, at(width - 1, y))
            done.value = 0
            ok = k.WriteConsoleA(buffer, data + b"B", 3, ctypes.byref(done), None)
            lines.append(f"{tag} wca-edge {said(ok)} cursor {cursor()} | end {rows(y, 4, width - 4)} | next {rows(y + 1, 4)}")
            # WriteConsoleOutputCharacterA: a lead byte last; at the end of a row.
            y = fresh()
            done.value = 0
            ok = k.WriteConsoleOutputCharacterA(buffer, b"AB" + lead, 3, at(0, y), ctypes.byref(done))
            lines.append(f"{tag} woca-lead-last {said(ok)} | {rows(y, 6)}")
            y = fresh()
            fresh()
            done.value = 0
            ok = k.WriteConsoleOutputCharacterA(buffer, data + b"B", 3, at(width - 1, y), ctypes.byref(done))
            lines.append(f"{tag} woca-edge {said(ok)} | end {rows(y, 4, width - 4)} | next {rows(y + 1, 4)}")
            y = fresh()
            done.value = 0
            ok = k.WriteConsoleOutputCharacterA(buffer, data + data + lead + b"\x20" + b"A", 7, at(0, y), ctypes.byref(done))
            lines.append(f"{tag} woca-lead-space {said(ok)} | {rows(y, 8)}")
            # Reads of two double-width characters and a letter: counts that end inside one.
            y = fresh()
            write_w([unit, other, 0x41], 0, y)
            lines.append(f"{tag} read 0+3 {read_a(0, y, 3)} | 0+4 {read_a(0, y, 4)} | 1+3 {read_a(1, y, 3)} | 1+2 {read_a(1, y, 2)} | 0+5 {read_a(0, y, 5)}"
                         f" | 2+1 {read_a(2, y, 1)} | 3+2 {read_a(3, y, 2)} | roa@1 {read_rect_at(False, 1, y, 4)} | roa@0 {read_rect_at(False, 0, y, 3)}")
            # A double-width character the code page has not, and a narrow one it has not.
            y = fresh()
            write_w([0x1F00 if code_page != 932 else 0x0E01, 0xD83D, 0xDE00, 0x41], 0, y)
            lines.append(f"{tag} read-lacking 0+6 {read_a(0, y, 6)} | roa {read_rect_at(False, 0, y, 5)}")
            # FillConsoleOutputCharacterA: a second byte, a byte that is a character alone.
            for byte in (trail[0], 0xB1, 0x80, 0xFF, 0x41):
                y = fresh()
                done.value = 0
                ok = k.FillConsoleOutputCharacterA(buffer, byte, 3, at(0, y), ctypes.byref(done))
                lines.append(f"{tag} filla-{byte:02x} {said(ok)} | {rows(y, 6)}")
            # WriteConsoleOutputA: a lead byte in the rectangle's last cell, a second byte first, a lead byte and a letter.
            for name, cells in (("lead-last", [(0x41, 7), (lead[0], 7)]), ("trail-first", [(trail[0], 7), (0x41, 7), (0x42, 7)]),
                                ("lead-letter", [(lead[0], 7), (0x41, 7), (0x42, 7)]), ("two", [(b, 7) for b in data + data]),
                                ("lead-lead-trail", [(lead[0], 7), (lead[0], 7), (trail[0], 7), (0x41, 7)])):
                y = fresh()
                lines.append(f"{tag} wouta-{name} {rect_w(cells, y, False)} | {rows(y, 6)} | roa {read_rect(False, y, 6)}")
            # Two rows of a rectangle: a lead byte last in the first row, its second byte first in the next.
            y = fresh()
            fresh()
            cells = [(0x41, 7), (lead[0], 7), (trail[0], 7), (0x42, 7)]
            buf = (ctypes.c_uint16 * 8)(*[v for cell in cells for v in cell])
            region = SMALL_RECT(0, y, 1, y + 1)
            ok = k.WriteConsoleOutputA(buffer, buf, at(2, 2), 0, ctypes.byref(region))
            lines.append(f"{tag} wouta-rows {int(bool(ok))} | {rows(y, 4)} | next {rows(y + 1, 4)}")
            # A lead byte in one call, then: two letters, a space, itself and the second byte.
            for name, second in (("letters", b"AB"), ("space", b" X"), ("lead", lead + trail + b"A"), ("tab", b"\tX")):
                y = fresh()
                fresh()
                k.SetConsoleCursorPosition(buffer, at(0, y))
                done.value = 0
                ok = k.WriteConsoleA(buffer, lead, 1, ctypes.byref(done), None)
                first = f"{said(ok)}"
                done.value = 0
                ok = k.WriteConsoleA(buffer, second, len(second), ctypes.byref(done), None)
                lines.append(f"{tag} wca-split-{name} {first} then {said(ok)} cursor {cursor()} | {rows(y, 12)}")
            # A lead byte and a new line in one call.
            y = fresh()
            fresh()
            fresh()
            k.SetConsoleCursorPosition(buffer, at(0, y))
            done.value = 0
            ok = k.WriteConsoleA(buffer, b"A" + lead + b"\r\nB", 5, ctypes.byref(done), None)
            lines.append(f"{tag} wca-newline {said(ok)} cursor {cursor()} | {rows(y, 6)} | next {rows(y + 1, 4)}")
            # A character of two bytes that takes one cell (Cyrillic De, the section sign).
            for name, narrow in (("de", 0x0414), ("section", 0xA7)):
                count = kernel32.WideCharToMultiByte(code_page, 0, (ctypes.c_uint16 * 1)(narrow), 1, out, 8, None, None)
                two = bytes(out[:count])
                y = fresh()
                lines.append(f"{tag} narrow-{name} bytes {two.hex()} woc {write_w([narrow, narrow, 0x41], 0, y)} | {rows(y, 6)}")
                lines.append(f"{tag} narrow-{name} read 0+1 {read_a(0, y, 1)} | 0+2 {read_a(0, y, 2)} | 0+3 {read_a(0, y, 3)} | 0+4 {read_a(0, y, 4)} | 0+5 {read_a(0, y, 5)}"
                             f" | 0+6 {read_a(0, y, 6)} | 1+2 {read_a(1, y, 2)} | 2+3 {read_a(2, y, 3)} | roa {read_rect(False, y, 4)}")
                y = fresh()
                done.value = 0
                ok = k.WriteConsoleOutputCharacterA(buffer, two + two + b"A", len(two) * 2 + 1, at(0, y), ctypes.byref(done))
                lines.append(f"{tag} narrow-{name} woca {said(ok)} | {rows(y, 6)}")
                y = fresh()
                fresh()
                k.SetConsoleCursorPosition(buffer, at(0, y))
                done.value = 0
                ok = k.WriteConsoleA(buffer, two + b"A", len(two) + 1, ctypes.byref(done), None)
                lines.append(f"{tag} narrow-{name} wca {said(ok)} cursor {cursor()} | {rows(y, 6)}")
                y = fresh()
                lines.append(f"{tag} narrow-{name} wouta {rect_w([(b, 7) for b in two + two] + [(0x41, 7)], y, False)} | {rows(y, 6)} | roa {read_rect(False, y, 6)}")
            # A character of two bytes in one cell beside one of one byte in two cells: as many bytes as cells.
            y = fresh()
            write_w([0x0414, 0xD83D, 0xDE00, 0x41], 0, y)
            lines.append(f"{tag} narrow-fits read 0+3 {read_a(0, y, 3)} | 0+4 {read_a(0, y, 4)} | 0+1 {read_a(0, y, 1)} | 1+2 {read_a(1, y, 2)} | roa {read_rect(False, y, 4)}")
            # ScrollConsoleScreenBufferA's fill: a lead byte, a byte that is a character.
            for byte in (lead[0], 0xB1):
                y = fresh()
                write_w([0x41, 0x42, 0x43, 0x44], 0, y)
                rect = SMALL_RECT(0, y, 3, y)
                ok = k.ScrollConsoleScreenBufferA(buffer, ctypes.byref(rect), None, at(6, y), (ctypes.c_uint16 * 2)(byte, 7))
                lines.append(f"{tag} scrolla-{byte:02x} {int(bool(ok))} | {rows(y, 12)}")
        k.SetConsoleOutputCP(437)

    def leftover():
        # L: what #837's measurements left open (#935).
        k.ScrollConsoleScreenBufferA.argtypes = [wintypes.HANDLE, ctypes.c_void_p, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p]
        k.SetConsoleOutputCP(437)
        w = 0x4E2D
        esc = 0x1B
        lines.append(f"L setmode {k.SetConsoleMode(buffer, 7)}")
        # An insertion or deletion that leaves half a character at the row's end.
        for name, back, x, text in (("ich-end", 2, 0, "[1@"), ("ich2-end3", 3, 0, "[2@"), ("ich3-end4", 4, 0, "[3@"), ("ich2-end2", 2, 0, "[2@"),
                                    ("ich-near", 2, -4, "[1@"), ("ich-at-lead", 2, -2, "[1@"), ("ich-at-trail", 2, -1, "[1@"),
                                    ("dch-at-lead", 2, -2, "[1P"), ("dch-at-trail", 2, -1, "[1P"), ("ech-at-trail", 2, -1, "[1X"),
                                    ("ech-at-lead", 2, -2, "[1X"), ("ich-two", 4, 0, "[1@"), ("ich-two3", 4, 0, "[3@")):
            y = fresh()
            fresh()
            write_w([w, w] if name.startswith("ich-two") else [w], width - back, y)
            units = [esc] + [ord(c) for c in text]
            lines.append(f"L {name} {console_w(units, x if x >= 0 else width + x, y)} | end {rows(y, 6, width - 6)} | next {rows(y + 1, 4)}")
        lines.append(f"L setmode-back {k.SetConsoleMode(buffer, mode.value)}")
        # ScrollConsoleScreenBufferW: a first half landing in the buffer's last column.
        row = [w, 0x41, w, 0x42, w, 0x43]
        for name, source, dest in (("last-lead", (0, 1), 9), ("last-pair", (0, 1), 8), ("last-run", (0, 8), 2), ("last-run3", (0, 8), 3),
                                   ("last-run1", (0, 8), 1), ("last-mid", (3, 4), 9), ("last-trail", (1, 1), 9)):
            y = fresh()
            fresh()
            x0 = width - 10
            write_w(row, x0, y)
            rect = SMALL_RECT(x0 + source[0], y, x0 + source[1], y)
            ok = k.ScrollConsoleScreenBufferW(buffer, ctypes.byref(rect), None, at(x0 + dest, y), (ctypes.c_uint16 * 2)(0x23, 7))
            lines.append(f"L scroll-{name} {int(bool(ok))} | end {rows(y, 12, width - 12)} | next {rows(y + 1, 4)}")
        # Clip rectangles that end or begin between the halves.
        for name, source, dest, clip in (("clip-12", (0, 8), 6, (0, 12)), ("clip-9", (0, 8), 6, (0, 9)), ("clip-6", (0, 8), 6, (0, 6)),
                                         ("clip-from7", (0, 8), 6, (7, 20)), ("clip-from10", (0, 8), 6, (10, 20)),
                                         ("clip-left1", (2, 8), 0, (1, 20)), ("clip-left2", (2, 8), 0, (2, 20)), ("clip-left4", (2, 8), 0, (0, 4)),
                                         ("clip-fill1", (0, 8), 12, (1, 20)), ("clip-fill3", (0, 8), 12, (0, 3)),
                                         ("clip-inside", (0, 8), 6, (7, 12)), ("clip-one", (0, 8), 6, (10, 10)),
                                         ("clip-wide-all", (0, 8), 12, (0, 40)), ("clip-wide-even", (0, 8), 12, (2, 20)),
                                         ("clip-wide-odd", (0, 8), 12, (1, 20))):
            y = fresh()
            write_w(row, 0, y)
            rect = SMALL_RECT(source[0], y, source[1], y)
            clip_rect = SMALL_RECT(clip[0], y, clip[1], y)
            fill = 0x3042 if name.startswith("clip-wide") else 0x23
            ok = k.ScrollConsoleScreenBufferW(buffer, ctypes.byref(rect), ctypes.byref(clip_rect), at(dest, y), (ctypes.c_uint16 * 2)(fill, 7))
            lines.append(f"L scroll-{name} {int(bool(ok))} | {rows(y, 22)}")
        # The same with letters alone: a clip rectangle apart from the source, one that holds part of it.
        for name, source, dest, clip in (("plain-apart", (0, 3), 10, (8, 20)), ("plain-touch", (0, 3), 10, (3, 20)), ("plain-dest-out", (0, 3), 10, (0, 5)),
                                         ("plain-all", (0, 3), 10, (0, 20)), ("plain-apart-left", (10, 13), 2, (0, 8))):
            y = fresh()
            write_w([0x41, 0x42, 0x43, 0x44], source[0], y)
            rect = SMALL_RECT(source[0], y, source[1], y)
            clip_rect = SMALL_RECT(clip[0], y, clip[1], y)
            ok = k.ScrollConsoleScreenBufferW(buffer, ctypes.byref(rect), ctypes.byref(clip_rect), at(dest, y), (ctypes.c_uint16 * 2)(0x23, 7))
            lines.append(f"L scroll-{name} {int(bool(ok))} error {0 if ok else ctypes.get_last_error()} | {rows(y, 22)}")
        # ReadConsoleOutputA and W of rectangles that cut a character, code page 437.
        y = fresh()
        write_w([w, 0x3042, 0x41], 0, y)
        lines.append(f"L read-cut roa@0 {read_rect_at(False, 0, y, 3)} | roa@1 {read_rect_at(False, 1, y, 4)} | row@0 {read_rect_at(True, 0, y, 3)} | row@1 {read_rect_at(True, 1, y, 4)}")
        # ScrollConsoleScreenBufferA's fill byte.
        for code_page, byte in ((65001, 0xE9), (65001, 0x41), (65001, 0x01), (437, 0x82), (437, 0x01), (1252, 0xE9), (437, 0x7F), (1252, 0x01),
                                (65001, 0x7F), (932, 0x01), (932, 0x7F)):
            k.SetConsoleOutputCP(code_page)
            y = fresh()
            write_w([0x41, 0x42, 0x43, 0x44], 0, y)
            rect = SMALL_RECT(0, y, 3, y)
            ok = k.ScrollConsoleScreenBufferA(buffer, ctypes.byref(rect), None, at(6, y), (ctypes.c_uint16 * 2)(byte, 7))
            lines.append(f"L scrolla {code_page} {byte:02x} {int(bool(ok))} error {0 if ok else ctypes.get_last_error()} | {rows(y, 12)}")
        k.SetConsoleOutputCP(437)
        # A surrogate pair in two calls of WriteConsoleW.
        for name, x, first, second in (("split", 0, [0x41, 0xD83D], [0xDE00, 0x42]), ("split-alone", 0, [0xD83D], [0xDE00]),
                                       ("high-then-letter", 0, [0x41, 0xD83D], [0x42]), ("low-first", 0, [0x41], [0xDE00, 0x42]),
                                       ("split-edge", -2, [0x41, 0xD83D], [0xDE00, 0x42]), ("split-han", 0, [0xD840], [0xDC00, 0x42]),
                                       ("high-high-low", 0, [0xD83D], [0xD83D, 0xDE00])):
            y = fresh()
            fresh()
            one = console_w(first, x if x >= 0 else width + x, y)
            done.value = 0
            ok = k.WriteConsoleW(buffer, (ctypes.c_uint16 * len(second))(*second), len(second), ctypes.byref(done), None)
            two = f"{said(ok)} cursor {cursor()}"
            if x >= 0:
                lines.append(f"L pair-{name} {one} then {two} | {rows(y, 6)}")
            else:
                lines.append(f"L pair-{name} {one} then {two} | end {rows(y, 4, width - 4)} | next {rows(y + 1, 4)}")
        # WriteConsoleOutputCharacterW in two calls (no state between them).
        y = fresh()
        one = write_w([0x41, 0xD83D], 0, y)
        lines.append(f"L pair-woc {one} then {write_w([0xDE00, 0x42], 2, y)} | {rows(y, 6)}")

    def input_bytes():
        # N: WriteConsoleInputA's bytes outside ASCII, by input code page (#935).
        import struct
        k.CreateFileW.argtypes = [ctypes.c_wchar_p, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
        k.CreateFileW.restype = wintypes.HANDLE
        conin = k.CreateFileW("CONIN$", 0xC0000000, 3, None, 3, 0, None)
        if not conin or conin == wintypes.HANDLE(-1).value:
            lines.append(f"N no CONIN$ ({ctypes.get_last_error()})")
            return
        for name in ("WriteConsoleInputA", "WriteConsoleInputW", "ReadConsoleInputA", "ReadConsoleInputW", "PeekConsoleInputW", "PeekConsoleInputA"):
            getattr(k, name).argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p]
        k.GetNumberOfConsoleInputEvents.argtypes = [wintypes.HANDLE, ctypes.c_void_p]
        k.FlushConsoleInputBuffer.argtypes = [wintypes.HANDLE]
        input_cp = k.GetConsoleCP()

        def records(chars):
            return b"".join(struct.pack("<HHiHHHHI", 1, 0, 1, 1, 0, 0, c, 0) for c in chars)

        def read(wide, peek=False):
            count = wintypes.DWORD()
            k.GetNumberOfConsoleInputEvents(conin, ctypes.byref(count))
            if count.value == 0:
                return "0 :"
            buf = (ctypes.c_uint8 * (20 * 16))()
            got = wintypes.DWORD()
            name = ("Peek" if peek else "Read") + "ConsoleInput" + ("W" if wide else "A")
            if not getattr(k, name)(conin, buf, 16, ctypes.byref(got)):
                return f"!{ctypes.get_last_error()}"
            raw = bytes(buf)
            out = []
            for i in range(got.value):
                kind, _, down, repeat, vk, scan, ch, state = struct.unpack_from("<HHiHHHHI", raw, 20 * i)
                out.append(f"{ch:04x}" if kind == 1 else f"type{kind}")
            return f"{got.value} : " + " ".join(out)

        for code_page, cases in ((65001, (("e9", [0xE9]), ("utf8", [0xC3, 0xA9]), ("ascii", [0x41]), ("high-word", [0x1141]))),
                                 (437, (("82", [0x82]), ("01", [0x01]))), (1252, (("e9", [0xE9]),)),
                                 (932, (("pair", [0x82, 0xA0]), ("kana", [0xB1]), ("lead", [0x82]), ("lead-letter", [0x82, 0x41]), ("pair-word", [0x82A0]))),
                                 (936, (("pair", [0xD6, 0xD0]),))):
            ok = k.SetConsoleCP(code_page)
            lines.append(f"N {code_page} set {int(bool(ok))} now {k.GetConsoleCP()}")
            if not ok:
                continue
            for name, chars in cases:
                data = records(chars)
                for wide in (True, False):
                    k.FlushConsoleInputBuffer(conin)
                    done.value = 0
                    ok = k.WriteConsoleInputA(conin, data, len(chars), ctypes.byref(done))
                    # (Bytes are only peeked at: a read of half a character might wait.)
                    wrote = said(ok)
                    lines.append(f"N {code_page} {name} wcia {wrote} | peek{'w' if wide else 'a'} {read(wide, True)}")
            # Written wide, read as bytes.
            for name, units in (("w-e9", [0xE9]), ("w-kana", [0x3042]), ("w-han", [0x4E2D]), ("w-pair", [0xD83D, 0xDE00]), ("w-half", [0xFF71])):
                k.FlushConsoleInputBuffer(conin)
                done.value = 0
                ok = k.WriteConsoleInputW(conin, records(units), len(units), ctypes.byref(done))
                wrote = said(ok)
                lines.append(f"N {code_page} {name} wciw {wrote} | peeka {read(False, True)} | peekw {read(True, True)}")
        k.FlushConsoleInputBuffer(conin)
        k.SetConsoleCP(input_cp)
        k.CloseHandle(conin)

    def input_cuts():
        # M: reads with room for part of a character's bytes (#951), and
        # ReadConsoleA / ReadFile of typed characters, by input code page.
        import struct
        k.CreateFileW.argtypes = [ctypes.c_wchar_p, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
        k.CreateFileW.restype = wintypes.HANDLE
        conin = k.CreateFileW("CONIN$", 0xC0000000, 3, None, 3, 0, None)
        if not conin or conin == wintypes.HANDLE(-1).value:
            lines.append(f"M no CONIN$ ({ctypes.get_last_error()})")
            return
        for name in ("WriteConsoleInputW", "ReadConsoleInputA", "ReadConsoleInputW", "PeekConsoleInputW", "PeekConsoleInputA"):
            getattr(k, name).argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p]
        k.ReadConsoleA.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p, ctypes.c_void_p]
        k.ReadFile.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p, ctypes.c_void_p]
        k.GetNumberOfConsoleInputEvents.argtypes = [wintypes.HANDLE, ctypes.c_void_p]
        k.FlushConsoleInputBuffer.argtypes = [wintypes.HANDLE]
        k.SetConsoleMode.argtypes = [wintypes.HANDLE, wintypes.DWORD]
        k.GetConsoleMode.argtypes = [wintypes.HANDLE, ctypes.c_void_p]
        input_cp = k.GetConsoleCP()
        old_mode = wintypes.DWORD()
        k.GetConsoleMode(conin, ctypes.byref(old_mode))
        lines.append(f"M input mode {old_mode.value:x}")

        def key(ch, vk=0, scan=0, down=1):
            return struct.pack("<HHiHHHHI", 1, 0, down, 1, vk, scan, ch, 0)

        def write(units, enter=False):
            data = b"".join(key(u, 0x41 if u == 0x41 else 0) for u in units)
            count = len(units)
            if enter:
                data += key(0x0D, 0x0D, 0x1C)
                count += 1
            done.value = 0
            k.WriteConsoleInputW(conin, data, count, ctypes.byref(done))
            return done.value

        def events():
            count = wintypes.DWORD()
            k.GetNumberOfConsoleInputEvents(conin, ctypes.byref(count))
            return count.value

        def records(name, length):
            # One record call with room for `length` records: what it gave.
            if events() == 0:
                return "0 :"
            buf = (ctypes.c_uint8 * (20 * 16))()
            got = wintypes.DWORD()
            if not getattr(k, name)(conin, buf, length, ctypes.byref(got)):
                return f"!{ctypes.get_last_error()}"
            raw = bytes(buf)
            out = []
            for i in range(got.value):
                kind, _, down, repeat, vk, scan, ch, state = struct.unpack_from("<HHiHHHHI", raw, 20 * i)
                out.append(f"{ch:04x}" if kind == 1 else f"type{kind}")
            return f"{got.value} : " + " ".join(out)

        def guarded(call):
            # A read that might wait: on a thread of its own; if it has
            # not returned after two seconds, a Z and Enter are typed for
            # it and the line says "waited".
            result = []
            thread = threading.Thread(target=lambda: result.append(call()), daemon=True)
            thread.start()
            thread.join(2)
            if thread.is_alive():
                write([0x5A], True)
                thread.join(5)
                return "waited " + (result[0] if result else "stuck")
            return result[0]

        def text_read(fn, length):
            buf = (ctypes.c_uint8 * 64)()
            got = wintypes.DWORD()
            if fn == "ReadConsoleA":
                ok = k.ReadConsoleA(conin, buf, length, ctypes.byref(got), None)
            else:
                ok = k.ReadFile(conin, buf, length, ctypes.byref(got), None)
            if not ok:
                return f"!{ctypes.get_last_error()}"
            return f"{got.value} : " + bytes(buf[: got.value]).hex()

        def text_reads(fn, lengths, total):
            # Reads of `lengths` bytes until `total` bytes came (or one gave nothing).
            out, seen = [], 0
            for length in lengths:
                if seen >= total:
                    break
                said_ = guarded(lambda: text_read(fn, length))
                out.append(f"{length}> {said_}")
                try:
                    seen += int(said_.split(" ")[0])
                except ValueError:
                    break
            return " | ".join(out)

        for code_page in (932, 936, 949, 950, 65001, 437):
            ok = k.SetConsoleCP(code_page)
            lines.append(f"M {code_page} set {int(bool(ok))} now {k.GetConsoleCP()}")
            if not ok:
                continue
            k.SetConsoleMode(conin, 0)
            for name, units in (("han-a", [0x4E2D, 0x41]), ("han-han", [0x4E2D, 0x4E2D]), ("a-han", [0x41, 0x4E2D])):
                # Record reads of one record at a time.
                k.FlushConsoleInputBuffer(conin)
                wrote = write(units)
                parts = [f"events {events()}"]
                for _ in range(6):
                    if events() == 0:
                        break
                    parts.append(f"ra1 {records('ReadConsoleInputA', 1)} ({events()})")
                lines.append(f"M {code_page} {name} wciw {wrote} | " + " | ".join(parts))
                # Peeks with room for one and two, a read of one, then
                # what a peek and a read of the W records give.
                k.FlushConsoleInputBuffer(conin)
                wrote = write(units)
                parts = [f"pa1 {records('PeekConsoleInputA', 1)}", f"pa2 {records('PeekConsoleInputA', 2)}",
                         f"ra1 {records('ReadConsoleInputA', 1)} ({events()})", f"pa4 {records('PeekConsoleInputA', 4)}",
                         f"pw4 {records('PeekConsoleInputW', 4)}", f"rw4 {records('ReadConsoleInputW', 4)} ({events()})"]
                lines.append(f"M {code_page} {name}-mixed wciw {wrote} | " + " | ".join(parts))
                # A read with room for three records.
                k.FlushConsoleInputBuffer(conin)
                wrote = write(units)
                lines.append(f"M {code_page} {name}-three wciw {wrote} | ra3 {records('ReadConsoleInputA', 3)} ({events()})"
                             f" | ra3 {records('ReadConsoleInputA', 3)} ({events()})")
            # ReadConsoleA and ReadFile of typed characters: in line mode
            # (7: processed, line, echo) with an Enter, and raw (mode 0).
            for fn in ("ReadConsoleA", "ReadFile"):
                for name, lengths in (("whole", [64]), ("ones", [1, 1, 1, 1, 1, 1, 1, 1]), ("twos", [2, 2, 2, 2, 2])):
                    k.FlushConsoleInputBuffer(conin)
                    k.SetConsoleMode(conin, 7)
                    wrote = write([0x4E2D, 0x41, 0x4E2D], True)
                    total = {65001: 3 + 1 + 3 + 2, 437: 1 + 1 + 1 + 2}.get(code_page, 2 + 1 + 2 + 2)
                    lines.append(f"M {code_page} {fn}-line-{name} wciw {wrote} | {text_reads(fn, lengths, total)}")
                    k.FlushConsoleInputBuffer(conin)
                    k.SetConsoleMode(conin, 0)
                    wrote = write([0x4E2D, 0x41])
                    total = {65001: 3 + 1, 437: 1 + 1}.get(code_page, 2 + 1)
                    lines.append(f"M {code_page} {fn}-raw-{name} wciw {wrote} | {text_reads(fn, lengths, total)} | left {events()}")
        k.FlushConsoleInputBuffer(conin)
        k.SetConsoleMode(conin, old_mode.value)
        k.SetConsoleCP(input_cp)
        k.CloseHandle(conin)

    for name, body in (("more", more), ("surrogates", surrogates), ("cuts", cuts), ("scrolls", scrolls), ("halves", halves), ("ansi", ansi),
                       ("double_byte", double_byte), ("no_wrap", no_wrap), ("double_byte_more", double_byte_more), ("leftover", leftover),
                       ("input_bytes", input_bytes), ("input_cuts", input_cuts)):
        # OEMFIT_GROUPS=a,b: those groups alone.
        only = os.environ.get("OEMFIT_GROUPS")
        if only and name not in only.split(","):
            continue
        group(name, body)
    watchdog.cancel()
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
    if os.environ.get("OEMFIT_ONLY") == "planes":
        return planes(out_dir)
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


def own_console():
    """A console of the program's own and a screen buffer of it."""
    k = kernel32
    k.FreeConsole()
    if not k.AllocConsole():
        return None
    buffer = k.CreateConsoleScreenBuffer(0xC0000000, 3, None, 1, None)
    return None if not buffer or buffer == wintypes.HANDLE(-1).value else buffer


def console_prototypes():
    k = kernel32
    k.ReadConsoleOutputCharacterW.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]
    k.ReadConsoleOutputAttribute.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p]
    k.ScrollConsoleScreenBufferW.argtypes = [wintypes.HANDLE, ctypes.c_void_p, ctypes.c_void_p, wintypes.DWORD, ctypes.c_void_p]


def planes(out_dir):
    """Every character of planes 2 and 3 (#935; OEMFIT_ONLY=planes), in a
    process of its own: console-planes.txt has "Q first count [codes]"
    for each 0x100 of them: how many took two cells, and those that did
    not when 16 or fewer."""
    k = kernel32
    console_prototypes()
    os.makedirs(out_dir, exist_ok=True)
    with open(os.path.join(out_dir, "console-planes.txt"), "w", encoding="ascii", newline="\n") as f:
        def say(text):
            f.write(text + "\n")
            f.flush()
        faulthandler.enable(file=f)
        buffer = own_console()
        say(f"# buffer {int(bool(buffer))}")
        done = wintypes.DWORD()
        attrs = (ctypes.c_uint16 * 2)()
        dots3 = (ctypes.c_uint16 * 3)(0x2E, 0x2E, 0x2E)
        pair = (ctypes.c_uint16 * 2)()
        first = int(os.environ.get("OEMFIT_PLANES_FIRST", "20000"), 16)
        for block in range(first, 0x40000, 0x100):
            narrow = []
            failed = 0
            for code in range(block, block + 0x100):
                k.WriteConsoleOutputCharacterW(buffer, dots3, 3, 0, ctypes.byref(done))
                v = code - 0x10000
                pair[0] = 0xD800 + (v >> 10)
                pair[1] = 0xDC00 + (v & 0x3FF)
                if not k.WriteConsoleOutputCharacterW(buffer, pair, 2, 0, ctypes.byref(done)):
                    failed += 1
                if not k.ReadConsoleOutputAttribute(buffer, attrs, 2, 0, ctypes.byref(done)):
                    failed += 1
                if attrs[0] & 0x100 == 0:
                    narrow.append(code)
            text = " ".join(f"{c:x}" for c in narrow) if 0 < len(narrow) <= 16 else ""
            say(f"Q {block:x} {0x100 - len(narrow)} {text}".rstrip() + (f" failed {failed}" if failed else ""))
        say("# done")


if __name__ == "__main__":
    main()
