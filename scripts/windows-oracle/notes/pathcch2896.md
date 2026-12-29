---
program: pathcch2896.c
issues: [2896]
prints: "What the PathCch functions about extensions, backslashes and the \\\\?\\ prefix answer and leave in the buffer, by path, extension and size, and what PathAllocCanonicalize and PathAllocCombine give"
kept_as:
  - crates/otw-win32-core/src/win32/nt6/path/testdata/pathcch2896-windows.txt
---

# pathcch2896: `pathcch2896.c`

`cl /nologo /W3 /MT pathcch2896.c pathcch.lib`, x64 and x86, as
`pathcch2896.yml` says, on the throwaway branch `ci-2896` (deleted),
Windows Server 2025 and 2022. All four print the same.

## Runs

- 52611530638: the first cases.
- 52612076097: the same with paths of 256 to 300 characters and more
  roots.

## What Windows does

- An extension starts at the last dot with no backslash and no space
  behind it. A slash and a colon do not count: `C:/dir.old/file` has the
  extension `.old/file`.
- An extension given may have its dot or not. One with another dot, a
  space or a backslash in it is E_INVALIDARG, as is one of more than 255
  characters after the dot; an empty one and a lone dot add nothing.
- PathCchRemoveExtension, PathCchAddExtension and PathCchRenameExtension
  look at 260 units at most, whatever size they are given: a path of 260
  characters is E_INVALIDARG, a result that long is
  ERROR_FILENAME_EXCED_RANGE (ERROR_INSUFFICIENT_BUFFER when the size
  given was the smaller one). PathCchAddExtension then leaves the path as
  it was, PathCchRenameExtension leaves as much as fits.
- PathCchAddBackslash gives an empty path none (S_FALSE).
- PathCchRemoveBackslash keeps the one of `\`, `\\`, `C:\`, `\\?\C:\` and
  `\\?\UNC\`, and takes a share's.
- PathAllocCanonicalize gives `\` for an empty result, takes the dots off
  the end of a path and the `\\?\` off a short one.

## Kept

A part of the lines of the second run; the PathAlloc functions' are not
kept (OTW does not have them yet).
