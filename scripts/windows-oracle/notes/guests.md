---
program: guests.py
issues: [781, 893, 829, 840, 866]
prints: "OTW's own guest programs from binaries/guests (WCTOMB, ARGV32, MIRROR, USP, HOOKS, LABELS), each in the ..."
kept_as:
  - crates/otw-win32-core/src/win32/inputhook.rs
  - crates/otw-win32-comctl/src/win32/comctl32/tests/labels_guest.rs
---

# guests: `guests.py`

| Program | Prints | Kept as |
| --- | --- | --- |
| `guests.py` | OTW's own guest programs from `binaries/guests` (WCTOMB, ARGV32, MIRROR, USP, HOOKS, LABELS), each in the folder and with the command line `guests.py` gives it, each with a time limit: exit code and output, to compare with what OTW's unit tests of the same checks hold (#781, #893). USP gets `fonts/DejaVuSans.ttf` and `fonts/Carlito-Regular.ttf` beside it and loads them (AddFontResourceExW), so its glyph numbers are the same fonts' on Windows and OTW (#829). `HOOKS.EXE inject` drives itself there (SendInput works on the runner's session): what a WH_KEYBOARD_LL hook, the window and GetKeyState/GetAsyncKeyState get for 61 KEYBDINPUTs (#840). LABELS and LABELS6 (the same program with a comctl32 version 6 manifest) get `fonts/DejaVuSans.ttf` too: which controls draw and measure their text as DrawText does, kerned, and which as TextOut (#866) | not kept: differences are filed as issues; the lines are in the tests of `crates/otw-win32-core/src/win32/inputhook.rs` and `llhook.rs`; LABELS' checks in `LABELS_CHECKS` of `crates/otw-win32-comctl/src/win32/comctl32.rs`'s tests and the tests that cite its run |

Run 50322233212 (2026-12-18, Windows Server 2025 10.0.26100.34034, image
windows-2025-vs2026 20261213.340.1, `guests.py` alone from a workflow on
branch `ci-840` made from master with the new HOOKS binaries): `HOOKS.EXE
inject` and `HOOKS32.EXE inject` (#840), the same lines from both. The
window was the foreground one and SendInput typed every key. What it
settled: a hook's scanCode is wScan as given (0 stays 0) and
LLKHF_EXTENDED is KEYEVENTF_EXTENDEDKEY, but the right Shift is always
extended; VK_CONTROL and VK_MENU with the flag are the right key, VK_SHIFT
stays the left one (the right one only by scan code 0x36); a side named
stays (VK_RCONTROL without the flag: the right Ctrl for the hook and
GetAsyncKeyState, not extended, and the left one for GetKeyState, which
goes by the message's extended bit); the Alt let go is WM_KEYUP for the
hook; KEYEVENTF_SCANCODE ignores wVk and gives 0xFF for a scan code
without a key; the window's lParam has wScan and the flag too (#848).

Run 50474751730 (the same day and image, `guests.py REPO OUT USP USP32`
from a workflow of its own on the same branch): the USP guest with its
kashida checks (`issue849`), 519 checks, 0 failed, 32- and 64-bit.
