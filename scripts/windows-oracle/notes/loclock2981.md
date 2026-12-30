---
program: loclock2981.c
issues: [2981]
prints: "which calls of another thread wait while a thread is between ucrtbase.dll's _lock_locales and _unlock_locales, whether the lock counts, and whether a thread can start and end meanwhile"
kept_as:
  - crates/otw-win32-core/src/win32/ucrt/locale_lock_tests.rs
---

# loclock2981

| Program | Prints | Kept as |
| --- | --- | --- |
| `loclock2981.c` (`cl /nologo /W3 /MT loclock2981.c`, x64), run by `loclock2981.yml` on a branch of its own | `KIND thread, in I out O: CALL ANSWER, its end ANSWER, then ends`: a holder took the lock I times and gave it back O times; whether CALL of another thread came back within 500 ms (`goes on`) or `waits`, and whether that thread could end. `known`: a thread that made the call once before the lock was taken; `new`: one started after | the names and answers, in the tests |

Run: 52683540695, Windows Server 2025 and 2022, x64, the same on both;
branch `ci-2981` (deleted).

- The lock counts: in twice and out once, others still wait.
- `_lock_locales`, `setlocale` (asking only, too), `_wsetlocale` and
  `_get_current_locale` wait; `_create_locale`, `_configthreadlocale(0)`,
  `localeconv`, `strtod`, `tolower`, `isspace`, `fopen` with `fgetc`, and
  `malloc` go on.
- The last error stays as it was (77).
- A thread that starts, and one that ends, waits as well (not kept: OTW's
  threads do not take the lock). The first three rounds of the probe
  (52682974444, 52683161183, 52683369371) watched for the thread's end or
  used a new thread and so had every call "wait", `malloc` too; only the
  fourth sets an event when the call returns.
