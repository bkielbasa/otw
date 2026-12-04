---
title: "A full drive C: that couldn't take a smaller file: copy-on-write replacement, an update that checks first, and growing FAT32 in place"
date: 2026-12-04
issue: [125]
tags: [filesystem, boot, testing]
description: "Rebuilding OTW's disk image died on a nearly full drive C: while replacing a font with one 72 bytes smaller. The FAT32 writer wrote every new version next to the old one, so a replacement needed room for both. There was no space check before the update started, and the volume couldn't grow."
---

OTW is an operating system that runs unmodified Windows programs on its
own kernel. Its drive C: is an ordinary FAT32 partition, `OTW-C`, the last
one on a GPT disk image. The kernel reads and writes it with OTW's own
FAT32 code (`src/fat32`). The same code runs on the build host in a small
tool, `otw-disk`, when `make image` is run again over an existing image. That
update keeps drive C: as it is (programs installed, downloads, settings),
rebuilds the boot partition with the new kernel, and syncs OTW's own files
(test programs, the fonts that stand in for Windows' fonts) onto C:.

## The symptom

On a drive C: that had filled up with installed programs, the update
stopped partway through:

```
==> updating target/os/otw.img (drive C: is kept; OTW_FRESH=1 to start anew)
made partition OTW of target/os/otw.img again
otw-disk: /WINDOWS/FONTS/LiberationMono-Bold.ttf: the FAT32 volume is full
```

The drive was 749 MiB with 8 KiB clusters: 95,776 clusters, and 0.3 MiB
(about 40 clusters) free. The file it was replacing was 308,068 bytes, and the
new one was 307,996 bytes: **72 bytes smaller**, in the same 38 clusters. By
then the boot partition had already been rebuilt, so the image was half
updated, and the message said nothing about how much space was missing.

The issue had three causes, and each one needed its own fix.

## 1. A replacement needed room for two copies

`Fat32FileSystem::write_file` replaced a file the crash-safe way. It wrote
the new contents into newly allocated clusters, chained them in the FAT,
pointed the directory entry at them, and only then freed the old chain:

```mermaid
sequenceDiagram
    participant W as write_file
    participant FAT as FAT (both copies)
    participant D as data clusters
    participant E as directory entry
    W->>FAT: find 38 free clusters
    Note over FAT: only ~40 free on a full drive:<br/>any file over 40 clusters fails here
    W->>D: write new contents
    W->>FAT: chain the new clusters
    W->>E: point at the new chain, new size
    W->>FAT: free the old 38 clusters
```

A crash at any step leaves either the old file or the new one, never a mix.
The cost is that, for a moment, both copies are on disk, so a replacement
needs free space for the whole new file, whatever its size. With 40 free
clusters, any replacement larger than 320 KiB failed, even one that shrank
the file.

The fix keeps copy-on-write wherever it fits and adds a fallback for when it
doesn't. When allocating the new chain fails with `Full`, and a file is
already there, `replace_in_place` writes the new contents into the old file's
own clusters. It then needs only the clusters the file *grows* by. The writes
are ordered so the volume stays consistent at every step:

```mermaid
flowchart TD
    A[allocation for a full copy fails: Full] --> B{file grows?}
    B -- yes --> C[allocate only the extra clusters<br/>none free: Full, nothing written]
    C --> D[write the tail into them, chain them<br/>not reachable yet: at worst lost clusters]
    D --> E[overwrite the old clusters]
    E --> F[link old chain's end to the new tail]
    F --> G[directory entry: new size]
    B -- no --> E2[overwrite the first N old clusters]
    E2 --> G2[directory entry: new size]
    G2 --> H[end the chain after N clusters]
    H --> I[free the rest]
```

One thing is lost, and only in the case that used to fail outright: if the
write is cut off partway, the file's contents can be part old, part new.
There was no room for a copy that would avoid that. The *volume* is still
sound. The worst case is a chain longer than the file's size (the file reads
whole up to its size, and `fsck` trims the chain) or a few lost clusters. For
`make image` it doesn't matter either way: an update that is cut off is run
again, and it rewrites every file that differs.

A unit test checks this ordering. It replaces the font on a full test volume
through a `Volume` that fails the *n*-th write, for every *n* from 0 until the
write succeeds, and runs a new `fsck`-style check (`Fat32FileSystem::check`)
on what is left after each failure. Its first run caught a case I hadn't
listed: a cut between the two FAT copies leaves them disagreeing. That has
always been true of every FAT change, and `fsck.fat` handles it by trusting
the first copy.

## 2. Check before changing anything

The update now works out up front how much of the free space it will use:

* a file added: its clusters;
* a file replaced: the clusters it grows by (never more, now; a file that
  shrinks counts as zero rather than as freed space, so the estimate is
  never too low);
* a folder made: the clusters for `.`, `..` and its entries;
* a folder already there: a cluster for every 16 (512-byte clusters) or
  256 (8 KiB) new directory slots that don't fit after its last entry,
  with long names counted at 13 UTF-16 units per slot.

The groups of folders (OTW's own files with `--replace`, then the user's
`OTW_DRIVE_C` without it) are merged the way the sync goes through them, so
a file in both is counted once. `otw-disk space` runs this before
`make-disk.py --update` touches the boot partition. If the update doesn't fit,
nothing has changed yet:

```
otw-disk: OTW-C: not enough room: this needs 5.0 MiB and 0.0 MiB is free (5.0 MiB short).
Nothing was changed. Make room on C: (uninstall programs, delete downloads), or grow drive C: by at least 6 MiB, more to leave room for programs (e.g. OTW_DRIVE_C_GROW=1024 make image), or start over with an empty drive C: (OTW_FRESH=1 make image).
```

`otw-disk sync` runs the same check itself, so it can't fail partway for lack
of space either.

## 3. Growing a FAT32 volume whose FATs are exactly full

The obvious remedy is a larger drive C:. Making the image file larger and
moving the GPT's backup copy to the new end is easy. The FAT32 volume is the
hard part. `make-disk.py` sizes each FAT with exactly one entry per cluster
the volume could hold. The 749 MiB volume has FATs of 749 sectors, which is
95,872 entries for 95,776 clusters. Grow the volume by more than 96 clusters
and the FATs need more sectors. The FATs sit between the reserved sectors and
the data area, so they can only grow if the data moves:

```
before   | reserved 32 | FAT 1: 749 | FAT 2: 749 | clusters 2 … 95,777 |
after    | reserved 32 | FAT 1: F'  | FAT 2: F'  | → clusters 2 … 95,777 | new clusters … |
                                                 ↑ data start moves by 2·(F' − 749) sectors
```

The data area moves as a whole, so **every cluster keeps its number**. No FAT
entry and no directory entry changes. Only the boot sector (its total sector
count and FAT size), its backup in sector 6, and FSInfo's free count are
rewritten. The new FAT size is the smallest `F'` that holds an entry for every
cluster the new layout leaves (a fixed point, because more FAT means fewer
clusters).

Moving hundreds of megabytes in place is not crash-safe, so `otw-disk grow`
doesn't do it in place. It writes the grown image *next to* the old one:

```mermaid
flowchart LR
    O[otw.img] -->|check: fsck-equivalent,<br/>refuse if anything is wrong| C1[ok]
    C1 --> W["otw.img.growing<br/>(sparse: zero runs skipped)"]
    W --> V{"check the new file:<br/>primary and backup GPT agree,<br/>volume checks clean,<br/>every file's CRC and cluster<br/>as before"}
    V -- yes --> R[rename over otw.img]
    V -- no --> X[delete it; otw.img untouched]
```

It writes the region before the partition (GPT, ESP), the reserved sectors,
each FAT's entries for the clusters that existed (the new entries are zero,
which means free), and the data area at its new offset. Then it patches the
boot sectors and FSInfo and writes the GPT again, with the partition's new
last LBA, the backup header and entries at the disk's new end, and every CRC
recomputed. `OTW_DRIVE_C_GROW=<MiB> make image` checks that the update will
fit *after* the growth, grows, then updates.

## How it was checked

Unit tests (no VM, no real installers) cover each behaviour: replacements on
a full volume (same size, smaller, larger, too large, emptied), the
cut-at-every-write test, the space plan against what a sync really takes, GPT
round trips and CRCs, and growing with and without moving the data. The
growth tests fill drive C: to the last cluster with 41 files in nested
folders, grow it, and compare every file byte for byte and the boot partition
bit for bit.

End to end on a test image: drive C: made with no spare space, a font on it
72 bytes larger than the image's (as in the issue), then filled to within 8
clusters:

| step | result |
|---|---|
| `make image` (font replaced by a smaller one) | succeeds: the font is rewritten in its own 602 clusters, and the 6 free clusters stay free |
| a 5 MiB file added to `OTW_DRIVE_C`, `make image` | fails with exit 1: "needs 5.0 MiB and 0.0 MiB is free". The image's sha256 is unchanged, ESP included |
| `OTW_DRIVE_C_GROW=1 make image` | fails with exit 1: "1.0 MiB is free once grown by 1 MiB (4.0 MiB short)". The image is unchanged |
| `OTW_DRIVE_C_GROW=64 make image` | drive C: grows from 64 to 128 MiB, its FATs from 1,024 to 2,017 sectors (the data moves 1,986 sectors on), then the update runs |
| `fsck.fat -n`, `sgdisk -v` on the grown image | `fsck.fat`: 90 files, 139,226/258,078 clusters. Its only remark is "free cluster summary uninitialized": OTW's writer sets the summary to unknown on purpose. `sgdisk -v`: no problems. The 66 MB file is byte-identical (read back with mtools) |
| boot the grown image | the kernel mounts `OTW-C`, writes to it and shows the first-run account screen (QMP screenshot) |

## What it teaches

* Copy-on-write is the right default, but it doubles the space a
  replacement needs at its worst moment. A writer that can't fall back to
  writing in place turns "the disk is nearly full" into "the disk can't be
  changed at all", even by an operation that would free space.
* Check before any side effects. The update had three steps, and the first
  (rebuilding the boot partition) couldn't be undone. Any check that can fail
  belongs ahead of it.
* "Exactly enough" FAT entries are fine until the volume has to grow. Making
  the FATs a little larger up front would only postpone the problem. Moving
  the data area while keeping cluster numbers turns a full rebuild into a copy
  with a few patched sectors.
* An `fsck` of your own pays for itself. Every test above ends in the same
  check, and it found the FAT-copy window the first time it ran.
