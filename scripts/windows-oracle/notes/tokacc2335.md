---
program: tokacc2335.c
issues: [2335]
prints: "(#2335) A token handle's access and AccessCheck: OpenProcessToken with each right, the generic ones and MAXIMUM_ALLOWED, and what the handle may then do (GetTokenInformation, DuplicateToken, DuplicateTokenEx, AdjustTokenPrivileges, ImpersonateLoggedOnUser, CheckTokenMembership, IsTokenRestricted, GetKernelObjectSecurity, DuplicateHandle); DuplicateTokenEx with each access and what that token may do (CheckTokenMembership, SetThreadToken, AccessCheck); AccessCheck of nineteen descriptors (owned by the user or by SYSTEM; allowing, denying, empty, no and NULL DACLs; OWNER RIGHTS entries) for fifteen desired accesses"
kept_as:
  - crates/otw-win32-core/src/win32/security/testdata/tokacc2335-windows.txt
---

# tokacc2335: `tokacc2335.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `tokacc2335.c` (MSVC `/MT`, x64 and x86; workflow `tokacc2335.yml`) | `open 0xACCESS: granted=… user=… …`, `dup 0xACCESS: granted=… member=… set-thread=…`, `LABEL want=0x…: ret=N granted=0x… verdict=0x… gle=N` (57005: the last error left alone). | `crates/otw-win32-core/src/win32/security/testdata/tokacc2335-windows.txt`, replayed by `security::tokaccess::tests` in a 32-bit and a 64-bit process |

## Runs

- Run 51914896984 (2026-12-26, branch `ci-2332`, deleted): Windows
  Server 2025 and 2022, x64 and x86, the same lines.

## What it showed

- A token's rights are 0xF01FF. OpenProcessToken asked for nothing, for
  0x200 or for SYNCHRONIZE fails with ERROR_ACCESS_DENIED; GENERIC_READ
  gives 0x2001A, GENERIC_WRITE 0x201E0, GENERIC_EXECUTE 0x20005,
  GENERIC_ALL and MAXIMUM_ALLOWED 0xF01FF.
- GetTokenInformation(TokenUser, TokenType) needs TOKEN_QUERY,
  TokenSource TOKEN_QUERY_SOURCE; DuplicateToken and DuplicateTokenEx
  TOKEN_DUPLICATE (DuplicateToken's handle has 0xC; DuplicateTokenEx's
  the source's access when asked for 0, every right for
  MAXIMUM_ALLOWED); AdjustTokenPrivileges TOKEN_ADJUST_PRIVILEGES;
  ImpersonateLoggedOnUser TOKEN_QUERY and TOKEN_DUPLICATE;
  CheckTokenMembership TOKEN_QUERY (a primary token then:
  ERROR_NO_IMPERSONATION_TOKEN); GetKernelObjectSecurity READ_CONTROL;
  SetThreadToken TOKEN_IMPERSONATE; AccessCheck TOKEN_QUERY (FALSE,
  ERROR_ACCESS_DENIED). IsTokenRestricted answers 0 and leaves the last
  error alone whatever the handle has. DuplicateHandle with
  DUPLICATE_SAME_ACCESS keeps the access.
- AccessCheck: asked for nothing TRUE with a verdict of FALSE and
  ERROR_ACCESS_DENIED; granted, the last error is left alone and the
  rights granted are those asked (with MAXIMUM_ALLOWED: all there are,
  and denied when another right asked with it is not among them, or
  there are none); ACCESS_SYSTEM_SECURITY a verdict of FALSE with
  ERROR_PRIVILEGE_NOT_HELD; 0x00200000 denied; a generic right FALSE
  with ERROR_GENERIC_NOT_MAPPED.
- The owner has READ_CONTROL and WRITE_DAC whatever the DACL denies,
  also with an empty DACL; unless the DACL has entries for OWNER RIGHTS
  (S-1-3-4): then the owner has what those and its other entries give
  and no more. To a token that is not the owner's the OWNER RIGHTS
  entries say nothing.
- No DACL and a NULL DACL grant every right of the mapping.
