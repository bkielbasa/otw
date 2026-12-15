---
title: "mkdir is no longer a lock: uutils coreutils and the oldest trick in shell scripting"
date: 2026-12-15
issue: [430]
tags: [shell, concurrency, locking, build, debugging]
description: "Four build scripts took the same mkdir lock at once on Ubuntu 26.04. Its mkdir is uutils' Rust rewrite, which checks whether the directory exists and then creates it. When the create fails because the directory exists, it reports success. A lock built that way lets two processes in."
---

Shell scripts have long used one trick to make processes take turns:

```bash
until mkdir "$lock" 2>/dev/null; do sleep 1; done
# ... only one process at a time gets here ...
rmdir "$lock"
```

It works because `mkdir(2)` is atomic. When several processes try to
create the same directory, the kernel lets exactly one of them succeed and
gives the others `EEXIST`. `mkdir(1)` passes that result on as its exit
status. Lock files, CI caches and package-manager helpers all use the
trick, because it needs no `flock`, which macOS and Git for Windows don't
ship.

On Ubuntu 26.04 the trick stopped working.

## The symptom

OTW's build downloads a cross toolchain (llvm-mingw) the first time a
build needs it. Tests run in parallel, so several builds can ask at once.
After an earlier bug, where two builds unpacked over each other, the fetch
went behind an `mkdir` lock (`scripts/toolchain.sh`). A test starts four
fetches at once from a `file://` archive and checks that exactly one of
them downloads it. The test failed once in a full check on a new Ubuntu
26.04 build host:

```
assertion `left == right` failed: fetched once, by one of the four
  left: 2
 right: 1
```

## Reproducing it

The test only gives a count. To see what happened, a loop ran the same
four-way race with `set -x` tracing, with `$BASHPID ${EPOCHREALTIME}` in
`PS4` so every line carries its process and a microsecond timestamp.
Sixteen copies of the loop ran at once to add load, and 22 of 480 races
failed. This is a failing one, cut down to the lock:

```
+ 1085877 1797327125.548791 mkdir /tmp/r430.1.uiV6/tc4/.fetch.lock
+ 1085879 1797327125.548854 mkdir /tmp/r430.1.uiV6/tc4/.fetch.lock
+ 1085875 1797327125.549889 mkdir /tmp/r430.1.uiV6/tc4/.fetch.lock
+ 1085880 1797327125.551071 mkdir /tmp/r430.1.uiV6/tc4/.fetch.lock
+ 1085877 1797327125.552992 otw_llvm_mingw_complete ''
+ 1085875 1797327125.553040 sleep 1
+ 1085877 1797327125.553048 otw_unpack_llvm_mingw file:///tmp/r430.1.uiV6/a.tar.xz
+ 1085879 1797327125.553409 otw_llvm_mingw_complete ''
+ 1085879 1797327125.553464 otw_unpack_llvm_mingw file:///tmp/r430.1.uiV6/a.tar.xz
+ 1085880 1797327125.554275 sleep 1
```

Processes 1085877 and 1085879 both ran `mkdir`, 63 µs apart. Neither
slept, and both went on to unpack. Both of them got the lock.

The script had no bug that could explain this, so the next suspect was
`mkdir` itself:

```
$ mkdir --version
mkdir (uutils coreutils) 0.10.0
$ readlink -f "$(command -v mkdir)"
/usr/lib/cargo/bin/coreutils/mkdir
```

Since 25.10, Ubuntu has shipped uutils, a Rust rewrite of coreutils, as
its default coreutils. GNU's tools are still installed, with a `gnu`
prefix. A race between four `mkdir`s of the same path, 500 rounds of it,
compares the two directly:

| `mkdir` | rounds with more than one winner |
| --- | --- |
| uutils 0.10.0 (`mkdir`) | 83 of 500 |
| GNU coreutils 9.7 (`gnumkdir`) | 0 of 500 |

`strace` shows how uutils' version works. It stats the path first and
only then calls `mkdir(2)`:

```
statx(AT_FDCWD, "/tmp/tmp.YDm9VaBvMY/y", ...) = -1 ENOENT (No such file or directory)
mkdir("/tmp/tmp.YDm9VaBvMY/y", 0777)    = 0
```

When the path already exists, the error comes from the `statx`
(`mkdir: …/x: File exists`). `mkdir(2)` itself can only succeed once for a
path. So when two processes both exit 0, one of them must have had
`EEXIST` from `mkdir(2)` and still reported success. That is what happens
when another process creates the directory between the look and the
create:

```mermaid
sequenceDiagram
    participant A as build A (mkdir)
    participant FS as kernel
    participant B as build B (mkdir)
    A->>FS: statx(lock) → ENOENT
    B->>FS: statx(lock) → ENOENT
    A->>FS: mkdir(lock) → 0
    B->>FS: mkdir(lock) → EEXIST
    Note over B: lock is a directory now:<br/>treated as success, exit 0
    A->>A: holds the lock
    B->>B: holds the lock too
```

For `mkdir -p`, treating an existing directory as success is correct.
Without `-p`, the exit status is the whole point.

## The fix

The fix doesn't depend on which `mkdir` a host has. Bash creates the lock
file itself, with `noclobber`:

```bash
otw_take_lock() {
  (set -C && : >"$1") 2>/dev/null
}
until otw_take_lock "$lock"; do sleep 1; done
# ...
rm -f "$lock"
```

Under `set -C`, bash opens a file that does not exist with
`O_CREAT|O_EXCL`. That is the kernel's own atomic create-if-absent, and
there is no separate check that another process could get in front of.
It is a builtin, so it behaves the same with GNU, BSD (macOS) or uutils
userlands, and in Git Bash on Windows, where MSYS maps `O_EXCL` to
`CREATE_NEW`. A stale lock from the previous version, which was a
directory, is removed when the waiter takes it over after its timeout.

To test it without a uutils host, a stand-in `mkdir` reproduces the race:
a shell script that looks first, then runs `mkdir -p`. It goes first on
`PATH`. With it, on a NixOS host with GNU coreutils:

| script | failing races (12 loops × 100) |
| --- | --- |
| `mkdir` lock | 1118 of 1200 |
| `noclobber` lock | 0 of 1200 |

The race is too unreliable to test on its own, so a deterministic unit
test covers the lock. It holds the lock, puts a `mkdir` first on `PATH`
that reports success for any directory that already exists, and checks
that the fetch waits for the holder (here, until its takeover timeout)
before it downloads. With the old script, the test fails at once.

## What it teaches

- **Atomicity lives in one syscall, not in a tool.** `mkdir` as a lock
  relied on `mkdir(1)` being a thin wrapper around `mkdir(2)`. A rewrite
  that keeps every documented behaviour can still add a check before the
  syscall. `mkdir`'s man page never promised that the exit status is
  atomic. Scripts relied on how GNU happened to implement it.
- **If a lock has to be atomic, make the shell create it.** `set -C; : > file`
  is `O_EXCL` without any external tool. `ln -s` and `mv -n` locks can
  break in the same way if a rewrite looks before it acts, so check
  yours.
- **Tracing with timestamps settles races.** A `PS4` of
  `'+ $BASHPID ${EPOCHREALTIME} '` (in single quotes, so it is expanded
  per line) gives every traced command its process and its microsecond.
  Sorting the merged traces showed two processes inside the lock within
  63 µs of each other. With that evidence, the question was no longer
  what was wrong with the script but what was wrong with `mkdir`.
