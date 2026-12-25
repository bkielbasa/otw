---
program: apiset2129.c
issues: [2129, 2138]
prints: "each API set of the process's API set map (schema 6) with its default host and the hosts it gives particular importers; each set hosted by uxtheme, comctl32 or gdiplus loaded through the loader and its file named; the uxtheme set loaded under other versions, cases and without .dll"
kept_as:
  - crates/otw-win32-core/src/win32/native_api_sets.txt
  - crates/otw-win32-core/src/win32/api_set_hosts.rs
---

# apiset2129: `apiset2129.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `apiset2129.c` (`cl /nologo /W3 apiset2129.c`, x86 and x64; a step of `dl2128.yml` on branch `ci-2128`, `windows-2025`) | `set NAME -> HOST [IMPORTER=HOST ...]` per set, `loaded NAME -> FILE`, `try NAME -> FILE (error N)` | `crates/otw-win32-core/src/win32/native_api_sets.txt`: `NAME HOST` for each set whose default host is a DLL outside the native overrides' protected list (kernel32, kernelbase, ntdll, user32, gdi32, win32u, advapi32, msvcrt, ucrtbase, msvcp_win), not a driver (`.sys`) and not none; read by `native_dlls::windows_api_set_host`, replayed by `native_dlls_tests.rs` |

`crates/otw-win32-core/src/win32/api_set_hosts.rs` (#2138, every build) is
made of the same output by `scripts/api-inventory.py api-set-hosts`: the
sets whose host is a DLL OTW serves and OTW's prefix rules
(`win32::api_set_host`) do not give, 125 of them; the sets of KERNELBASE
and ntdll are left to the rules (OTW has their functions as ADVAPI32's,
VERSION's, SHLWAPI's, USER32's and KERNEL32's), Windows Storage's sets are
SHELL32's.

Runs 51753285191 and 51753617944 (2026-12-25, Windows Server 2025
10.0.26100): 982 sets, the same for x86 and x64; 478 of them kept (hosts ending
`.dll` or `.drv`).

- The loader's answer agrees with the map for every set hosted by
  uxtheme, comctl32 or gdiplus (`loaded` lines).
- `ext-ms-win-uxtheme-themes-l1-1-0.dll`, `-l1-1-3`, `-l1-1-9`, the name
  in capitals and the name without `.dll` all load uxtheme.dll (the map
  has `-l1-1-3`); `-l1-2-0`, `-l2-1-0` and the name without its version
  are not found (126). So a set is matched without its last version
  number, in any case, with or without `.dll`.
