---
program: locale2924.c
issues: [2924]
prints: "What the UCRT's setlocale and _wsetlocale give back for 63 names (the name given, NULL for a refused one), and what localeconv's decimal point and thousands separator, _getmbcp, printf's %.2f, strtod of 1234,5 and of 1234.5 then read"
kept_as: []
---

# locale2924: `locale2924.c`

`cl /nologo /W3 /MT locale2924.c`, x64 and x86, workflow `locale2924.yml`,
Server 2025 and Server 2022, from the throwaway branch `ci-2924` (deleted
after the run). Output lines: `A [name] ret=[...] after=[...]` for
setlocale, `W [name] ...` for _wsetlocale, then `mbcp dp ts grp fmt comma
dot` (hex bytes for the separators, `-` for none).

## Runs

- 52638645648 (2026-12-30): every job success. Server 2025 and Server
  2022 gave the same lines, x64 and x86 the same but for the header; the
  W lines are the A lines' again.

## What it found

- The names UCRT takes that OTW refused: `en_GB`, `en-GB`, `en-gb`,
  `English_United Kingdom[.1252|.utf8|.UTF-8|.65001|.437|.850|.1250]`,
  `English_United Kingdom`, `eng` (= English_United Kingdom.1252),
  `en_GB.UTF-8`, `en_GB.`, `en_US.UTF-8`, `ja_JP`, `de_DE`, `fr_FR`, `pl_PL`.
- An ISO name with a numeric code page is refused: `en_GB.1252`,
  `en_US.1252`, `fr-FR.1252`, `ja-JP.932`, `xx-YY.1252`, `en_GB.9999`.
- ISO names are given back as typed (`en_GB`, `en-gb`, `pl-PL`), the others
  in the long form (`English` = English_United States.1252, `.1252`, `""`).
- Refused: `C.UTF-8`, `POSIX`, `Klingon`, `English_Nowhere.1252`,
  `English_United_Kingdom.1252`, ` en_GB`, `English_United Kingdom.abc`.
- Accepted and not taken here (OTW does not match them yet): `en` alone
  given back as `en`, `pl` as `pl`, `xx_YY` as `xx_YY`,
  `English_United Kingdom.1252 ` (trailing space) given back without it,
  `English_United Kingdom.65001` as the UTF-8 name.
- Numbers (decimal point, thousands separator, grouping):
  - en-US, en-GB, ja-JP: `.` `,` and 3; `xx_YY` also `.` `,` 3.
  - pl-PL, fr-FR: `,` U+00A0 (byte A0 in the code page) and 3.
  - de-DE, el-GR (Greek_Greece.1253): `,` `.` and 3.
  - C: `.`, no separator, no grouping.
  - `printf("%.2f", 1234567.891)` and `strtod("1234,5")` follow the
    locale's point: `1234567,89` and `1234,5` in pl-PL; `1234567.89` and
    `1234` in en-GB. So a program's formatting and parsing are the
    locale's, and not only localeconv's.
- `_getmbcp()` is 0 in every locale measured.
