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
says which Windows it was and where it ran. The files are measurements to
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
    for code_page in code_pages:
        code_page_file(out_dir, code_page)
        print(f"cp{code_page}.txt", flush=True)
    char_to_oem_file(out_dir)
    try:
        console = console_files(out_dir, code_pages)
    except Exception as error:  # a console is a bonus: record why there is none
        console = f"error: {error!r}"
    print(f"console: {console}", flush=True)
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
    }
    with open(os.path.join(out_dir, "meta.txt"), "w", encoding="utf-8", newline="\n") as f:
        f.writelines(f"{key}: {value}\n" for key, value in meta.items())
    print(open(os.path.join(out_dir, "meta.txt"), encoding="utf-8").read())


if __name__ == "__main__":
    main()
