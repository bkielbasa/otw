---
program: bufanim2831.c
issues: [2831]
prints: "BeginBufferedAnimation and its family with client-area animations off and on (what Begin gives, what End, Render and Stop answer and draw, bad arguments); GetEffectiveRightsFromAcl for trustees against groups, orders of entries, mask bits and bad arguments"
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/bufanim2831-windows.txt
  - crates/otw-win32-core/src/win32/security/testdata/effrights2831-windows.txt
---

# bufanim2831: `bufanim2831.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `bufanim2831.c` (`cl /nologo /W3 bufanim2831.c uxtheme.lib user32.lib gdi32.lib advapi32.lib`, x64; run as `anim`, `rights` and `order ACCOUNT` by `bufanim2831.yml`, which makes the account with `net user /add`) | One line per call | `uxtheme/animation_tests.rs` and `security/api/effective_tests.rs` replay the two kept files |

Runs 52580157747 and 52580726017 (2026-12-29, Windows Server 2025), branch
`ci-2831`. The first run's `anim` lines print the pixel before the call of
the same line (MSVC evaluates printf's arguments right to left); the
second run's are one call a statement.

- The runner gave no DC for the old state (`from` NULL) with any style
  and duration, with client-area animations and UI effects on as well as
  off: `EndBufferedAnimation(h, TRUE)` shows the new state at once. What a
  desktop that does animate gives was not measured.
- GetEffectiveRightsFromAcl counts the trustee, Everyone and the local
  groups it is a member of; an ACL with a denying entry after an allowing
  one is ERROR_INVALID_ACL; generic bits are dropped. A TRUSTEE with a
  multiple trustee pointing to itself overflows the stack, and a NULL
  trustee or out faults.
- Not measured: object and callback entries, a trustee of a domain.
