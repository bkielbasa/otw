---
title: "Seven registry tests that failed only at 16 threads: a cache that threw away its handles with its tree"
date: 2026-12-04
issue: [117]
tags: [registry, advapi32, testing, concurrency]
description: "OTW keeps the registries of at most eight drives in memory. Letting the ninth in saved the oldest and dropped it, open HKEYs included, so a key opened before came back as ERROR_INVALID_HANDLE. The tree may go; what processes hold in it must not."
---

OTW is an operating system that runs unmodified Windows programs on its own
kernel by reimplementing the Win32 API. Its registry is a tree kept in
memory per drive C: and written to `C:\WINDOWS\REGISTRY.REG`: every process
on that drive works on the same tree, as on Windows, and `RegOpenKeyEx`
hands out `HKEY` values that name a path in it.

## The symptom: tests that pass alone and fail together

While working on Firefox's default-browser check (#109), a run of the
registry-heavy unit tests on the build machine with cargo's default thread
count failed seven of them:

```
scripts/cargo.sh test --lib -- userchoice appassoc cryptapi assoc registry
...
failures:
    the_machines_keys_need_elevation
    what_a_transaction_writes_appears_when_it_commits
    a_commit_keeps_what_others_changed_meanwhile
    ... (4 more)
```

Each passed on its own, and the whole default suite passed too: it runs with
`--test-threads=4`. On the 16-thread run each failing test had got
`ERROR_INVALID_HANDLE` (6) from a call on a key it had itself created a
moment before.

## Tracking it down

Every OTW unit test that touches the registry gives itself its own drive C:
(a temporary folder), so tests do not see each other's keys. The registries
live in one list:

```rust
static REGISTRIES: Mutex<Vec<Registry>> = ...;
/// Drives whose registries stay in memory at once (tests use many).
const KEPT: usize = 8;
```

and `take_registry` found a drive's registry there, or loaded it, and when
the list was full saved and dropped the least recently used one. A
`Registry` held the tree *and* the handle table (`handles: HashMap<u32,
Vec<String>>`, an `HKEY` to the key's path) and the kernel transactions
open in it. Dropping it to save memory dropped the handles too.

With four threads at most four drives are in use at once and the cache never
evicts a live one. With sixteen, a test that paused between two registry
calls could find that nine other tests had used their drives meanwhile:

```mermaid
sequenceDiagram
    participant T as Test A (drive 0)
    participant R as REGISTRIES (8 kept)
    participant O as Tests B..J (drives 1..9)
    T->>R: RegCreateKeyEx(...\Kept)
    R-->>T: HKEY 0x0C000010 (in drive 0's handles)
    O->>R: 9 other drives' calls
    R->>R: drive 0 least recently used: save tree, drop Registry
    Note over R: the handle table goes with it
    T->>R: RegSetValueEx(0x0C000010, ...)
    R->>R: load drive 0 from REGISTRY.REG (no handles)
    R-->>T: ERROR_INVALID_HANDLE
```

The tree was safe: it had been saved and came back from the file. Only the
process's view of it, the handles, was lost.

## Why it matters outside tests

A real machine rarely has nine drives C:, but OTW runs a program on the
drive it was installed to, and the shell, installers and programs on other
drives each bring theirs. A program that opened `HKEY_CURRENT_USER\Software\X`
at start and wrote to it an hour later would have found its handle invalid
if enough other drives had been used meanwhile. On Windows an `HKEY` stays
good until it is closed, whatever the configuration manager does with the
hive's pages in between.

## The fix: let the tree go, keep what processes hold

The cache now keeps, beside the registries in memory, what each one let go
had open:

```rust
struct Registries {
    kept: Vec<Registry>,                  // the most recently used last
    let_go: BTreeMap<PathBuf, Open>,      // by registry file
}
struct Open { handles, next_handle, transactions }
```

Evicting a registry saves its tree, then moves its handles, its next handle
number and its transactions into `let_go`. Loading a registry looks there
first and gives them back. The memory a registry costs is its tree; the
handle table is a few paths, so keeping it is cheap, and the alternative,
never evicting a registry with open handles, would have kept every test's
tree for the rest of the run (tests seldom close their keys).

```mermaid
stateDiagram-v2
    [*] --> InMemory: first use (load REGISTRY.REG)
    InMemory --> LetGo: 9th drive used: save tree,<br/>handles + transactions to let_go
    LetGo --> InMemory: used again: load tree,<br/>handles back from let_go
    InMemory --> InMemory: used: most recently used
```

Keeping `next_handle` matters too: a reloaded registry that started its
numbering again at `0x0C000010` would hand out a value a process still holds
for another key.

A unit test pins it: it opens a key on one drive, starts a transaction,
uses nine other drives, comes back and still finds the handle's path, the
key and the transaction, and a new key gets a new handle. The seven tests
now pass at `--test-threads=16`.

## What it teaches

A cache may drop what it can rebuild. The registry tree can be rebuilt from
its file; the handle table cannot, because it is the only record of what
processes were given. When a structure mixes the two, eviction has to split
them. The bug was invisible at the thread count the suite runs at, which is
a good argument for running a suite now and then with more parallelism than
it was tuned for.
