---
program: fontinst2445.c fontinst2445_ttc.py
issues: [2445]
prints: "What installing a font leaves behind: the Fonts registry value (name, type, data) and the file of the shell's Install and Install for all users on a .ttf and a .ttc, of a copy into the Fonts shell folder, and what AddFontResourceW alone does (#2445)"
kept_as:
  - crates/otw-win32-core/src/win32/fonts/testdata/fontinst2445-windows.txt
---

# fontinst2445: `fontinst2445.c`

Built with `cl /nologo /W3 fontinst2445.c user32.lib gdi32.lib advapi32.lib
shell32.lib ole32.lib shlwapi.lib`, 64-bit, and run by `fontinst2445.yml`
on a branch of its own (`ci-2445`, deleted). No font is downloaded: the
probe installs copies of OTW's own open fonts from the repository's
`fonts/` (Carlito, Gelasio, Caladea, Liberation Sans, DejaVu Sans,
Inconsolata) under names of its own; `fontinst2445_ttc.py` puts two of
them into one collection. The user's folders are printed as
`%LOCALAPPDATA%` and `%WINDIR%`.

| Run | Date | Windows | What it settled |
| --- | --- | --- | --- |
| 52296419488 | 2026-12-28 | Server 2025 (26100), Server 2022 (20348) | A font file's context menu has "Install" and "Install for all users", neither with a canonical verb (they are found by their text); a file copied into the Fonts shell folder (`Shell.Application`, `Namespace(0x14).CopyHere`) is installed for the user; AddFontResourceW |
| 52296703981 | 2026-12-28 | Server 2025, Server 2022 | The two menu items invoked. Its last step, installing a file that is installed already, waited for an answer (Windows asks) until the step's time was up, so the job is marked failed; the lines before it are whole. That step is no longer in the workflow |
| 52302845057 | 2026-12-28 | Server 2025, Server 2022 | Which name the value takes (fonts whose full name is not their family and style), and another font in a file whose name is taken. The whole workflow as it is now; what is kept is from this run |

Both Windows versions printed the same (but for other programs' menu
items).

What Windows does:

- **Install** (for the user): the file is copied, under its own name, to
  `%LOCALAPPDATA%\Microsoft\Windows\Fonts`, and
  `HKCU\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts` gets a REG_SZ
  value named after the font's full name (name 4) with ` (TrueType)`
  after it, holding the file's full path: `Carlito Regular (TrueType)`
  (Carlito's full name spells Regular out), `Liberation Sans (TrueType)`
  (family Liberation Sans, style Regular), `DejaVu Sans (TrueType)`
  (style Book), `Inconsolata SemiExpanded (TrueType)`.
- **Install for all users**: the file goes to `%WINDIR%\Fonts` and the
  same key under HKLM gets `Carlito Bold (TrueType)` holding the bare file
  name, `otw2445all.ttf`.
- A collection's value names its faces joined by " & ": `Gelasio Regular &
  Gelasio Bold (TrueType)`.
- Another font in a file whose name a font in the folder has is copied
  with `_0` after the name, `otw2445user_0.ttf`, without a question.
- The same font again: Windows asks (round 2 waited for the answer).
- GDI enumerates the font at once (EnumFontFamiliesEx in a new process).
- AddFontResourceW of a file elsewhere returns 1 and writes nothing to
  either key; the font is enumerated; adding it twice needs removing it
  twice (the second RemoveFontResourceW still returns 1 and only then is
  the font gone; a third returns 0).

Not measured: the value's suffix for a font with PostScript outlines (no
open `.otf` is at hand on a runner; OTW writes ` (OpenType)`), and
removal.

Kept: the lines that say the above, in
`crates/otw-win32-core/src/win32/fonts/testdata/fontinst2445-windows.txt`,
replayed by `fonts/installed_tests.rs`
(`value_names_and_paths_are_windows`).
