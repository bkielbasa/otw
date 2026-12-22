---
program: tthint1204.py
issues: [1204]
prints: "a move along a slanted freedom vector (#1204): tthint966.py's font and GGO_NATIVE read-out with glyphs that each move up to 40 points by MSIRP along one pair of vectors (freedom vectors exact by SFVFS and normalised by SFVTL, projection vectors along x, along y and slanted; moves -16 to 16 and those whose quotient ends nearest a half), at 32 and 20 pixels per em, then the same vectors through MDRP, MIRP, MIAP, ALIGNRP, SCFS, SHP, SHC and IP"
kept_as:
  - crates/otw-win32-core/src/win32/tthint/testdata/tthint1204-windows.txt
---

# tthint1204: `tthint1204.py`

    python -m pip install fonttools
    python tthint1204.py OUT.txt

Run 51075414370 (2026-12-22, `windows-latest`, a trimmed workflow on
branch `ci-1204` with this step, `tthint966.py` and #1113's step with
its seventh round, `notes/tthint1113-1204.md`). `tthint966.py`'s probes
came out as kept.

What it showed (4190 moves of the `M` glyphs, each point's x and y):

- y is the move times the freedom vector's y over the product of the
  two vectors, to the nearest, halves away from zero: every move.
- x is the move times the freedom vector's x over the product, with
  half the product added and cut off towards zero (#966's rule), except
  where the freedom vector's x is the product itself: there x is the
  move, also a negative one (#966's rule would give a 64th less). That
  is every move with the projection vector along x, and those along y
  with the freedom vector at 45 degrees (`Myf`); with the freedom vector
  at 135 degrees (x minus the product) #966's rule holds (1 gives 0).
- A product of one (the freedom vector on the projection vector) still
  multiplies.

Kept: `tthint1204-windows.txt`, the output as it came (CRLF removed).
Replayed by `tthint::windows_tests::the_moves_are_windows`.
