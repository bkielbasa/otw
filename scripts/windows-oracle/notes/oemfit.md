---
program: oemfit.py
issues: [827, 836, 837, 934, 935, 951, 781, 808, 813, 823, 825]
prints: "WideCharToMultiByte of every BMP code point in code pages 437, 850, 852 and 866, with best fit and with ..."
kept_as:
  - crates/otw-win32-core/src/win32/unicode/oem_bestfit.rs
---

# oemfit: `oemfit.py`

| Program | Prints | Kept as |
| --- | --- | --- |
| `oemfit.py` (Python, ctypes; no build) | WideCharToMultiByte of every BMP code point in code pages 437, 850, 852 and 866, with best fit and with WC_NO_BEST_FIT_CHARS (bytes, lpUsedDefaultChar), MultiByteToWideChar of every byte (plain, MB_USEGLYPHCHARS, MB_ERR_INVALID_CHARS), CharToOemA/W and OemToCharA/W, and each unit through a console screen buffer (WriteConsoleOutputCharacterW, ReadConsoleOutputCharacterA); `console-wide.txt`: what a double-width character takes of a screen buffer (the W and A reads of its cells, their attributes, ReadConsoleOutput, the cursor after WriteConsoleW, fills, the last column, writing over a half; #827; then, in a console of its own, halves that do not pair up in WriteConsoleOutputW, surrogate pairs, escape sequences and ScrollConsoleScreenBuffer cutting a character in half, the A functions' bytes outside ASCII in code page 65001, the double-byte code pages 932, 936, 949 and 950 (two bytes in one call and in two, the counts the A functions give, reads that end inside a character), and a row that does not wrap; #836, #837, #934; a scroll's clip rectangle, ScrollConsoleScreenBufferA's fill byte, a surrogate pair in two calls, WriteConsoleInputA's bytes by input code page; #935; `OEMFIT_ONLY=console-wide` runs that alone, `OEMFIT_ONLY=planes` the count of cells of every character of planes 2 and 3, `console-planes.txt`; its S, C, R, H, A, D, W, K and L lines are kept as `crates/otw-win32-core/src/win32/console/testdata/console-cells-windows.txt`, which `windows_console_measurements` replays, its N lines as `console-input-windows.txt` there, which `console_input_in_the_input_code_page` replays, its M lines (ReadConsoleInputA, PeekConsoleInputA, ReadConsoleA and ReadFile with room for part of a character's bytes, #951) as `console-input-cuts-windows.txt`, which `console_input_cut_short` replays; `OEMFIT_GROUPS=input_cuts` runs one group of the console lines alone); with code pages named (`oemfit.py OUT 932 936 949 950 1253`), `cpNNN.txt` of each, a double-byte one's every lead byte with every second byte too; `meta.txt` names the Windows build and the run (#781) | not kept: `scripts/gen-oem-bestfit.py --dir out/oemfit` generates `crates/otw-win32-core/src/win32/unicode/oem_bestfit.rs` from it, after checking the plain mappings against `oem.rs`; `scripts/gen-dbcs.py --dir out/oemfit --single 1253` generates `unicode/dbcs_tables.rs` (#934, #915), after checking every measured line against the tables |

Run 50305170450 (2026-12-18, Windows Server 2025 10.0.26100.34034, image
win25-vs2026 20261213.340.1, this workflow on branch `ci-781`): #781's
steps, `oemfit.py` and `guests.py` (Python 3.12 from actions/setup-python,
no build), and `textanalyzer.cpp` with #808/#813's AnalyzeBidi strings
(#818: its `bidi` lines are in the analyzer's tests; OTW already answered every one of them). `scripts/gen-oem-bestfit.py` made `oem_bestfit.rs` from it. Runs
50303745427 and 50304306890 (2026-12-18, Windows Server 2022
10.0.20348.6019, the same two scripts from a workflow of their own before
they moved here) measured the very same conversions; their guests' output
was the same but for USP's widths of one line and its count of scripts.

Runs 50307884638 and 50309333321 (2026-12-18, Windows Server 2025
10.0.26100.34034, the Python steps alone on branch `ci-823`): WCTOMB with
more cases, to settle #823 (WC_COMPOSITECHECK with each way of treating
what it cannot compose, the flags code pages and UTF-8 refuse), #825
(which hooks SetWindowsHookEx refuses, a message's text along a hook
chain in either order, the hooks' wParam for another thread's message)
and #826 (OemToCharA/W and MB_USEGLYPHCHARS; MultiByteToWideChar's flags),
and `oemfit.py`'s `console-wide.txt` (#827). `wctomb_guest_lines_conversions`
(crates/otw-win32-core/src/win32/unicode/wctomb_guest.rs) holds what the second printed. In the first, SetWindowsHookExA for every thread
with the program's own module (`GetModuleHandleA(0)`) failed with
ERROR_HOOK_NEEDS_HMOD for every kind but the low-level ones; that check
is no longer in the program (#835).

Runs 50481522207, 50482149726, 50482453464 and 50482772179 (2026-12-19,
Windows Server 2025 10.0.26100.34034, image win25-vs2026 20261213.340.1,
the two Python scripts alone on branch `ci-934`; the last run's output is
kept): `oemfit.py` for code pages 932, 936, 949, 950 and 1253 and its
console lines for #934 and #935, `compose.py`'s lines for #935. The
first two runs ended in the console step with exit code 1 and no
message, the third with 0xC0000005 after its last line: not the console,
but the probe, which read 22 cells into ctypes buffers made for 16
(`read_w`, `read_attrs`), and the heap went wrong some calls later. A
ctypes probe that dies without a traceback has most likely written past
a buffer of its own: look there before suspecting Windows. What the runs
say, beyond the lines the tests replay:
- every character of planes 2 and 3 takes two cells, U+2FFFE, U+2FFFF,
  U+3FFFE and U+3FFFF one (`console-planes.txt`);
- FoldStringW(MAP_PRECOMPOSED) composes by Unicode's table, not
  WC_COMPOSITECHECK's (it leaves pairs alone that WC_COMPOSITECHECK
  composes, and the other way round), so it does not say what the 22
  pairs become that no code page has;
- SetConsoleOutputCP and SetConsoleCP take 932, 936, 949 and 950 on an
  English Windows.
