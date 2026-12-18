---
title: "Which Windows controls kern their labels: DrawText or TextOut, control by control, and how comctl32 version 6 changed it"
date: 2026-12-18
issue: [866, 853]
tags: [user32, gdi, fonts, testing, emulation]
description: "DrawTextW kerns and TextOutW does not, so the same label is 8 pixels narrower in one than in the other. Which of the two each Windows control uses is not documented and changes between comctl32 version 5 and 6. A small program that measures ink width, run on a real Windows machine, and the table it printed."
---

On Windows the same string in the same font has two widths. `TextOutW`
and `GetTextExtentPoint32W` place one glyph per character at its advance.
`DrawTextW` goes through Uniscribe, which applies the font's `kern` pairs
and ligatures. In DejaVu Sans at 16 pixels, "AVATAR To office" is 136
pixels wide by `GetTextExtentPoint32W` and 128 by `DrawTextW` with
`DT_CALCRECT`: the pairs AV, VA, AT, TA and To pull it in, and "ffi" is
one glyph.

Anyone who draws Windows controls themselves has to decide, for every
control, which of the two it is: a toolkit that imitates native controls,
a theme engine, a UI test that compares pixels, or, here, an operating
system that reimplements USER32 and comctl32. Guess wrong and a label
is a few pixels too wide, a tab strip wraps a tab early, a column fitted
to its content cuts its last letter. The documentation does not say, so
it was measured.

## The measurement

One C program creates each control in a visible window with the same
text and font, lets it paint, copies its client area off the screen
(`BitBlt` from the window's DC) and measures the width of the ink. A text chosen to kern heavily gives two clearly different answers:

| text, DejaVu Sans 16 | `DT_CALCRECT` | `GetTextExtentPoint32W` | `DrawTextW` ink | `TextOutW` ink |
|---|---|---|---|---|
| "AVATAR To office" | 128 | 136 | 127 | 135 |
| "nnnnn mm nnnnnn" (no pairs) | 150 | 150 | 148 | 148 |

A control whose label inks 127 pixels used DrawText; 135, TextOut. For
sizes that have no ink (a tab's rectangle, a column fitted to its
content, a tool tip's window) the program asks for the size with the
kerned text and with the plain one: the padding is whatever is left when
the right one of the two widths is subtracted from both, and only one of
them leaves the same padding twice.

The font is loaded from a file beside the program (`AddFontResourceExW`
with `FR_PRIVATE`), so the numbers do not depend on what is installed.
The program was built twice, once with a manifest asking for comctl32
version 6, and both ran on a GitHub Actions Windows runner (Windows
Server 2025, 10.0.26100).

```mermaid
flowchart LR
    A[control created with<br/>'AVATAR To office'] --> B[painted, then BitBlt<br/>from the window's DC]
    B --> C{ink width}
    C -->|127| D[DrawText:<br/>Uniscribe, kerned]
    C -->|135| E[TextOut:<br/>glyph per character]
    A --> F[item rectangle for the kerned<br/>and for the plain text]
    F --> G{which width leaves<br/>the same padding twice}
    G -->|128 and 150| D
    G -->|136 and 150| E
```

## What Windows does

| control | comctl32 5 | comctl32 6 |
|---|---|---|
| push button, check box, radio button, group box | DrawText | DrawText |
| static (left, centred, `SS_LEFTNOWORDWRAP`, `SS_NOPREFIX`, `SS_ENDELLIPSIS`) | DrawText | DrawText |
| static `SS_SIMPLE` | DrawText | **TextOut** |
| list box item | TextOut | TextOut |
| list box item with `LBS_USETABSTOPS` | DrawText | DrawText |
| `TabbedTextOutW`, `GetTabbedTextExtentW` | DrawText (128) | DrawText |
| drop-down list's field | TextOut | **DrawText** |
| simple combo box: list item / its edit | TextOut / DrawText | TextOut / DrawText |
| edit control (`EM_POSFROMCHAR`) | Uniscribe (119 for the text before the last character) | the same |
| tab: label and width | TextOut, text + 12 | **DrawText**, text + 12 |
| header item | TextOut | **DrawText** |
| list view: report item, subitem, column header | TextOut | **DrawText** |
| list view: small-icon item, `LVIR_LABEL` | DrawText | DrawText |
| `LVM_GETSTRINGWIDTHW`, `LVSCW_AUTOSIZE` | `GetTextExtentPoint32W` (+ 8) | the same |
| tree view item | TextOut, text + 4 | TextOut |
| toolbar button text and width | DrawText, text + 11 | DrawText |
| status bar | TextOut | **DrawText** |
| tool tip | TextOut, text + 6 | **DrawText**, text + 13 |
| menu bar item width | `DT_CALCRECT` + 14 | the same |
| message box text | DrawText | DrawText |

Three things in it are worth knowing even if you never draw a control:

- **Version 6 moved the list-like controls to DrawText** (tabs, headers,
  list views, status bars, tool tips, the combo box's field). The same
  program lays its tabs out differently depending on its manifest, by a
  few pixels per tab.
- **A list view measures with one width and draws with the other.**
  `LVM_GETSTRINGWIDTHW` and `LVSCW_AUTOSIZE` answer
  `GetTextExtentPoint32W`'s width in both versions, while version 6 draws
  the item with DrawText. The fitted column is therefore wider than the
  text it shows, never narrower: the mismatch is on the safe side. A
  reimplementation that "fixes" it to the drawn width makes columns 8
  pixels narrower than programs expect.
- **`SS_SIMPLE` went the other way**: DrawText in version 5, TextOut in
  version 6. It is the fast static; version 6 seems to have taken the
  shortcut the name promises (a guess; the measurement only says what it
  draws).

`TabbedTextOutW` being DrawText's line, kerning included, is the one I
would not have guessed: it sits in USER32 beside DrawText and returns the
kerned width (128), though it is documented beside `TextOut`.

## The fix, and the lesson

OTW now has one function for "a control's label as DrawText draws it"
and one for its width, and each control calls it or the TextOut pair as
the table says, by the comctl32 version the program asked for. The
measuring program stays in the tree as a test: it prints which of the
two each control used and fails when a control differs from the table,
and the same binary passes on Windows (34 and 35 checks in the two
versions) and on OTW.

The lesson is about the measuring text. Most labels have no kerning
pair that changes a rounded pixel width, so with an ordinary string
every control looks the same under both hypotheses. Pick the input so
that the two give answers far apart (here 8 pixels), and add a control
case that must give the same answer under both ("nnnnn mm nnnnnn"), so a
difference that comes from somewhere else (a padding, a clipped pixel)
is not mistaken for the effect. And measure both versions of a library
that ships two: half of this table differs between them.
