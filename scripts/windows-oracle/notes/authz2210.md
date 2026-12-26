---
program: authz2210.c
issues: [2210]
prints: "(#2210) AUTHZ's resource manager, client contexts from a token, its UAC-filtered copy and SIDs (an administrator, a standard user, Everyone), their groups, AuthzAccessCheck with MAXIMUM_ALLOWED and specific rights on 22 SDDL descriptors, and the bad calls (NULL outs, bad handles, no owner, junk)"
kept_as:
  - crates/otw-win32-core/src/win32/security/testdata/authz2210-windows.txt
---

# authz2210: `authz2210.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `authz2210.c` (MSVC `/MT`, x64 and x86; workflow `authz2210.yml`, which makes the standard user `otwstd2210`) | What the MSYS2 runtime's `authz_ctx` (mintty's login shell, #2210) gets from AUTHZ: a manager, contexts, the rights granted. | `crates/otw-win32-core/src/win32/security/testdata/authz2210-windows.txt` (Server 2025 x64) |

## Runs

- Run 51821340642 (2026-12-25, branch `ci-2210`): the standard user was
  not made (`net user` in PowerShell), so no `std` lines; otherwise as
  below.
- Run 51821578097 (2026-12-25, branch `ci-2210`): Windows Server 2025
  and 2022, x64 and x86. The four outputs are the same but for the logon
  session's SID and `check-bad-ctx`: a manager's handle as the context
  raised an access violation in the x64 build and gave
  ERROR_INVALID_PARAMETER in the x86 one.

## What it showed

- Generic rights are not mapped: asked for, ERROR_GENERIC_NOT_MAPPED; in
  an entry, they grant nothing.
- The owner's READ_CONTROL and WRITE_DAC survive an entry denying them
  (`ownerdenied`).
- A context from an account's SID holds Everyone, Authenticated Users,
  the domain's None (enabled only), Administrators for an administrator,
  Users; no INTERACTIVE. From Everyone's SID, no groups.
- A mandatory label in the SACL changed nothing for these High tokens.
