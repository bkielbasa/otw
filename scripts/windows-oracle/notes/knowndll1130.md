---
program: knowndll1130.c
issues: [1130]
prints: "for a DLL's name: whether a file of that name beside a program is what an import of it, LoadLibrary by name and LoadLibrary by full path load, or Windows' own; and the names in the KnownDLLs registry key"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/knowndll1130-windows.txt
---

# knowndll1130: `knowndll1130.c`

Built three ways (the file beside the program, a program that imports from
it, the loader); workflow `knowndll1130.yml`, branch `ci-1130`,
`windows-2025` and `windows-2022`, x86 and x64.

Run: 52591653860 (2026-12-29); branch deleted. Kept: the lines of the DLLs
only OTW provides, from Server 2025 x86.

What it showed:

- A KnownDLL (and ntdll, kernelbase, ucrtbase, crypt32, wintrust, comctl32)
  is Windows' own for an import and for LoadLibrary by name, whatever the
  program's folder has. LoadLibrary by the full path of the copy loads the
  copy.
- Others (version, uxtheme, winmm, wininet, dbghelp, msi, urlmon and so on)
  are the program folder's copy.
- bcrypt is the program's copy on Server 2025 and Windows' own on Server
  2022. The wow64 and xtajit names differ between runs too.
- KnownDLLs that OTW takes from a file when there is one: clbcatq, combase,
  comctl32 (not in the registry key), gdiplus, imagehlp, msvcrt, normaliz,
  oleaut32, psapi, sechost, setupapi, shcore, shlwapi, wldap32, ws2_32.
