---
title: "Whose changes are these? A per-thread \"don't save\" flag that outlived the per-thread registry"
date: 2026-12-04
issue: [121, 117]
tags: [registry, concurrency, testing]
description: "Helper processes such as Firefox's content processes never write OTW's registry file: their parent does. Once every process of a drive shared one tree, that rule quietly started dropping other processes' changes whenever a helper's call happened to evict a drive's registry from memory."
---

OTW is an operating system that runs unmodified Windows programs on its own
kernel by reimplementing the Win32 API. Its registry is a tree kept in
memory per drive C: and written to `C:\WINDOWS\REGISTRY.REG`. At most eight
drives' trees stay in memory; when a ninth drive is used, the least recently
used tree is saved and dropped (its open `HKEY`s and transactions stay, see
[the #117 post](2026-12-04-registry-handles-outlive-the-tree.md)).

This post is about a bug found while fixing #117 by reading the code, not
by a crash: a rule written for one design that became wrong, silently, when
the design under it changed.

## The rule: helper processes do not save

When Firefox starts a content process, OTW runs it on a host thread of its
own next to its parent (a "helper" process: 64-bit child of a 64-bit
parent, inheriting handles). Such a thread is marked read-only:

```rust
thread_local! {
    /// This host thread leaves the registry file to others: it runs a
    /// helper process (a browser's content process), whose parent saves.
    static READ_ONLY: Cell<bool> = const { Cell::new(false) };
}

fn save(&mut self) {
    if !self.dirty || self.transactions.swapped || READ_ONLY.with(|r| r.get()) {
        return;
    }
    // ... write the whole tree to REGISTRY.REG
}
```

The flag came in with content processes, when **every host thread kept its
own copy of the registry** and saving wrote that whole copy back. Two
copies of the same file, both saving, is a lost update: the last writer
wins and the other's changes vanish. Making the helper never write was the
simple way out; its parent owned the file.

## The design underneath changed

Later (`53b99aa`, "one tree for every process of a drive") the per-thread
copies went away: all processes of a drive now work on **one** tree behind a
mutex, as on Windows. A helper's `RegSetValueEx` lands in the same tree its
parent saves, so the original reason for `READ_ONLY` is gone; the flag
stayed, now meaning "this thread does not start writes", which is harmless
for the thread's own saves (`RegCloseKey`'s save-every-two-seconds,
`RegFlushKey`): someone else's next save writes the same tree.

But one save is not "someone else will do it later". Eviction:

```rust
while kept.len() >= KEPT {
    let mut old = kept.remove(0);
    old.save();          // READ_ONLY thread: returns at once
    // ... keep its handles and transactions ...
}                         // `old`'s tree is dropped here
```

`save` asks *the calling thread* whether it may write. On eviction the
calling thread is whichever process happened to touch a ninth drive, and
the tree being dropped holds changes from *other* processes, on another
drive. If the caller was a helper, nobody writes them, and the tree is
freed: the changes are gone, with no error to anyone.

```mermaid
sequenceDiagram
    participant A as Installer (drive 0)
    participant R as Registries (8 kept)
    participant H as Content process (READ_ONLY)
    participant D as drive 0 REGISTRY.REG
    A->>R: RegSetValueEx (tree 0 dirty, not yet saved)
    Note over R: drives 1..7 used since
    H->>R: registry call on drive 8
    R->>R: evict tree 0, save()
    R--xD: READ_ONLY: thread may not write, returns
    R->>R: drop tree 0
    A->>R: RegQueryValueEx on drive 0
    R->>D: load tree 0 again
    D-->>A: the value is not there
```

## Reproducing it

A unit test of the cache alone: a dirty change on drive 0 from an ordinary
thread, then a thread that calls `set_read_only()` uses drives 1 to 8.
Before the fix:

```
---- a_registry_let_go_by_a_read_only_thread_is_saved stdout ----
panicked at src/win32/registry.rs:2038:74:
saved as it was let go: Os { code: 2, kind: NotFound, ... }
```

The drive 0 registry file was never written.

## The fix: ask the data, not the caller

Whether a tree's unsaved changes may be written depends on the tree, not on
the thread that happens to be holding the lock. Since the tree is shared,
its changes may belong to anyone, and on eviction this is the last chance
to write them. So `save` is split in two:

| | who calls it | honours `READ_ONLY` |
|---|---|---|
| `save` | a process's own call (`RegFlushKey`, `RegCloseKey`, `flush`) | yes: someone else will save the same tree |
| `write` | eviction, right before the tree is dropped | no: nobody else will |

Both still refuse while a transaction's private tree is swapped in
(`transactions.swapped`), which is a property of the tree, too.

Is it safe to let a helper's thread write? What `READ_ONLY` protected
against was a *second copy* of the tree overwriting the first. There is no
second copy any more: the helper writes the one tree, under the same mutex
every other save takes, which is byte-for-byte what its parent would have
written. Nothing a helper process holds privately reaches the file through
this path.

```mermaid
flowchart LR
    E[evict least recently used tree] --> W{tree dirty and no<br/>transaction swapped in?}
    W -- yes --> F[write REGISTRY.REG<br/>whatever thread evicts]
    W -- no --> K[keep handles and transactions]
    F --> K --> X[drop the tree]
```

## What it teaches

A flag that answers "may this be written?" has to live with the thing that
is written. `READ_ONLY` was attached to the thread because, when it was
written, the thread *was* the data's owner: each thread had its own copy.
When ownership moved to a shared structure, the flag kept answering for the
caller, and the one code path where the caller and the owner differ
(an LRU eviction triggered by an unrelated process) became a silent data
loss. Grepping for every check of a per-caller flag after making state
shared is cheap; this one survived a refactor and a later rewrite of the
same function.
