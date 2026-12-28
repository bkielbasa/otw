---
program: fileurl2435.c
issues: [2435]
prints: "what ShellExecuteA/W and ShellExecuteExA/W do with file: URLs (what is started with which command line, folders, This PC, failures, by verb), what PathCreateFromUrlA/W, UrlCreateFromPathA/W, UrlIsA/W and PathIsURLA/W make of a table of URLs and paths, and UrlCanonicalizeW, UrlEscapeW and UrlUnescapeW with characters that are not ASCII"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/fileurl2435-windows.txt
---

# fileurl2435: `fileurl2435.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `fileurl2435.c` (`cl /nologo /W3 fileurl2435.c shell32.lib advapi32.lib user32.lib ole32.lib shlwapi.lib`, x86 and x64; workflow `fileurl2435.yml`, branch `ci-2435`, `windows-2025` and `windows-2022`), run as `fileurl2435.exe` by an administrator | `url`, `path`, `UrlCanonicalize`...: a conversion's HRESULT, length and text, `W ... \| A ...` where the two print differently; `run VERB "FILE" in "DIR"`: by function, hInstApp, the last error, the box (closed by the probe) and the command line started, or the folder window's title | `crates/otw-win32-core/src/win32/testdata/fileurl2435-windows.txt` (a selection, condensed) |

Everything the probe makes is in `C:\r35w` (not run when that is there) and
under its own `r35*` keys in `HKEY_CURRENT_USER\Software\Classes`. It ends
the `OpenWith.exe` and `msedge.exe` processes that come up during a call.

Run 51948826371 (2026-12-26): Windows Server 2025 and 2022, 32-bit and
64-bit, the same but for the folder windows' titles. (Runs 51946485603 and
51947529591 were earlier rounds with fewer lines.)

- A `file:` URL is the path PathCreateFromUrl gives for it, with every
  verb: the program started gets the path, never the URL. The query is
  dropped; so is a fragment, but only after `.htm`, `.html`, `.xml`, `.pdf`
  and `.hta`, whose program is not told of it. Elsewhere `#` is part of the
  name.
- `%XX` is one character, U+0000 to U+00FF: `%C3%A9` is not é, and
  ShellExecute does not find a file named é by it. `%E9` does.
  UrlCreateFromPath escapes only up to U+00FF. UTF-8 is used by UrlEscape
  and UrlUnescape alone, when flag 0x40000 asks for it.
- The path has to be in full and plain: relative ones, `.`, `..`, a doubled
  separator and a `/` from `%2F` are not found, though the same path
  without `file:` is. One separator, dot or space at the end does not
  count. The program gets the name as the drive spells it.
- Not there: 2, ERROR_FILE_NOT_FOUND, on a missing drive too (a path: 5,
  15) and for a server that is not there. A class whose program is gone: 31
  with a verb, 5 without one, as for other URLs.
- `file:`, `file:///` and `file://localhost`, and a file name of only
  quotes, open This PC.
- A class's `%1` without quotes around it gets a path with spaces as it is,
  without quotes (`edit C:\r35w\sp ace+b.r35ok`).

Not measured: a server that is there, shortcuts, a user who is not
elevated, a class with a command that wants URLs (`%u`).
