---
program: netfx443.c
issues: [443]
prints: "which entry RtlLookupFunctionEntry gives for a piece of a function moved away from it (a RUNTIME_FUNCTION ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/netfx443-windows.txt
---

# netfx443: `netfx443.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `netfx443.c` | which entry RtlLookupFunctionEntry gives for a piece of a function moved away from it (a RUNTIME_FUNCTION whose UnwindData has bit 0 set) and what RtlVirtualUnwind does with the piece's own entry; VerLanguageNameW's names, CryptGetDefaultProviderW's providers, BCryptGetFipsAlgorithmMode (#443) | `crates/otw-win32-core/src/win32/testdata/netfx443-windows.txt` |

Run 49663294862 (2026-12-15, `cl netfx443.c version.lib advapi32.lib
bcrypt.lib`, from `ci.yml` on branch `ci-443`): #443. The runner's
clr.dll, ntdll.dll and kernelbase.dll have no such pieces (the .NET
Framework 4.8 offline installer's clr.dll of 2019 has them), so the
program makes a table of its own with RtlAddFunctionTable.
