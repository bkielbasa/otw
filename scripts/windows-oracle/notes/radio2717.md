---
program: radio2717.c
issues: [2717]
prints: "What BS_RADIOBUTTON and BS_AUTORADIOBUTTON buttons, with and without BS_NOTIFY, get and tell their parent when the focus reaches them: SetFocus, BM_SETDONTCLICK, WM_SETFOCUS sent, Alt+letter and the letter through IsDialogMessage and without it, the arrows, Tab, Space, BM_CLICK, the mouse, a dialog that opens on one; with a comctl32 6 manifest and without"
kept_as:
  - crates/otw-win32-controls/src/win32/controls/testdata/radio2717-windows.txt
---

# radio2717: `radio2717.c`

`cl /nologo /W3 /MT radio2717.c user32.lib`, with a common controls 6
manifest and (`/DNOMANIFEST`) without, x64 and x86, as `radio2717.yml`
says, on the throwaway branch `ci-2717` (deleted), Windows Server 2025 and
2022.

## Runs

- 52462988634 (2026-12-29): whole. All four systems print the same lines,
  one text for each of the two builds. The kept file has two of the four
  styles, without the `get` lines and without the rounds `focus-lbutton`
  (as `focus`), `click`, `mouse` (as `sent-mouse`), `activate` and
  `dialog`.

## What Windows does

- A radio button that is not checked sends BN_CLICKED when it gets the
  focus, whichever way: SetFocus, a WM_SETFOCUS that is only sent, the
  arrows, a dialog that opens on it. It does so for both styles and does
  not check itself, not even BS_AUTORADIOBUTTON: the parent does, or not.
  Checked already, it says nothing.
- Not from a mouse press: the button says BN_CLICKED once, at the release.
  (VK_LBUTTON down in the key state makes no difference.)
- With BS_NOTIFY every button tells BN_SETFOCUS and BN_KILLFOCUS;
  BN_SETFOCUS comes before the BN_CLICKED.
- comctl32 6's button keeps quiet after BM_SETDONTCLICK TRUE; user32's
  own does not know the message.
- Alt+A and A through IsDialogMessage: the focus, then BM_CLICK. comctl32
  6's button says BN_CLICKED once for the two, user32's twice. Without
  IsDialogMessage the key does nothing.
- BM_CLICK is a WM_LBUTTONDOWN and a WM_LBUTTONUP: it takes the focus.
- Tab goes to the radio button of the group that is checked, though its
  style had no WS_TABSTOP when it was made.
- BM_GETSTATE has BST_FOCUS (8) between WM_SETFOCUS and WM_KILLFOCUS.
- `activate`: the window did not come back to the front on the runner, so
  the round says nothing about activation.

## Why

Inno Setup's licence page (Delphi's TRadioButton): the form gives the
button of the mnemonic the focus and checks it on BN_CLICKED. OTW moved the
focus and the button said nothing.
