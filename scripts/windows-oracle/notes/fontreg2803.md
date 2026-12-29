---
program: fontreg2803.c
issues: [2803]
prints: "The registry's Fonts key as Windows ships it: every value (name, type, data, whether its file is in the fonts folder), and for each TrueType style EnumFontFamiliesEx gives, the value found by its full name or its family"
kept_as:
  - crates/otw-win32-core/src/win32/fonts/testdata/fontreg2803-windows.txt
---

# fontreg2803: `fontreg2803.c`

Built with `cl /nologo /W3 fontreg2803.c user32.lib gdi32.lib
advapi32.lib`, 64-bit and 32-bit, and run by `fontreg2803.yml` on a branch
of its own (`ci-2803`, deleted).

| Run | Date | Windows | What it settled |
| --- | --- | --- | --- |
| 52577170807 | 2026-12-29 | Server 2025, Server 2022, each 64-bit and 32-bit | All of it |

It looks a face up as Qt's FreeType font database does
(`qwindowsfontdatabase_ft.cpp`): " (TrueType)" off the value's name, the
rest split at "&", then the face's elfFullName, else its family.

What Windows does:

- `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts` has a REG_SZ
  value for every font file it ships, named after the full names of the
  file's faces, holding the bare name of a file of `%WINDIR%\Fonts`; every
  file is there. The regular style's full name is the family's (`Segoe
  UI`), but for Yu Gothic's, which has "Regular" in it.
- A collection has one value, its faces' names joined by " & ", in the
  order of the faces in the file: `Cambria & Cambria Math (TrueType)`.
- The raster and vector fonts are there without " (TrueType)", with their
  sizes or resolutions in the name.
- Every enumerated style of the families OTW enumerates is found by its
  full name. The ones found by their family or not at all are the named
  instances of variable fonts (Bahnschrift, Segoe UI Variable, Sitka,
  Cascadia Code), the names a collection leaves out (MingLiU_MSCS), Marlett, and Malgun Gothic
  Semilight, whose value spells it "SemiLight".
- The 32-bit build prints the same as the 64-bit one (the key is one for
  both views).

Kept: the face lines of the families OTW enumerates, in
`crates/otw-win32-core/src/win32/fonts/testdata/fontreg2803-windows.txt`,
replayed by `fonts/own_values_tests.rs`.
