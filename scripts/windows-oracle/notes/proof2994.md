---
program: proof2994.c
issues: [2994]
prints: "for Segoe UI, Arial and Tahoma at lfHeight -12, -13 and -16 in each lfQuality 0 to 6: the grey and the coloured pixels of a line of black text on white drawn by TextOutW, a hash of the picture and the qualities that drew the same"
kept_as:
  - crates/otw-win32-core/src/win32/ttfont/testdata/proof2994-windows.txt
---

# proof2994: `proof2994.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `proof2994.c` (`cl /nologo /W3 /MT proof2994.c user32.lib gdi32.lib`; run by `proof2994.yml` on branch `ci-2994`, `windows-2025` and `windows-2022`, x64) | `"FACE" h HEIGHT q QUALITY grey N colored N hash H same ...` | `crates/otw-win32-core/src/win32/ttfont/testdata/proof2994-windows.txt` (Server 2025), replayed by `ttfont/subpixel_tests.rs` |

Run 52703870376 (2026-12-30), system smoothing ClearType. On both
releases DRAFT_QUALITY (1), PROOF_QUALITY (2) and CLEARTYPE_QUALITY (5)
draw the pixels of DEFAULT_QUALITY (0). NONANTIALIASED (3) has no grey
and no colour, ANTIALIASED (4) is grey in Segoe UI and black and white
in Arial and Tahoma at these sizes.
