---
program: riched2936.c
issues: [2936]
prints: "What RichEdit20A and RICHEDIT50W keep of the line ends of six texts (LF, CR, CR LF, CR CR LF, LF LF, CR LF CR LF) sent by WM_SETTEXT, EM_SETTEXTEX and EM_STREAMIN (SF_TEXT, SF_RTF of RTF, SF_RTF and SF_UNICODE of plain text) read whole, one byte per callback or with a first read of 1 or 2 bytes: the line count, the stream's error and the text as hex units"
kept_as: []
---

# riched2936: `riched2936.c`

`cl /nologo /W3 /MT riched2936.c user32.lib gdi32.lib`, x64 and x86,
workflow `riched2936.yml`, Server 2025 and 2022, from the throwaway branch
`ci-2936` (deleted after the runs). Output: `control method mode text
lines= reads= err= text=` with the text as hex (`41 0D 0A 42`; wide units
as four digits).

## Runs

- 52638884259 (2026-12-30): failed to link (user32 and gdi32 not on the
  command line); no measurement.
- 52639033668 (2026-12-30): success; the SF_TEXT, SF_RTF of RTF and
  SF_UNICODE rows. Server 2025 and 2022, x64 and x86 the same.
- 52639741139 (2026-12-30): success; added SF_RTF of plain text and of a
  UTF-16 text with its byte-order mark (`SF_RTF/plain`, `SF_RTF/bomW`).
  Kept lines below are from this run.

## What it found

- A whole text: a lone LF, a lone CR and a CR LF each end a line and come
  back as CR LF (`A\nB` is `41 0D 0A 42`, lines 2). Same for WM_SETTEXT,
  EM_SETTEXTEX and EM_STREAMIN SF_TEXT, in both widths.
- A CR CR LF is not a line end: an ANSI control keeps a space (`41 20 42`,
  one line), a wide one keeps nothing (`41 42`, one line).
- LF LF and CR LF CR LF give two line ends each (`41 0D 0A 0D 0A 42`).
- SF_RTF of text that is no RTF fails: the stream's error is -16
  (`0xFFFFFFF0`) and no text is inserted, in both widths, for the plain
  text and for the byte-order-marked UTF-16 text. A caller then streams
  the text as SF_TEXT (Inno Setup's `RichEditViewer.pas`, SetRTFText).
- In RTF a raw LF or CR is only white space: `{\rtf1\ansi A\nB}` keeps
  `41 42`.
- Split reads change the CR CR LF text: with one byte per read the
  control keeps two line ends (`41 0D 0A 0D 0A 42`), not a space. An RTF
  stream cut into single bytes fails with -16. The OTW fix takes the whole
  text as the probe's `whole` rows do; how the control splits a longer
  stream (the setup's file is read as it asks) was not measured.
- The wide SF_UNICODE stream read one byte at a time splits UTF-16 units,
  so its rows show nothing meaningful; not a finding.
