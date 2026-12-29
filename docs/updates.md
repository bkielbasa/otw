# Updates

OTW updates its own parts from its GitHub releases, and from any update repository an administrator adds (a developer's PC serving its builds on the local network, see [Repositories](#repositories)):

| Part | Files | Installed at | Its version |
|---|---|---|---|
| `kernel`: the kernel, with the shell and Settings, and its symbol file | `otw-kernel.efi` and `otw-kernel.sym` (`x86_64`), `otw-kernel-aarch64.efi` and `otw-kernel-aarch64.sym` (`aarch64`); the kernel [packed](#the-packed-kernel) | `EFI\BOOT\BOOTX64.EFI` (`x86_64`) or `EFI\BOOT\BOOTAA64.EFI` (`aarch64`) on the EFI system partition (ESP); the symbol file as `EFI\OTW\KERNEL.SYM` | `OTW_VERSION` when built (the release tag without `v`), else the crate's (`otw_vm::update::VERSION`); About shows it |
| `app-center`: the App Center and the updater | `app-center.exe`, `app-center-gui.exe`, `otw-update.exe`, `libunwind.dll` (`*-aarch64.*` in the ARM64 release assets, installed under those names via `"as"`) | `C:\Program Files\App Center` | the programs' version resource (`ProductVersion`: `APP_CENTER_VERSION` when built, which the release workflow sets from `scripts/release-version.sh`; else `apps/app-center/Cargo.toml`'s version with a development build's `+dev.N.gHASH`, as the kernel's, so that a repository of development builds offers a newer App Center, #1782) |

The code: `crates/otw-fs/src/update/` (manifest, signature, versions, the kernel's staging and rollback, when to look, the repositories in `repos.rs`, the packed kernel in `packed.rs` and `unpack.rs`, the room on the ESP in `room.rs`), `baremetal/boot/` (the boot stub of the packed kernel), `src/shell/updates.rs` (the Updates page, the notifications, downloading and installing), `src/shell/update_repos.rs` (the page's repositories, the Add form, its keyboard order), `scripts/dev-update-repo.sh` and `scripts/fake-release-server.py` (a repository of one's own builds), `baremetal/src/update.rs` (the boot path), `apps/app-center/src/fetch.rs` (the updater), `scripts/make-update-manifest.py` (the release's manifest), `.github/workflows/release.yml`.

## The release

Each release has, besides the `x86_64` (`otw-<tag>.img.xz`) and ARM64 (`otw-<tag>-aarch64.img.xz`) disk images, every part's files as assets, and a signed manifest per architecture (`otw-update.json` for `x86_64` and `otw-update-aarch64.json` for `aarch64`):

- `otw-update.json`, the manifest:

  ```json
  {
    "format": 1,
    "release": "v0.2.0",
    "published": "2026-12-01T10:00:00Z",
    "notes": "The start of the release notes.",
    "notes_url": "https://github.com/bkielbasa/otw/releases/tag/v0.2.0",
    "parts": [
      {"id": "kernel", "name": "OTW", "version": "0.2.0",
       "files": [{"name": "otw-kernel.efi", "size": 5853696, "sha256": "4c2a…"}]},
      {"id": "app-center", "name": "App Center", "version": "0.1.0",
       "files": [{"name": "app-center.exe", "size": 3446272, "sha256": "9956…"}, …]}
    ]
  }
  ```

- `otw-update.json.sig`: the 64-byte Ed25519 signature of the manifest's exact bytes.

The kernel part carries the kernel's symbol file after the kernel (#486): its function names, from the linker's map (`otw-disk symbols MAP OUT`), which the crash screen names the stack with. It is signed as every file is, through its SHA-256 in the manifest; `make-update-manifest.py` refuses one that is not the kernel's (its `OTW-SYMBOLS` timestamp is not the kernel image's TimeDateStamp). Compatibility: an OTW from before #486 checks every file of the part and stages the first, the kernel, so it still takes such a release (without the names); a release without a symbol file (from before #486) still installs, and then leaves no `KERNEL.SYM` claiming to be the new kernel's. The symbol files stay among the release's assets: `otw-disk crash-stack otw-kernel.sym 'OTW1|...'` names the stack of a crash report with bare addresses (`docs/crash-reports.md`).

The workflow signs with the private key in the `OTW_UPDATE_SIGNING_KEY` secret (PEM, `openssl genpkey -algorithm ed25519`); the public half is `RELEASE_KEY_HEX` in `crates/otw-fs/src/update/mod.rs`, built into the kernel. `tests/update_release.rs` checks that what the script makes is what OTW accepts.

## Downloading, and why it is safe

OTW's kernel has TCP/IP but no TLS, and GitHub serves releases only over HTTPS (`github.com/…/releases/latest/download/…` redirects to `objects.githubusercontent.com`/`release-assets.githubusercontent.com`). The App Center has HTTPS already: rustls with compiled-in Mozilla roots, through ureq, which follows the redirects. So the downloads are made by `otw-update.exe`, a small program of the App Center's crate, which OTW runs in the background:

```
otw-update.exe C:\ProgramData\OTW\Updates\status.txt <url> <file> [<url> <file> ...]
```

It writes each file as `<file>.part`, renames it when complete, and keeps `status.txt` (`state=running|done|failed`, `done=<bytes>`, `error=…`) for the progress bar.

Authenticity does not rest on TLS: whatever the helper brings is checked in OTW, by the shell, before anything is installed — the manifest's signature against its repository's key (the release key in the kernel, for the releases), then each file's size and SHA-256 against the signed manifest, on the very bytes then written (read once into memory; the download folder is writable by everyone, so nothing found there is trusted unchecked). A manifest that is not signed by the release key, or a file that differs, installs nothing, and the Updates page says why.

## Looking for updates

Two minutes after someone logs on, then every 24 hours, and on "Check now" (F5) in Settings → Updates: for each repository switched on, in the list's order, one helper run fetches `<base>/latest/download/otw-update.json` and `.sig` (the stable URL of the latest release: no GitHub API, no rate limit) and the signature is checked against that repository's key; then each part's newest version among the manifests that passed is compared with what is installed ([the version order](#version-order)). A repository that does not answer, or whose manifest is not signed with its key, offers nothing, and its row on the page says why; the others go on. A look where no repository answered is retried after an hour.

It is quiet: nothing new, no network, a bad signature — no toast; the page shows the last check's time and what happened. When something is new, once per release: a toast ("Updates are ready: OTW 0.2.0, App Center 0.2.0") and an icon in the notification area, both opening the Updates page.

## Repositories

Settings → Updates lists where OTW looks for updates (#1769), as a package manager lists its repositories: per repository its name, its address, an on/off switch, and how its last look went ("Last checked Mon 23 Dec 2026, 10:02 UTC: Offered OTW 0.5.0+dev.520.gabc1234", "...: Nothing new", "...: Could not be reached: ...", "...: Refused: the signature is not valid"). Each part offered says which repository it is from.

- **The built-in repository**, "OTW releases": GitHub's releases and the release key, or in a test build what `OTW_UPDATE_URL` and `OTW_UPDATE_KEY` named when the kernel was built. It can be switched off, never removed.
- **Added repositories**: a name, a base address laid out as GitHub's releases are (`<base>/latest/download/otw-update.json` and `.sig`, the files at `<base>/download/<release>/<name>`), and the Ed25519 public key its manifests are signed with. Switched on or off, or removed.

Decisions:

- **Who.** A repository's key decides who may replace the kernel, so adding, removing or switching one needs an administrator: the page asks through User Account Control, as installing does (the prompt names the change, an added key by its fingerprint). Declined, nothing changes and the page says so.
- **The key.** Typed as 64 hex digits (either case, spaces between groups allowed), or brought with "Get key": the repository serves `otw-repo.json` at its base address (`{"name": "...", "key": "<64 hex digits>"}`); the form fills the key (and the name, if none was typed) and shows the key's fingerprint, its first 16 hex digits in groups of four ("82e0 ada2 8b11 c098"), which the administrator compares with what the publishing script printed. Nothing is trusted by being fetched: the repository is added only when the administrator presses Add and agrees in the prompt. The form shows the fingerprint of a typed key as well.
- **Plain http.** An added repository's address may be `http://` (a PC on the local network has no certificate): authenticity rests on the signature, checked in OTW against the key the administrator added, never on TLS. The helper fetches `http://` and `https://` alike.
- **Where the list is kept.** `C:\ProgramData\OTW\update-repositories.txt`, beside the update folder (`state.txt`, the downloads) and not in it, since a manifest names the files downloaded there. `C:\ProgramData\OTW` is the system's and administrators' only (#531), and on drive C: it survives restarts and kernel updates (an update replaces only the ESP's kernel files). The text:

  ```text
  # OTW's update repositories (Settings > Updates). Administrators change them there.
  builtin=on
  repo=on <64 hex digits> http://192.168.1.3:8765/releases Dev PC
  ```

  A file that cannot be read whole (a line damaged, an address twice) counts as none: the built-in repository alone, switched on, and the page says the list was not read. Each repository's last look is kept in `state.txt` (`repo=<unix time>\tok|failed\t<id>\t<result>`), so the page shows it after a restart.
- **Which version.** Per part, the newest version found among the repositories that answered, by the order below; of equal versions, the first repository's in the list. A part's files are downloaded from the repository and release it was found in, and checked against that manifest.

### Version order

Versions compare by, in turn:

1. the numbers (major, minor, patch), numerically;
2. the pre-release, as Semantic Versioning orders it (`1.0.0-rc.1` < `1.0.0`);
3. a development build's commit count: build metadata `dev.N.gHASH` (build.rs and `scripts/release-version.sh`: N commits after the last release tag) is newer the higher N is. A release, other build metadata, and `+dev` without a count count as N = 0; the hash is not compared.

So `0.5.0` < `0.5.0+dev.516.g…` < `0.5.0+dev.520.g…` < `0.5.1-rc.1` < `0.5.1` < `0.6.0`, and `0.5.0+dev.0.g…` (built at the tag) is the release itself. A part is offered when it is newer than what is installed, so a release is never offered over a development build of the same or a later version, asked or not: the next release is newer than every development build after the last one, and is offered when it comes. The one exception is a build that does not know its release (`0.1.0+dev`, built without git tags): it is offered any version, but only when someone presses Check now. (Before #1769 build metadata was not compared at all, which kept a build of master from being offered the release it came from, issue #98, but also kept it from ever being offered a newer build.)

### The page and the keyboard

Tab and Shift+Tab go through the page: Check now (when it can be pressed), the main button (Download and install, Restart now), each repository's switch and its Remove, then "Add a repository..." (or, with the form open, its Name, Address and Key fields, Get key, Add and Cancel). Enter or Space presses what has the keyboard; Enter in a field is Add; Enter with nothing chosen is the main button; F5 is Check now; Escape closes the form (else Settings). A click works as well.

## Installing

The Updates page lists each part (its new version, the installed one, the size), the start of the release notes and their link, "Download and install", a progress bar and "Check now". Installing changes the computer, so it starts with User Account Control: an administrator agrees (a standard user is told that an administrator must approve, and the prompt asks for an administrator's name and password). Then:

- **App Center**: each file is written as `<name>.new` and renamed over the old one. If the App Center (or the updater) is running, the files wait, checked, and replace the old ones as soon as it closes; no restart. They are kept in `C:\ProgramData\OTW\Updates\app-center-pending\` too (the list, with each file's SHA-256, in `app-center-pending.txt`), because the App Center's background check (`app-center-gui --background`, from the user's Run key) runs from every logon to the restart: the next logon installs them before the startup programs run (#2178; before, the update was lost at the restart and offered again at every start).

The page's headline, the tray icon's text and the toast name the part offered and the version installed ("App Center 0.1.0+dev.915.g1228ef80 (installed: 0.1.0)"): a development build's App Center carries the kernel's build metadata, and its offer read as the kernel's.
- **Kernel**: staged on the ESP (below). The page, the toast, the tray icon and the menu ("Restart and install OTW 0.2.0...") offer to restart.

After the restart the desktop says once "OTW was updated to 0.2.0", and the page shows what is new in it.

## The kernel across restarts

The machine must stay bootable at every step, so the kernel the firmware boots (`EFI\BOOT\BOOTX64.EFI`) is replaced only once the new one has reached its desktop. The files, in `EFI\OTW\` on the ESP the kernel was loaded from (found by its partition GUID, as for `DISPLAY.TXT`):

| File | What |
|---|---|
| `STAGED.EFI` | the new kernel, checked |
| `STAGED.TXT` | its marker: `version=`, `size=`, `sha256=`. Without it nothing is staged |
| `TRIAL.TXT` | `attempts=N`: the starts the staged kernel has had |
| `STAGED.SYM` | the new kernel's symbol file, when the release has one; its SHA-256 is the marker's `symbols=` |
| `KERNEL.SYM` | the installed kernel's symbol file |
| `PREVIOUS.EFI` | the kernel before the last update |
| `PREVIOUS.SYM` | its symbol file |
| `REFUSED.TXT` | versions that failed to start, one per line: never offered again |
| `NOTICE.TXT` | `updated=X`, `rolledback=X` or `nottried=X`, for the next desktop |
| `FAILED.TXT` | why the update to a version did not finish: `version=`, `step=`, `free=` (bytes free then, when known), `error=` (#2189, see [Why an update did not finish](#why-an-update-did-not-finish)) |

1. **Staging** (the shell, with OTW's FAT32 driver): an earlier staging is removed (marker first), then [room is made](#room-on-the-esp); `STAGED.NEW` is written, read back and checked, renamed `STAGED.EFI`; the symbol file, if it is the kernel's, is written as `STAGED.SYM` and read back; the marker is written last (`symbols=` after the kernel's fields, which a kernel reading the marker at boot in 256 bytes finds first).
2. **Next start** (`baremetal/src/update.rs`, before ExitBootServices, with the firmware's file protocol and no heap): the installed kernel reads the marker and `TRIAL.TXT`, and decides (`update::boot::decide`):
   - attempts left: it *first* writes `TRIAL.TXT` with the attempt counted, then reads `STAGED.EFI`, checks its SHA-256 against the marker, and starts it with UEFI `LoadImage`/`StartImage` (as if loaded from `\EFI\OTW\STAGED.EFI` on the ESP) and the load options `OTW-TRIAL`;
   - the attempts used up (3): it boots itself, and once the disks are up, puts the version in `REFUSED.TXT`, writes `rolledback=X` and removes the staging;
   - the staged version is its own (installed, the clean-up interrupted): it removes the staging.
3. **On trial**, the new kernel does nothing before it is up. Ten seconds after its desktop (the log-on screen counts) is on the screen it installs itself, copying nothing (#1782): the old `PREVIOUS.EFI` goes, `PREVIOUS.EFI` becomes a second directory entry for the old `BOOTX64.EFI`'s clusters (and `PREVIOUS.SYM` for `KERNEL.SYM`'s, if it is that kernel's), then `BOOTX64.EFI`'s entry is pointed at the staged file's clusters (checked again, and read back), `STAGED.SYM` (checked against the marker) becomes `KERNEL.SYM` the same way — or, staged without one, `KERNEL.SYM` is removed —, `updated=X` is noted, the staging's names removed (their clusters stay: `BOOTX64.EFI` and `KERNEL.SYM` have them).
4. **Rollback**: a kernel on trial that stops (a blue screen) says so and restarts the machine after 10 seconds; one that hangs needs a reset. Either way the installed kernel counts the attempt at the next start, and after the third rolls back: the machine is back on the version it had, and its desktop says "OTW 0.2.0 did not start, OTW went back to 0.1.0 and will not offer 0.2.0 again".
5. **Not tried** (#2178): a start whose boot path did nothing about a staged kernel of another version (the firmware did not read `STAGED.TXT`, or could not write `TRIAL.TXT`, which comes before the try) would do the same at every start while the desktop said "Restart to finish installing". Once its disks are up it refuses that version (`REFUSED.TXT`), writes `nottried=X` and removes the staging; the desktop says that this computer's start did not try it.

What the desktop says about the staging (`update::boot::staging`): another version staged is "Restart to finish installing OTW X"; its own version staged is either on trial ("Finishing the update to OTW X...", until it installed itself; when it records why it could not, the page and a toast say that reason, see [below](#why-an-update-did-not-finish); with nothing recorded a minute after logon, the page says it could not be made the installed version) or installed with the staging left over, which the desktop finishes itself (`update::boot::finish`), saying why if it cannot. Before #2178 the trial desktop, logged on before its install ten seconds in, said "Restart to finish installing" its own version for the whole session.

A kernel and its symbol file are two files, so a cut can come between them; the crash screen uses only a symbol file whose timestamp is the running image's (it looks in `KERNEL.SYM`, `STAGED.SYM` and `PREVIOUS.SYM`), so a kernel is never named with another's symbols, and the next start (`update::boot::finish`) puts the staged symbol file in place before removing the staging.

Atomicity: the installed kernel is never written until the new one has run. Files are replaced with OTW's FAT32 `write_file`, which writes the new contents to free clusters and then switches the directory entry to them in one sector write: a power cut leaves the old file or the new one (renaming over a file would first remove the old name). New files are written under a temporary name and renamed. Installing uses links (`Fat32FileSystem::link`): one directory entry pointed at another file's clusters, one sector write, no free space. Between a link and the removal of the other name two entries share clusters (what `fsck.fat` would call cross-linked), so the update's `remove` gives a kernel file's clusters back only when no other of the kernel's files has them (`boot::KERNEL_FILES`). Every step is idempotent: a start after a cut repeats or finishes it.

### Why an update did not finish

The log says why, but a machine started from a USB stick has nobody reading its log, so the reason is kept in `EFI\OTW\FAILED.TXT` (`update::failed`, #2189) and the desktop shows it, in Settings → Updates and in a toast, naming the version:

- **A kernel on trial that cannot install itself** (`update::boot::install_or_record`, from `desktop_up`) records the step that failed and the file system's error: reading the marker (nothing staged, a marker it does not understand, another version), reading `STAGED.EFI`, checking it against the marker (size or SHA-256), keeping the old kernel as `PREVIOUS.EFI`, making the new one `BOOTX64.EFI`, reading it back, installing `KERNEL.SYM`, writing the confirmation (`NOTICE.TXT`), removing the staging. The file system's errors are said in words: `Full` as "the boot partition is full (N MB free)", `ReadOnly` as "the boot partition is read-only (OTW cannot write to it)", a disk error with the file it was writing. Its desktop looks at the boot partition every 5 seconds while on trial and shows "OTW X runs on trial, but it could not be made the installed version: making the new kernel EFI\BOOT\BOOTX64.EFI failed: the boot partition is read-only (OTW cannot write to it). The next start tries it again; …", with the toast "OTW X could not be installed". Only when nothing was recorded does the page fall back, a minute after logon, to the guess from the time passed ("the boot partition could not be changed").
- **A boot partition that takes no record** (read-only, full) or **was not found**: the kernel keeps the reason in memory too (`failed::remember`), and its own desktop shows it the same way (`updates::Host::update_failure`).
- **The installed kernel's boot path**, before ExitBootServices, has no heap and cannot write the record then; it keeps a code (`failed::BootPath`) and writes the record once its disks are up: no file access to its own partition from the firmware, `STAGED.TXT` not readable or not understood in its first 256 bytes, `TRIAL.TXT` not writable (these three are the "not tried" of #2178), `STAGED.EFI` not readable, its checksum not the marker's, or LoadImage/StartImage failing (the UEFI status by name: `EFI_SECURITY_VIOLATION` is Secure Boot refusing it). The desktop after a not-tried start then says "this computer's start did not try it: counting the attempt in EFI\OTW\TRIAL.TXT at the start failed: …" instead of the generic words, and after a rollback "OTW X did not become the installed version on this computer, so OTW went back to Y: <the reason>", with the reason in the toast. The boot stub (`baremetal/boot`) only inflates and starts the kernel; it sees none of this.

The record stays until an update installs (`install` and `finish` remove it, as does the desktop when it reads `updated=`); a start on trial removes an earlier start's, since it tries again. A record of another version than the one a notice or the trial is about is not shown.

### Room on the ESP

What is on the ESP, and what each step needs free (`x86_64`, OTW 0.5.0's 40 MiB ESP: 80 608 clusters of 512 bytes, 41.3 MB of data):

| Moment | On the ESP | Free needed |
|---|---|---|
| installed | `BOOTX64.EFI` (0.5.0: 22.5 MB), `KERNEL.SYM` (1.4 MB), maybe `PREVIOUS.EFI` and `PREVIOUS.SYM`, small text files | 17.4 MB free on a 0.5.0 image as released |
| staged | and `STAGED.EFI`, `STAGED.SYM`, `STAGED.TXT` | the new kernel, its symbols, 64 KiB |
| installing, before #1782 | and a copy of the old kernel as `PREVIOUS.EFI`, then a copy of the new one over `BOOTX64.EFI` (written beside the old before it goes) | two kernels more |
| installing, since #1782 | links only | none |

So before #1782 an update needed about four kernels' room. With the 25.7 MB kernel of 0.6.0 not even the staging fitted ("EFI/OTW/STAGED.NEW: Full"), and no 40 MiB installation could take any kernel update; even 0.4.0 to 0.5.0 could not install (the copy of `PREVIOUS.EFI` did not fit, the new kernel stayed on trial and was rolled back).

The design (#1782), chosen for being exactly as safe as before and working with what OTW 0.5.0 does:

- **The kernel is packed** ([below](#the-packed-kernel)): a third of its size on the ESP (32.2 MB to 10.6 MB; deflated, as first done, it was 15.3 MB and no longer fitted, #2605). OTW 0.5.0 stages and tries it as it would any kernel, so its 17.4 MB are enough, with its symbol file.
- **Installing links instead of copying**, so it needs no room: the trial kernel's install is new code, run by the new kernel, so it does not depend on 0.5.0.
- **Staging makes room**: when the new kernel and its symbols do not fit beside the installed one, `PREVIOUS.EFI` and `PREVIOUS.SYM` (a manual rollback copy only; the automatic rollback needs the installed kernel, which stays) go first; then the symbol file is left out (a help for the crash screen only); when even the kernel alone does not fit, nothing is removed and the Updates page says in words what is wrong and what to do ("the boot partition ... is too small: the new kernel needs 30.1 MB and 17.4 MB is free. Nothing was changed, and this OTW keeps working. To update, write the new release's disk image ..."), never the file system's "Full".
- **New images get a 256 MiB ESP** (`OTW_ESP_MIB`, default 256, in `build-os-image.sh`): room for three unpacked kernels of 64 MiB with their symbols (an installed one, the one before, one staged), so years of growth even unpacked. 256 MiB is FAT32 with 2 KiB clusters (130 552 clusters; FAT32 needs at least 65 525, and some firmware boots no FAT16 ESP; Windows makes 100 to 260 MB). An image built again over an existing one keeps its ESP's size (`make-disk.py --update`); growing an existing ESP in place would mean moving drive C:, which cannot be made safe against a power cut, so it is not done.

Options weighed and left: the rollback copy on drive C: (the firmware boots only the ESP, and the copy is not what the automatic rollback uses); symbols staged only after the trial (saves 1.4 MB, which the packing makes unnecessary); a smaller kernel (it is 20 MB of code, `.text`, and 2.3 MB of read-only data: no large tables or files to move out; issue #1783 is about its size).

Checked when images are built: `build-os-image.sh` runs `otw-disk kernel-room` on the packed kernel it made: on an ESP of the size images get, two kernels a quarter larger than this one with the one before must stage and install; on a 40 MiB ESP of OTW 0.5.0 (its kernel's released size), 0.5.0's staging code (`room::stage_0_5_0`, kept as it was released) must take this kernel, and the update after it must fit too. It rehearses with OTW's FAT32 and staging code on an ESP laid out as `make-disk.py` lays it out, and the build stops when one does not fit (with the symbols, or with a quarter more, it warns). The release workflow builds its images with it.

A power cut at each step, and what the next start does (`boot_power_tests.rs` cuts after every write, on OTW's FAT32, and starts the machine until it settles, with OTW 0.5.0's code for the old kernel):

| Cut after | On the ESP | Next start |
|---|---|---|
| any write of staging | the installed kernel; a staging without its marker, or with it complete | the installed kernel boots (a staging without marker is ignored and removed by the next staging), or tries the staged one |
| the attempt counted (`TRIAL.TXT`) | as staged | the installed kernel tries again (an attempt more); after 3, rolls back |
| `PREVIOUS.EFI` removed | as staged, no previous kernel | the installed kernel tries again; the trial installs |
| `PREVIOUS.EFI` linked to `BOOTX64.EFI` | two names, one old kernel | the installed kernel tries again; the trial's install finds `PREVIOUS.EFI` is that kernel's and links it again. If the trial then failed three times, 0.5.0 rolls back without touching `PREVIOUS.EFI`; the link stays until the next start of a later kernel (fsck would call it cross-linked; nothing in OTW minds). Later kernels drop such a second name (`boot::untangle`, #1792) in their own rollback and clean-up and at each start |
| `BOOTX64.EFI` pointed at the staged kernel | the new kernel installed, the staging's names still there | the firmware boots the new kernel, which finds its own version staged and finishes (`update::boot::finish`: the symbol file, the notice, the staging's names removed without their clusters) |
| `KERNEL.SYM` removed, before the new one linked | the new kernel, no symbol file | as above: `finish` links it |
| the notice, the staging removed | done | nothing to do |

A cut inside a small write (a marker, a notice) can lose its cluster ("lost clusters"); never a kernel's worth.

### What an installation of OTW 0.5.0 can do

- **It can install 0.6.0** (and later), from GitHub as any update, with no manual step, on a disk or a USB stick, if the release's `otw-kernel.efi` is the packed kernel (the release workflow uploads it): 0.5.0 downloads and checks it, stages it in its 17.4 MB (it is about 10.6 MB, the symbol file 2.1 MB), starts it on trial at the next start, and the new kernel installs itself with links. Its first update keeps 0.5.0 as `PREVIOUS.EFI`; the next update removes it for room. With 2.1 MB of symbols the packed kernel may grow to 15.3 MB (about 46 MB unpacked) before this stops, which `kernel-room` tells when an image is built.
- **It cannot install an unpacked kernel** of more than 17.3 MB: 0.5.0's staging stops with "EFI/OTW/STAGED.NEW: Full" (its own words; nothing is changed, it keeps working). A repository serving a kernel built by hand must serve the packed one (`otw-kernel-packed.efi`; `dev-update-repo.sh` warns).
- **Its ESP stays 40 MiB.** After the first update about 25 MB of it are free with `PREVIOUS.EFI` removed, room for kernels of up to about 19 MB packed (about 58 MB unpacked) with symbols. A larger one is refused in words, and a new image (256 MiB ESP) is the way on.

### The packed kernel

The kernel on the ESP, and in a release, is `otw-kernel-packed.efi`: the boot stub (`baremetal/boot`, a UEFI program of a few KiB, no dependencies) with the kernel compressed in a section of its own (`.otwkrnl`: a header with the kernel's size and Adler-32, then a raw LZMA stream; an x86_64 kernel goes through the x86 branch filter first, which saves another 4 %). `scripts/pack-kernel.py KERNEL SECTION` compresses it with Python's `lzma` module (the same kernel and liblzma give the same bytes), `otw-disk pack-kernel STUB KERNEL SECTION OUT` puts the section into the stub once it has unpacked it with the stub's own decoder and compared, and `otw-disk unpack-kernel` gives the kernel back. No OTW looks inside the file: what unpacks it is always the stub that comes with it, so the packing can change from one version to the next (development builds before #2605 have a deflate stream). The firmware, or a kernel trying an update, loads it as any UEFI program; the stub unpacks the kernel into pool memory (`update/unpack.rs`, which the stub includes by path: core only, no allocation; the output is LZMA's dictionary, so it takes 28 KiB of stack and no other memory; about half a second on a desktop CPU), checks its Adler-32, and starts it with LoadImage and StartImage with its own device, file path and load options (`OTW-TRIAL` stays `OTW-TRIAL`). The kernel finds its ESP and its trial as before. The packed file has the kernel's COFF TimeDateStamp, so the kernel's symbol file pairs with it (`boot::pairs`) and `make-update-manifest.py` accepts the pair. If the stub cannot start the kernel it says so on the console and returns the error: the firmware goes to its next boot option, a kernel trying an update rolls it back.

## Testing

Unit tests: `crates/otw-fs/src/update/*` (SHA-256, JSON, versions and their order, manifest and signature, the repositories' list, the newest part across repositories, staging, install, rollback and the boot decisions on a FAT32 image; `boot_power_tests.rs`: a power cut after every write of staging and installing; `room.rs`: the room on 0.5.0's 40 MiB ESP and on new images' ESP; `packed.rs` and `unpack.rs`: packing, staging and rolling back from a packed kernel, the stub's decoder on what Python's `lzma` made and on damaged streams), `crates/otw-fs/src/fat32/write.rs` (links), `src/shell/updates.rs` (looking, quiet failures, a bad signature, a tampered file, installing, the App Center replaced when it closes, the notices, the page's states and buttons, a kernel with no room explained; several repositories: each part from the newest, each manifest against its own key, one that does not answer, the list kept and a damaged one, Get key), `src/shell/update_repos_tests.rs` (the page's keyboard order, the Add form and its fingerprint), `scripts/dev-update-repo.sh self-test` (key, publish and serve on dummy files, with a scratch HOME), `src/shell/tests/settings_window.rs` (Restart, the Updates page, the tray icon and the toast), `apps/app-center/src/fetch.rs` (the updater), `tests/update_release.rs` (the release script and the verifier).

In a VM, against a fake release server on this computer:

```sh
# A test key pair (never the release key).
openssl genpkey -algorithm ed25519 -out test.pem
KEY=$(openssl pkey -in test.pem -pubout -outform DER | tail -c 32 | xxd -p -c 64)
# The "new release": a kernel 0.2.0 and an App Center 0.2.0, signed with the test key.
(cd baremetal && OTW_VERSION=0.2.0 OTW_UPDATE_URL=http://10.0.2.2:8765/releases OTW_UPDATE_KEY=$KEY cargo build --release)
(cd baremetal/boot && cargo build --release --target x86_64-unknown-uefi)
scripts/pack-kernel.py baremetal/target/x86_64-unknown-uefi/release/otw-kernel.efi kernel.section
target/debug/otw-disk pack-kernel baremetal/boot/target/x86_64-unknown-uefi/release/otw-boot.efi baremetal/target/x86_64-unknown-uefi/release/otw-kernel.efi kernel.section rel/otw-kernel.efi
APP_CENTER_VERSION=0.2.0 scripts/build-app-center.sh && cp apps/app-center/target/x86_64-pc-windows-gnullvm/release/{app-center,app-center-gui,otw-update}.exe apps/app-center/target/x86_64-pc-windows-gnullvm/release/libunwind.dll rel/
scripts/make-update-manifest.py --release v0.2.0 --key test.pem --out rel \
  --part kernel OTW 0.2.0 rel/otw-kernel.efi \
  --part app-center "App Center" 0.2.0 rel/app-center.exe rel/app-center-gui.exe rel/otw-update.exe rel/libunwind.dll
scripts/fake-release-server.py 8765 rel v0.2.0 &
# The machine to update: OTW 0.1.0 looking at the fake server.
OTW_UPDATE_URL=http://10.0.2.2:8765/releases OTW_UPDATE_KEY=$KEY OTW_DRIVE_C= OTW_FRESH=1 OS_IMAGE=target/os/test-update.img scripts/build-os-image.sh
OS_IMAGE=target/os/test-update.img VM_MEMORY=3G scripts/run-os.sh
```

### Updating a test machine from your own repository

Instead of writing a kernel to a USB stick for every fix (#1769). The machine needs once a kernel that has repositories (this one or later); from then on:

1. **Once, on the computer that publishes:** `scripts/dev-update-repo.sh key` makes the development signing key `~/.local/share/otw-keys/otw-dev-update.pem` (mode 600; never the release key, never printed, never committed) and prints its public key and fingerprint.
2. **Each build:** run the release workflow by hand on the branch (Actions → Release images → Run workflow; it versions the build `0.5.0+dev.N.gHASH`), then
   ```sh
   scripts/dev-update-repo.sh publish ~/otw-repo --from-run RUN_ID
   ```
   which downloads the run's `parts-x86_64` artifact (kept one day) with `gh run download`, reads the kernel's version from the image's name in it (`otw-v0.5.0+dev.N.gHASH.img.xz`) and the App Center's from its programs' version resource, signs `otw-update.json` with the dev key and writes `otw-repo.json`. A folder of parts built here works too (`--parts DIR`: the kernel's version is then read from the kernel, which carries it, or given with `--kernel-version`). The App Center is offered only when its version is newer than the installed one (`APP_CENTER_VERSION` when building it).
3. **Serve it** (and leave it running): `scripts/dev-update-repo.sh serve ~/otw-repo` listens on port 8765 on every address and prints the address to add, `http://<this computer>:8765/releases`, and the key's fingerprint. It reads the release from `otw-update.json` on each request, so a later `publish` into the same folder needs no restart.
4. **Once, on the test machine:** Settings → Updates (the Menu, type "updates", Enter). Tab to "Add a repository..." and press Enter. Type a name, Tab, complete the address after `http://` (`192.168.1.3:8765/releases`), Tab twice to "Get key" and press Enter: the form shows what the repository says and the key's fingerprint; compare it with what the script printed. Tab to Add, press Enter, and agree in User Account Control.
5. **Each build after:** Check now (F5) offers "OTW 0.5.0+dev.N..., from Dev PC"; Download and install, restart. A newer build of yours is offered over an older one, and the next release over all of them.

Release builds set neither `OTW_UPDATE_URL` nor `OTW_UPDATE_KEY` (the workflow checks the kernel has no test server in it). A kernel built with `OTW_TEST_FAIL_BOOT=1` stops before its desktop: staged as an update, it shows the rollback.
