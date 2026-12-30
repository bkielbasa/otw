---
program: locale2924.c locale2924n.cpp
issues: [2924]
prints: "What setlocale and _wsetlocale give back for locale names and what localeconv then holds, and which functions of the UCRT, the C++ library and MSVCRT.DLL read and write floating-point numbers with LC_NUMERIC's decimal point (printf, scanf, strtod and their _l forms, _gcvt, _ecvt, std::to_string, iostreams)"
kept_as:
  - crates/otw-win32-core/src/win32/ucrt/testdata/locale2924-windows.txt
---

# locale2924: `locale2924.c`, `locale2924n.cpp`

`cl /nologo /W3 /MT` (`/EHsc` for the .cpp), x64 and x86, workflow
`locale2924.yml` (add the two `cl` steps of `locale2924n.cpp` to it), from
the throwaway branch `ci-2924` (deleted after each run). `locale2924.c`
prints `A [name] ret=[...] after=[...]` for setlocale and `W [name] ...` for
_wsetlocale, then localeconv's fields (hex bytes for the narrow separators,
`-` for none). `locale2924n.cpp` prints one line per function, locale and
input; doubles as their bits.

## Runs

- 52638645648 (2026-12-30, `locale2924.c`, 63 names): every job success,
  Server 2025 and 2022 the same.
- 52643929694 (2026-12-30, both): every job success. `locale2924n.cpp` gave
  the same lines on both servers, x64 and x86. `locale2924.c` differs
  between them in one thing: fr-FR's wide thousands separator is U+202F on
  Server 2025 and U+00A0 on Server 2022.
- 52644373407 (2026-12-30, `locale2924n.cpp` with its `S`, `N` and
  `C loc=x+y` lines, Server 2022).

## What it found: names and localeconv

- The UCRT takes `en_GB`, `en-GB`, `en-gb`, `English_United Kingdom` with
  any code page or none, `eng`, ISO names with `.UTF-8` or a trailing point,
  and the two letters alone (`en`, `pl`, `de`, `fr`, `ru`, `cs`, `ja`,
  `el`, `xx_YY`), given back as typed; `uk` is the United Kingdom and comes
  back in the long form. `English_United Kingdom.65001` and
  `Russian_Russia.65001` come back with `.utf8`.
- Refused: a numeric code page after an ISO or two-letter name
  (`en_GB.1252`, `en.1252`, `en_GB.65001`), `C.UTF-8`, `POSIX`, `Klingon`,
  `English_Nowhere.1252`, `English_United_Kingdom.1252`, ` en_GB`,
  `Czech_Czech Republic.1250`.
- MSVCRT.DLL refuses `pl`, `en`, `de`, `fr`, `ru`, `ru-RU`, `uk-UA` and
  `English_United Kingdom.65001`; it takes `uk`.
- Numbers (decimal point, thousands separator, grouping 3): en-US, en-GB,
  ja-JP `.` `,`; pl-PL, fr-FR, ru-RU, cs-CZ, uk-UA `,` U+00A0; de-DE, el-GR
  `,` `.`; C `.` and none.
- The narrow thousands separator is converted in LC_CTYPE's conversion,
  whatever named LC_NUMERIC: A0 in "C" and 1250, FF in 852, C2 A0 in UTF-8.
- `_getmbcp()` is 0 in every locale measured.

## What it found: the decimal point

- Every `%f %e %g %a` of the printf families (narrow, wide, `_s`, `_p`,
  stream, MSVCRT's) writes LC_NUMERIC's point. No grouping. `inf` and `nan`
  are unaffected.
- `strtod`, `wcstod`, `strtof`, `strtold` and the wide ones, `atof`,
  `_wtof`, `_atodbl`, `_atoflt`, `_atoldbl`, `scanf`'s floating-point
  fields and MSVCRT's take it in place of `.`, which is then no part of a
  number: German "1.5" is 1, "0x1,8p1" is 3. Separators are never read.
- `_gcvt` and `_gcvt_s` write it; `_ecvt` and `_fcvt` write no point.
- `_l` functions use their locale's (made with LC_ALL or LC_NUMERIC; a
  LC_CTYPE one has "C"'s); NULL is the current one. `_get_current_locale`
  keeps the point it was made with.
- `std::to_string` and `std::stod` follow the C locale; iostreams of the
  classic locale do not.
- A thread's own locale (`_configthreadlocale`) has its own point.
- A scan whose input ends after a sign, the point or both answers -1.
