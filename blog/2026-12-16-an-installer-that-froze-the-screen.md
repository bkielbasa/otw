---
title: "1.5 GB of files that need 2 GB: how LibreOffice's installer looked hung"
date: 2026-12-16
issue: [482]
tags: [installer, filesystem, memory, locking, debugging]
description: "After the user agreed to elevate, LibreOffice's MSI left the User Account Control screen frozen and then failed with the disk full. Three causes, each useful elsewhere: a 1.5 GB solid cabinet folder unpacked in one piece, free space counted in 4 KiB units on a volume of 32 KiB clusters, and a long call holding the lock the compositor needs."
---

The report was short: open LibreOffice's installer, agree to the User
Account Control prompt, and nothing happens. The prompt stays on the
screen, the pointer does not move, and a minute or so later an error box
says the package "could not be installed (error 5)".

The installer is the official LibreOffice 26.8.3 x64 MSI (376 MB), run by
OTW's own `msiexec`, which does Windows Installer's work inside a single
call. "Hung" turned out to be three separate problems. None of them is
specific to OTW.

## 1. One cabinet folder of 1.5 GB

A cabinet (`.cab`) file groups its files into *folders*. Each folder is
one compressed stream (MSZIP, Quantum or LZX), and its files sit back to
back in the uncompressed data. The format is *solid*: the bytes of file
2 000 come out only after the bytes of files 1 to 1 999. LibreOffice's
package keeps all 19 407 of its files in one folder: 1 509 MiB once
unpacked.

OTW's cabinet reader decompressed a whole folder into one buffer before
it wrote the first file. On the Linux test runner, whose allocator refuses
blocks over 1 GiB as the bare-metal kernel's does, the run ended there:

```
[msi] CostFinalize: 5993 of 6091 components to install
memory allocation of 1588129189 bytes failed
```

With 8 GB of memory the bare-metal kernel gave the block, but it also held
the 376 MB package and a 376 MB cached copy of it, so about 2.3 GB was in
use for one install.

The fix is to stream. The decoder passes each decoded piece (an MSZIP
block, an LZX frame) to a sink. The sink fills the files that span that
piece and writes each file as soon as it is complete. The only buffers left are
one block, plus the file being filled (151 MB at most, for
`mergedlo.dll`). One detail: an LZX bitstream does not restart at the
cabinet's 32 KiB data blocks. A code can begin in one block and end in the
next, so the bit reader has to read across block boundaries without first
copying the blocks into one buffer.

Windows Installer also never caches a package's embedded cabinets: the copy
under `C:\Windows\Installer` keeps the database and its sub-storages (here,
the language transforms), and a repair reads the files from the original
source. Leaving the cabinet out made OTW's cached copy a small fraction of the
376 MB (under 50 MB, which the test checks).

## 2. Free space counted in the wrong unit

With the memory fixed, the install ran until the drive filled:

```
OTW kernel: writing C:/Program Files/LibreOffice/program/resource/ar/LC_MESSAGES/sca.mo: the FAT32 volume is full
[msi] action InstallFiles failed (5); rolling back
```

Two things let it start an install that could not fit. First,
`GetDiskFreeSpaceEx` returned a fixed 8 GB, so nothing could have
noticed. Second, once it returned the real free space, the costing still
said the install fit: 1 553 MiB needed (the file sizes rounded up to
4 KiB) against 1 672 MiB free. The drive still filled.

The drive was FAT32 with 32 KiB clusters. On a 2.2 GB FAT32 volume a
formatter has to choose large clusters to stay under the FAT's size. Each
file takes whole clusters, and LibreOffice has many small files: 11 366
of the 19 407 are under 4 KiB, and each still takes 32 KiB.

| what is counted                          | MiB   |
|------------------------------------------|-------|
| the files' bytes                         | 1 509 |
| in 4 KiB clusters                        | 1 553 |
| in 32 KiB clusters                       | 1 973 |
| plus 1 370 new folders, a cluster each   | 2 016 |

On a small volume, one in three bytes went to cluster slack. The costing
now asks the volume for its cluster size (on Unix, `statvfs`'s
`f_frsize`; on Windows, `GetDiskFreeSpace`'s sectors per cluster), rounds
each file up to whole clusters, and adds a cluster for each folder that
does not exist yet. With that, the 1 672 MiB drive fails `InstallValidate`
before anything is written, with Windows Installer's own wording:
"Out of disk space -- Volume: 'C:'; required space: … KB".

Any tool that checks free space before it writes a tree of files (an
installer, a package manager, an unpacker) has the same trap. Summing
file sizes ignores the allocation unit, and the error is largest on the
small volumes where the check matters most.

## 3. A long call holding the compositor's lock

The frozen screen was a third, separate problem. In OTW each process has
one big lock: a program's API call runs while it holds the lock, so the
Win32 subsystem stays single-threaded. The desktop takes the same lock,
ahead of the program's threads, to read a program's windows when it
composes a frame. `msiexec`'s whole install is one call, so it held the
lock for the entire install.

```mermaid
sequenceDiagram
    participant D as Desktop (compositor)
    participant L as msiexec's lock
    participant M as msiexec (one call)
    M->>L: take (the install starts)
    D->>L: take, to read msiexec's windows
    Note over D: waits: no frame is drawn,<br/>the UAC screen stays up
    M->>M: unpack and write 19 407 files (minutes)
    M->>L: give up (the call returns)
    L-->>D: taken
    Note over D: the next frame shows<br/>"could not be installed"
```

Every frame waited on that one lock, not only frames of `msiexec`'s
windows, so the last thing drawn, the User Account Control prompt,
stayed on the screen. The fix has two parts:

- At most every 30 ms (after a file is written, or after a block is
  decoded) the install releases the lock and takes it back. The lock
  hands itself to a waiting urgent taker first, so the desktop gets in
  and draws a frame.
- `msiexec` now shows what Windows shows during an install: a progress window
  with the file being copied, a bar and a Cancel button. It handles its
  own messages at the same points, so it does not appear as "not
  responding" either.

The general lesson: a lock that guards state is also a scheduling
decision. A UI thread that needs one lock to read every client's state
is only as responsive as the longest critical section of any client.
Either keep long work out of the lock, or give the lock up at points
where the state is consistent.

## Result

On the same 2.2 GB drive, the install now stops at once with the
out-of-disk-space error. On a larger drive it shows its progress window
for just over a minute, and ends with "LibreOffice_26.8.3_Win_x86-64.msi was
installed." Starting `soffice.exe` then needs the 64-bit Visual C++
runtime in its own system folder, which is a separate issue (#37).
