# The API inventory: what OTW implements, what programs want, what Windows has

`scripts/api-inventory.py` (#1598) answers three questions without
running anything (Python standard library only, any machine):

1. **Does OTW implement `DLL!Name`?** Read from the sources.
2. **What do these programs want that OTW lacks?** Read from their PE
   files, ranked by how many programs want each function.
3. **How much of each Windows DLL does OTW have?** Against Windows' own
   export lists, measured on a Windows runner and kept in
   `scripts/api-inventory/exports`.

## Running it

    scripts/api-inventory.py has KERNEL32.dll!CreateFileW ntdll.dll!NtQueryInformationFile
    scripts/api-inventory.py implemented            # every implemented name
    scripts/api-inventory.py implemented --doubtful # names with half the evidence
    scripts/api-inventory.py scan DIR_OR_FILE... [--exclude FOLDER] [--top N] [--json]
    scripts/api-inventory.py windows [DLL...] [--arch x64|x86] [--missing]
    scripts/api-inventory.py own-exports [--check]  # system_exports.txt
    scripts/api-inventory.py --self-test

`own-exports` writes `crates/otw-win32-core/src/win32/system_exports.txt`:
for every DLL OTW provides itself that Windows has in System32, the
counted names (all GetProcAddress asks for, see below) with the ordinals
of Windows' x64 export list, and of the x86 one where that differs (the
third column, #2421). The files OTW writes for those DLLs get their
export directories from it (`win32/system_exports.rs`, #2406); `--check`
says whether the file is what the tool would write now. The unit test
`src/leaves/system_exports_tests.rs` asks OTW for every export of
Windows' lists, x64 and x86, and fails on a name that is served and not
in the file, or the other way round (#2476): the tool cannot read how the
source counts it (teach `arms`, `counted_apart`, `FAMILIES` or `OWNERS`),
or the two must differ (`scripts/api-inventory/own-exports-allowed.txt`,
with the reason).

`scan` takes folders (an installed drive, `Program Files`), single PE
files and `.zip` files (read in place). A folder directly under the
folder given is one program (one level deeper under `Program Files` and
`Windows`); a zip is one program.

### `scan`'s columns

| column | meaning |
|---|---|
| `progs` | how many distinct programs want the function |
| `how` | `import`: in an import table; `delay`: in a delay-load table only; `string`: only named as a string near the DLL's name (see below) |
| `function` | `DLL!Name`, the DLL as OTW serves it (API sets resolved as `win32::api_set_host` does; `#N` an ordinal Windows' list does not name); a trailing `?`: a doubtful name (see below), which may be served after all |
| `programs` | which ones |

Only DLLs OTW serves are counted (`builtin-dlls`: those with a module
handle in `kernel32::system_module_name`, and `WINDOWS_DLLS`, which load
with few or no functions); a DLL that is among the scanned files is
loaded from its file, as OTW does, unless only the subsystem provides it
(`module::subsystem_only`).

### `windows`' columns

`windows` (Windows' export count for the DLL), `otw` (how many of those
names OTW implements), `missing` (the difference; `--missing` lists
them); `(loads only)` marks a DLL of `WINDOWS_DLLS`; `(all)` totals.

## How "implemented" is decided

A call reaches OTW only when an argument count is found for it (the CPU
hook asks `arg_count`; `None` is "unimplemented import", or a stub, see
`win32::stubs`); GetProcAddress asks the same (`kernel32::dynamic_thunk`).
The count and the call are separate `match name { ... }` chains. The
script reads both kinds of match arm from every `.rs` file under
`crates/` and `src/` (tests left out) and tells them apart by the
function they are in and what follows `=>` (the module docstring has the
rules). A name is **implemented** when it is both counted and
dispatched. A name with only one is **doubtful**
(`implemented --doubtful`): counted with no arm is mostly a catch-all's
answer (OLE32's `_ => E_NOTIMPL`) but sometimes a name rewritten before
its arm (VERSION's `GetFileVersionInfoExW` becomes
`GetFileVersionInfoW`), dispatched with no count mostly a family the
script does not read (see Limits). Imports by ordinal are served when
OTW's ordinal tables (`ordinal_name`, `comctl32_ordinal`,
`oleaut32_ordinal_name`, ...) name an implemented function, or when
`ole::oleaut32_args` counts the ordinal itself.

## Windows' export lists

`scripts/api-inventory/exports/x64/<dll>.txt` (System32) and
`.../x86/<dll>.txt` (SysWOW64, only where it differs from x64): each
export's ordinal and name, an ordinal alone for an export without a
name. The names are those of Microsoft's DLLs' export tables, kept as
generated data for this tool; each file's header says where it was
measured. To regenerate, run the workflow
`scripts/windows-oracle/exports1598.yml` on a throwaway `ci-1598` branch
(it runs `dump-exports` on Windows Server 2025 and 2022), download the
artifact, and

    scripts/api-inventory.py import-exports --run RUN_ID ARTIFACT/exports1598-windows-2025

## Limits

- **Per name, not per DLL.** Most of the core's chains do not look at the
  DLL (`nt::arg_count` answers `NtClose` from any DLL), and the script
  does the same; only the files OTW asks for some DLLs alone (`OWNERS` in
  the script: the C runtimes', the registry's, GDI's, ...) are kept to
  those. So `USER32.dll!NtClose` counts as implemented. This is also how OTW
  answers GetProcAddress today.
- **One function, several DLLs.** A function OTW counts for one DLL that
  Windows exports from another too (the registry's from KERNEL32 and
  KERNELBASE, Uniscribe's from GDI32, everything of GDI32's from
  `gdi32full.dll`, BCRYPT's from NCRYPT, SHELL32's from
  `windows.storage.dll`) is a row of
  `crates/otw-win32-core/src/win32/also_exported.rs` (#2486): OTW asks
  that table before any count and answers the import as the owner's, and
  the script reads the same table (`also_exported`, `Inventory.owner`).
  One OTW serves to 32-bit or to 64-bit programs alone is in that width's
  file only (`ALSO_ONE_WIDTH` in the script).
  Only the same function goes there, not another one under the same name
  (KERNELBASE's own C runtime, TBS's `GetDeviceID`).
- **A static reading.** Names built at run time are missed unless the
  script knows the family: OpenGL's `glColor3f` family is read from
  `family_signature`; the C runtime's `_stat`/`_findfirst`/`_utime` width
  families, `_spawn*`/`_exec*`, OLEAUT32's `VarI4FromR8` and others are
  patterns in the script (`FAMILIES`), matched against Windows' names.
- **32-bit and 64-bit together.** A function implemented for one only
  counts for both.
- **`string` evidence is weak.** A zero-ended ASCII identifier within
  4 KiB of a DLL's name (ASCII or UTF-16) that the DLL exports is taken
  for a `GetProcAddress` lookup. It finds the real ones (the C runtime's
  `mscoree.dll!CorExitProcess`) but also names in tables that are not
  looked up, and misses lookups whose DLL name is far away or built.
- **`api_set_host` is copied**, not called; `--self-test` pins it against
  the core's answers.
