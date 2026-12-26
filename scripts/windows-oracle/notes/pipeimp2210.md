---
program: pipeimp2210.c
issues: [2210]
prints: "(#2210) ImpersonateNamedPipeClient of a server end before and after a read, by the client's security QOS level, after its close and a disconnect, of anonymous and one-way pipes and of handles that are no pipe; NtAccessCheck beside AccessCheck: verdicts, privilege set lengths, token kinds and levels, descriptors without an owner, a group or a DACL; a control pipe ended by its own process"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/pipeimp2210-windows.txt
---

# pipeimp2210: `pipeimp2210.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `pipeimp2210.c` (MSVC `/MT`, x64 and x86; workflow `pipeimp2210.yml`) | What the MSYS2 runtime's pty master asks before it takes the request to end; without the two functions mintty's window stayed after bash's `exit`. | `crates/otw-win32-core/src/win32/testdata/pipeimp2210-windows.txt` (Server 2025 x64) |

## Runs

- Run 51854925174 (2026-12-25, branch `ci-2210`): what the thread printed
  while it impersonated an anonymous or identifying client never reached
  the redirected stdout, and an unnamed event's descriptor (no owner)
  hid the other checks. The probe prints after RevertToSelf since, and
  asks about a named event.
- Run 51855078781 (2026-12-25, branch `ci-2210`): Windows Server 2025 and
  2022, x64 and x86. The four outputs are the same but for the first
  line's word size.
- Run 51859410857 (2026-12-25, branch `ci-2210`): the kept output, with
  NtFsControlFile(FSCTL_PIPE_IMPERSONATE) added; the other lines as in
  the run before.

## What it showed

- The runtime calls NtFsControlFile(FSCTL_PIPE_IMPERSONATE) itself: a pipe
  end's status (STATUS_CANNOT_IMPERSONATE, STATUS_ILLEGAL_FUNCTION of the
  client's) is in the I/O status block too, and the event is set; another
  handle's status leaves both alone.

- A client opened without SECURITY_SQOS_PRESENT can be impersonated once
  something of it was read or peeked at (ERROR_CANNOT_IMPERSONATE before),
  at SecurityImpersonation; one that gave a level at once, at that level.
  It can be after it closed, not after DisconnectNamedPipe.
- OpenThreadToken of a thread at the anonymous level:
  ERROR_CANT_OPEN_ANONYMOUS.
- The client's end and an anonymous pipe's write end:
  ERROR_INVALID_FUNCTION, as a file; no handle or another object's:
  ERROR_INVALID_HANDLE.
- NtAccessCheck puts the verdict in its status out; asked for nothing it
  is denied. A failed one (a generic right, a wrong token, a descriptor
  without an owner or a group, a short privilege set) writes neither out.
- AccessCheck fails for the same reasons with the matching errors.
- An unnamed event's descriptor is empty: no owner, group or DACL.
- The runtime's session: the thread ends at its own process's request, in
  the second turn, and the pipe's CloseHandle is TRUE.
