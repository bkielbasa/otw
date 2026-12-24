---
program: netapi1988.c
issues: [1988]
prints: "(#1988) NETAPI32 on a workgroup machine: NetUserGetInfo's levels, errors and servers, the local group calls, the domain calls' errors, the NetApiBuffer calls; and NtSetValueKey's argument checks"
kept_as:
  - crates/otw-win32-core/src/win32/security/testdata/netapi1988-windows.txt
  - crates/otw-win32-core/src/win32/testdata/ntset1988-windows.txt
---

# netapi1988: `netapi1988.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `netapi1988.c` (x86 and x64, MSVC, `netapi32.lib`; workflow `netapi1988.yml`) | (#1988) NetUserGetInfo for the current user and Guest at each level (field offsets, structure sizes, flags, which strings are empty), for unknown users, bad levels and each way of naming the server; NetLocalGroupGetInfo, NetUserGetLocalGroups and NetUserGetGroups; DsGetDcName, NetGetDCName, NetGetAnyDCName and DsEnumerateDomainTrusts on a machine in no domain; NetApiBufferSize and NetApiBufferFree; NtSetValueKey's answers to NULL and odd arguments and to handles it may not write. The user's and the computer's names are replaced before printing and SIDs are printed as structure only. | `crates/otw-win32-core/src/win32/security/testdata/netapi1988-windows.txt`, `crates/otw-win32-core/src/win32/testdata/ntset1988-windows.txt` |

## What Windows does

Windows Server 2025 workgroup runner, x86 and x64 alike.

- NetUserGetInfo answers one block: the structure, then its strings and SIDs.
  Every string field is a string, empty ones too, except the password (NULL).
  A user's flags are 0x201 and its primary group is 513; Guest's flags are
  0x10263. An unknown user is 2221 (checked before the level), a NULL name
  2202, a bad level 124; the out pointer is NULL on failure.
- NULL, "", the computer's name with or without `\\`, `\\localhost` and
  `\\127.0.0.1` all mean this computer; any other server is 1722.
- NetLocalGroupGetInfo answers levels 0, 1 and 1002; a group that does not
  exist is 2220, a user's name 1376.
- DsGetDcName is 1355, NetGetDCName 2453, NetGetAnyDCName and
  DsEnumerateDomainTrusts 1722.
- NtSetValueKey ignores the title index and takes any type; a NULL name, or
  NULL data with a size, is STATUS_ACCESS_VIOLATION; an odd name length is
  STATUS_INVALID_PARAMETER; a KEY_READ handle is STATUS_ACCESS_DENIED.
