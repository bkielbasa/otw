---
program: rtlver2707.c
issues: [2707]
prints: "which bytes RtlGetVersion, GetVersionExW and GetVersionExA write for eleven structure sizes, their result and last error, x86 and x64"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/rtlver2707-windows.txt
---

# rtlver2707: `rtlver2707.c`

`cl /nologo /W3 /MT rtlver2707.c` for x86 and x64, workflow
`rtlver2707.yml`, from the throwaway branch `ci-2707b` (deleted).

## Runs

- 52470134302 (2026-12-29): Server 2025 and 2022, x86 and x64, all four
  alike.

## What Windows does

- RtlGetVersion succeeds whatever the size says. It writes the four numbers
  and the terminator of szCSDVersion (two bytes), never the rest of the
  string; for the size 284 alone also the Ex form's fields but its reserved
  byte.
- GetVersionExW takes 276 and 284, GetVersionExA 148 and 156; any other size
  fails with ERROR_INSUFFICIENT_BUFFER (122), nothing written. They too write
  the string's terminator alone, and the Ex form's reserved byte with the
  rest of its fields.

Why: Avalonia (ShareX 22) declares the structure with 128 ANSI characters,
148 bytes, and has it on the stack.
