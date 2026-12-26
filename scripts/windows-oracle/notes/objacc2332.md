---
program: objacc2332.c
issues: [2332]
prints: "(#2332) The access an event, mutex, semaphore and waitable timer handle has and what it may do: the maker's, a second Create of the name, OpenEvent/OpenMutex/OpenSemaphore/OpenWaitableTimer and the NtOpen calls with each single right, the generic ones and MAXIMUM_ALLOWED, DuplicateHandle with the same masks from the maker's handle and from one that may only wait, each then asked for its granted access (NtQueryObject), a wait, the set, reset, pulse, release and cancel calls and the NtQuery call; and Open calls of a missing name, another kind's name, no name and an empty name"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/objacc2332-windows.txt
---

# objacc2332: `objacc2332.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `objacc2332.c` (MSVC `/MT`, x64 and x86; workflow `objacc2332.yml`) | `LABEL KIND 0xACCESS: granted=0x… wait=… set=… …` per handle, or `err N` when none was made. | `crates/otw-win32-core/src/win32/testdata/objacc2332-windows.txt` (without the `ntopen` and `dup-narrow` lines, which say what the `open` and `dup` lines say), replayed by `objaccess::tests` in a 32-bit and a 64-bit process |

## Runs

- Run 51914897018 (2026-12-26, branch `ci-2332`, deleted): Windows
  Server 2025 and 2022, x64 and x86, the same lines.

## What it showed

- The rights: an event, a semaphore and a timer 0x1F0003, a mutex
  0x1F0001. GENERIC_READ is 0x20001, GENERIC_WRITE 0x20002 (a mutex:
  0x20000), GENERIC_EXECUTE 0x120000, GENERIC_ALL every right.
- An Open call grants what was asked, MAXIMUM_ALLOWED every right. Asked
  for nothing or for a bit the kind has not (MUTEX with 2 too):
  ERROR_ACCESS_DENIED, STATUS_ACCESS_DENIED from the NtOpen call.
  ACCESS_SYSTEM_SECURITY: ERROR_PRIVILEGE_NOT_HELD (1314),
  STATUS_PRIVILEGE_NOT_HELD.
- A Create call of a name that is there gives every right.
- DuplicateHandle grants what was asked, also more than the source has;
  the bits the kind has not are dropped; MAXIMUM_ALLOWED adds nothing;
  0 gives a handle with no right; ACCESS_SYSTEM_SECURITY fails with 1314;
  DUPLICATE_SAME_ACCESS keeps the source's.
- A wait needs SYNCHRONIZE; SetEvent, ResetEvent, PulseEvent,
  ReleaseSemaphore, SetWaitableTimer and CancelWaitableTimer need the
  right 2; NtQueryEvent, NtQueryMutant, NtQuerySemaphore and
  NtQueryTimer the right 1 (STATUS_ACCESS_DENIED); ReleaseMutex needs
  none (ERROR_NOT_OWNER when it is not the owner's).
- An Open call of a missing name: 2; of another kind's name: 6; with no
  name: 87; with an empty name: 6.
