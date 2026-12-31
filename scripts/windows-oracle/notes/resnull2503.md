---
program: resnull2503.c resnull2503.rc
issues: [2503]
prints: "In which module FindResource, LoadString (W, W with length 0, A), LoadMenu, LoadAccelerators, CreateDialogParam, DialogBoxParam and a property sheet page look for a resource, with hInstance NULL, the program's and a DLL's, called by the program's code and by the DLL's, and the last error where it is not there"
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/resnull2503-windows.txt
---

# resnull2503: `resnull2503.c`

One source built twice, as the program and (`/DHELPER`) as a DLL beside
it, `cl /nologo /W3 /MT`, x64 and x86, each with its half of
`resnull2503.rc`. Workflow `resnull2503.yml` on the throwaway branch
`ci-2503` (deleted), Windows Server 2025 and Server 2022 in a matrix.
Resource 1 is in both files, 2 in the DLL alone, 3 in neither.

## Run

- 52362399456 (2026-12-28): whole. The four outputs (x86 and x64, Server
  2022 and 2025) are the same line for line. The kept file has 36 of the
  162 lines; the ones left out say the same for the program's own code
  and for resources 1 and 3.

## What Windows does

- hInstance NULL is the program's own file, whichever module's code
  makes the call (LoadString too).
- A resource is looked for in the module given and nowhere else: one
  that only a loaded DLL has is ERROR_RESOURCE_NAME_NOT_FOUND (1814)
  with hInstance NULL or the program's, from every call.
- CreatePropertySheetPage gives a page whose template is not there, and
  PropertySheet a sheet with it; the page's dialog is never made.

## Not measured

- LoadIcon, LoadCursor, LoadBitmap and LoadImage with hInstance NULL:
  documented as the system's own images.
