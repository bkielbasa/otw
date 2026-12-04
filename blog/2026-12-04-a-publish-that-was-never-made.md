---
title: "A publish that was never made: a helper process's firewall change, and a counter shared by every drive"
date: 2026-12-04
issue: [123, 121]
tags: [registry, concurrency, testing]
description: "A helper process's change to the shared firewall policy was marked as published without being written, so the next re-read of the drive (set off by any drive's publish, through one global counter) quietly took it back."
---

OTW is an operating system that runs unmodified Windows programs on its own
kernel by reimplementing the Win32 API. Its registry is one tree in memory
per drive C:, shared by every process of that drive and written to
`C:\WINDOWS\REGISTRY.REG`. A few subtrees are *shared* in a stronger sense:
the firewall policy
(`HKLM\SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy`)
goes to the file the moment it changes, and every process's firewall cache
re-reads it when a counter, the *shared generation*, moves.

This is the second bug found by following one flag after
[the per-thread "don't save" flag post](2026-12-04-read-only-belongs-to-the-data.md)
(#121): `READ_ONLY`, set on the host thread of a helper process such as a
browser's content process. Like #121 it was found by reading the code, then
pinned with a unit test that failed before the fix.

## Three pieces that each looked right

After every registry call, a call that changed a shared subtree publishes
it:

```rust
fn publish_shared(&mut self) {
    self.shared_dirty = false;
    if READ_ONLY.with(|r| r.get()) {
        return;            // a helper: leave the file to the parent
    }
    // merge this tree's shared subtrees into the file, then
    self.synced = SHARED_GENERATION.fetch_add(1, SeqCst) + 1;
}
```

Before every call, the tree takes the shared subtrees from the file again if
the shared generation moved since it last did:

```rust
fn sync_shared(&mut self) {
    let generation = shared_generation();   // one counter for every drive
    if self.synced == generation { return; }
    self.synced = generation;
    // replace this tree's shared subtrees with the file's
}
```

And `SHARED_GENERATION` is a single global counter, bumped by a publish to
*any* drive's file: the firewall caches only need "something may have
changed".

Each is fine alone. Together, on a helper's thread:

1. The helper's `RegSetValueEx` changes a firewall rule. `shared_dirty` is
   set.
2. `publish_shared` clears `shared_dirty`, sees `READ_ONLY`, returns. The
   change is in the tree, not in the file, and nothing remembers that.
3. Any process publishes a shared subtree, on this drive or another. The
   global counter moves.
4. The next registry call on this drive runs `sync_shared`: the counter
   differs from `synced`, so the firewall subtree is replaced with the
   file's. The helper's rule is gone, with no error anywhere.

```mermaid
sequenceDiagram
    participant H as Helper process (READ_ONLY thread)
    participant T as Drive C: registry tree
    participant F as C:\WINDOWS\REGISTRY.REG
    participant O as Another drive's registry
    H->>T: RegSetValueEx(FirewallRules\X)
    Note over T: shared_dirty = true
    H->>T: publish_shared()
    Note over T: shared_dirty = false, READ_ONLY: return<br/>(X only in memory)
    O->>O: publish_shared()
    Note over O: SHARED_GENERATION += 1 (global)
    H->>T: next registry call: sync_shared()
    T->>F: generation moved: read file
    F-->>T: FirewallPolicy without X
    Note over T: X replaced by the file's subtree: lost
```

Even without step 3, the change was half-lost: the publish never bumped
the counter, so other processes' firewall caches, keyed on it, kept
enforcing the old policy.

## Why the helper was not publishing

As #121 found, `READ_ONLY` dates from when every host thread had its own
copy of the registry: a helper writing its copy would have overwritten its
parent's. Since all processes of a drive share one tree, nothing in that
tree is "the helper's" or "the parent's". And `publish_shared` never wrote
the whole tree anyway: it reads the file, replaces only the shared subtrees
with the tree's, and writes that back, under a lock. A helper publishing
writes exactly what its parent would have written on its next call.

## The fix

Three changes, each covering one of the pieces above:

| Piece | Before | After |
|---|---|---|
| `publish_shared` on a helper's thread | marks published, writes nothing | publishes like any thread |
| a publish that fails (file not written) | `shared_dirty` cleared anyway | `shared_dirty` stays; cleared only once written |
| `sync_shared` | re-reads when *any* drive published, even over unpublished changes | re-reads only when *this file*'s generation moved, and never while the tree has unpublished shared changes |

The global `SHARED_GENERATION` stays for what it is good at, telling
firewall caches to look again, and is now bumped by a helper's publish too.
Next to it, a per-file generation decides when a tree re-reads its own
file, so a publish on drive D: no longer makes drive C:'s tree parse its
whole registry file again.

```mermaid
stateDiagram-v2
    [*] --> Clean
    Clean --> Unpublished: shared key changed
    Unpublished --> Clean: published (file written,<br/>file and global generations bumped)
    Unpublished --> Unpublished: publish failed / sync_shared skipped
    Clean --> Clean: sync_shared when this file's generation moved
```

## Tests

Two unit tests, no VM, both failing before the fix:

- `a_read_only_threads_shared_change_is_published_and_kept`: on a thread
  marked read-only, a firewall rule is added and published; it must be in
  the file, the global generation must have moved, and after another
  drive's registry publishes, `sync_shared` must keep it. Before the fix
  the first assertion already failed: the file never had it.
- `an_unpublished_shared_change_is_not_synced_over`: a tree with a shared
  change not yet published must not have it replaced when another publish
  moves the file's generation, and must still know it has to publish.

## What it teaches

A flag that means "this thread does not write" spread into a second
function, where "does not write" became "pretends it wrote": clearing a
dirty bit on a path that skips the write. Dirty bits should be cleared
only by the code that knows the write succeeded. And a change counter is a
cache-invalidation signal, not a statement about *which* data changed:
fine for "look again", wrong for "what you hold is stale, replace it".
