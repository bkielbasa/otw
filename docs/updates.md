# Updates

OTW updates its own parts from its GitHub releases, and from any update repository an administrator adds (a developer's PC serving its builds on the local network, see [Repositories](#repositories)):

| Part | Files | Installed at | Its version |
|---|---|---|---|
| `kernel`: the kernel, with the shell and Settings, and its symbol file | `otw-kernel.efi` and `otw-kernel.sym` (`x86_64`), `otw-kernel-aarch64.efi` and `otw-kernel-aarch64.sym` (`aarch64`) | `EFI\BOOT\BOOTX64.EFI` (`x86_64`) or `EFI\BOOT\BOOTAA64.EFI` (`aarch64`) on the EFI system partition (ESP); the symbol file as `EFI\OTW\KERNEL.SYM` | `OTW_VERSION` when built (the release tag without `v`), else the crate's (`otw_vm::update::VERSION`); About shows it |
| `app-center`: the App Center and the updater | `app-center.exe`, `app-center-gui.exe`, `otw-update.exe`, `libunwind.dll` (`*-aarch64.*` in the ARM64 release assets, installed under those names via `"as"`) | `C:\Program Files\App Center` | the programs' version resource (`ProductVersion`, from `apps/app-center/Cargo.toml`, `APP_CENTER_VERSION` to override) |

The code: `crates/otw-fs/src/update/` (manifest, signature, versions, the kernel's staging and rollback, when to look, the repositories in `repos.rs`), `src/shell/updates.rs` (the Updates page, the notifications, downloading and installing), `src/shell/update_repos.rs` (the page's repositories, the Add form, its keyboard order), `scripts/dev-update-repo.sh` and `scripts/fake-release-server.py` (a repository of one's own builds), `baremetal/src/update.rs` (the boot path), `apps/app-center/src/fetch.rs` (the updater), `scripts/make-update-manifest.py` (the release's manifest), `.github/workflows/release.yml`.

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

- **App Center**: each file is written as `<name>.new` and renamed over the old one. If the App Center (or the updater) is running, the files wait, checked, in memory, and replace the old ones as soon as it closes; no restart.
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
| `NOTICE.TXT` | `updated=X` or `rolledback=X`, for the next desktop |

1. **Staging** (the shell, with OTW's FAT32 driver): `STAGED.NEW` is written, read back and checked, renamed `STAGED.EFI`; the symbol file, if it is the kernel's, is written as `STAGED.SYM` and read back; the marker is written last (`symbols=` after the kernel's fields, which a kernel reading the marker at boot in 256 bytes finds first).
2. **Next start** (`baremetal/src/update.rs`, before ExitBootServices, with the firmware's file protocol and no heap): the installed kernel reads the marker and `TRIAL.TXT`, and decides (`update::boot::decide`):
   - attempts left: it *first* writes `TRIAL.TXT` with the attempt counted, then reads `STAGED.EFI`, checks its SHA-256 against the marker, and starts it with UEFI `LoadImage`/`StartImage` (as if loaded from `\EFI\OTW\STAGED.EFI` on the ESP) and the load options `OTW-TRIAL`;
   - the attempts used up (3): it boots itself, and once the disks are up, puts the version in `REFUSED.TXT`, writes `rolledback=X` and removes the staging;
   - the staged version is its own (installed, the clean-up interrupted): it removes the staging.
3. **On trial**, the new kernel does nothing before it is up. Ten seconds after its desktop (the log-on screen counts) is on the screen it installs itself: the old `BOOTX64.EFI` is kept as `PREVIOUS.EFI` and its `KERNEL.SYM` (if it is that kernel's) as `PREVIOUS.SYM`, the staged file (checked again) replaces `BOOTX64.EFI`, `STAGED.SYM` (checked against the marker) becomes `KERNEL.SYM` — or, staged without one, `KERNEL.SYM` is removed —, `updated=X` is noted, the staging removed.
4. **Rollback**: a kernel on trial that stops (a blue screen) says so and restarts the machine after 10 seconds; one that hangs needs a reset. Either way the installed kernel counts the attempt at the next start, and after the third rolls back: the machine is back on the version it had, and its desktop says "OTW 0.2.0 did not start, OTW went back to 0.1.0 and will not offer 0.2.0 again".

A kernel and its symbol file are two files, so a cut can come between them; the crash screen uses only a symbol file whose timestamp is the running image's (it looks in `KERNEL.SYM`, `STAGED.SYM` and `PREVIOUS.SYM`), so a kernel is never named with another's symbols, and the next start (`update::boot::finish`) puts the staged symbol file in place before removing the staging.

Atomicity: the installed kernel is never written until the new one has run. Files are replaced with OTW's FAT32 `write_file`, which writes the new contents to free clusters and then switches the directory entry to them in one sector write: a power cut leaves the old file or the new one (renaming over a file would first remove the old name). New files are written under a temporary name and renamed. Every step is idempotent: a start after a cut repeats or finishes it.

## Testing

Unit tests: `crates/otw-fs/src/update/*` (SHA-256, JSON, versions and their order, manifest and signature, the repositories' list, the newest part across repositories, staging, install, rollback and the boot decisions on a FAT32 image), `src/shell/updates.rs` (looking, quiet failures, a bad signature, a tampered file, installing, the App Center replaced when it closes, the notices, the page's states and buttons; several repositories: each part from the newest, each manifest against its own key, one that does not answer, the list kept and a damaged one, Get key), `src/shell/update_repos_tests.rs` (the page's keyboard order, the Add form and its fingerprint), `scripts/dev-update-repo.sh self-test` (key, publish and serve on dummy files, with a scratch HOME), `src/shell/tests/settings_window.rs` (Restart, the Updates page, the tray icon and the toast), `apps/app-center/src/fetch.rs` (the updater), `tests/update_release.rs` (the release script and the verifier).

In a VM, against a fake release server on this computer:

```sh
# A test key pair (never the release key).
openssl genpkey -algorithm ed25519 -out test.pem
KEY=$(openssl pkey -in test.pem -pubout -outform DER | tail -c 32 | xxd -p -c 64)
# The "new release": a kernel 0.2.0 and an App Center 0.2.0, signed with the test key.
(cd baremetal && OTW_VERSION=0.2.0 OTW_UPDATE_URL=http://10.0.2.2:8765/releases OTW_UPDATE_KEY=$KEY cargo build --release)
cp baremetal/target/x86_64-unknown-uefi/release/otw-kernel.efi rel/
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
3. **Serve it** (and leave it running): `scripts/dev-update-repo.sh serve ~/otw-repo` listens on port 8765 on every address and prints the address to add, `http://<this computer>:8765/releases`, and the key's fingerprint.
4. **Once, on the test machine:** Settings → Updates (the Menu, type "updates", Enter). Tab to "Add a repository..." and press Enter. Type a name, Tab, complete the address after `http://` (`192.168.1.3:8765/releases`), Tab twice to "Get key" and press Enter: the form shows what the repository says and the key's fingerprint; compare it with what the script printed. Tab to Add, press Enter, and agree in User Account Control.
5. **Each build after:** Check now (F5) offers "OTW 0.5.0+dev.N..., from Dev PC"; Download and install, restart. A newer build of yours is offered over an older one, and the next release over all of them.

Release builds set neither `OTW_UPDATE_URL` nor `OTW_UPDATE_KEY` (the workflow checks the kernel has no test server in it). A kernel built with `OTW_TEST_FAIL_BOOT=1` stops before its desktop: staged as an update, it shows the rollback.
