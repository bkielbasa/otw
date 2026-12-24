# App Center

Find and download Windows applications listed in winget's community
repository ([microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs)),
so that a user of OTW can get software without a browser.

```
app-center search <query> [--limit N]
app-center show <id> [--version V] [--arch x64|x86] [--versions]
app-center download <id> [--version V] [--arch x64|x86] [--dir PATH] [--any-type]
app-center update
app-center list
app-center install <id> [--version V] [--arch x64|x86]
app-center upgrade [<id> | --all]
app-center pin <id> | unpin <id> | skip <id> [--version V]
```

`<id>` is a package identifier (`7zip.7zip`, any case) or a moniker or name
that only one package has (`7zip`, `notepad++`). Global options: `--source
URL`, `--cache DIR`, `--refresh`.

```
$ app-center download 7zip --dir /tmp/dl
7-Zip 26.06 (7zip.7zip)
Installer: x64 exe  https://github.com/ip7z/7zip/releases/download/26.06/7z2606-x64.exe
Chosen because: matches the requested x64 architecture; exe installers run directly
Saved /tmp/dl/7z2606-x64.exe (1.6 MiB in 0.7s)
SHA-256 verified: 9b697f65ecc2d9b0152f5ee96d72dde522a7827690349d9307935dacf40f42ec
Silent install switch: /S
```

## Keeping programs up to date

`list` shows the installed programs (the uninstall registry: the
machine's, its 32-bit view under `WOW6432Node`, and the user's) with the
package each one is and the newer version, if there is one. `upgrade`
lists the programs that can be updated; `upgrade <id>` or `upgrade --all`
updates them. `install` installs a package unattended.

```
$ app-center upgrade
Name                     Id                   Version  Available
-------------------------------------------------------------------
Notepad++ (64-bit x64)   Notepad++.Notepad++  8.9.8    8.9.9.1
1 can be updated: app-center upgrade --all, or app-center upgrade <id>.
```

A program is matched to its package as winget matches it (`src/upgrade.rs`):

1. what the App Center installed itself (it notes the package, version and
   uninstall key in `state.tsv`, in `APP_CENTER_DATA` or
   `%LOCALAPPDATA%\AppCenter`);
2. the uninstall key's name, which is a Windows Installer product code or
   a name the installer chose ("Notepad++"), or an upgrade code, against
   the index's `productcodes2` and `upgradecodes2`;
3. its `DisplayName` and `Publisher`, normalized by winget's rules
   (`src/normalize.rs`: architecture, locale, versions, brackets, paths and
   legal-entity suffixes go, "Mozilla Firefox 161.0 (x64 en-US)" is
   `mozillafirefox`), both found for the same package in `norm_names2` and
   `norm_publishers2`. The normalizer agrees with the index for 17,415 of
   its 17,416 package names (`APP_CENTER_INDEX_DB=index.db cargo test
   agrees_with -- --ignored`).

Two packages for one program is no match. The newest version is newer
when winget's version ordering says so; a program without a
`DisplayVersion` is not offered an update. Where a package's programs
write other versions in the registry than the package's own (a package
`2024.1` whose program writes `24.1.0.7`), the program's `DisplayVersion`
is first mapped to a package version as winget maps it
(`src/arp_version.rs`, from winget-cli under its MIT licence): each
version's manifest gives the lowest and highest `DisplayVersion` of its
`AppsAndFeaturesEntries` (the index's `arp_min_version`/`arp_max_version`
for the newest version, `aMiV`/`aMaV` in the package's version list for
every version, which is fetched once per index and cached); the program
is the version whose range holds its `DisplayVersion`, "< v" between
ranges and "> newest" above them all.

Updating downloads the newest version's installer, of the same kind as
the installed one (the one whose `ProductCode` is the program's key, else a
Windows Installer package for a Windows Installer product and an installer
that runs directly otherwise) and the same architecture (x86 for a
program in the 32-bit view), checks its SHA-256, runs it silently with
the manifest's switch or the type's own (NSIS `/S`, Inno Setup `/SP-
/VERYSILENT /SUPPRESSMSGBOXES /NORESTART`, Burn and Windows Installer
`/quiet /norestart`, the manifest's `Custom` and `Upgrade` switches added),
through `ShellExecuteEx` (so User Account Control asks where the installer
wants an administrator) and waits for it. Then it reads the registry
again and records the program. An `exe` installer without a silent switch
in its manifest is not run.

A `zip` with an installer inside (`NestedInstallerType` exe, msi, wix,
nullsoft, inno or burn) is unpacked beside the download (`src/nested.rs`)
and the one file `NestedInstallerFiles` names runs as its type does; the
unpacked folder is deleted afterwards. A program winget installed as a
portable one (its uninstall key, under the user's, has
`WinGetInstallerType` = `portable`) is updated from a portable installer
(`portable`, or `zip` with portable programs inside) without running
anything (`src/portable.rs`): the new exe or the unpacked archive is put
in its folder (`InstallLocation`, in winget's
`%LOCALAPPDATA%\Microsoft\WinGet\Packages`), the old version's folder
goes, winget's links are pointed at the new exes and the key's
`DisplayVersion` (and a single exe's `SHA256`) set, all or nothing: a
program that is running, a damaged archive or any failure midway leaves
the old version as it was. Portable programs installed for every user are
not updated yet.

`pin` keeps `upgrade --all` away from a package (an `upgrade <id>` still
updates it); `skip` passes over one version, and a newer one is offered
again.

Several updates go together (`src/updater.rs`): every installer is chosen
and downloaded (and checked) first; then the ones installed for the user
alone run as they are, and the ones that need an administrator (a program
for every user, or a manifest that says so) run together after **one**
request for those rights. The App Center starts itself elevated as a
helper (`--run-batch PLAN RESULTS DOWNLOADS`, `src/batch.rs`) that runs
the installers one after the other (they inherit its rights, so nobody is
asked again) and appends a line to the results file as each is checked,
starts and ends, which the window reads to show where each one is.
Declining the request changes nothing and fails only those updates.

The helper trusts nothing the unelevated App Center wrote, since any
program running as the user could change those files after the user said
yes:

- The plan names only packages, versions, the uninstall keys of the
  programs they update and installer architectures; a line with anything
  else (a path, a command line, a quote) refuses the whole plan.
- The helper downloads the package index itself over HTTPS, trusting the
  compiled-in root certificates only (not `SSL_CERT_FILE` or
  `C:\ProgramData\OTW\ca-certificates.crt`), and reads the version list and
  manifest through it, each checked against the hash the step before gives.
  The installer and its command line come from that manifest.
- It copies each installer from DOWNLOADS (or downloads it again when it
  is not there) into a new folder in `%SystemRoot%\Temp` made with a DACL
  for SYSTEM and Administrators only, checks the copy's SHA-256 against
  the manifest's and runs only a copy that matches. One that does not is
  deleted and its update fails ("The installer was changed").
- The results file must be new (nothing there is written through).

## The graphical App Center

`app-center-gui.exe` is the same thing as a window: a search box, a list
of apps (popular ones before anything is typed), and a details panel with
the description, licence, homepage, versions and the installer that would
be chosen and why. **Download** fetches it in the background with a
progress bar (size, speed, time left), checks its SHA-256 and saves it to
the Downloads folder (`FOLDERID_Downloads`, else `C:\My Documents\Downloads`);
then **Run installer** and **Show in folder** appear. The look follows
OTW's shell: dark, flat, one blue accent.

Keys: typing searches (after a short pause; Enter searches at once), Up,
Down, Page Up/Down and Ctrl+Home/End move through the list, Esc clears the
search, F5 updates the index, Ctrl+V pastes.

The **Updates** page (the switch next to the search box, or Ctrl+Tab;
Ctrl+1, Ctrl+2 and Ctrl+3 pick a page) lists the installed programs that have a
newer version: each with its icon (its uninstall entry's `DisplayIcon`, else
a letter tile), name, publisher, installed and new version and download
size, and **Update**, **Skip this version** / **Don't skip** and **Pin** /
**Unpin**. **Update all** updates every one that is not skipped or pinned.
It checks when the App Center starts (the tab shows how many) and after
every batch. While updating, each program shows where it is (waiting,
getting ready, downloading with a progress bar, checking the download,
waiting for permission, installing, updated) and the page shows "Updating
1 of 3"; **Cancel** stops what has not started installing. A failure says
in plain words what happened and what to do, with **Retry**. Everything
runs on worker threads, so the window never stops answering. A program
whose installer cannot run unattended says so up front, and Update all
leaves it alone.

On the Updates page Tab and Shift+Tab move through the buttons (with a
focus ring), Up and Down move to the same button of the program above or
below, Enter or Space presses it, Ctrl+U updates all, F5 checks again and
Esc goes back. The status bar reads out the focused control in full ("Update,
button. Notepad++, by Notepad++ Team. Installed version 8.9.8, new version
8.9.9.1, download 6.1 MiB."), the text a screen reader would be given.

The **Installed** page lists every installed program, the same list as
OTW's Settings → Apps (both read it with `crates/installed-programs`: the
uninstall keys of the machine's two registry views and the user's, without
system components and updates): name, publisher, version, whether it is
installed for everyone or for the user, and its package where the App
Center can tell (the ones it installed say so). **Uninstall** asks first on
the program's row, saying what will happen: removed without questions (its
`QuietUninstallString`, or `msiexec /x {product code} /quiet` for a Windows
Installer product), or its own uninstaller opening (its
`UninstallString`), and that Windows asks an administrator for a program
installed for everyone (only then is the uninstaller elevated; the user's
own are not). The command is read from the registry again just before it
runs. The row then shows the uninstaller running and the check that the
program is gone, and what came of it: an NSIS uninstaller's first copy
exits at once, so the App Center waits for the program's key to go (up to
two minutes) and never calls a program that is still listed uninstalled;
Windows Installer's "cancelled", "another installation is running" and
failures say so, with **Try again**. What the App Center recorded of the
program is forgotten (and of programs uninstalled elsewhere, when the list
is read again), and the Updates page looks again. One uninstalls at a time,
and not while updates install. Tab, Up/Down, Enter, F5 (refresh) and Esc
work as on the Updates page.

It is raw Win32 through `windows-sys`, using only classic USER32/GDI32
calls that OTW implements: one custom-painted, double-buffered window
(`CreateCompatibleDC`/`BitBlt`, `FillRect`, `RoundRect`, `Ellipse`,
`TextOutW`, `GetTextExtentPoint32W`), timers, and `PostMessageW` from
worker threads. Text wrapping, ellipsis, the search box's editing and caret
are done in Rust rather than by `DrawText` or an EDIT control. Opening
files uses `ShellExecuteW`. On other systems the binary just says that it
needs Windows.

All the state and what is shown lives in the library's `ui` module, which
has no Win32 in it and is unit-tested on Linux; the binary
(`src/bin/app-center-gui/`) only paints it and feeds it input.

## Repositories

Programs come from repositories (#1803): OTW's own catalogue (on; its
programs say which OTW they were checked on, #1804; built from
`catalogue/`, [docs/app-catalogue.md](../../docs/app-catalogue.md)),
winget's community catalogue (off by default; `repo enable community`,
`--community` or `--source URL`) and added ones in OTW's signed format. The
format, the trust model and publishing one:
[docs/app-center.md](../../docs/app-center.md). OTW's catalogue is published at
`https://bkielbasa.github.io/otw/apps` (its address and key are
`PUBLISHED_URL` and `PUBLISHED_KEY` in `src/repos.rs`). A development build
reads a test catalogue when built with `OTW_CATALOGUE_URL` and `OTW_CATALOGUE_KEY`.

```
app-center repo list
app-center repo add <address> <name> [--key HEX]
app-center repo remove|enable|disable <name or address>
app-center install <id> --repo <name>
```

## Where the data comes from

winget's default source, `winget`, is a static file tree on
`https://cdn.winget.microsoft.com/cache`. App Center reads the same files the
winget client reads (the "source2" format, index schema 2.x):

| File | What it is |
|------|------------|
| `source2.msix` (≈4 MB) | An MSIX package, i.e. a ZIP64 archive. `Public/index.db` inside is an SQLite database (≈9 MB) with one row per package: id, name, moniker, latest version, and the SHA-256 of its version list; plus tags, commands, product codes, normalized names and publishers. |
| `packages/<id>/<first 8 hex digits of that hash>/versionData.mszyml` | The package's versions, as YAML compressed with the Windows Compression API's MSZIP format. Each entry has the version, the path of its manifest (`rP`) and the manifest's SHA-256 (`s256H`). |
| `manifests/<letter>/<publisher>/<package>/<version>/<hash>` | The merged YAML manifest of one version: metadata plus the `Installers` list with `InstallerUrl`, `InstallerSha256`, `Architecture` and `InstallerType`. |

So a search is local (the index is cached for a day in `APP_CENTER_CACHE`,
`%LOCALAPPDATA%\AppCenter` or `~/.cache/app-center`), and `show`/`download`
cost two small requests (≈1 KB and ≈5 KB) before the installer itself.

The chain of hashes is checked end to end: the version list must match the
hash in the index, the manifest the hash in the version list, and the
installer the `InstallerSha256` in the manifest. An installer is written as
`<name>.part` and renamed only after its hash matched; on a mismatch it is
deleted. An installer without a hash is not downloaded.

### Alternatives considered

* **The older `source.msix` (index schema 1.x).** Also an SQLite database,
  but it holds every version of every package in normalized tables
  (the package is ≈22 MB against ≈4 MB for source2). source2 is
  smaller, is what current winget uses, and gives a hash per manifest.
* **Reading `microsoft/winget-pkgs` on GitHub** (raw.githubusercontent.com
  for manifests, the API or a clone for listing). Manifests there are split
  into three or more files per version, listing the repository needs the
  GitHub API (60 requests an hour without a token) or a clone of a
  repository with hundreds of thousands of files, and there is no search
  index. It is the fallback if the CDN format changes.
* **A winget REST source** (the protocol private sources use). The
  community repository does not offer one.

### Trade-offs

* The source2 layout and the `.mszyml` container are not documented by
  Microsoft; they were worked out from the files themselves and match what
  the open-source winget client does. If Microsoft changes them, the
  readers in `src/mszip.rs` and `src/index.rs` fail with a clear error
  (`index schema version ... is not supported`, `bad MSZIP header`).
* The signature of `source2.msix` is not checked; trust rests on HTTPS to
  `cdn.winget.microsoft.com` and the hash chain above.
* Only the default locale of a manifest is shown, and the index has no
  descriptions, so search uses ids, names, monikers, tags and commands.

## Choosing an installer

A manifest usually lists several installers. They are grouped by what OTW
can run, and the group decides first:

1. **runs directly**: `nullsoft`, `inno`, `exe`, `burn`, `portable`, and
   `zip` archives holding one of those;
2. **Windows Installer**: `msi`, `wix`, which OTW's msiexec installs;
3. **packaged apps**: `msix`, `appx`, `msstore`, `pwa`, `font` and zips of
   them. These need the Windows app deployment stack and are skipped unless
   `--any-type` is given.

Then the architecture: the requested one (default x64), then one that runs
on it (x86 on x64), then neutral; arm and arm64 builds are never chosen for
x86 or x64. Then the type (an NSIS or Inno Setup installer before a generic
exe, before a portable exe, before a zip), then a matching or missing
locale, then the manifest's order. `show` marks the chosen installer and
`download` prints why it was chosen.

## Layout

The library (`src/lib.rs`) does all the work; `src/main.rs` is a thin CLI
and `src/bin/app-center-gui/` a thin Win32 front end.

| Module | |
|--------|---|
| `source` | the source's URLs, the `Fetch` trait (HTTP or a fake), index caching |
| `zip` | minimal ZIP/ZIP64 reader for `source2.msix`, and unpacking zip installers |
| `nested`, `portable` | zip installers with an installer inside; updating winget's portable programs in place |
| `sqlite` | minimal read-only SQLite file-format reader (tables, WITHOUT ROWID tables, overflow pages) |
| `index` | packages, tags and commands from `index.db` |
| `mszip` | `.mszyml` (Compression API MSZIP buffer) decompression |
| `manifest` | version lists and merged manifests |
| `version` | winget's version ordering |
| `search` | ranking packages against a query |
| `select` | installer selection |
| `download`, `hash` | streaming download with SHA-256 verification, cancellable |
| `details` | a package's manifest, versions and chosen installer in one owned value |
| `upgrade`, `normalize` | installed programs matched to packages, updates, silent installs, the App Center's state |
| `updater`, `batch` | updating several programs: download all, then one elevation request for those that need it; the elevated helper: its plan of package names, its own index and checked copies |
| `uninstall` | the Installed page's list (installed programs and their packages) and uninstalling: the registered command, elevation for everyone's, waiting for the key to go |
| `winsys` | (Windows) the uninstall registry, running installers and uninstallers, the elevated batch helper |
| `cli` | argument parsing |
| `ui::app` | the GUI's state machine: input and worker events in, effects and view models out |
| `ui::updates` | the Updates page: each program's phase, Update / Update all, skip and pin, keyboard focus and what a screen reader would be told |
| `ui::installed` | the Installed page: the list, Uninstall asked first, each program's phase and outcome, keyboard focus |
| `ui::layout`, `ui::scroll`, `ui::geom` | window layout, list selection and scrolling, hit testing |
| `ui::text_input`, `ui::format`, `ui::theme` | the search box, user-facing text (progress, errors, wrapping), colours and fonts |

## Dependencies

All pure Rust except `ring` (rustls' crypto, which has C and assembly):
`ureq` with `rustls` and the compiled-in Mozilla root store (`webpki-roots`;
no OpenSSL, no reliance on an OS certificate store, which OTW does not
have), `miniz_oxide` (deflate), `sha2` and `yaml-rust2`. SQLite and ZIP are
read by small modules in this crate instead of `rusqlite` (bundled C SQLite)
and `zip`, to keep cross-compiling for Windows free of a C toolchain except
for ring.

## Building and testing

```
cargo build --release
cargo test                    # offline, uses tests/fixtures
cargo test -- --ignored       # also the tests that use the real CDN
```

The crate has its own `[workspace]` so it is not part of the `otw-vm`
package in the repository root: `cargo test` at the root does not run its
tests. `make test`, CI and the per-batch check run them with
`scripts/test-app-center.sh` (the same `cargo test`, from anywhere).

`tests/fixtures/` holds real files from the CDN (7-Zip's version list;
manifests of 7-Zip, Notepad++, Rustup and Windows Terminal), a cut-down
`index.db` made by `make_index_db.sh` (512-byte pages and synthetic rows, so
that the tables are multi-level B-trees and one row uses overflow pages),
and small ZIP/MSZIP files made by `make_small_fixtures.py`.

### Windows

The goal is to run App Center inside OTW. It builds for
`x86_64-pc-windows-gnullvm` with llvm-mingw (`ring` needs its C compiler):

```
CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER=x86_64-w64-mingw32-clang \
CC_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang \
AR_x86_64_pc_windows_gnullvm=llvm-ar \
cargo build --release --target x86_64-pc-windows-gnullvm
```

which gives `app-center.exe` and `app-center-gui.exe`. The code has no
Unix-only parts (the cache directory uses `%LOCALAPPDATA%` on Windows).
