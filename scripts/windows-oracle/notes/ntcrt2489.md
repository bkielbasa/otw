---
program: ntcrt2489.c
issues: [2489]
prints: "What ntdll.dll answers for the C runtime functions it exports (strings, memory, sorting, numbers, printf and scanf, character classes, maths and the 32-bit _CI*, _ftol* and _libm_sse2_*_precise helpers), next to msvcrt.dll and ucrtbase.dll; msvcp60.dll's wide-character functions, msvcirt.dll's class exception and ucrtbase.dll's setjmp."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/ntcrt2489-windows.txt
---

# ntcrt2489: `ntcrt2489.c`

`cl /nologo /W3 /MT ntcrt2489.c` for x64 and x86 (`ilammy/msvc-dev-cmd`),
workflow `ntcrt2489.yml`, Server 2025 and Server 2022 in a matrix, from the
throwaway branch `ci-2489` (runs 52403804525 and 52404746292; the second
has more cases and is the one kept). The program asks each function of
GetProcAddress in the DLL named; what a DLL does not export prints nothing.

- `ntcrt2489 calls P [N]`: `BITS P CALL => ret= [errno=] [error=]
  [buf=] ...`, as `crt2256.c` prints them. P is `n` (ntdll), `m` (msvcrt),
  `u` (ucrtbase) or `p` (msvcp60). `errno` is the DLL's own. `932:` or
  `1252:` before a call: after MSVCRT's `setlocale` to that code page.
- `ntcrt2489 classes P`: how many characters a function answers other than
  0 for, and an FNV hash of each one and its answer (for `iswctype`, 1).
- `ntcrt2489 x87 P` (32-bit): the compiler's helpers.
- `ntcrt2489 other P`: which addresses two DLLs share, `setjmp`, and the
  class `exception`.

In the kept lines `x` and `n` before the DLL's letter are x64 and x86.

## What it showed

- NTDLL has an `errno` of its own (`_errno`). Only a number that does not
  fit (`_atoi64`, `strtol` and their kin) and the maths functions set it;
  a refused argument sets none and calls no handler.
- NTDLL has no locale: `_stricmp`, `_strlwr`, `_wcsupr_s` change and fold
  A to Z alone, whatever MSVCRT's `setlocale` was told. `mbstowcs`,
  `wcstombs` and `toupper` go through the ANSI code page.
- `atoi` and `atol` keep the low 32 bits of a number that does not fit.
- Its printf and scanf functions have no floating point: `%f` is an
  unknown conversion and takes no argument. An unknown one writes its
  letter, or ends a `_s` function with -1. `%Z` is an ANSI_STRING, `%wZ` a
  UNICODE_STRING; `%hhd` is `%hd`. The `_s` functions put a NUL in the
  last place they may write to besides the text's own.
- The comparisons without regard to case give the difference of the two
  characters, but -1 or 1 from the narrow ones in a 32-bit program.
- NTDLL's `_ftol2_sse` gives 64 bits, MSVCRT's 32. Server 2022's NTDLL has
  no `_libm_sse2_*_precise`.
- MSVCP60's `btowc`, `mbrlen`, `mbrtowc`, `mbsrtowcs`, `wcrtomb`,
  `wcsrtombs` and `wctob` are MSVCRT's; `towctrans`, `wctrans` and
  `wctype` are its own, and its `wctype("blank")` is 0. `wctob` gives the
  byte as a signed `char`: 233 is -23. Its `mbstate_t` is one `int`.
- MSVCIRT's class `exception` is laid out and answers as MSVCRT's.
- The x64 ucrtbase's `setjmp` is its `__intrinsic_setjmp`.

## Not kept

The functions' addresses; `%hs` in `swscanf_s` and `%ls` in `sscanf_s`
(their buffers held what was there before); the last digits in which a
32-bit program's `cos(1e22)` and `pow(2.5, 0.5)` differ from a 64-bit
one's; `sscanf_s` of NULL, which faults; what OTW answers otherwise of
MSVCRT's own functions (in the follow-up issue). Whether the `_CI*`
helpers set `errno` was not measured.
