---
program: objctx.cpp
issues: [466]
prints: "COM's object contexts: CoGetContextToken and CoGetObjectContext outside an apartment, in single-threaded ..."
kept_as:
  - crates/otw-win32-core/src/win32/nt6/objctx.rs
---

# objctx: `objctx.cpp`

| Program | Prints | Kept as |
| --- | --- | --- |
| `objctx.cpp` | COM's object contexts: CoGetContextToken and CoGetObjectContext outside an apartment, in single-threaded ones, in the multithreaded one (joined and implicit); the interfaces the context object answers, its AddRef and Release, IContextCallback::ContextCallback from inside the context (#466) | inline, in `crates/otw-win32-core/src/win32/nt6/objctx.rs`'s tests |

Runs 49674982807 (did not build) and 49675123409 (2026-12-15, Windows
10.0.26100, `cl /EHsc objctx.cpp ole32.lib uuid.lib`, run as `objctx.exe`,
from `ci.yml` on branch `ci-466`): COM's object contexts, #466.
