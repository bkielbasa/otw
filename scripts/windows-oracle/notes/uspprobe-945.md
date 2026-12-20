---
program: uspprobe.c nokashida945.py rlig949.py
issues: []
prints: "uspprobe.exe FONTS r945 NOKASHIDA.ttf (run 50498365137, 2026-12-19, Windows Server 2025 10.0.26100, from a ..."
kept_as: []
---

# uspprobe-945: `uspprobe.c`, `nokashida945.py`, `rlig949.py`

`uspprobe.exe FONTS r945 NOKASHIDA.ttf` (run 50498365137, 2026-12-19,
Windows Server 2025 10.0.26100, from a throwaway branch with only that
step; `nokashida945.py` makes the font, DejaVu Sans with U+0640 out of
its cmap) and `uspprobe.exe FONTS r949 "FAMILY=PATH"...` (run
50501749961; `rlig949.py` makes DejaVu Sans with a `rlig`, `dlig` or
`zzzz` feature added to its Hebrew script) print: bet with every one, two
and three of 23 Hebrew points and accents (`marks945`, #948), the Hebrew
fonts' tables, feature tags and points with no letter (`fonts945`, #949:
Windows draws no dotted circles in Tahoma, Arial, Times New Roman,
Segoe UI, Courier New, Microsoft Sans Serif and Calibri, and does in
DejaVu Sans, Liberation Sans, Lucida Sans Unicode and the three modified
DejaVu Sans, so a `rlig` feature is not what decides it),
SCRIPT_PROPERTIES of every script and the items of variation selectors
(`props945`, `vs945`, #950), bracket pairs two and three embeddings deep
(`bidi60`, #974), GCP_KASHIDA and SSA_FIT in the font with no kashida
(`kashida`, `sweep5`, #946) and ScriptJustify with two diacritics before
a kashida letter (`sj945`, #943; 13203 lines, none hung). Kept in
`crates/otw-win32-dwrite/src/win32/usp10/testdata/` as
`hebrew948-windows.txt`, `vs950-windows.txt` and
`bidi60d-windows.txt`, and in
`crates/otw-win32-core/src/win32/testdata/` as
`nokashida946-windows.txt` and `justify943-windows.txt`.
