---
program: deadqueue.c
issues: [445]
prints: "which thread's GetMessage/PeekMessage gets the messages of a window destroyed while they wait (posted ones ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/deadqueue-windows.txt
---

# deadqueue: `deadqueue.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `deadqueue.c` | which thread's GetMessage/PeekMessage gets the messages of a window destroyed while they wait (posted ones, TranslateMessage's WM_CHAR, a key-up whose key-down destroyed the focus window), with which filters, from real SendInput too (#445) | `crates/otw-win32-core/src/win32/testdata/deadqueue-windows.txt` |

Run 49566864246 (2026-12-15, `cl deadqueue.c user32.lib`, from
`ci.yml` on a branch of its own run with `gh workflow run ci.yml --ref
ci-445`): the messages of a destroyed window, #445.
