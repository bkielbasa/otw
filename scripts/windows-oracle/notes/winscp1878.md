---
program: winscp1878.c
issues: [1878, 1879, 1880]
prints: "What WinSCP's Login dialog and drive box lean on: a multiline edit's formatting rectangle after EM_SETRECTNP and EM_SETRECT (EM_GETRECT, EM_POSFROMCHAR; ES_LEFT, ES_RIGHT, ES_CENTER; no edge, WS_EX_CLIENTEDGE, WS_BORDER; margins, NULL, a resize, a single-line edit), an edit's WM_PAINT with a DC in wParam, an ILC_COLOR32 image list's ImageList_Add of a 32-bit DIB with alpha drawn by ImageList_Draw and DrawEx over white and grey, ILD_MASK and ILD_IMAGE into a 32-bit DIB and a monochrome bitmap (mask1880), and SHGetFileInfoW's SHGFI_DISPLAYNAME of C:\\ by path and by ID list"
kept_as: []
---

# winscp1878: `winscp1878.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `winscp1878.c` (`cl /nologo /W3 /MT winscp1878.c comctl32.lib user32.lib gdi32.lib shell32.lib ole32.lib`, x86 and x64, a common controls 6 manifest; a workflow of its own on branch `ci-1878`, Server 2025 and Server 2022 in a matrix) | `edit multi ALIGN EDGE CASE client= rect= margins= pos=`, `edit wmpaint-dc`, `edit single`, `alpha row/flat LIST` and the pixels of each draw, `mask1880 LIST` and the pixels of each ILD_ style, `name ...` | nothing: the numbers are in `controls::edit_tests`, `commctrl::imagelist_tests` and `xp_user::tests` |

## Runs

- 51532430835 (2026-12-24, branch ci-1878): round 1 (edit, alpha, name). Server 2025 and 2022, x86 and x64 alike but for ILD_BLEND50's last bit and SHFILEINFOW's size (692 and 696).
- 51563740065 (2026-12-24): round mask1880 added.
- 51564315302 (2026-12-24): the `wmpaint-dc` lines added; every other line as before.

## What Windows does

- EM_SETRECTNP and EM_SETRECT set a multiline edit's formatting rectangle to the one given, its border's inset in from the sides (1 for WS_EX_CLIENTEDGE, 2 for WS_BORDER), and from the top and bottom when the rectangle is a line and two insets high; the margins are not applied to it, but a later EM_SETMARGINS moves it in by what they grow. A NULL rectangle and a resize give back the client area's. A relative one (wParam 1) changed nothing in these cases. A single-line edit ignores both. ES_RIGHT ends the line at the rectangle's right (`22` in a rectangle to 51: from 39).
- WM_PAINT with a DC in wParam draws the edit into that DC and leaves the window invalid (a multiline edit leaves the DC's pixels outside its text alone; a single-line one fills its client area).
- An ILC_COLOR32 list given a 32-bit DIB with alpha (ILC_MASK or not, no mask) keeps the alpha: it stores the colours premultiplied and draws them as AlphaBlend does (alpha 0 see-through, 0x8000FF00 over white 0x7FFF7F); an image whose alpha is 0 everywhere is opaque. DrawEx with a background colour fills it first unless ILD_TRANSPARENT.
- ILD_MASK draws a list's mask as SRCAND does: black where the image shows, the DC kept where it is see-through (a 24-bit list with a mask bitmap). A list of alpha images added without a mask (ImageList_Add of a 32-bit DIB, ImageList_AddIcon of a CreateIconIndirect icon with an all-black mask) has an all-black mask: ILD_MASK draws black all over. A list without ILC_MASK draws its image with ILD_MASK. ILD_IMAGE draws a masked list's see-through pixels black.
- SHGetFileInfoW(SHGFI_DISPLAYNAME) of `C:\` and of `C:`, and of the ID list SHParseDisplayName makes of `C:\` (SHGFI_PIDL), is `LABEL (C:)` ("Windows (C:)" on the runners, whose C: is labelled "Windows"); of `C:\Windows`'s ID list, `Windows`.
