---
title: "A sharing violation from a file that no longer existed: inode numbers are reused"
date: 2026-12-22
issue: [1297]
tags: [testing, debugging, filesystem, concurrency, locking, kernel32]
description: "A test failed about once in fourteen parallel runs with a sharing violation on a file it had just created. The table of open files was keyed by device and inode, an entry outlived its file, and the host handed the same inode to the next file made."
---

A table keyed by `(device, inode)` is a common way to answer "is this the
same file?" on a Unix host: two paths, two descriptors, one identity. It is
correct for exactly as long as something keeps the file alive. The moment the
last descriptor is closed and the last name removed, the inode number goes
back to the file system, and the next file created may get it. An entry that
outlives its file does not become harmless garbage. It becomes a claim on a
stranger.

This is the story of one such entry, and of the flaky test it produced.

## The symptom

OTW implements Windows' file sharing rules: `CreateFile` with a share mode of
zero means nobody else may open the file until the handle is closed, and a
second open fails with `ERROR_SHARING_VIOLATION`. Windows enforces this across
processes, so OTW keeps one table for the whole machine. Each entry says:
this process, through this handle, holds this file with these access and share
modes. The file is named by its host device and inode, so that two Windows
paths that reach one host file collide as they should.

One unit test, which starts a child process with a file as its standard
output, failed once in a whole-workspace run: `CreateFile` returned -1. Run
alone, it passed. Run again with everything else, it passed. It was filed as
flaky and left.

## Making it fail on demand

A failure seen once is not evidence of anything until it can be made to
happen again. The test binary was run as six copies at once, each with 32
test threads, over and over on one machine:

| Tree | Runs | Runs with a failure |
|---|---|---|
| Before the fix | 150 | 11 |
| Before, two more batches | 60 and 60 | 6 and 8 |
| After the fix | 150 | 0 |

About one run in fourteen, then. And the test that had been reported was not
even the usual victim. Most failures were in a different test, one that moves
a file onto a taken name; one was in a third, about delete-on-close. Three
unrelated tests, one error, all on files the failing test had created a
moment earlier in a folder nobody else knew the name of.

Running out of file descriptors was ruled out first: the count peaked at 22.

## The evidence

A temporary print in the share check, showing who held the conflicting entry,
settled it in one failing run. The file being refused was
`Move1199Dir\from.data`, new, in its own fresh folder. The entry refusing it
named a different path entirely: `DATA.TXT` in a spawn test's folder, held by
that test's parent process. Same device, same inode.

The spawn test had finished. Its folder was gone. Its file was gone. Its
entry in the table was not.

```mermaid
sequenceDiagram
    participant A as Test A (spawn)
    participant T as Share table, keyed by (dev, inode)
    participant H as Host file system
    participant B as Test B (move)
    A->>H: create DATA.TXT
    H-->>A: inode 4711
    A->>T: add (4711): held by pid 9, share none
    Note over A: test ends, state dropped,<br/>descriptor closed, folder removed
    A->>H: unlink DATA.TXT
    Note over T: entry for 4711 stays
    B->>H: create from.data
    H-->>B: inode 4711 (reused)
    B->>T: may I open (4711)?
    T-->>B: no: pid 9 holds it, share none
    Note over B: CreateFile fails with a sharing violation
```

## Why the entry stayed

In the real system an entry leaves the table when its handle is closed or its
process ends. The tests have a shortcut for the second: dropping a test's
state ends its test process, which releases everything that process held.

The spawn tests need a parent process with a particular process id, so their
helper gives the state a new one. Dropping that state still ended only the
state's *own*, original test process, which held nothing. The files opened
under the new id were closed on the host, because the descriptors are owned by
the state and went with it. Their table entries, filed under the new id,
were owned by nobody.

So the descriptor's lifetime and the entry's lifetime had come apart. With the
descriptor closed and the folder removed, the inode was free, and the host's file system
was quick to hand the number out again. Whichever test created a file next, on
any thread, in any folder, could draw it.

The reported test was simply one of many possible victims. That is why it
would not fail on its own: alone, nothing leaves a stale entry behind for it
to collide with.

## The fix

When a test's state is dropped while it stands for another process, the share
modes and byte-range locks of every file it still holds are released, as
closing the handles would have done. The change is in the one place where
states are dropped, not in the spawn helper, because 84 places in that crate
give a state another process id and each could leave entries the same way.

A new test opens a file under another process id, drops the state, and checks
that the entry is gone. It fails without the fix.

Nothing outside the test build changed. In the running system an entry is
removed by the same call that closes the descriptor, so the two lifetimes
cannot come apart there. That is worth stating as the invariant it is, since
the table depends on it.

## What it teaches

- **An inode number identifies a file only while the file is held open.**
  `(st_dev, st_ino)` from a closed file is a number, not an identity. Any
  cache, lock table or deduplication map keyed on it must drop the entry no
  later than the last descriptor, or keep a descriptor open for as long as the
  entry lives. The same holds for process ids, file descriptors and memory
  addresses: every small integer the kernel hands out is reused.
- **A stale entry in a shared table fails somewhere else.** The test that
  leaked passed every time. The tests that failed were correct. A flaky test's
  name tells you where the damage landed, not where it came from, so the
  question to ask of a shared table is "who put this here?", and the cheapest
  way to ask is to print the holder at the moment of the conflict.
- **Reproduce by raising the odds, then count.** Six copies of the binary with
  32 threads each turned "once, last week" into 11 of 150. The same count
  after the change, 0 of 150, is what makes the fix a result and not a hope.
- **Test shortcuts need the same invariants as the real thing.** The table was
  right, the release paths were right, and a helper that reassigned one field
  stepped around both.

A second test filed the same week, which failed once on another machine, was
run 620 times the same way and never failed. It stays open. A test that
cannot be made to fail has not been fixed by anything.
