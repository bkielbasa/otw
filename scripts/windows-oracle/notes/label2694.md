---
program: label2694.c
issues: [2694]
prints: "(#2694) SetVolumeLabelA and SetVolumeLabelW on NTFS, FAT32, FAT and exFAT volumes of virtual disks: which labels each file system takes and how it keeps them, which roots are taken and what the others are refused with, and the answers to a caller without the administrators' group"
kept_as:
  - crates/otw-win32-core/src/win32/smallapi/testdata/label2694-windows.txt
---

# label2694: `label2694.c`

`cl /nologo /W3 /MT label2694.c`, x86 and x64, Server 2025 and 2022, run by
`tpio2705.yml` (branch `ci-2705`), which makes a virtual disk per file
system with diskpart: `label2694 T ntfs`, `U fat32`, `V exfat`, `Y fat`,
then `T limited` (a thread that impersonates a LUA_TOKEN token).

## Runs

- 52461418280 (2026-12-29). The kept lines are Server 2025's, x86 and x64
  alike. Server 2022 differs in one thing: on FAT it keeps `ä` and `Ö` as
  other characters (U+017D, U+2122).

## What Windows does

- The root is looked at first, then the caller's rights (error 5), then the
  label (error 154, also for a character the file system refuses).
- NTFS takes 32 characters of any kind; exFAT 11, without control
  characters and `"*/:<>?\|`; FAT 11 of the OEM code page, without
  `+,.;=[]` either, kept as capitals and without the spaces at its end.
- NULL and "" leave the volume without a label.
- `X:` and `X:/` set the label though the last error is 123; every other
  root needs its `\`. `\\?\X:\`, `\\.\X:\`, the volume's name, `\` and NULL
  (the current drive) work. A folder is error 144, a missing one 2, a
  missing drive or "" 3, a share 50, a missing share 67.
- Success leaves the last error at 234, but with a NULL root, where it stays
  as it was.
- Not measured: a removable drive without elevation, a read-only volume.

## Tests

`crates/otw-win32-core/src/win32/smallapi/kernel32_label_tests.rs`.
