---
program: dlgex3036.c
issues: [3036]
prints: "The extended styles of a dialog made from a template (top-level, child, DS_CONTROL, DLGTEMPLATEEX) and of a #32770 window made by CreateWindowEx: at WM_INITDIALOG, after a child is added, after WS_EX_CONTROLPARENT is cleared, and where Tab goes with and without it"
kept_as:
  - crates/otw-win32-controls/src/win32/controls/testdata/dlgex3036-windows.txt
---

# dlgex3036: `dlgex3036.c`

x64 and x86 as `dlgex3036.yml` says, on the throwaway branch `ci-3036`
(deleted), Windows Server 2025 and 2022: run 52759064811. All four printed
the same.

## What Windows does

- A dialog made from a template has WS_EX_CONTROLPARENT unless it is a child
  window without DS_CONTROL, whether the template asks for it or not. It is
  there at WM_INITDIALOG already.
- A `#32770` window made by CreateWindowEx does not get it.
- IsDialogMessageW moves the focus on Tab with the style cleared too.
