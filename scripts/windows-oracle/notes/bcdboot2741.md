---
program: bcdboot2741.c
issues: [2741]
prints: "Which programs of the system folders there are in Windows, System32 and SysWOW64 (bcdboot, bcdedit, explorer, reg, taskkill and others), with their attributes and version numbers"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/bcdboot2741-windows.txt
  - crates/otw-win32-comctl/src/win32/testdata/tb2741-windows.txt
---

# bcdboot2741: `bcdboot2741.c`

`cl /nologo /W3 /MT bcdboot2741.c` for x64, workflow `bcdboot2741.yml`,
Server 2025 and 2022, from the throwaway branch `ci-2741`. Built with
`/DCOMCTL6` too (comctl32 version 6); `bcdboot2741 toolbar` measures
TB_GETIDEALSIZE, which Rufus 4.16 sizes its toolbars by.

## Runs

- 52480446860 (2026-12-29): both servers, the same files in the same
  folders. The kept testdata is bcdboot.exe's lines.
- 52495572892 (2026-12-29): `toolbar`, both versions of comctl32. The
  kept testdata is Server 2025's version 6 lines.

## What it settled

- bcdboot.exe and bcdedit.exe are in System32 only, not in SysWOW64.
- explorer.exe and regedit.exe are in the Windows folder and SysWOW64,
  not in System32.
- reg, taskkill, tasklist, schtasks, dism, diskpart, format.com, attrib,
  xcopy, icacls, where, findstr, shutdown, mshta, wscript, cscript,
  svchost and WindowsPowerShell\v1.0\powershell.exe are in both.
- Each has attributes 0x20 and a version of VFT_APP (diskpart VFT_DLL).
- TB_GETIDEALSIZE answers TRUE and writes one field of the SIZE. The
  width is the visible buttons' and separators' widths side by side,
  without the indent, whatever the toolbar's width or rows. The heights
  seen are a column of the buttons and do not all add up (a separator
  appended last, an indent): not implemented.
