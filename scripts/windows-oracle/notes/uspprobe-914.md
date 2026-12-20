---
program: uspprobe.c
issues: [914, 920]
prints: "uspprobe.exe FONTS bidi60, bidi60b and bidi60c (#914, #920; runs 50481309882, 50482740003 and 50484299033 ..."
kept_as: []
---

# uspprobe-914: `uspprobe.c`

`uspprobe.exe FONTS bidi60`, `bidi60b` and `bidi60c` (#914, #920; runs
50481309882, 50482740003 and 50484299033, each from a throwaway branch
with only that step) print ScriptItemize's items for numbers under
fDigitSubstitute and fOverrideDirection in five languages (`state60`
lines), and for texts with embedding codes and brackets written as
patterns (`bidi60` lines; `decode60` in uspprobe.c names the letters):
the 716 texts #834 gave DirectWrite, every sequence of up to five
embedding codes and PDFs with a letter pair after each, nests of 1 to
130 embeddings and of up to 600 brackets, neutrals and numbers beside
each code. Uniscribe embeds to level 29 at most, ignores a code that
repeats the one before it and a PDF after a PDF, pairs brackets only
when all of them nest properly and at most 100 deep, and has European
digits at level 2 with fDigitSubstitute whatever the language. The
lines are kept in `crates/otw-win32-dwrite/src/win32/usp10/testdata/`
as `state60-windows.txt` and `bidi60*-windows.txt` (of `bidi60b`: the
sequences of up to three codes, and four of the nests).
