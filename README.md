# Open The Window (otw)

An operating system, written in Rust, that runs unmodified Windows programs. OTW boots on a PC by itself, with no other operating system underneath: its own kernel brings up the machine, and on top of it the Win32 API and a desktop are reimplemented. Programs run natively on the CPU, in user mode, their threads on all cores. 64-bit Firefox browses the web on it.

![Firefox on OTW](docs/screenshots/firefox.png)

| | |
|---|---|
| ![LibreOffice Writer](docs/screenshots/writer.png) | ![PrusaSlicer](docs/screenshots/prusaslicer.png) |
| LibreOffice Writer, with its spelling check | PrusaSlicer with a model, drawn with OpenGL |
| ![The menu](docs/screenshots/start-menu.png) | ![Settings](docs/screenshots/settings.png) |
| The menu: programs and search | Settings: accounts, fonts, display, network, updates and more |
| ![App Center](docs/screenshots/app-center.png) | ![Get started](docs/screenshots/get-started.png) |
| App Center: programs from OTW's own catalogue | Get started: components many programs need, after the first sign-in |

## What it has

- **Its own kernel** (`baremetal/`, on `x86_64` and `aarch64`): UEFI boot, all CPUs, the timer, USB xHCI and PS/2 keyboard and mouse, NVMe and SATA (AHCI) disks, and network cards: virtio, Intel (e1000, e1000e including the I217/I218/I219 in Intel chipsets, igb/igc) and Realtek (RTL8169/8168/8111/8125). TCP/IP with DHCP and DNS (smoltcp).
- **Protection**: programs in user mode (`ring 3` on `x86_64`, `EL0` on `aarch64`) with their own address spaces; DEP (no-execute data, per program as on Windows), UMIP on `x86_64` and PAN on `aarch64`, and write-protected kernel code.
- **Files**: drive C: is FAT32; NTFS disks (a Windows disk, say) are read, compressed system files included, and can be written. Share modes and byte-range locks work as on Windows.
- **Accounts**: administrators and standard users, the elevation prompt, per-user profiles and registry, access checks on system folders and machine-wide settings.
- **A firewall** that decides each connection before it is made, with prompts when a program wants to accept connections.
- **The desktop**: a menu with search, a taskbar, Settings (your account and password, the desktop's background — OTW's own or your picture: BMP, PNG, JPEG —, user accounts, screen resolution — live on QEMU's standard VGA, otherwise at the next start —, the firewall, and what the computer has).
- **Updates**: OTW looks for new releases on GitHub and, with an administrator's approval, installs them: the App Center at once, the kernel (with the shell and Settings) at the next start, going back by itself if the new one does not reach its desktop. Releases are signed; OTW checks the signature and every file before installing ([`docs/updates.md`](docs/updates.md)).
- **Programs**: 32- and 64-bit Windows programs on `x86_64`, and on `aarch64` native 64-bit ARM64 Windows programs (`0xAA64` PE32+) as well as 32-bit x86 and x64 ones, which OTW's own x86 interpreter runs (slower than native code). Firefox; Internet Explorer 5, IrfanView and Notepad++, installed with their own installers; Windows Installer packages (`.msi`, opened with OTW's own msiexec, and WiX bundles such as the Visual C++ Redistributable, which programs built with Visual C++ need); and the App Center, which installs programs from OTW's own catalogue and from repositories you add.

## Try it

Each [GitHub release](https://github.com/bkielbasa/otw/releases) has a ready disk image: `otw-<version>.img.xz`, with OTW's own test programs, free fonts standing in for Windows' ([`docs/fonts.md`](docs/fonts.md)) and the App Center on drive C: (no third-party programs). Each release also has OTW's parts as files and their signed manifest (`otw-update.json`), from which a running OTW updates itself. It is a GPT disk image, not an ISO: write it to a USB stick and boot it with UEFI and Secure Boot off.

```sh
xz -dc otw-<version>.img.xz | sudo dd of=/dev/sdX bs=4M conv=fsync status=progress
```

Or boot it in QEMU with UEFI (OVMF):

```sh
xz -dk otw-<version>.img.xz
qemu-system-x86_64 -machine q35,accel=kvm -cpu host -smp 4 -m 4G \
  -drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
  -drive if=pflash,format=raw,file=my-vars.fd \
  -drive file=otw-<version>.img,if=none,id=disk,format=raw -device nvme,drive=disk,serial=OTW \
  -vga std -netdev user,id=n -device virtio-net-pci,netdev=n
```

(`my-vars.fd`: a copy of `/usr/share/OVMF/OVMF_VARS_4M.fd`.) On ARM64 (`otw-aarch64.img`), boot with `qemu-system-aarch64 -machine virt,gic-version=max` (`accel=hvf` on Apple Silicon macOS, `accel=kvm` or `accel=tcg` on Linux), AAVMF / `edk2-aarch64-code.fd`, `-device bochs-display`, and USB xHCI keyboard + tablet (`make os ARCH=aarch64` sets this up automatically). On the first start OTW asks for the first account, which is an administrator.

## Build it

Requirements: Rust (`x86_64-unknown-uefi` or `aarch64-unknown-uefi`, or `lld-link` + `rust-src` for `-Z build-std`), a C toolchain with CMake and Python 3 with `libclang` (for the tests), and QEMU with UEFI firmware (OVMF for `x86_64`, AAVMF / `edk2-aarch64` for `aarch64`) to try the image.

```sh
make image               # build the disk image for this machine's CPU (otw.img on x86_64, otw-aarch64.img on ARM64)
make os                  # boot it in QEMU (KVM on Linux, HVF on macOS, else TCG)
make image ARCH=aarch64  # cross-build target/os/otw-aarch64.img explicitly (or ARCH=x86_64 for otw.img)
make os ARCH=aarch64     # boot the chosen architecture in QEMU
```

Drive C: is a FAT32 partition named `OTW-C`, filled from `~/.otw/C` when the image is built (`OTW_DRIVE_C` to choose another folder). What programs save, download and install there stays on the disk. Running `make image` again keeps it: the kernel is replaced, OTW's own files on C: are brought up to date and new files from `~/.otw/C` are added, but nothing already on C: is removed or overwritten (`OTW_FRESH=1 make image` starts from an empty drive). It refuses while a VM is running on the image. Drive C: has 2 GiB free (`OTW_DRIVE_C_FREE`, in MiB, when the image is made anew).

Before it changes anything, the update works out how much of C:'s free space it needs (new files, the growth of replaced ones, folders). If that isn't there it stops, says how much is missing, and leaves the image as it was. To make room, uninstall programs or delete downloads in OTW, or grow drive C::

```sh
OTW_DRIVE_C_GROW=2048 make image                   # update, with drive C: 2 GiB larger (set it for one run only)
target/debug/otw-disk grow target/os/otw.img OTW-C 2048   # or grow it by itself
target/debug/otw-disk check target/os/otw.img OTW-C       # check drive C: as fsck.fat -n would
```

Growing extends the image file and drive C:'s partition (the last one), and enlarges the FAT32 volume. Its FATs grow with it, and the files move up past them. The grown image is written next to the old one and checked (partition table, FATs, every file and folder) before it replaces it, so the host needs room for a copy while it runs.

The App Center (`apps/app-center` — `app-center-gui.exe`, `app-center.exe`, and `otw-update.exe`) is put in `C:\Program Files\App Center`, with a shortcut on the desktop: `make image` fetches `llvm-mingw` into `~/.local/share/otw-toolchain` (no root needed; `OTW_NO_FETCH=1` uses only an already-installed toolchain) and builds the App Center for `{x86_64,aarch64}-pc-windows-gnullvm` (and the native ARM64 `C:\OTW\*.EXE` programs when `ARCH=aarch64`). Without a Windows toolchain the image is built without the App Center (`OTW_APP_CENTER=0` leaves it out on purpose).

`make os` opens a window in a desktop session; without one the screen is at `vnc://127.0.0.1:5901` (`VM_DISPLAY=gtk` or `sdl` to choose). Other settings, all in `scripts/run-os.sh`: `OS_IMAGE`, `VM_CPUS`, `VM_MEMORY`, `VM_DISK` (`nvme`, `sata`, or `usb`: a USB stick on xHCI as the only disk), `VM_NIC` (`e1000`, `e1000e` or `igb` for an Intel card instead of virtio), `VM_DISK2` (a second disk, such as an NTFS volume), `VM_HOSTFWD`, `VM_PCAP`, `VM_QMP`, `VM_SERIAL` (the kernel's log goes to the serial port).

On a real machine:

```sh
sudo dd if=target/os/otw.img of=/dev/sdX bs=4M conv=fsync status=progress
```

`/dev/sdX` is the whole stick (see `lsblk`; not a partition such as `sdX1`): everything on it is overwritten. Then start the machine from it: UEFI boot, Secure Boot off, the stick chosen in the firmware's boot menu (often F12, F9 or Esc at power-on). OTW runs from the stick alone and leaves the internal disk as it is: the kernel takes its boot partition and drive C: from the disk the firmware loaded it from, and waits for the stick's USB controller to find it (up to 20 seconds; sticks on a hub and slow ones too). What is saved goes to the stick, so shut down from the Start menu before pulling it out. The stick has to be on an xHCI controller (any USB port of a PC made since about 2012) and speak the usual bulk-only protocol or UAS (USB Attached SCSI, what fast disk cases use; the firmware has to start from it too). A write-protected stick or card (its lock switch on) runs read-only: changes are kept in memory. The kernel's log and Settings' About page name the transport and speed the stick got (for example `USB disk SanDisk Ultra (bulk-only, SuperSpeed)`). A crash report is saved on the stick as on an internal disk.

To put OTW on the computer's own disk, start it from the stick and open **Settings > Install OTW** (a notice offers it once): choose a disk, then the whole of it (everything on it is erased, after `ERASE` is typed) or its unallocated space (nothing else on the disk changes; OTW does not shrink another system's partition). The running system is copied as it is, read back and compared, and the partition table is written last, so a power cut leaves the old table or the new one. OTW never writes to the disk it runs from, to another system's EFI system partition, or to the firmware's boot entries: beside another system it is started from the firmware's boot menu. It has been installed on and started from a laptop's internal disk, but on few computers so far: read [`docs/install.md`](docs/install.md), which also has the test to do in a VM first, and back up the disk.

## For developers

```sh
make test       # the unit tests and quick integration tests, under 10 s once built (scripts/cargo.sh: the right libclang)
make test-release  # the eight whole-program tests (Firefox 64- and 32-bit and its installer, VLC, LibreOffice setup, Notepad++, WinForms, ILSpy) on the emulated CPU: slow, run before a release
```

The OTW library (`src/`) is built twice: without `std` into the kernel, and with `std` on Linux and macOS for the tests. `otw-vm` is a headless runner that executes x86, x64 and ARM64 (`0xAA64`) Windows programs on an emulated CPU (Unicorn) with the same Win32 code: the integration tests in `tests/` install and run real programs through it, and it is the quickest way to debug a program (`make run TARGET=path/to/PROGRAM.EXE`). It is a tool for working on OTW, not a way to use it.

Tracing, on Linux and on the kernel (`OTW_KERNEL_ENV=...` when building the image): `OTW_TRACE_FILES`, `OTW_TRACE_IO=<part of a path>`, `OTW_TRACE_IPC`, `OTW_TRACE_THREADS`, `OTW_TRACE_FAULTS`, `OTW_TRACE_DEP`, `OTW_TRACE_INPUT` (the desktop's clicks and keys, and where they went), `OTW_TRACE_AUDIO` (programs' sound calls: waveOut, PlaySound, WASAPI). On Linux, `OTW_AUDIO_WAV=file.wav` records what the mixer plays (there is no sound card there: the clock takes the frames); `VM_AUDIO=wav=file.wav scripts/run-os.sh` gives the VM an Intel HD Audio card and records what it plays. A kernel built with `OTW_PROFILE=1` logs where the CPUs' time goes, and how long input and frames take (`[latency]`), every ten seconds (`OTW_KERNEL_ENV=OTW_PROFILE_SECONDS=1` for a report every second).

Microsoft's files are not included. Tests that need them (copied into `binaries/win95/`) are skipped when they are missing.

## Layout

| | |
|---|---|
| `baremetal/` | The kernel: boot, CPUs, memory, drivers, network, running programs |
| `src/win32/` | The Win32 API DLLs |
| `src/shell/` | The desktop shell and Settings |
| `crates/otw-fs/src/update/` | Updates: the signed manifest, versions, the kernel's staging and rollback |
| `crates/otw-kernel/src/` | PE loading, processes, scheduling, exceptions (and the test runner's CPU) |
| `crates/otw-fs/src/ntfs/`, `crates/otw-fs/src/fat32.rs` | File systems |
| `src/vm.rs`, `src/session.rs` | Programs and the desktop session |
| `apps/app-center/` | The App Center |
| `tests/` | Integration tests with real programs |

See [`docs/`](docs/) for details.

## License

GPL-2.0-only (see [`LICENSE`](LICENSE)). The UI bitmap font is rendered from DejaVu Sans (`binaries/fonts/LICENSE.DejaVu`) but for its MS Sans Serif 8, 10 and 12 and System faces, which are Wine's (LGPL-2.1-or-later, `binaries/fonts/LICENSE.Wine`). The fonts on drive C: (Liberation, Carlito, Caladea, Gelasio, Selawik, Inconsolata, DejaVu, Wine's Tahoma, Symbol and Wingdings, Droid Sans Fallback, Nanum Gothic, Noto Emoji) are committed in [`fonts/`](fonts), pinned to upstream releases in `scripts/fonts.manifest`; images carry them with their licenses in `C:\WINDOWS\FONTS\LICENSES` (OFL-1.1, Apache-2.0, LGPL-2.1-or-later, Bitstream Vera; see [`docs/fonts.md`](docs/fonts.md)). Mozilla's root certificates are compiled in from the rustls project's `webpki-roots` and `webpki-root-certs` (CDLA-Permissive-2.0, https://cdla.dev/permissive-2-0/). Not affiliated with Microsoft.
