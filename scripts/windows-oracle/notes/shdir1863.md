---
program: shdir1863.c
issues: [1863, 1868]
prints: "SHCreateDirectoryExW, SHCreateDirectory (ordinal 165) and SHCreateDirectoryExA: the answer, the last error and whether the folder is there, for new paths of several folders, folders and files that are there, a path through a file, relative paths, slashes, a trailing backslash, `.` and `..`, a drive that is not there, an empty path, bad names, roots and paths of 244 to 275 characters"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/shdir1863-windows.txt
---

# shdir1863: `shdir1863.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `shdir1863.c` (`cl /nologo /W3 /MT shdir1863.c shell32.lib`, x86 and x64; workflow `shdir1863.yml` on branch `ci-1863`, Server 2025 and Server 2022 in a matrix) | `pointer=` and whether ordinal 165 is there, then a line a case: `exw`/`ord165`/`exa NAME "PATH" ret= err= attr=` with the path less `C:\shdir1863` | `crates/otw-win32-core/src/win32/testdata/shdir1863-windows.txt` (Server 2025, x64, the second run), replayed by `shell::dir_tests` |

## Runs

- 51522508017 (2026-12-24, branch ci-1863): round 1; the x64 run found the x86 run's folders (every case "already there"), so only the x86 lines counted.
- 51522886957 (2026-12-24, branch ci-1863): the folder removed between the two, the current directory the probe's folder, and paths of each length from 244 to 262; kept. x86 and x64, Server 2025 and 2022 agree line for line (but `pointer=`).

## What Windows does

- The three answer alike (ordinal 165 is SHCreateDirectory, Unicode). They answer a Win32 error code and leave it as the last error: 0 when the folder was made (every missing folder above it too), ERROR_ALREADY_EXISTS (183) when a folder or a file of that name is there.
- An empty path, or one without a drive or a leading backslash (`x\y`, `.\x`): ERROR_BAD_PATHNAME (161). `C:x` (against C's current folder) and `\x` (against the current drive's root) are made.
- 248 characters or more (MAX_PATH - 12): ERROR_FILENAME_EXCED_RANGE (206), nothing made; the last error is 206 up to 259 characters and ERROR_PATH_NOT_FOUND (3) from 260 on. 247 is made.
- A drive's root (`C:\`, or `C:` when C's current folder is its root): ERROR_ACCESS_DENIED (5); `C:` when C's current folder is another: 183.
- Otherwise CreateDirectory's error: 3 through a file (`file.txt\x\y`) and on a drive that is not there, ERROR_INVALID_NAME (123) for `?` in a name, ERROR_DIRECTORY (267) for a colon past the drive's.
- Only backslashes divide the folders it makes in turn: `C:\x\fs/a` with `fs` missing is 3. A trailing backslash, doubled backslashes, `.`, `..` and a `\\?\` prefix make the folder.
- `Sp ace \x` is 3 (#1868): making the parent `Sp ace ` makes `Sp ace`, the blank inside the full path stays; `dotend.\x` is made.
