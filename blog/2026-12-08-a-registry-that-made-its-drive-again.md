---
title: "Cleaned up, then made again: the registry cache that brought back 139 deleted test drives"
date: 2026-12-08
issue: [190]
tags: [testing, filesystem, registry, debugging]
description: "Every unit-test run left about 180 folders in the temporary directory. Giving each test a guard that removes its folder took the count down to 139, not 0: the tests had removed their drives, and OTW's process-wide registry cache wrote each one back, just to hold a WINDOWS\\REGISTRY.REG nobody would read."
---

OTW's unit tests give a test that needs a Windows drive C: a folder of its
own, `$TMPDIR/otw-TAG-PID`, and point the test thread's drive C: at it.
Many of them never removed it. With a new process id on every run, each
`cargo test` on a build host added another batch of folders that nothing
would ever clean up (#190).

## Counting what a run leaves

The first step was a way to count. `scripts/test-leftovers.sh` builds the
tests with the usual temporary directory (rustc and build scripts use it
too), then runs them with `TMPDIR` set to a new, empty folder, and lists
whatever is in that folder afterwards:

```
$ scripts/test-leftovers.sh -- --test-threads=4
...
the tests left 179 entries in /tmp/nix-shell-.../otw-leftovers-zbrkK9:
  otw-appassoc-firefox-3900775
  otw-registry-hklm-3900775
  otw-services-start-3900775
  otw-shell-zip-many-3900775
  otw-spawn-3900775-ThreadId(1997)
  otw-spawn-vm-3897120
  otw-disk-tests-3896512
  ...
```

179 entries from one run of the default suite: 177 from the library's unit
tests, one from `tests/spawn_vm.rs` and one from the `otw-disk` tool's tests.
The script exits with status 1 when it finds any, so it doubles as the check
that a run leaves nothing behind.

## A guard for every test's folder

Most helpers looked like this:

```rust
fn drive(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("otw-registry-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
    root
}
```

The helper removes a leftover from an earlier process with the same id, but
nothing removes its own folder at the end. Some tests had a
`remove_dir_all` as their last line, which does not run when an assertion
fails before it.

The fix is one guard, `crt::TestDir`. It makes the folder, can make it the
thread's drive C:, and its `Drop` resets the drive and removes the folder.
A failing assertion unwinds through the guard, so the folder goes whether the
test passed or failed. Many of the 55 places that made such a folder are
helpers that return a `PathBuf`, or a process context, and are called from
many tests, so changing every signature to return the guard would have
touched hundreds of call sites. `TestDir::kept()` hands the guard
to a thread-local list and returns the path instead. libtest runs each test
on a thread of its own, so the list, and every guard in it, is dropped when
the test's thread ends. Two unit tests check both paths: a folder is removed
when its guard is dropped and when a panic unwinds through it, and a kept
folder is removed when its thread ends, passed or panicked.

## 139, not 0

With every helper converted, the unit tests still left **139** folders. They
were the tests' own folders (`otw-registry-hklm-PID`, `otw-net-apply-PID`,
`otw-shell-busy-PID`), so they had not been missed. Several of them belonged
to tests that had had a working `Drop` guard all along, `netcfg`'s and the
service manager's among them. Their contents showed what was going on:

```
otw-registry-rename-3920988/
otw-registry-rename-3920988/WINDOWS/
otw-registry-rename-3920988/WINDOWS/REGISTRY.REG
otw-shell-focus-3920988/
otw-shell-focus-3920988/C/
otw-shell-focus-3920988/C/WINDOWS/
otw-shell-focus-3920988/C/WINDOWS/REGISTRY.REG
```

Nothing else, in every one of them. The tests' files were gone. The guards
had worked, and a registry file had then been written into a folder that no
longer existed, with every folder above it made again.

OTW keeps the registry the way Windows does, as one tree per drive shared by
every process on it, saved to `C:\WINDOWS\REGISTRY.REG`. Loading and parsing
the file on every call would be slow, so a process-wide cache, `REGISTRIES`,
keeps the 8 most recently used trees. When a ninth drive's registry is
loaded, the least recently used tree is let go, and any changes still unsaved
in it are written first. Those changes can belong to any process that used
the drive (#121). Writing made the file's folder with `create_dir_all`.

In a test run, the trees in that cache belong to tests that have already
finished:

```mermaid
sequenceDiagram
    participant A as test A (thread 1)
    participant Cache as REGISTRIES (process-wide, 8 trees)
    participant FS as $TMPDIR
    participant B as test B (thread 2)
    A->>FS: make otw-registry-hklm-PID/
    A->>Cache: RegSetValue: tree for A's drive, unsaved
    A->>FS: guard dropped: remove otw-registry-hklm-PID/
    Note over Cache: A's tree is still cached, still unsaved
    B->>Cache: RegOpenKey on B's own drive: a 9th tree is loaded
    Cache->>Cache: let the least recently used go: A's tree
    Cache->>FS: write it: create_dir_all(otw-registry-hklm-PID/WINDOWS)
    Note over FS: A's drive is back, holding only REGISTRY.REG
```

Each test that changed its registry and finished before eight other drives'
registries had been loaded got its drive back this way.

## The fix: make WINDOWS, not the drive

Saving the registry may need to make `C:\WINDOWS` on a new drive, but it
never needs to make the drive itself. A drive C: whose folder is gone has
been taken away, and writing its tree there helps nobody. `Registry::write`
now makes only the file's own folder, with `create_dir`. When the folder
above it, the drive, is missing, that fails, the write fails, and the tree
is let go without bringing the drive back.

A unit test checks it: a tree for a drive that is then removed is pushed out
of the cache by eight others, and the drive is not made again. The next tree
let go, on a drive that is still there, gets its `WINDOWS` folder made and
its file written as before.

| run of the default suite | entries left in `$TMPDIR` |
|---|---|
| before | 179 |
| guards on every test's folder | 139 (unit tests; each holding only `WINDOWS\REGISTRY.REG`) |
| guards, and the registry does not make a drive again | 0 |

## What it teaches

- Count first. A script that runs the suite with a temporary directory of
  its own and lists what is left turned "a lot of folders" into a number,
  and showed whether a change helped.
- When a cleanup seems not to work, look inside what is left. Every one of
  the 139 folders held the same single file, and that file named the code
  that had written it.
- A process-wide cache outlives the tests that fill it. Here a test's
  registry tree outlived the test, and its drive with it. A write made with
  `create_dir_all` makes every missing folder above the file too, so it
  could bring a deleted drive back. Making only the folder that must
  exist turns that into a failed write.
