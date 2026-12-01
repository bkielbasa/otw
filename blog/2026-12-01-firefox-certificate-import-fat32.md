---
title: "1,800 certificates in a folder: path lookups that listed every directory, and a cache every write threw away"
date: 2026-12-01
issue: [93, 82, 102]
tags: [firefox, filesystem, performance, profiling, kernel, locking]
description: "On its first run Firefox stores 1,800 certificates as files in one IndexedDB folder. Each file call on OTW listed every directory on its path and the folder itself, and every write emptied the directory cache, so a call took 2-3 ms and grew with the folder. One walk down the path and a cache that forgets only what changed made the calls ten times cheaper."
---

OTW runs unmodified Windows programs on its own bare-metal kernel. Its
drive C: is a FAT32 partition that the kernel reads and writes itself.
Firefox 161 runs on it, and on a fresh profile it does something most
people never notice: for the first minute or two it imports Remote
Settings' intermediate certificates. `RemoteSecuritySettings` downloads
about 1,800 certificates, stores each one in the `remote-settings`
IndexedDB database, then reads every one back and hands it to the
certificate store.

IndexedDB keeps each stored blob as a file of its own, in a folder next to
the SQLite database, and writes a small journal file beside it while the
transaction runs:

```
...\Profiles\xxxx.default-release\storage\permanent\chrome\idb\
    3870112724rsegmnoittet-es.sqlite
    3870112724rsegmnoittet-es.files\1
    3870112724rsegmnoittet-es.files\2
    ...
    3870112724rsegmnoittet-es.files\1800
    3870112724rsegmnoittet-es.files\journals\<id>
```

Thirteen folders deep, and the last one ends up with 1,800 files.

## The symptom

While the import runs, Firefox's main thread always has an IndexedDB
callback to run, so after its window closes its event loop never finds
itself idle and never leaves. Firefox's own shutdown watchdog then ends
the process with a breakpoint, a minute later:

```
RunWatchdog: Shutdown hanging at step AppShutdownConfirmed.
OTW kernel: firefox.exe exited with 2147483651
```

That was issue #93: close Firefox in its first minute or two and it hangs
for another 80 seconds. On Windows the import takes seconds.

## Measuring a call

OTW's status report (`OTW_TRACE_STATUS=1`) prints, every ten seconds, each
program's calls by count and by wall time spent in them. During the import,
the main Firefox process on master looked like this:

```
[calls] CreateFileW 1422, GetFileAttributesExW 1123, GetFileAttributesW 1111,
        CreateDirectoryW 561, DeleteFileW 550, ...
[time]  CreateFileW 2428ms/1422 (max 5ms), GetFileAttributesW 663ms/1111,
        GetFileAttributesExW 545ms/1123, DeleteFileW 464ms/550, ...
```

and over the next minute the counts fell (561, 480, 403, 398, 350
directories made in each ten seconds) while `CreateFileW` went from 1.7
to 3.2 ms. A call that gets slower as a folder fills is looking at the
whole folder.

## Where a file call went

Every file call starts by translating the program's path to the drive's:
`C:\users\TESTER\appdata\...` has to become the names as the drive spells
them, because FAT32 names are case-insensitive but the access checks and
the rest of OTW work on the stored spelling. The translation did this, one
component at a time:

```rust
for component in path {
    let matched = std::fs::read_dir(&path)?   // list the directory
        .find(|entry| entry.name.eq_ignore_ascii_case(component));
    ...
}
```

On bare metal `read_dir` asks the kernel to list the directory, and the
kernel's FAT32 reader finds a directory by walking from the root. So one
translation of a path thirteen folders deep walked from the root thirteen
times (a hundred directory reads), decoded every entry of every folder on
the way, and built a list of all 1,800 entries of the IndexedDB folder to
find one name in it. `GetFileAttributesW` asked the kernel about the file,
and the kernel answered that by listing the file's folder too. A single
`CreateFileW` translated the path twice, asked about the file three times
and then opened it.

```mermaid
sequenceDiagram
    participant P as Firefox (IndexedDB thread)
    participant T as path translation
    participant F as FAT32 reader
    P->>T: CreateFileW(...\idb\...files\1234)
    loop each of 13 components
        T->>F: list the directory so far
        F->>F: walk from the root, decode each folder
        F-->>T: every entry (1,800 for the last folder)
    end
    T->>F: is it a directory? (list its folder)
    T->>F: does it exist? (list its folder)
    Note over P,F: before: 2-3 ms, growing with the folder<br/>all of it with the process lock held
```

An earlier fix (#79) had made this bearable while nothing was written: the
FAT32 reader kept the directories it had decoded. But it emptied that cache
at every write, and during the import every record writes: a journal file
made, the blob file made and written, the journal deleted. So nearly every
lookup started from a cold cache.

## The fix

Three changes, all in the file layer:

- **One walk down a path.** The file system got a `spell(directory,
  components)` call that walks the path once, from the top, matching each
  name in any case or by its 8.3 alias, and returns the stored names as far
  as they exist. Translation calls it once per path instead of listing
  each folder.
- **Ask about an entry, don't list its folder.** `GetFileAttributes` and
  friends go to `Fat32FileSystem::entry(path)`, which finds the entry and
  copies only it; a cached directory is shared (`Arc`) rather than copied
  for each lookup.
- **Forget only what changed.** A write now marks the directories it
  actually changes (the folder an entry is added to or removed from, a
  directory whose clusters are given back) and only those are dropped from
  the cache, and not cached again until the write is done. The
  `.files\journals` folder changes on every record; the twelve folders
  above it stay cached.

```mermaid
flowchart LR
    W[write: add or remove an entry] -->|marks| C[that directory: changing]
    C -->|dropped from cache| X[(directory cache)]
    L[lookup of another path] -->|hit| X
    D[write done] -->|forget the changed ones, bump generation| X
```

Reads made while a directory is being changed are not cached, and a
generation counter keeps a lookup that read a directory from the disk
across a change from caching what may be stale, as before. Freeing a
directory's clusters forgets it too, so a new directory that gets the same
cluster is not mistaken for the old one; there is a unit test for exactly
that, and one that writes into one folder twenty times and checks that a
lookup in another folder never reads the disk again.

## After

Same session on the same image (fresh profile, Firefox started from the
Start menu, closed with Alt+F4 at +66 s):

| per call, during the import | before | after |
|---|---|---|
| `CreateFileW` | 1.7-3.2 ms | 0.13-0.35 ms |
| `GetFileAttributesW` | 0.6-1.1 ms | 0.07-0.11 ms |
| `GetFileAttributesExW` | 0.5-0.9 ms | 0.04-0.17 ms |
| `DeleteFileW` | 0.8-1.5 ms | 0.11-0.16 ms |
| records stored per second | 30, falling to 17 | 49, steady |
| waits for the process lock over 1 ms (10 s) | 7,000-11,000 | 60-800 |

Storing the certificates takes about 40 s instead of well over a minute,
and it no longer slows down as the folder fills. In one run Firefox's
process ended normally 36 s after its window closed, without the watchdog;
in another it was still reading the certificates back when the watchdog
came.

## What is left

With the file calls cheap, reading the certificates back still runs at
about 73 records a second, and the machine is 85% idle. The status report
says why: the main process makes about 280 system calls per record
(`WakeByAddressSingle`, `timeGetTime`, `PeekMessageW`, `PostMessageW`,
`DispatchMessageW`...), two thirds of them have to wait for the process's
lock, and each such wait costs 150-280 µs on average although almost no
call holds the lock that long. The time is in handing the lock from one
thread to the next. That is #102.

```mermaid
pie title Firefox main process, 10 s of reading certificates back (thread-seconds)
    "waiting for the process lock" : 25
    "in file calls" : 0.4
    "in the other calls" : 1.5
```

(About 140,000 contended acquisitions at ~180 µs each, against the wall
time the status report gives the calls themselves; threads idle in their
own waits are left out.)

## What it teaches

- A "case-insensitive lookup" written as *list the directory, compare each
  name* is fine on a host with a page cache and short paths. Under a
  thirteen-folder path and a folder of 1,800 files it is quadratic in the
  path and linear in the folder, on every call.
- A cache that is thrown away on every write is a cache only for read-only
  workloads. Track what a write changes; the rest of the tree is still
  good.
- Fixing the slowest thing moves the bottleneck. After this change the
  per-call times dropped tenfold, but the import only got about twice as
  fast, because the next limit (hand-offs of a shared lock) had been
  hiding behind it.
