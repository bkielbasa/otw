---
program: crtlocale.c
issues: [796, 915]
prints: "the C run-time's conversions in a _locale_t (#796), each DLL's functions looked up with GetProcAddress: which ..."
kept_as:
  - crates/otw-win32-core/src/win32/ucrt/testdata/crtlocale-ucrtbase.txt
  - crates/otw-win32-core/src/win32/ucrt/testdata/crtlocale-msvcrt.txt
---

# crtlocale: `crtlocale.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `crtlocale.c` run as `crtlocale.exe ucrtbase` and `crtlocale.exe msvcrt` | the C run-time's conversions in a `_locale_t` (#796), each DLL's functions looked up with GetProcAddress: which `_l` names it exports, which names `_create_locale` takes and what code page each makes, then `_mbstowcs_l`, `_mbstowcs_s_l`, `_wcstombs_l`, `_wcstombs_s_l`, `_mbtowc_l`, `_mblen_l`, `_wctomb_l`, `_wctomb_s_l`, `_mbstrlen_l`, `_mbstrnlen_l` and the printf family with a locale (`__stdio_common_v*printf`; MSVCRT's `_sprintf_l`, `_snwprintf_l` and their kin) in locales ".1250", ".1252", "C", ".UTF8", LC_NUMERIC and LC_CTYPE ones, NULL and `_get_current_locale`'s, while setlocale's is "C" and ".1250": return values, errno and the whole buffer | `crates/otw-win32-core/src/win32/ucrt/testdata/crtlocale-ucrtbase.txt` and `crtlocale-msvcrt.txt` (replayed line by line in `ucrt/locale_tests.rs`) |

Runs 50468585178, 50468735445 and 50469138429 (2026-12-19, Windows Server
2025 10.0.26100.34034, `cl /nologo /W3 crtlocale.c`, run as `crtlocale.exe
ucrtbase` and `crtlocale.exe msvcrt` for x64 and x86, from a workflow of
its own on branch `ci-796`): #796. The third's 64-bit output is kept; the
32-bit one is the same but for its first line. The first run ended in
ucrtbase itself (c0000005): `%.1hs` in wide output with a ".UTF8" locale,
the precision ending inside a UTF-8 character; the program no longer asks
that. What it settled: a `_locale_t` converts as its LC_CTYPE says
whatever setlocale's locale is then or later (`_get_current_locale`'s is
a copy too), NULL is setlocale's, a locale of another category converts
as "C", `_free_locale(NULL)` does nothing. `_create_locale` gives NULL
for a category outside 0-5, no name and a name it does not know;
MSVCRT.DLL knows no UTF-8, no "pl-PL" names and no language without its
country before a code page ("Polish.1250", "Polish.OCP"). Both DLLs
convert alike but for two things. MSVCRT's wcstombs in "C" with no
destination counts without looking at the characters. And MSVCRT's
narrow printf functions with a locale (`_sprintf_l`, `_snprintf_l`...)
convert `%ls` and `%lc` in setlocale's locale, not in the one given;
its wide ones (`_snwprintf_l`...) read `%hs` and `%hc` in the one given,
as the UCRT does both ways. `_vswprintf_l` takes no count in MSVCRT.
Details that are the same in every locale: wcstombs with a destination
fails only for a character among those it writes, in a code page after
writing all of them with '?'; mbtowc and mblen give -1 without touching
errno for the start of a UTF-8 character cut short, the UCRT's mbtowc
(not its mblen) fails with EILSEQ for any UTF-8 character of more than
one byte when given exactly 2 bytes, and gives U+FFFD for one past
U+FFFF; a wide character narrow output cannot say ends `%ls` (-1) but
is left out of `%lc` (errno alone tells).

Run 50481356412 (2026-12-19, the same Windows, a trimmed copy of this
workflow on branch `ci-915` running the same two commands for x64): #915.
Its output replaced the two files: the same lines, and the stream
printers once more with the file opened "wb" (`mode=wb`) and one more
format, `w_ls_fit` (`[%ls]\n` of U+00B3, ł, ж and x). Wide output to a
stream opened "wb" is the UTF-16 units in both DLLs. To one opened "w"
it is bytes, the count still the units': the UCRT converts in the locale
given as WideCharToMultiByte does, best fits and `?` (in "C" `?` past
U+00FF), and leaves errno alone; MSVCRT converts in setlocale's locale
whatever the one given is, takes best fits too (U+00B3 is `3` in 1250)
and leaves out a character with none, errno EILSEQ. Both write a line
feed as CR LF there.
