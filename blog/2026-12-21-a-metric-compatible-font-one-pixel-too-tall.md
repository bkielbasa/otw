---
title: "A metric-compatible font is a pixel too tall: Segoe UI's cell comes from a per-size table, not its design metrics"
date: 2026-12-21
issue: [1083]
tags: [fonts, gdi, testing, user32]
description: "Selawik has Segoe UI's design metrics, yet at 9 pt its text cell is 16 pixels where Segoe UI's is 15. Windows takes Segoe UI's ascent and descent from a table with an entry for every size from 7 to 255 pixels per em, and resolves a cell height through that table by a rule that is not \"the largest size that fits\". How it was measured, and how to replay it."
---

"Metric-compatible" is a promise about design units. A stand-in font
such as Selawik (Microsoft's open fallback for Segoe UI), Liberation
Sans for Arial or Carlito for Calibri, has the same advance widths and
the same ascent, descent and em as the font it replaces, so a line of
text breaks in the same places. It does not promise the same *pixels*.
A rasteriser does not always get its vertical metrics by scaling the
design ones. A font can carry device metrics per size: hinted ascents
and descents, and a VDMX table of the real top and bottom at each
pixel size. A clone that copies the design metrics but not those tables
ends up a pixel off at exactly the sizes user interfaces use.

This is how that showed up, how Windows' rule was measured instead of
guessed, and how the measurement is replayed. The setting is OTW, an
operating system that runs Windows programs and ships Selawik where
programs ask for Segoe UI, because Segoe UI cannot be redistributed.

## The symptom: everything one pixel taller

A program that asks for Segoe UI 9 pt at 96 dpi asks for an em of 12
pixels (`lfHeight = -12`). On Windows Server 2022 and 2025,
`GetTextMetrics` gives back a cell (`tmHeight`) of 15. With Selawik
standing in, OTW said 16. A pixel is not much, but the cell is the unit
everything else is built from:

- version 6 list views with small icons make each row the cell plus 4
  pixels: 20 in OTW, 19 on Windows;
- toolbar label lines were 16 instead of 15;
- status bars and dialog base units, which are also derived from the
  font's height, grew with them.

So every list, toolbar and dialog laid out a little taller than on
Windows, and any test that compared row positions with Windows' numbers
failed.

Selawik itself was not wrong. Its design metrics are Segoe UI's: an em
of 2048 units with 2210 above the baseline and 514 below. Scaled to 12
pixels per em that is 12.95 and 3.01, which round to 13 and 3, a cell
of 16. And Selawik on Windows, asked for by its own name, also has a
cell of 16 at 12 pixels per em. The 15 belongs to Segoe UI only.

## Measuring it: every height, both signs, every face

Windows is the only reference, so the question went to a Windows
machine: a small C program, run on GitHub Actions' Windows Server 2022
and 2025 runners
([run 50798487350](https://github.com/bkielbasa/otw/actions/runs/50798487350)),
that creates a font for every `lfHeight` from -300 to 400 and prints
the `TEXTMETRIC`. Both signs matter: a negative `lfHeight` asks for an
em ("character height"), a positive one for a cell. It does this for
Segoe UI at weights 300 to 900, italic and upright, and for the
separate Light, Semilight, Semibold and Black faces: 17 faces, 701
heights each, almost 12,000 lines.

```c
lf.lfHeight = height;          /* -300..-1, 0, 1..400 */
lf.lfWeight = face->weight;
lf.lfItalic = (BYTE)face->italic;
wcscpy(lf.lfFaceName, face->face);
HFONT font = CreateFontIndirectW(&lf);
SelectObject(dc, font);
GetTextMetricsW(dc, &tm);
printf("h %d tm %ld %ld %ld %ld %ld %ld %ld\n", height, tm.tmHeight,
       tm.tmAscent, tm.tmDescent, tm.tmInternalLeading,
       tm.tmExternalLeading, tm.tmAveCharWidth, tm.tmMaxCharWidth);
```

Here are rows of the regular face as Windows printed them (height,
ascent, descent, internal and external leading, average and maximum
width):

```
h -11 tm 13 11 2 2 0 6 28
h -12 tm 15 12 3 3 0 6 31
h -13 tm 17 14 3 4 0 7 33
```

The 12 pixel em has an ascent of 12, not 13. Its neighbours show that
this is not a different rounding mode. Rounding 11 × 2210 / 2048 = 11.87
gives 12, and Windows says 11. Rounding 13 × 514 / 2048 = 3.26 gives 3,
and Windows agrees. Some ems come out lower than the design metrics
scaled and some higher:

| em (px) | Windows' ascent + descent | scaled and rounded |
| --- | --- | --- |
| 10 | 10 + 2 = 12 | 11 + 3 = 14 |
| 11 | 11 + 2 = 13 | 12 + 3 = 15 |
| 12 | 12 + 3 = 15 | 13 + 3 = 16 |
| 13 | 14 + 3 = 17 | 14 + 3 = 17 |
| 18 | 20 + 5 = 25 | 19 + 5 = 24 |
| 20 | 23 + 5 = 28 | 22 + 5 = 27 |
| 32 | 36 + 9 = 45 | 35 + 8 = 43 |

From 7 to 255 pixels per em, each em has an ascent and a descent of its
own, and at 205 of those 249 ems they are not the scaled ones. Below 7
and above 255 the design metrics are scaled, as for any font without
such a table. That is how a VDMX table behaves: a list of (pixel size,
yMax, yMin) records over a range of sizes, which the rasteriser uses
in place of the scaled values.

## A cell height is not "the largest em that fits"

A positive `lfHeight` asks for a cell. With scaled metrics the cell
grows with the em, so the obvious rule is to take the largest em whose
cell is no taller than the height asked for. With a per-size table that
rule breaks, because the table is not monotonic:

```
h -131 tm 174 141 33 43 0 71 337
h -132 tm 176 142 34 44 0 71 339
h -133 tm 175 142 33 42 0 72 342
```

The 133 pixel em is *shorter* than the 132 one. So what does a cell of
175 get? The largest em that fits would be 133, which is exactly 175.
Windows gives the 131 pixel em instead:

```
h 174 tm 174 141 33 43 0 71 337
h 175 tm 174 141 33 43 0 71 337
h 176 tm 176 142 34 44 0 71 339
h 177 tm 177 143 34 43 0 72 345
```

Every row of the sweep fits one rule. Windows walks the table in em
order and stops at the first record whose cell is at least the height
asked for. If that cell is exactly the height, that em is used.
Otherwise the em before it is used. For 175 the walk stops at 132
(176), which is too tall, so it steps back to 131 (174), and it never
reaches 133. The same rule picks the first of two equal cells: the 9
and 10 pixel ems are both 12 high, and `lfHeight = 12` gets the 9
pixel one (internal leading 3, not the 10 pixel em's 2). At the size
from the symptom, a cell of 16 gets the 12 pixel em, which is only 15
high. That is what keeps a dialog asking for a 16 pixel cell at
Segoe UI 9.

```mermaid
flowchart TD
    A["lfHeight"] --> B{"sign"}
    B -- "negative: an em" --> C{"em in 7..255?"}
    C -- yes --> D["that em's ascent and descent from the table"]
    C -- no --> S["design metrics scaled to the em"]
    B -- "positive: a cell" --> E{"cell in 10..339?<br/>(7 px em's cell .. 255 px em's)"}
    E -- no --> T["design metrics scaled,<br/>tmHeight = the height asked"]
    E -- yes --> F["walk the records in em order"]
    F --> G{"this record's cell<br/>vs. the height"}
    G -- "less" --> H["remember it, next record"]
    H --> G
    G -- "equal" --> I["use this em"]
    G -- "greater" --> J["use the remembered em"]
    B -- "zero" --> K["the 16 pixel em<br/>(tmHeight 21)"]
```

The edges match the flowchart. A cell under the 7 pixel em's 10 is
scaled and gets exactly the height asked for (`h 9 tm 9 7 2 2 0 4 18`).
So is one over the 255 pixel em's 339 (`h 340 tm 340 276 64 85 0 137
656`). Two of those scaled cells, 6 and 340, have an internal leading a
pixel larger than rounding the scale gives (2 and 85, where a plain
computation says 1 and 84). Their em is a pixel smaller, and that is
still not explained. `lfHeight = 0` is not a cell of 16 but the 16
pixel em: `h 0 tm 21 17 4 5 0 9 41`, the same row as `h -16`.

## One table for the family, with two exceptions

The faces of the family share the regular face's cells. Bold, italic,
bold italic, and Segoe UI Light, Semilight and Semibold all have the
same height, ascent, descent and leading at every one of the 701
heights. The exceptions are Segoe UI Semibold Italic on Server 2025
and Segoe UI Black on Server 2022. From 25 pixels per em, Server
2022's Black has a pixel of external leading and a taller cell than
Server 2025's. So the font version shipped with the OS matters too,
which is one more reason to keep the measurement with the OS it was
taken on.

## Replaying it

The fix in OTW does not change Selawik. When a program asks for one of
the Segoe UI faces by name and Selawik is what gets realised, the cell
comes from a table of Segoe UI's 249 (ascent, descent) pairs for 7 to
255 pixels per em. These are the measured `tmAscent` and `tmDescent`,
not bytes from Microsoft's font file. The same `vdmx_pick` that reads
a font's own VDMX records resolves the cell:

```rust
fn vdmx_pick(entries: impl Iterator<Item = (i32, i32, i32)>, height: i32)
    -> Option<(i32, i32, i32)> {
    let mut entries = entries;
    let picked = if height > 0 {
        let mut before = None;
        loop {
            let entry = entries.next()?;
            match (entry.1 - entry.2).cmp(&height) {
                Ordering::Less => before = Some(entry),
                Ordering::Equal => break Some(entry),
                Ordering::Greater => break before,
            }
        }
    } else {
        entries.find(|&(ppem, _, _)| ppem == -height)
    };
    picked.filter(|&(ppem, high, low)| ppem > 0 && high - low > 0)
}
```

Two details turned out to matter. The em that a cell selects is a whole
number of pixels: a cell of 16 draws the letters at a 12 pixel em, not
at the 12.03 pixels that Selawik's own scaling gives for a cell of 16.
And the widths stay Selawik's, measured at that em, so only the
vertical metrics are borrowed. Selawik asked for by its own name keeps
its own cell of 16, as it does on Windows.

The whole sweep is kept as test data and replayed by unit tests. Every
face, at every measured height of either sign, has to come out with
Windows' height, ascent, descent and both leadings. The only
exceptions are the two unexplained internal leadings, which are
written down in the test. A separate test drives `vdmx_pick` through
the non-monotonic rows above. No Windows machine and no copy of Segoe
UI is needed to run them.

## What to take away

- "Metric-compatible" covers design metrics and advances. It does not
  cover hinted or VDMX device metrics, and those decide the cell height
  at UI sizes. If your layouts come out a pixel taller or shorter with a
  substitute font, check whether the original has per-size vertical
  metrics before you suspect your rounding.
- Per-size tables are not monotonic. Any code that searches them
  ("the largest size whose cell fits") needs the real search rule, and
  the only way to get it is to ask the reference implementation at
  every size, near the non-monotonic spots.
- Sweep densely and in both directions. Here the em-to-cell direction
  gives the table and the cell-to-em direction gives the search rule.
  Neither can be inferred from the other.
- Keep the raw measurement next to the tests that replay it, and note
  which OS build it came from. The same font can differ between two
  Windows releases.
