# Installing OTW on a computer's disk

An OTW started from a USB disk can put itself on one of the computer's own disks (#15): **Settings > Install OTW**. On the desktop of an OTW that runs from a USB disk, on a computer with a disk that could take it, a notice offers it once.

The install copies the running system as it is — the partition it was started from (the kernel and its settings) and all of drive C: (programs, accounts, files) — to two new partitions on the disk chosen. It is not a fresh system: what is on the stick is what the disk gets.

The code: `crates/otw-fs/src/install/` (what a disk holds in `gpt.rs`, the plan and its refusals in `plan.rs`, letting go of the running system's drives on the disk in `release.rs`, the guards every write passes in `volume.rs`, FAT32 made in `mkfs.rs`, the copy and its check in `copy.rs`, the install's order in `run.rs`, what is said about starting it in `boot.rs`; all tested on the host over disks in memory, `testing.rs`), `src/shell/install_page.rs` (the page), `baremetal/src/install.rs` (the kernel's disks behind it). Where OTW runs as a program on another system (the hosted runner) the page says so and does nothing.

## The steps

1. **Choose a disk.** Each disk is listed with its model, size, whether it is a USB or an internal disk, and what is on it (its partitions by kind and size; "Empty"; or that OTW is running from it). Under the list, two ways:
   - **Use the whole disk**: a new partition table; everything on the disk is erased.
   - **Use the free space**: two partitions more in the disk's largest unallocated run; nothing else on the disk changes.

   A way that cannot be taken says why (see [Refusals](#refusals)).
2. **The summary.** The disk; every partition that will be erased, in red, or "Erased: nothing" and what stays; what OTW makes; how OTW will be started afterwards. Where anything is lost (the whole of a disk that is not empty), `ERASE` has to be typed before **Install** can be pressed. **Back** forgets the plan and what was typed. Where the disk holds drives of the running OTW, **Install** asks about them once more ([below](#drives-of-the-running-otw-on-the-disk)).
3. **The install**, with what it is doing and how far it is. **Stop** stops it while it copies; the disk's partition table is then as it was (after "Use the whole disk" the old partitions are still listed, but what they held is partly overwritten, as the summary said).
4. **Restart now**, and take the USB disk out when the screen goes dark.

## What is made

| | Name in the table | File system | Size |
|---|---|---|---|
| OTW's boot partition (an EFI system partition) | `OTW` | FAT32, 2 KiB clusters | 256 MiB, as in OTW's disk images |
| Drive C: | `OTW-C` | FAT32 (what OTW's drive C: is, #2116); 4 KiB clusters to 8 GiB, 8 KiB to 16 GiB, 16 KiB to 32 GiB, 32 KiB above | the rest of the disk or of the unallocated run, at most 2 TiB less a megabyte (FAT32's limit) |

Both start and end on a megabyte. The partition table is a GUID partition table with 128 entries, the same bytes `sgdisk` writes for the same partitions (`crates/otw-fs/src/install/testdata/`). The new drive C: is as large as its partition whatever the stick's was; the files are copied one by one, so nothing of the stick's free space or layout comes along.

Not copied from the boot partition: an update's staged kernel and its trial state, the kernel before the last update (`EFI\OTW\PREVIOUS.EFI`), and what an update left to say. An install is refused while an update waits for a restart.

Every file is hashed (SHA-256) as it is read from the stick, and read back from the new disk — from the disk itself, not from the kernel's cache — and compared before the partition table is written. A file that changes while it is copied is copied again, up to three times.

## How the installed OTW starts

OTW writes no boot entry (`Boot####`, `BootOrder`) into the computer's firmware: its kernel calls no firmware service after it has left the boot services, and a firmware variable written by a kernel never made for it is the one write that could harm a computer beyond its disk (#2274).

- **The whole disk**: OTW's kernel is `\EFI\BOOT\BOOTX64.EFI` (`BOOTAA64.EFI` on ARM) on the disk's only EFI system partition, the path a firmware tries by itself. The computer starts OTW once that disk is in its boot order; if it starts something else, choose the disk in the boot menu (often F12, F9 or Esc at power-on).
- **Free space**: the other system keeps starting first. OTW never writes to another system's EFI system partition — not its `\EFI\BOOT\BOOTX64.EFI`, not a folder beside it — because OTW's updater replaces `\EFI\BOOT\BOOTX64.EFI` on the partition OTW was started from, which there would be the other system's own file. So OTW has an EFI system partition of its own (named `OTW`), which a firmware does not try by itself: choose the file `\EFI\BOOT\BOOTX64.EFI` on the partition named `OTW` in the boot menu, or add it as a boot entry in the firmware's setup. Not every firmware offers either; until #2274 such a computer can start an OTW installed beside another system only from the stick.

## Refusals

OTW prefers refusing to guessing. A disk is not installed to when:

| | Whole disk | Free space |
|---|---|---|
| OTW runs from it (it holds the partition the kernel was started from, or drive C:) | refused | refused |
| its partition table has a wrong checksum (header or entries), was written for another sector size (a 4096-byte-sector disk's image on a 512-byte one, or the reverse), has a backup header or a protective MBR but no primary header, has an MBR with partitions of its own beside the GPT, has an unusual shape (header not 92 bytes, entries not 128 bytes or more than 128, not at sectors 1 and 2), or lists partitions that overlap or lie outside the usable sectors; or it cannot be read | refused (#2276) | refused |
| its sectors are not 512 bytes | refused (#2277) | refused |
| one of its partitions is open as a drive of the running OTW (an NTFS volume, D: and on) | allowed, with `ERASE` typed and the drives agreed to by name; refused while a program has a file open on such a drive (see [Drives of the running OTW](#drives-of-the-running-otw-on-the-disk)) | allowed: the free space is no drive's, and no drive is closed |
| it is too small (256 MiB, what drive C: holds and a quarter more, at least 512 MiB free and 1 GiB in all, and the megabytes at both ends) | refused | |
| it has no GUID partition table (empty, an MBR disk, something not recognised) | allowed, with `ERASE` typed unless it is empty | refused: there is no free space to add to |
| the table's backup copy is missing, differs, or is not at the disk's end (a smaller disk's image was copied onto it) | allowed, with `ERASE` typed | refused |
| no unallocated run is large enough | | refused: OTW does not make another system's partition smaller (#2273) |
| the table has fewer than two entries left | | refused |

## Drives of the running OTW on the disk

OTW opens the NTFS volumes it finds on the computer's disks as drives D: and on (not FAT volumes: another system's EFI system partition is never a drive). The whole of a disk with such a volume can be erased (#2275), after the drives are let go of:

1. The list of disks says which drives a disk holds ("open here as drive D:"), the summary lists them first among what is erased, and `ERASE` is typed even where the disk has no partition table (a volume over the whole disk).
2. **Install** then asks once more, by name, on a page of its own: OTW closes drive D: now, it disappears from the file manager and every program, everything on it is erased, nothing brings it back. Only the button **Close and install** goes on (Enter does not); Back and Escape forget the plan.
3. The kernel (`otw_fs::install::release`, `baremetal/src/install.rs`), before the first write to the disk and in this order:
   - looks at the disk's drives itself: a drive the plan does not name stops the install (the user was not asked about it);
   - writes out what open files hold back, then hides the drives: no path on them opens any more;
   - asks what is in use there: a file a program has open (by the program's handles), a program started from the drive or with a library loaded from it, a file OTW itself has open. Anything found stops the install with the program and the file named ("NOTEPAD.EXE has D:\Notes\todo.txt open ..."); the drives are shown again and nothing was written;
   - flushes the disk, shuts each drive's gate, flushes again. A shut gate (`release::Gated`, under the volume's cache) refuses every read, write and flush of that volume for good, so the NTFS driver cannot read or write into what is by then OTW's new partition. The letters are gone from programs and the shell (they ask the kernel each time). They do not come back before a restart, also when the install fails or is stopped afterwards: by then the disk is partly overwritten, as the summary said.

Never done to the disk OTW runs from: that disk is refused before any of this. "Use the free space" closes nothing.

## What guards the disk

- **The disk OTW runs from** is marked when the kernel starts, by the very disk object the boot partition and drive C: were taken from — not by anything read from a disk — and is refused by the planner, and again by the kernel when an install is started, whatever the plan says.
- **The disk chosen** is named by its place in the list the kernel made at start (never reordered). The install starts only if the disk has the size the plan was made for and its partition table (or MBR, or emptiness) still reads as it did then: both are looked at again just before the first write.
- **The plan is checked against itself** before the first write (`run::check_plan`): the two partitions inside the usable sectors, on megabytes, overlapping neither each other nor any partition that stays; every entry that stays byte for byte as it was; the table's sectors the table's.
- **Every write passes a fence** (`volume::Fence`): while files are copied it takes writes to the two new partitions' sectors only; while the table is written, to the table's own sectors only. The file systems see a partition as a volume that ends where the partition ends. A write outside is refused, not clipped.
- **The partition table is written last**, after the copy is flushed and checked: the backup copy at the disk's end, a flush, the primary copy's entries, a flush, its header, a flush, the protective MBR (only on a disk that had none). Cut off after any sector, the disk shows its old table (or its old MBR) or the new one whole; the tests cut after every sector. Only sectors that differ are written: adding partitions beside Windows writes four sectors.
- A disk that returns an error stops the install; while files are copied the table is untouched.

Where a wrong answer from hardware could still misdirect a write: a disk that reports a size or sector size other than its own (OTW believes it; the table would then be for the size reported — the check that the disk still reads as planned catches a size that changes, not one that was always wrong), and a driver that writes a sector other than the one asked for (nothing above the driver can see that; the read-back of every file and of the table catches the data not being where it was put, after the fact).

## Testing it by hand

Unit tests cover every decision and every byte of the table, on disks in memory. No VM and no real disk has run this code yet. Before trusting it with a laptop:

**In a VM** (QEMU with OVMF; the OTW image as a USB disk, `VM_DISK=usb`, and a second, empty image file as the internal disk, `VM_DISK2`, NVMe or SATA):

1. Start from the USB image. The notice "Install OTW on this computer?" appears once; Settings > Install OTW lists two disks; the USB one says "OTW is running from this disk" and cannot be chosen.
2. Choose the empty disk, "Use the whole disk", Next: the summary says the disk is empty and asks for no word. Install. Watch the stages; the kernel's log (`VM_SERIAL`) names the disk and both partitions' first sectors.
3. On the host, with the VM stopped: `sgdisk -v` and `sgdisk -p` on the image file (no problems; partitions `OTW` and `OTW-C`, 1 MiB aligned), `fsck.fat -n` on each partition (clean), and compare a few files with the stick's.
4. Start the VM with only the installed disk: OTW starts, logs on with the stick's account, drive C: has the disk's size (Explorer's properties, or About).
5. Again onto a disk image that has a GPT with partitions and at least 2 GiB unallocated (`sgdisk -n 1:0:+1G -t 1:0700` and so on, with files in them): "Use the free space". Afterwards the old partitions' contents are byte for byte the same (`cmp` on the partition ranges with a copy made before), and `sgdisk -v` is clean. Starting it needs the firmware's boot menu (OVMF: Boot Maintenance Manager > Boot From File, the `OTW` partition).
6. "Use the whole disk" on that image: the summary lists each partition in red and Install stays grey until `ERASE` is typed.
7. Stop an install while it copies: the image's table is as it was (`sgdisk -p`). Kill the VM during "Writing the partition table" a few times if it can be hit: `sgdisk -v` must show the old table or the new one.
8. A disk image with a damaged header (`dd` a byte into sector 1) is refused with the reason; one with 4096-byte sectors (`-device nvme,logical_block_size=4096`) is refused.
9. A second disk with a GPT and an NTFS partition holding a text file (`mkfs.ntfs -Q` on the partition's range of the image): the log says `drive D: NTFS`, and Install OTW lists the disk with "open here as drive D:". Open the text file from D: in Notepad, then "Use the whole disk", `ERASE`, Install, **Close and install**: the page says Notepad has `D:\...` open, the log says `OTW is not installed on ...`, D: is still in the file manager and the image is unchanged (`cmp` with a copy). Close Notepad and do it again: the log says `drive D: on ... is closed: its disk is erased for an install`, D: is gone from the file manager, the install runs to its end, and the checks of step 3 pass.

**Then on the laptop**, with a backup of anything on its disk that matters:

1. Start from the stick. Settings > Install OTW: check that the internal disk's model, size and partitions are the ones you expect, and that the stick is the one marked as running OTW.
2. If the disk has an NTFS volume that OTW opened as drive D:, "Use the whole disk" asks about the drive by name after `ERASE` (#2275). Close every program that uses files on it first (a file manager window showing it is no open file); a program that still has one is named and nothing is written.
3. Read the summary line by line before typing `ERASE`.
4. After the install: restart, remove the stick, and see whether the firmware starts OTW by itself (whole disk) or the boot menu lists the `OTW` partition (free space). Compare the start-up and a program's start time with the stick's — that is what the install is for.
5. From another system or the stick: `sgdisk -v` on the disk, and that the other system (if kept) still starts and its volumes check clean.
