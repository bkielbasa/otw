---
program: muilang2911.c
issues: [2911]
prints: "What COMCTL32's GetMUILanguage says before and after InitMUILanguage, by the thread's UI language and on another thread, and the last error after each"
kept_as:
  - crates/otw-win32-comctl/src/win32/testdata/muilang2911-windows.txt
---

# muilang2911: `muilang2911.c`

`cl /nologo /W3 /MT muilang2911.c comctl32.lib` for COMCTL32 version 5 and
the same with `/DV6` for version 6, x64 and x86, as `muilang2911.yml` says,
on the throwaway branch `ci-2911` (deleted), Windows Server 2025 and 2022.
One process for each case. All print the same.

## Runs

- 52631157858.

## What Windows does

- The language is the process's: one thread's InitMUILanguage is what
  another's GetMUILanguage gives.
- It is 0 until a program names one, also after SetThreadUILanguage.
- Whatever is given is kept, what is no language (0x7777, 0xFFFF) and 0 too.
- Neither function sets the last error.

## Kept

Case 0's lines without the version.
