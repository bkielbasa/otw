---
program: lvimg1920.c
issues: [1920]
prints: "a version 6 report list view's LVN_GETDISPINFOW notifications (item, subitem, mask) for items with and without LVIF_IMAGE, I_IMAGECALLBACK, I_IMAGENONE and an index, as LVM_GETITEM and a paint ask them; LVM_GETITEM's images; the colour drawn in each LVIR_ICON; what LVIF_DI_SETITEM keeps"
kept_as:
  - crates/otw-win32-comctl/src/win32/testdata/lvimg1920-windows.txt
---

# lvimg1920: `lvimg1920.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `lvimg1920.c` (`cl /nologo /W3 lvimg1920.c user32.lib gdi32.lib comctl32.lib`, a comctl32 6 manifest dependency; run by `shfi1920.yml` on branch `ci-1920`, `windows-2025`, x86 and x64) | `insert N (...)`, `  GETDISPINFOW item sub mask stateMask iImage cchTextMax` lines, `LVM_GETITEM(LVIF_IMAGE) item N -> ok iImage N`, `item N icon l t r b pixel COLOUR(image)` | `crates/otw-win32-comctl/src/win32/testdata/lvimg1920-windows.txt` (x86; x64 printed the same), replayed by `comctl32/tests/list_image_callback.rs` |

Run 51639616396 (2026-12-24, Windows Server 2025 10.0.26100). What it
showed (the tests pin each):

- An item inserted without LVIF_IMAGE has image 0 and is drawn with it;
  I_IMAGENONE stays -2 and draws nothing.
- LVM_GETITEM(LVIF_IMAGE) of an I_IMAGECALLBACK item sends
  LVN_GETDISPINFOW with mask LVIF_IMAGE alone and gives the answer.
- A paint asks each row's subitem 0 once for what the parent keeps:
  mask 3 for LPSTR_TEXTCALLBACK with I_IMAGECALLBACK, 2 for the image
  alone, 1 for the text alone; then the other column's text (mask 1).
  It draws the image the parent gave.
- An answer with LVIF_DI_SETITEM is kept: later paints and LVM_GETITEM
  ask no more (for the image nor the texts) until LVM_SETITEM makes the
  image I_IMAGECALLBACK again.
