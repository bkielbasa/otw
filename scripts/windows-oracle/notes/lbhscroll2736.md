---
program: lbhscroll2736.c lbhscroll2736.yml
issues: [2736]
prints: "when a list box (plain, superclassed as Delphi's TNewCheckListBox, LBS_OWNERDRAWFIXED, LBS_OWNERDRAWVARIABLE, LBS_MULTICOLUMN, with and without LBS_DISABLENOSCROLL) shows its horizontal scroll bar: creation, LB_ADDSTRING, WM_MEASUREITEM, LB_SETHORIZONTALEXTENT, LB_GETHORIZONTALEXTENT, mutual H/V scroll bar cascades, LB_DELETESTRING, LB_RESETCONTENT, MoveWindow, WM_HSCROLL, LB_GETITEMRECT, WM_DRAWITEM and ShowScrollBar"
kept_as:
  - crates/otw-win32-controls/src/win32/controls/testdata/lbhscroll2736-windows.txt
---

# lbhscroll2736: `lbhscroll2736.c`

Built x64 and x86 with a comctl32 6 manifest and (`/DNOMANIFEST`) without, run
by `lbhscroll2736.yml` on the throwaway branch `ci-2736` (deleted).

## Runs

- 53291358873 (2027-01-02, Windows Server 2025 and 2022, x64 and x86, comctl32
  6 and 5): all eight outputs match across Parts 2 to 7. In Part 1's creation
  trace, `LBS_OWNERDRAWFIXED`'s initial `WM_MEASUREITEM` leaves stack bytes in
  `itemID` outside Server 2025 x64 (as `bars985.c` saw), and comctl32 6 sends
  `WM_STYLECHANGING`/`WM_STYLECHANGED` when `WM_NCCREATE` clears `WS_VSCROLL`
  from an `LBS_MULTICOLUMN` list box while user32's v5 clears the bit directly.

## What Windows does

- A list box remembers from creation whether it was made with `WS_HSCROLL` and
  whether it was made with `WS_VSCROLL` (`LBS_MULTICOLUMN` clears `WS_VSCROLL`
  at `WM_NCCREATE` and never scrolls vertically). Setting `WS_HSCROLL` later
  with `SetWindowLong(GWL_STYLE)` does not make `LB_SETHORIZONTALEXTENT` manage
  a horizontal scroll bar.
- Without `LBS_DISABLENOSCROLL`, both `WS_HSCROLL` and `WS_VSCROLL` are hidden
  once creation finishes (`GWL_STYLE` clears both bits, `GetClientRect` gives
  the whole inside, and `GetScrollBarInfo` answers `STATE_SYSTEM_INVISIBLE`,
  `0x8000`). With `LBS_DISABLENOSCROLL`, the bars the list box was made with
  stay in `GWL_STYLE` with `0..0` page `1` and `GetScrollBarInfo` states
  `1,1,1,0,1,1` (`STATE_SYSTEM_UNAVAILABLE`).
- Neither `LB_ADDSTRING` (even with a 400-character string) nor
  `WM_MEASUREITEM` (even if the parent writes `itemWidth = 500`) ever changes
  `LB_GETHORIZONTALEXTENT` or shows `WS_HSCROLL`.
- `LB_SETHORIZONTALEXTENT` answers `0` and stores `wParam` as a signed 32-bit
  integer (`LB_GETHORIZONTALEXTENT` answers it even on a list box made without
  `WS_HSCROLL`). On a single-column list box made with `WS_HSCROLL`:
  - The horizontal scroll bar is needed iff `extent > client_width` (at
    `extent == client_width` it stays hidden, or unavailable with
    `LBS_DISABLENOSCROLL`).
  - Its `SCROLLINFO` is `0..0` page `1` when `extent <= 1`, and
    `0..(extent - 1)` page `min(client_width, extent)` when `extent > 1`, with
    `nPos` clamped to `0..=max(0, extent - client_width)`.
- Showing or hiding one bar changes the client area by 17 pixels (`SM_CXVSCROLL`
  / `SM_CYHSCROLL`) and re-checks the other bar against the new client size:
  - Showing `WS_HSCROLL` (`extent = 201` on `200x64` with four 16px rows)
    shrinks client height to `47`, which shows `WS_VSCROLL`, shrinking client
    width to `183` and setting `SB_HORZ`'s `nPage` to `183`. While both bars
    show (`client = 183x47`), `extent` down to `184` keeps both bars; `183`
    hides `WS_HSCROLL` (`client_h -> 64`), which hides `WS_VSCROLL` (`client ->
    200x64`).
  - Adding a fifth 16px row when `extent = 190` on `200x64` shows `WS_VSCROLL`
    (`client_w -> 183`), which shows `WS_HSCROLL` (`190 > 183`, `client ->
    183x47`); deleting rows keeps both until two remain (`2 * 16 <= 47`).
  - `LB_RESETCONTENT` keeps `LB_GETHORIZONTALEXTENT`, resets horizontal `nPos`
    and `top` to `0`, hides `WS_VSCROLL` (unless `LBS_DISABLENOSCROLL`), and
    re-checks `WS_HSCROLL` against the wider client width.
  - `MoveWindow` / `WM_SIZE` clamps `nPos` and `top` and shows or hides both
    bars for the new client size.
- `WM_HSCROLL` on a single-column list box steps by the font's average
  character width (`8` for the System font) on `SB_LINELEFT`/`SB_LINERIGHT`, by
  `(client_width / 3) * 2` (`132` for `200`) on `SB_PAGELEFT`/`SB_PAGERIGHT`,
  and goes to `0`, `max_pos`, or the 16-bit position on `SB_LEFT`, `SB_RIGHT`,
  `SB_THUMBPOSITION` and `SB_THUMBTRACK`.
- Scrolled horizontally to `pos`, `LB_GETITEMRECT` answers `(0, y, client_width
  + pos, y + height)`, plain items shift left by `pos`, and `WM_DRAWITEM` is
  given a DC with `WindowOrg = (pos, 0)` and `rcItem = (0, y, client_width +
  pos, y + height)`.
- An `LBS_MULTICOLUMN` list box with `WS_HSCROLL` scrolls by columns:
  `rows_per_col = max(1, client_h / item_h)`, `cols = ceil(count /
  rows_per_col)`, `shown = max(1, client_w / col_w)`, needed when `cols >
  shown`, with range `0..max(0, cols - 1)` and page `min(shown, max(1, cols))`.

Replayed by `crates/otw-win32-controls/src/win32/controls/list_box_hscroll_tests.rs`.
