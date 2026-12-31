---
program: mnemonic2880.c
issues: [2880]
prints: "What Alt+letter does in a wizard with a page: which control gets it (buttons, check boxes, labels, group boxes; disabled, hidden, the same letter twice, the focus on the match), the messages it gets, the WM_COMMAND and the focus"
kept_as:
  - crates/otw-win32-controls/src/win32/controls/testdata/mnemonic2880-windows.txt
---

# mnemonic2880: `mnemonic2880.c`

Built with and without a comctl32 6 manifest, x64 and x86, as
`mnemonic2880.yml` says, on the throwaway branch `ci-2880` (deleted),
Windows Server 2025 and 2022. Each case is run twice: with a synthesized
`WM_SYSCHAR` given to `IsDialogMessageW`, and with `SendInput`; they print
the same.

## Runs

- 52600134470: the first cases, the commands and the focus only.
- 52600674087: the same with the messages the controls get.
- 52601300839: with letters only one control has, a plain window and more.
  The two systems and widths agree; user32's own radio button also says
  BN_CLICKED when the focus reaches it (lines kept: comctl32 6's).

## What Windows does

- A push button (the matching one, or the one a matching label leads to) is
  sent BM_SETSTATE 1 and 0 and its parent gets WM_COMMAND. No BM_CLICK, and
  the focus stays where it is.
- Another button takes the focus and, if no other control marks the letter,
  is sent BM_CLICK.
- A label or group box leads to the next visible, enabled tab stop.
- A static with SS_NOPREFIX marks nothing. Disabled controls do not count.
- Not followed by OTW: hidden controls can count, a child window is looked
  into only with WS_EX_CONTROLPARENT, and a disabled page is looked into.
