---
program: mscms2955.c
issues: [2955]
prints: "What mscms.dll answers OpenColorProfileW, GetColorProfileFromHandle and CloseColorProfile: a small profile of the probe's own in a file and in memory, files that are no profile or not there, names with and without a folder, and arguments that are wrong."
kept_as:
  - crates/otw-win32-core/src/win32/smallapi/testdata/mscms2955-windows.txt
---

# mscms2955: `mscms2955.c`

`cl /nologo /W3 /MT mscms2955.c mscms.lib` for x64 and x86, workflow
`mscms2955.yml`, Server 2025 and Server 2022 in a matrix, from the throwaway
branch `ci-2955`.

## Runs

- 52650748973 (2026-12-30): all four programs printed the same lines.

## What it showed

- A success leaves the last error at ERROR_TAG_NOT_FOUND (2012);
  GetColorProfileFromHandle and CloseColorProfile leave it alone.
- GetColorProfileFromHandle gives as many bytes as the profile's header
  says, also from a longer buffer. No buffer or one too short:
  ERROR_INSUFFICIENT_BUFFER and the size; no size pointer, a NULL or a
  closed handle: ERROR_INVALID_PARAMETER; a number never given faults.
- A name alone is looked for in the colour folder, not the current one.
- cbDataSize bounds the name: 0 is ERROR_INVALID_PARAMETER, 2 bytes leave a
  name that is not there.
- 132 zero bytes, an empty file and the profile cut at 100 bytes are
  ERROR_INVALID_PROFILE. An empty buffer in memory is taken.
- Not asked: what GetColorProfileFromHandle gives for that empty buffer, and
  which fields of a header Windows checks.
