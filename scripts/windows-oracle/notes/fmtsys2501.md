---
program: fmtsys2501.c
issues: [2501]
prints: "FormatMessageA/W with FORMAT_MESSAGE_FROM_SYSTEM, alone and after a module's message table: what each language id gives, the errors (317, 15100, 15105, 87) and what they depend on (the call, the language, the thread, the process), the pointer of FORMAT_MESSAGE_ALLOCATE_BUFFER after a failure, and which numbers the system has a message of"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/fmtsys2501-windows.txt
  - crates/otw-win32-core/src/win32/system_messages.txt
---

# fmtsys2501: `fmtsys2501.c`

Built `cl /nologo /W3 /MT fmtsys2501.c /link /MANIFEST:NO`, x64 and x86.
Workflow `fmtsys2501.yml` on the throwaway branch `ci-2501` (deleted),
Windows Server 2025 and Server 2022 in a matrix, en-US the only language
installed on both. The probe makes its own files (a copy of itself, with
UpdateResource). Every "seq" line is a process of its own. No text of
the system is printed: its length alone.

## Runs

- 52350543483 (2026-12-28): the "seq" lines, and the scan of the numbers
  (`scan 1`) up to 0x8556FFFF on Server 2025 and 0x8D30FFFF on Server
  2022, stopped by its time.
- 52352167374 (2026-12-28): the kept run of the "seq" and "langs" lines:
  the first run's again, the same, and the sequences of an ID of no
  language; the rest of the scan (`scan 2`, 0x85500000-0x8FFFFFFF).

The four outputs (x86 and x64, both servers) are the same byte for byte
but for "langs" (x64 alone; 0x458 is a language on Server 2022 and none
on Server 2025) and the scans (each server has a few numbers the other
has not, most of them Server 2025; x86 scanned
0x0000-0x000F and 0x8000-0x800F alone, the same as x64). The kept
numbers are Server 2025's.

## What Windows does

- The language id is 16 bits: the rest of dwLanguageId is not looked at
  (0x10000 is 0, 0x10415 is 0x415).
- An ID with no primary language (0, 0x400, 0x800 ... 0xFC00) gives the
  system's text, whatever the thread's preferred UI languages (with none
  of them installed) and its locale are. So does 0x409, the installed
  language itself. No other English does: 0x9, 0x809 and the rest fail
  as a language that is not installed.
- Any other language: ERROR_MUI_FILE_NOT_FOUND (15100) the first time
  its primary language is asked for in the process,
  ERROR_MUI_FILE_NOT_LOADED (15105) after, by any of its sublanguages
  (0x15 after 0x415, 0x809 after 0x9), on any thread, by A or W, for any
  number. 0x409 works after 0x809 failed.
- An ID of no language (0x1234, 0x3FF, 0xFFFF): ERROR_INVALID_PARAMETER
  (87) for the first two calls of the process with that ID, on any
  thread, and ERROR_MUI_FILE_NOT_LOADED after. Each ID has its own two:
  0x1234 and 0x234 do not count together.
- The language comes before the number: a number the system has no
  message of is ERROR_MR_MID_NOT_FOUND (317) in a language there is, and
  the language's error in one there is not.
- 0x8007NNNN is the message NNNN where there is one, and has none where
  NNNN has none. The other facilities have only their own numbers.
- With none of the three FROM flags: ERROR_INVALID_PARAMETER.
- A failed call with FORMAT_MESSAGE_ALLOCATE_BUFFER sets the pointer to
  NULL, whatever the error; a failed call into a buffer leaves it. A
  call that succeeds leaves the last error.
- After a module's table (FROM_HMODULE and FROM_SYSTEM) the system's
  message is taken where the module's table has not the number (317),
  and then the language's rules above hold: a table with Polish and a
  number only the system has, asked for in Polish, is
  ERROR_MUI_FILE_NOT_FOUND. It is not taken after
  ERROR_RESOURCE_DATA_NOT_FOUND (1812, no resources),
  ERROR_RESOURCE_TYPE_NOT_FOUND (1813), ERROR_RESOURCE_NAME_NOT_FOUND
  (1814) and ERROR_RESOURCE_LANG_NOT_FOUND (1815).

## Not measured

- Which sublanguages of a primary language are no language, but for
  0x7, 0x9 and 0x15 (and 0x400 of each).
- The system with a second language installed.
- Numbers whose high word is not one of the scanned ones (0x24820003 and
  0xFFFFFFFF have no message).
