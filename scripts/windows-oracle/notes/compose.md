---
program: compose.py
issues: [838, 935, 836]
prints: "compose.txt: which UTF-16 units WideCharToMultiByte's WC_COMPOSITECHECK takes for nonspacing marks, every ..."
kept_as:
  - crates/otw-win32-core/src/win32/unicode/testdata/compose-windows.txt
---

# compose: `compose.py`

| Program | Prints | Kept as |
| --- | --- | --- |
| `compose.py` (Python, ctypes; no build) | `compose.txt`: which UTF-16 units WideCharToMultiByte's WC_COMPOSITECHECK takes for nonspacing marks, every pair of a base and a mark it composes (and the character, read back from 38 code pages), what each pair becomes in OTW's code pages, MultiByteToWideChar's MB_COMPOSITE decomposition of every character of those code pages, and single calls: chains of marks, the flags together, surrogates, buffers too small (#838; without MB_COMPOSITE and in the double-byte code pages too, and FoldStringW's MAP_PRECOMPOSED of each pair, #935) | `crates/otw-win32-core/src/win32/unicode/testdata/compose-windows.txt`; `scripts/gen-compose.py` generates `unicode/compose.rs` from it and unicode.org's UnicodeData.txt |

Runs 50469959640, 50470889578, 50471533257 and 50471739821 (2026-12-19,
Windows Server 2025 10.0.26100.34034, image win25-vs2026 20261213.340.1,
the two Python scripts alone on branch `ci-838`): `compose.py` (#838; the
last run's output is kept) and `oemfit.py`'s console lines for #836 and
#837 (the third run's are kept). A GitHub runner's step has a console
(GetConsoleOutputCP answers), and AllocConsole after FreeConsole gives
the probe one of its own, 110 x 30 cells. Runs 50468674883 and
50469211181 before them were cancelled after ten minutes in the console
step: with ENABLE_WRAP_AT_EOL_OUTPUT off and no virtual-terminal
processing (output mode 1), WriteConsoleW of a double-width character
with the cursor in the last column does not return. The first two of
the four runs above reached the same call again (their other lines are
complete): the probe's watchdog found the main thread still in it after
90 and 60 seconds; in the first of them the step then lasted until its
five-minute limit although the watchdog had called os._exit, in the
second it ended at once. The probe now leaves that call out, writes each
line to a progress file as it goes and stops itself after a minute; the
workflow's step has a time limit as well.
