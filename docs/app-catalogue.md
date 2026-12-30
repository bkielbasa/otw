# OTW's application catalogue

The App Center's default source is **OTW's catalogue** (#1804): a short,
signed list of programs someone has seen working on OTW, each downloaded
from its maker. winget's community catalogue is still there but off by
default (App Center > Repositories), and will be removed later. The
repository format, the trust model and how the App Center reads it are in
[app-center.md](app-center.md); this page is about what goes into OTW's
catalogue and how it is published.

```mermaid
flowchart LR
  src["catalogue/programs/*.toml<br/>(OTW's words, status)"] --> build
  winget["winget-pkgs manifests<br/>(MIT)"] -- "refresh --verify" --> lock["catalogue/catalogue.lock.json<br/>(versions, URLs, SHA-256, checked)"]
  lock --> build["catalogue.py build"]
  build --> tree["index.json (unsigned)"]
  tree -- "catalogue.py sign<br/>(owner, release key)" --> pub["index.json + index.sig + otw-apps.json"]
  pub -- "GitHub Pages" --> ac["App Center"]
```

## What is in it

One TOML file per program in `catalogue/programs/`:

| Field | |
|---|---|
| `id` | The App Center's id: the winget id, so a program installed either way is the same one (`Mozilla.Firefox`). |
| `name`, `publisher` | As the App Center lists it. |
| `description` | OTW's own words, not the maker's marketing text: first line the summary, then a line or two. At most 4000 characters. |
| `homepage`, `license` | `https://` only; the licence as an SPDX expression or a few words. |
| `tags` | Optional words for search. |
| `upstream` | The winget package it is refreshed from. |
| `architectures` | Which of `x64`, `x86`, `arm64` to take, in order of preference; only those someone checked. |
| `kind` | The installer kind taken: `exe` (with silent switches), `inno`, `nullsoft`, `msi`, `zip` (portable) or `portable`. winget's `wix` is `msi`, `burn` is `exe`. |
| `locale`, `scope` | Optional, when the manifest has several installers of that kind for an architecture. |
| `silent` | Optional switches instead of the manifest's. |
| `status` | `works`, `works-with-notes` or `untested`. |
| `checked_on` | The OTW version it was last seen working on (`0.5`); needed unless `untested`. |
| `notes` | Shown in the details; needed for `works-with-notes`. At most 600 characters. |
| `evidence` | For reviewers, not published: what showed it works (a test, an issue). Needed unless `untested`. |

The App Center shows the status: "checked on OTW 0.5" (or "not tested on
OTW") beside each result, and "On OTW", "Checked on" and "Notes" in the
details ([app-center.md](app-center.md#the-format), the `otw` object).

### How a program gets in

The bar is evidence that it works on OTW, not that it is popular:

- **works**: it installs from the catalogue's installer kind and does its
  main job on that OTW version, shown by one of: one of the pre-release
  program tests (`make test-release`), a closed issue whose run shows it
  (install and use, with the OTW version), or a program request whose
  report a maintainer has seen again. `evidence` names it.
- **works-with-notes**: the same, with something a user should know first
  (slow, a feature missing, a step needed). The notes say what.
- **untested**: listed so it can be tried. The App Center says "Listed, not
  tested on OTW" in plain words; use it rarely.

Only programs whose maker offers the installer to anyone; OTW links to the
maker's own download address (the manifest's) and hosts nothing. A
manifest whose installer is on a third-party download site is not taken.

Asking for one: a **Program request** issue
(`.github/ISSUE_TEMPLATE/program-request.yml`) says the program, its
winget id and, if tried, what happened on which OTW.

### The programs now

| Program | Status | Evidence |
|---|---|---|
| Firefox (x64, x86) | works, 0.5 | `tests/firefox_setup.rs`, `tests/firefox_start.rs`, `tests/firefox32_start.rs` |
| VLC media player (x64) | works, 0.5 | `tests/vlc_play.rs` (vlc-3.0.24-win64.exe) |
| LibreOffice (x64 MSI) | works with notes, 0.5 | `tests/libreoffice_setup.rs` (the 26.8.3 MSI) |
| Notepad++ (x86) | works, 0.5 | `tests/notepadpp_unicode.rs` (npp.8.9.9.1.Installer.exe) |
| 7-Zip (x64) | untested | none yet (#613 dropped its VM check) |
| PhotoCraft (x64 MSI) | works with notes, 0.6 | #2010 (photocraft-0.24.6: installs, new document, brush stroke, a PNG opened and inverted; slow) |
| EffectCraft (x64 MSI) | works with notes, 0.6 | #2010 (effectcraft-0.27.0: installs, new composition, a solid on its timeline; slow, #2140) |
| LightCraft (x64 MSI) | works with notes, 0.6 | #2010 (lightcraft-0.23.0: installs, a sample photo rendered on the processor in minutes; slow, #2140) |
| WordCraft (x64 MSI) | works with notes, 0.6 | #2010 (wordcraft-0.21.0: installs, blank document, typing; slow) |
| GridCraft (x64 MSI) | works with notes, 0.6 | #2010 (gridcraft-0.20.0: installs, a number typed into a cell; slow) |
| MaterialCraft (x64 MSI) | works with notes, 0.6 | #2010 (materialcraft-0.5.0: installs, new graph, a node added; slow) |
| VectorCraft (x64 MSI) | works with notes, 0.6 | #2010 (vectorcraft-0.27.0: installs, new Letter document, a rectangle drawn; slow) |
| DesignCraft (x64 MSI) | works with notes, 0.6 | #2010 (designcraft-0.23.0: installs, new Letter document, a rectangle drawn; slow) |
| PdfCraft (x64 MSI) | works with notes, 0.6 | #2010 (pdfcraft-0.23.2: installs, blank PDF, a freehand line and a comment; slow) |
| ArtCraft's other Craft programs (x64 MSIs): FigCraft, TextureCraft, DeckCraft, CADCraft, SoundCraft, FilmCraft, Craft Anything | untested | #2010: what each does on OTW today is in its notes (TextureCraft's dialog buttons do not take clicks yet, #2140; five need Direct3D 12, #2050) |

ArtCraft publishes each Craft program with its own MSI on its GitHub
releases (`storytold/<name>`) and its own winget manifest
(`ArtCraft.<Name>`); none needs the ArtCraft Launcher to install. AniCraft,
StencilCraft and FontCraft have releases but no winget manifest yet, so
the catalogue cannot take them (#2039). The ArtCraft desktop app (a Tauri
program on WebView2, a front end for online AI image and video services)
is not listed.

Not listed: ILSpy (works as its self-contained zip in `tests/dotnet_ilspy.rs`,
but winget offers only the MSI that needs the .NET 8 Desktop Runtime);
IrfanView (seen running, #653, but its manifest's installers are on a
third-party download site).

### Get started's picks

The shell's Get started window (#2439, shown once after a user's first
sign-in; later from the Menu's All programs and Settings > About) offers
one program for each of six kinds. Which id fills which kind is the table
`src/shell/get_started/picks.rs`; a kind whose ids the catalogue does not
list has no row, so a pick shows only once its program is published here:

| Kind | Id |
|---|---|
| Web browser | `Mozilla.Firefox` |
| Mail | `Mozilla.Thunderbird` (not in the catalogue yet) |
| Office | `TheDocumentFoundation.LibreOffice` |
| Media player | `VideoLAN.VLC` |
| Archiver | `7zip.7zip` |
| Text editor | `Notepad++.Notepad++` |

The window asks and installs through the App Center, started out of sight
as `app-center-gui --starter` (`apps/app-center/src/starter.rs`): the same
signature and SHA-256 checks, elevation and record as `app-center install`.

### The Components page

The same window has a second page (#3051), shown once after a user's first
sign-in before the programs, and later from Get started's "Components..."
button and Settings > About: the runtimes many programs need, to install in
advance instead of when a program fails to start.

| Row (id) | Ticked at first | Downloaded from | Found installed by |
|---|---|---|---|
| Visual C++ Redistributable x64 (`vcredist-x64`) | yes | `aka.ms/vc14/vc_redist.x64.exe` | `Version` under `...\VisualStudio\14.0\VC\Runtimes\x64` |
| Visual C++ Redistributable x86 (`vcredist-x86`) | yes | `aka.ms/vc14/vc_redist.x86.exe` | the same, `x86` |
| .NET Desktop Runtime 10, x64 (`dotnet-desktop`) | no | `aka.ms/dotnet/10.0/windowsdesktop-runtime-win-x64.exe` | a `10.*` folder in `Program Files\dotnet\shared\Microsoft.WindowsDesktop.App` |
| Edge WebView2 Runtime (`webview2`) | no | the Evergreen Bootstrapper's `go.microsoft.com` link | `pv` under `...\EdgeUpdate\Clients\{F3017226-...}` |
| Firefox (`firefox`) | no | `download.mozilla.org` (latest release, win64, en-US) | `CurrentVersion` under `SOFTWARE\Mozilla\Mozilla Firefox` |

The table is `COMPONENTS` in `apps/app-center/src/components.rs`; the page
(`src/shell/get_started/components/`) only shows what the App Center's
helper (`app-center-gui --components`) lists. OTW ships none of the files:
each is fetched on the user's machine, after Install was pressed on a page
that shows where it comes from and its publisher's terms, and nothing is
kept afterwards.

These addresses are the publishers' permanent links, whose content changes
with every update, so they cannot be pinned by a SHA-256 in the catalogue.
The check is the file's Authenticode signature instead: a good chain to a
root OTW trusts for code signing, and the publisher's name as the signer.

```mermaid
sequenceDiagram
  participant S as Shell (the page)
  participant H as app-center-gui --components (the user's)
  participant E as app-center-gui --run-components (elevated)
  participant P as Publisher's site
  S->>H: look
  H-->>S: rows, what is installed, free room (no network)
  S->>H: install id... (Install pressed)
  H->>E: one request for an administrator's rights, ids only
  loop each component
    E->>P: its own table's address
    P-->>E: the installer, into a folder only administrators can write
    E->>E: open it (nobody can write, rename or delete it), check the signature of that held file
    E->>E: run it with the publisher's silent options, then delete it
    E-->>H: downloading / checking / installed / failed / refused
    H-->>S: status file
  end
```

A file that fails the check is deleted and never run. Cancel (the page
writes the run's number to `<status file>.cancel`) stops a download at
once, lets an installer that is running end, and starts no more. Nothing
is kept between runs: after a cancel, a failure or a power cut the next
look shows what is missing and Install fetches it again.

Trying it without the publishers' sites: an administrator sets the text
value `Source` under `HKEY_LOCAL_MACHINE\SOFTWARE\OTW\Components` to a
local server's address; each file is then asked for as
`<address>/<file name>` (`vc_redist.x64.exe`, `vc_redist.x86.exe`,
`windowsdesktop-runtime-win-x64.exe`, `MicrosoftEdgeWebview2Setup.exe`,
`firefox-setup.exe`). The signature check is the same, so only the
publishers' real installers pass.

Another part of OTW opens the page with one row ticked through
`Shell::open_components_with(id)` (a program that would not start for lack
of a runtime, #2969).

## Refreshing

```sh
python3 scripts/catalogue.py refresh            # newest versions; sizes from Content-Length; not verified
python3 scripts/catalogue.py refresh --verify   # and download every installer once, checking size and SHA-256
python3 scripts/catalogue.py refresh --only VideoLAN.VLC --verify
python3 scripts/catalogue.py check              # offline: the source files and the lock
python3 scripts/catalogue.py self-test          # offline: the script itself, then check
```

`refresh` reads the winget-pkgs repository at its current commit (recorded
in the lock): for each program one listing of its manifest folder through
GitHub's contents API and its newest `.installer.yaml` from
`raw.githubusercontent.com`, a second apart. `GITHUB_TOKEN`, if set, is
sent to GitHub only (an unauthenticated run makes about a dozen API
requests, well inside GitHub's 60 an hour). The newest version is taken;
a manifest with no installer of the program's kind for one of its
architectures, or two, fails the refresh with words, and nothing is
written. A hash from a manifest is not trusted on its own: `--verify`
streams every installer (at most `--max-bytes`, 3 GiB by default), checks
its size and SHA-256, and records when (`verified`); an installer at the
same address with the same hash stays verified in later refreshes. `build`
takes only verified installers.

A new upstream version is not tested on OTW by the refresh: `checked_on`
says which OTW the program was checked on, not which version of the
program. A release that breaks a program on OTW is held back by keeping
its old lock entry (do not refresh it) until it is fixed.

The lock is generated and reviewed like code: what changed is a version,
addresses and hashes, each traceable to the manifest it cites. Its data
comes from [winget-pkgs](https://github.com/microsoft/winget-pkgs) (MIT
licence, Copyright (c) Microsoft Corporation); the lock and the index say so
(`attribution`).

The **Catalogue** workflow (`.github/workflows/catalogue.yml`, run by hand
from Actions) runs `self-test`, `refresh --verify`, `check` and `build` on
a GitHub runner and uploads the unsigned `index.json` and the refreshed
lock as the artifact `otw-catalogue-unsigned`. It signs, pushes and opens
nothing.

## Publishing (the owner)

Hosted on the project's GitHub Pages site, beside the blog: the Pages
workflow builds `blog/` with Jekyll, which copies files without front
matter as they are, so the signed tree goes in **`blog/apps/`** and is
served at **`https://bkielbasa.github.io/otw/apps/`** (`index.json`,
`index.sig`, `otw-apps.json`). Over https, and signed, so a copy or a
mirror cannot change it.

Once, the release key (Ed25519, never in the repository, never printed):

```sh
mkdir -p ~/.local/share/otw-keys && chmod 700 ~/.local/share/otw-keys
(umask 077 && openssl genpkey -algorithm ed25519 -out ~/.local/share/otw-keys/otw-catalogue.pem)
```

Each time:

```sh
# 1. Refresh and verify: Actions > Catalogue > Run workflow, then
gh run download <run id> -n otw-catalogue-unsigned -D /tmp/otw-catalogue
cp /tmp/otw-catalogue/out-lock.json catalogue/catalogue.lock.json
#    (or locally: python3 scripts/catalogue.py refresh --verify)
git diff catalogue/                         # review versions, addresses, hashes
python3 scripts/catalogue.py check
git commit -m "build(catalogue): refresh" catalogue/

# 2. Build from the reviewed lock and sign it with the release key.
python3 scripts/catalogue.py build blog/apps
python3 scripts/catalogue.py sign blog/apps --key ~/.local/share/otw-keys/otw-catalogue.pem
#    prints "Public key: <64 hex digits>" and its fingerprint

# 3. Publish: the Pages workflow deploys blog/ on a push to master.
git add blog/apps/index.json blog/apps/index.sig blog/apps/otw-apps.json
git commit -m "build(catalogue): publish"
git push origin master

# 4. Check what is served is what was signed.
curl -sf https://bkielbasa.github.io/otw/apps/index.json | sha256sum; sha256sum blog/apps/index.json
```

The two constants in `apps/app-center/src/repos.rs` (`PUBLISHED_URL`,
`PUBLISHED_KEY`, behind `OTW_CATALOGUE_URL` and `OTW_CATALOGUE_KEY`) were
set when the catalogue was first published (#1804):

```rust
const PUBLISHED_URL: Option<&str> = Some("https://bkielbasa.github.io/otw/apps");
const PUBLISHED_KEY: Option<&str> = Some("22628bcb927fe3076bf0023e600390a34db71d0c655625c305c8997a06bae843");
```

A unit test checks that the committed `blog/apps/` files are accepted with
that key. A build given an empty pair would show "Not published yet".

The key does not change after that: an App Center checks every later index
with it. The serial is the later of the lock's refresh time and the last
commit of `catalogue/` (Unix seconds), so each publish is above the last;
`build --serial N` gives another (it must never go down, or App Centers
that saw the higher one refuse the index).

### A test catalogue

A development App Center can read another catalogue: the address and key
are taken at build time from `OTW_CATALOGUE_URL` and `OTW_CATALOGUE_KEY`
(empty is unset):

```sh
python3 scripts/catalogue.py build /tmp/cat --allow-unverified
HOME=/tmp/scratch-home scripts/dev-app-repo.sh key        # a scratch key
python3 scripts/catalogue.py sign /tmp/cat --key /tmp/scratch-home/.local/share/otw-keys/otw-dev-apps.pem
python3 -m http.server --directory /tmp/cat 8766 &
OTW_CATALOGUE_URL=http://127.0.0.1:8766 OTW_CATALOGUE_KEY=<public key> \
  cargo run --manifest-path apps/app-center/Cargo.toml --bin app-center -- search firefox
```

`scripts/catalogue.py sign` is `scripts/dev-app-repo.sh sign`: one signing
code for OTW's catalogue and a developer's repository.
