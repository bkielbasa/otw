---
program: uspprobe.c
issues: [911, 913, 912]
prints: "#911, #913 and #912. The second run's output is kept (it has the first's lines and more). uspprobe.c's ninth ..."
kept_as: []
---

# uspprobe-911: `uspprobe.c`

Runs 50481308491 and 50482272516 (2026-12-19, Windows Server 2025
10.0.26100.34034, a workflow with the one step on branch `ci-usp60`,
built as above, run as `uspprobe.exe ..\..\fonts ninth`): #911, #913 and
#912. The second run's output is kept (it has the first's lines and
more). `uspprobe.c`'s ninth round:
- `tags9`: ScriptItemizeOpenType's items (position, script, level, fRTL,
  tag) of the marks' texts of the fifth round and of joiners before
  marks, at paragraph level 0 and 1. A mark is of the item of the
  character before it and makes no item of script 73, a mark after a
  space is a space, and only marks with nothing before them are script
  73; a digits', a "."'s, a space's and script 73's item have no tag.
- `marks9`: ScriptItemize's items of the joiner texts. A mark after a
  joiner is the reverse in the two functions: "a", ZWJ, U+0301, "b" is
  one Latin item to ScriptItemize and [a ZWJ U+0301: 73] [b] to
  ScriptItemizeOpenType. A joiner is of the item and the level of the
  character after it (alone: a Latin item, level 2 in a right-to-left
  paragraph).
- `circle9`, `scripts9`: each item of marks with and without letters
  shaped by ScriptShape in DejaVu Sans, Tahoma and Liberation Sans, in
  visual and logical order, and the scripts ScriptGetFontScriptTags
  lists for each font. An Arabic mark with nothing but such marks before
  it in its item is two glyphs, the dotted circle (U+25CC's glyph, a
  cluster start of no class) and the mark, each such mark with a circle
  of its own; a Hebrew point not on a Hebrew letter likewise in DejaVu
  Sans and Liberation Sans, after a space, a no-break space, the maqaf
  and a dotted circle of the text too. Tahoma's Hebrew is shaped another
  way though the font lists `hebr`: no circle under a point alone, and
  the dotted circle's glyph in place of a space before a point.
  A joiner's blank glyph is no space to GSUB (DejaVu Sans makes a space
  and a fatha one glyph, a joiner and a fatha two). A glyph of GDEF
  class 3 is fDiacritic and fZeroWidth as a cluster start too. A font
  with no Arabic gives USP_E_SCRIPT_NOT_IN_FONT for an Arabic item of
  marks, spaces or punctuation alone. Thai's mai han-akat alone stands
  on a circle too (not OTW's yet), and a dagesh is put before its
  letter's vowel point (not OTW's yet).
