---
program: search2538.c
issues: [2538]
prints: "SearchPathW and SearchPathA: the order of the folders with no mode set, safe and unsafe (SetSearchPathMode), with a DLL directory and NoDefaultCurrentDirectoryInExePath; lpPath's and PATH's parts (empty, blanks, quotes, relative, slashes, `\\?\\`); names with a path, a drive, an extension, dots and blanks at the end, wildcards, streams, devices, folders; lpExtension; buffers too small or NULL; lpFilePart; last errors; a file whose attributes may not be read; System32, SysWOW64 and Sysnative with the redirector on and off; comctl32 with version 6 active"
kept_as:
  - crates/otw-win32-core/src/win32/smallapi/testdata/search2538-windows.txt
---

# search2538: `search2538.c`

`cl /nologo /W3 /MT search2538.c kernel32.lib`, x86 and x64; workflow
`search2538.yml`, branch `ci-2538`, `windows-2025` and `windows-2022`. It has
to be `C:\t2538\app\search2538.exe` and makes files in the Windows folders:
only for a throwaway machine.

Each line is a step the replay does again, fields parted by tabs:
`file`, `folder`, `delete`, `cd PATH`, `env NAME VALUE`, `mode FLAGS RESULT`,
`dlldir PATH`, `redirect off|on`, and
`search PATH NAME EXT BUFFER -> RESULT`, with the A function's result after
`A:` where it differs. A text is `<text>`, no pointer NULL. BUFFER is the size
in characters (`null:` no buffer, `:nopart` no lpFilePart). RESULT is the value
returned, the last error (57005 before the call), *lpFilePart as an offset in
characters (`kept`: not written) and the buffer (`kept`: not written).

## Runs

- 52372277613 (2026-12-28): the first round.
- 52372914484 (2026-12-28): round 2 added; its `icacls` was not found, so
  `shut.tst` could be read.
- 52373399969 (2026-12-28): that put right. The kept file is a selection of
  this run. Server 2025 and 2022 differ in the WinSxS folder's version only,
  32-bit and 64-bit programs in the system folders' part only.

## What it showed

- Without lpPath: the program's folder, the current one, `SYSTEM32`,
  `system`, the Windows folder, PATH's. In the safe mode the current folder
  comes after the Windows folder. No mode set is the unsafe order.
  SetDllDirectory (a folder or `""`) and NoDefaultCurrentDirectoryInExePath
  change nothing.
- The parts of lpPath and PATH are taken as they are: a part with a blank
  before or after it, or in quotes, finds nothing; variables are not expanded.
  An empty part is the current folder, but not after a `;` at the very end;
  an empty lpPath finds nothing.
- A name with a drive, a `\` first, `.\` or `..\` is looked for at that path
  only, lpPath or not: as it is, then with the extension put after it, even
  when it has one (`v.w` finds `v.w.tst`). Another name, `sub\file` too, is
  looked for in every folder; it gets the extension only when its last part
  has no dot, and is then not looked for without it.
- Blanks at the end of the name go before the extension is put on; dots and
  blanks at the end of the whole path go too (`one.tst. .`). A name of blanks
  or none: ERROR_INVALID_PARAMETER. All else not found:
  ERROR_FILE_NOT_FOUND, also for a folder or a drive that is not there.
- Folders are found as files are; `.` is the first folder searched.
- The answer is the full path in the caller's spelling, not the drive's.
- Too small a buffer: the length with the NUL. The A function writes nothing
  unless all fits. The W function sets *lpFilePart to NULL, and empties the
  buffer (if its size is not 0) when it is too small and when a search
  without lpPath finds nothing. A path that ends in `\` has the buffer's start
  as its file part.
- Success leaves the last error alone.
- A file GetFileAttributes answers ERROR_ACCESS_DENIED for is found when it is
  named by its path, and passed over in a folder that is searched.
- A 32-bit program is told `C:\Windows\SYSTEM32\...` for what is in SysWOW64;
  a `SysWOW64` or `Sysnative` in lpPath or in the name stays in the answer.
- With common controls version 6 active and no lpPath, `comctl32.dll` is the
  one in WinSxS.

Left out of the kept file, OTW answering otherwise:

- the steps with `C:\Windows\System` (OTW shows its files in System32 too);
- in 32-bit programs, what a file in one system folder looks like through
  another: `t2538native.tst` through Sysnative, `t2538own.tst` with the
  redirector off or through Sysnative (OTW's 64-bit system folder is
  `SYSTEM`, which shows SysWOW64's files to them);
- lpPath `C:\t2538\a.`: the dot goes on Windows (GetFullPathName's, #2539);
- `\\localhost\c$`, and version 6 of comctl32 (OTW has no WinSxS folder).
