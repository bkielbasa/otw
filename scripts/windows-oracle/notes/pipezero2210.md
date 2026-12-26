---
program: pipezero2210.c
issues: [2210]
prints: "(#2210) A WriteFile of no bytes to a pipe while one or two overlapped reads, or a thread blocked in ReadFile, wait at its other end: byte pipes, message pipes read as messages and as bytes, anonymous pipes, a read of 0 bytes; and what a write of two bytes then ends"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/pipezero2210-windows.txt
---

# pipezero2210: `pipezero2210.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `pipezero2210.c` (MSVC `/MT`, x64 and x86; workflow `pipezero2210.yml`) | How the MSYS2 runtime wakes its pty forwarding thread to end it; without it mintty's window stayed after bash's `exit`. | `crates/otw-win32-core/src/win32/testdata/pipezero2210-windows.txt` (Server 2025 x64) |

## Run

- Run 51863386334 (2026-12-25, branch `ci-2210`): Windows Server 2025 and
  2022, x64 and x86. The four outputs are the same.

## What it showed

- On a message pipe an empty write ends the first waiting read with 0
  bytes (TRUE, STATUS_SUCCESS, its event set), also when the pipe is read
  as bytes; the next write goes to the next read.
- On a byte pipe, named or anonymous, it is TRUE and does nothing: the
  read waits on.
- An empty message no read waited for is skipped by a later read as bytes
  (`pipe1518.c msg-bytemode-read-empty`).
