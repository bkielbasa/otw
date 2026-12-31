---
program: lbchar2953.c
issues: [2953]
prints: "what each WM_CHAR and each moving WM_KEYDOWN does to a list box (one, several selected, sorted, wanting its keys, owner-drawn without strings) and to a drop-down list (closed, dropped, sorted): the selection, the top item and what the parent hears"
kept_as:
  - crates/otw-win32-controls/src/win32/controls/testdata/lbchar2953-windows.txt
---

# lbchar2953: `lbchar2953.c`

Built x64 without and with a comctl32 6 manifest and run by
`lbchar2953.yml` on branch `ci-2953` (deleted).

| Run | Date | Gave |
| --- | --- | --- |
| 52659594921 | 2026-12-30 | Windows Server 2025 and 2022, both builds; the comctl32 5 one's rounds with strings kept, in short form |

What it settled:

* Both servers print the same. comctl32 6 differs only in the drop-down
  lists' page: its list is as high as its 16 items, so a page is 15.
* A list that is not sorted takes each character by itself: the next item
  that begins with it, round to the first. A sorted one takes characters
  typed within the time as the beginning of an item, drops one that no item
  goes on with, and goes to the next item for the same character again.
  Three seconds start afresh; the limit itself was not measured.
* The parent hears of an item found, the one selected already too. Keys at
  an end say nothing, but for a list of several selected.
* Page Up and Page Down move by the rows shown less one, Left and Right are
  Up and Down, in the closed drop-down list too.
* LBS_WANTKEYBOARDINPUT: WM_VKEYTOITEM for each key (not characters); an
  owner-drawn list without strings: WM_CHARTOITEM for each character but
  Backspace. An answer of 0 or more is the item selected, with
  LBN_SELCHANGE; -2 nothing; -1 was not measured on its own. OTW sends
  neither yet.
