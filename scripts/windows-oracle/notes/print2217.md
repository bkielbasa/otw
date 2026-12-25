---
program: print2217.c
issues: [2217]
prints: "what DefWindowProc does with WM_PRINT for each PRF_* combination: the messages the window (and its child and owned window) get, with the DC, lParam, viewport origin and clip box, DefWindowProc's answer and the pixels left in the memory DC; hidden with and without PRF_CHECKVISIBLE"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/print2217-windows.txt
---

# print2217: `print2217.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `print2217.c` (`cl /nologo /W3 /MT print2217.c user32.lib gdi32.lib`, x64; workflow `print2217.yml` on branch `ci-2217`, `windows-2025`) | for flags 0, 4, 8, c, 2, e, 10, 14, 1c, 24, d on a visible window, c and d hidden: one line per message the probe's windows get (`top`, `child`, `owned`; msg, whether wParam is the DC, lParam, viewport origin, clip box), then DefWindowProc's answer and pixels; `sendmessage`: the same through SendMessage | `crates/otw-win32-core/src/win32/testdata/print2217-windows.txt`, replayed by `user/print_msg_tests.rs` |

Run 51832522563 (2026-12-25, Windows Server 2025, branch `ci-2217`,
deleted). What it showed (the probe's procedure fills blue on
WM_ERASEBKGND and a 4 x 4 red square on WM_PRINTCLIENT; COLORREFs are
printed, 0000ff red):

- DefWindowProc(WM_PRINT) answers 1 for every flag value (0 too); 0, with
  nothing sent, only for PRF_CHECKVISIBLE on a hidden window. A hidden
  window without the flag is printed as a shown one.
- PRF_CLIENT: WM_PRINTCLIENT (wParam the DC, lParam the flags as given),
  after WM_ERASEBKGND (wParam the DC, lParam 0) when PRF_ERASEBKGND is
  there too. During both the DC's clip box is the client area (0,0,118,88
  for a 120 x 90 window with a one-pixel border) at the DC's 0,0: the
  client is not moved past the frame, even with PRF_NONCLIENT, and the
  viewport origin stays 0,0. PRF_ERASEBKGND alone sends nothing.
- PRF_NONCLIENT: the frame is drawn into the DC (its border grey 646464
  at 0,0) with no WM_NCPAINT sent; with PRF_CLIENT the client's pixels
  stay at 0,0 and the frame's corner is drawn over them.
- PRF_CHILDREN: after the window's own messages each visible child gets
  WM_PRINT with PRF_NONCLIENT | PRF_ERASEBKGND | PRF_CLIENT added
  (lParam 0x1e for 0x14 and 0x1c) and answers it by DefWindowProc
  (WM_ERASEBKGND, WM_PRINTCLIENT), clip box its own client area, its
  pixels at its place in the parent (10,10).
- PRF_OWNED: the owned popup gets WM_PRINT with the flags as given and
  then WM_PRINTCLIENT with an empty clip box.
- SendMessage(WM_PRINT) to a window whose procedure leaves it to
  DefWindowProc: the same messages, answer 1.
