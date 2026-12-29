---
program: constructed2890.c
issues: [2890]
prints: "What GetLocaleInfoEx answers for LOCALE_ICONSTRUCTEDLOCALE (0x7d), as a number and as text, for the user's locale, known and neutral names, names only shaped like a locale's and no locale's name; and GetLocaleInfoW by identifier"
kept_as:
  - crates/otw-win32-core/src/win32/nt6/testdata/constructed2890-windows.txt
---

# constructed2890: `constructed2890.c`

`cl /nologo /W3 /MT constructed2890.c` for x64 (`ilammy/msvc-dev-cmd`),
workflow `constructed2890.yml`, Server 2025 and Server 2022 in a matrix,
from the throwaway branch `ci-2890`.

## Runs

- 52625052857 (2026-12-29): both systems, the same output.

## What it settled

- A locale Windows has data for (neutral ones and `qps-ploc` too) is not
  constructed: 0. A name that is only shaped like a locale's (`xx-YY`,
  `en-PL`, `x-foo`) and identifier 0x1000 are: 1.
- wxWidgets asks this before it takes a locale: without an answer
  PrusaSlicer 2.9 stopped at "Switching PrusaSlicer to language en
  failed."
