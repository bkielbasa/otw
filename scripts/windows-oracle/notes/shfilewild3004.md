---
program: shfilewild3004.c
issues: [3004]
prints: "SHFileOperation (copy, move, delete, rename) with wildcards in the file name or the folder, several names, FOF_FILESONLY and a destination folder that is not there: its answer, fAnyOperationsAborted and everything on the disk afterwards"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/shfilewild3004-windows.txt
---

# shfilewild3004: `shfilewild3004.c`

`cl /nologo /W3 /MT shfilewild3004.c shell32.lib user32.lib`, x64,
workflow `shfilewild3004.yml` on branch `ci-3004`, Server 2025 and Server
2022.

## Runs

- 52718989088: both servers the same.

## What Windows does

- A wildcard in the file name stands for all it matches, folders too; with
  FOF_FILESONLY only the files. `*`, `*.*` and `*.` match every name.
- One that matches nothing: 0, and nothing done, but the destination folder
  is made.
- The destination folder of a wildcard, or of several names, is made when it
  is not there, those above it too (all runs had FOF_NOCONFIRMMKDIR).
- A folder that is not there, or a wildcard in the folder: 0x7C, nothing
  made. A rename with a wildcard: 0x72.
