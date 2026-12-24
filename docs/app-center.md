# App Center repositories

The App Center finds programs in **repositories** (#1803), as a package
manager does. Settings for them are on the App Center's **Repositories**
page (the fourth tab; Ctrl+4 or Ctrl+R) and in `app-center repo ...` on the
command line.

| Repository | What it is | Default |
|---|---|---|
| **OTW catalogue** | OTW's own catalogue of programs checked on OTW, in the signed format below ([app-catalogue.md](app-catalogue.md): what is in it, how it is refreshed and published). Built in: switched off and on, never removed. Its address and key are constants (`OTW_CATALOGUE_URL`, `OTW_CATALOGUE_KEY` in `apps/app-center/src/repos.rs`, which a build given those variables takes instead, #1804); until it is published the page says "Not published yet" and nothing is fetched. | on |
| **Community catalogue (winget, not checked on OTW)** | winget's community catalogue (`https://cdn.winget.microsoft.com/cache`), read as before. Thousands of programs, none of them tried on OTW. Built in. | off |
| Added repositories | A name, a base address and an Ed25519 public key. Anyone can publish one from a static file server ([Publishing](#publishing-a-repository-in-five-commands)). | on when added |

Search, details, install, updates and uninstall go across every repository
switched on. Each result says which repository it is from (beside its
publisher; "Repository" in its details); the same id in two repositories is
listed twice, labelled. On Discover, Ctrl+Enter presses the selected app's
first button (Install for a repository's program, Download for one of the
community catalogue's). A program installed from a repository is recorded
with it (`state.tsv`: `installed<TAB>id<TAB>version<TAB>key<TAB>repository`)
and is updated **only from that repository**; a program installed another way
is never matched to an added repository's program by its name or product
code (a repository could otherwise claim another publisher's program).
Installing it again with `--repo` from another repository moves it there.

A repository that fails (it cannot be reached, its signature does not verify,
its index is older than the last one seen) costs only its own programs: its
row on the Repositories page says why, results show a quiet note in the status
bar, the others are used. One that cannot be reached is used from its last
good index (checked again) and says so. With nothing to list, the start page
says what to do (switch on the community catalogue, or add a repository).

The default changed with #1803/#1804: the community catalogue is off. A
command line that relies on it passes `--community` (or `--source URL`, which
switches it on for that run); `APP_CENTER_SOURCE` does the same for the
window. The pre-release program tests (`make test-release`) do not use the
App Center.

## The list

`C:\ProgramData\OTW\app-repositories.txt`, beside OTW's update repositories
(`update-repositories.txt`, [updates.md](updates.md#repositories)) and in the
same text form; only administrators and the system may change the folder
(#531):

```text
# The App Center's repositories (App Center > Repositories). Administrators change them there.
otw=on
community=off
repo=on 3c1e...64 hex digits... http://192.168.1.3:8766 Dev PC
```

A file that cannot be read whole counts as none: the built-in ones as they
start, and the page says so. On a computer that is not Windows (the tests, a
developer's machine) the list is `APP_CENTER_REPOS`, else
`~/.config/app-center/app-repositories.txt`; Windows takes no variable.

Adding, removing and switching a repository needs an administrator. The page
first shows what will change, with the name, the address and the key's whole
fingerprint, and asks to be sure; then the App Center starts itself elevated
(`--repo-change add|remove|on|off ...`; User Account Control asks), checks
every field again and writes the file. OTW's User Account Control screen does
not show a program's command line yet (#1807), so the App Center's own
confirmation is where the fingerprint is read. Declined, nothing changes and
the page says so.

## The format

Three files at a base address (any web server; `http://` is fine, see
[Trust](#trust)):

`<base>/otw-apps.json`, what the repository says about itself, for "Get key":

```json
{"name": "Dev PC", "key": "<the Ed25519 public key, 64 hex digits>"}
```

`<base>/index.json`, the programs, and `<base>/index.sig`, the 64-byte
Ed25519 signature of `index.json`'s exact bytes:

```json
{
  "format": 1,
  "serial": 7,
  "name": "Dev PC",
  "programs": [
    {
      "id": "Example.Tool",
      "name": "Example Tool",
      "publisher": "Example",
      "version": "1.2.0",
      "description": "First line is the summary.\nThe rest is shown below it.",
      "homepage": "https://example.test/tool",
      "license": "MIT",
      "tags": ["utility"],
      "icon": {"url": "icons/tool.png", "sha256": "<64 hex digits>"},
      "installers": [
        {"arch": "x64", "url": "files/tool-1.2.0.zip", "size": 123456,
         "sha256": "<64 hex digits>", "kind": "zip", "exe": "tool/tool.exe", "alias": "tool"},
        {"arch": "x86", "url": "https://cdn.example.test/tool-setup.exe", "size": 2345678,
         "sha256": "<64 hex digits>", "kind": "exe", "silent": "/quiet /norestart", "scope": "machine"}
      ],
      "uninstall": {"product_code": "ExampleTool", "display_name": "Example Tool",
                    "publisher": "Example", "display_version": "1.2.0"},
      "otw": {"status": "works-with-notes", "checked_on": "0.5", "notes": "Slow to start the first time."}
    }
  ]
}
```

- `format` is 1; an index of another format is refused with words (a newer
  App Center may read it). `serial` is a whole number the publisher raises
  with every index. Fields this App Center does not know are passed over;
  anything damaged (a field of the wrong type, a bad hash, an id twice, an
  address with `..`) refuses the whole index. At most 8 MiB, 5000 programs,
  16 installers a program; nested at most 32 deep.
- `id` and `version`: letters, digits and `. - _ +`.
- `url`: relative to the base address (no `..`, no leading `/`) or an
  absolute `http://`/`https://` address. `size` and `sha256` are required.
- `kind` maps onto the installers the App Center already runs: `exe` (needs
  `silent`, its switches for an unattended install), `inno`, `nullsoft`, `msi`
  (their own silent switches unless `silent` gives others), `zip` (a portable
  program: the archive is unpacked into
  `%LOCALAPPDATA%\Programs\AppCenter\<id>`, `exe` is the program in it, a
  shortcut goes in the user's Start menu and an uninstall entry under the
  user's `Uninstall` key, removed again by `app-center remove-portable`) and
  `portable` (a single exe, the same way). `scope` is `user` or `machine`;
  `machine` installs through the elevated helper, as winget packages do.
- `uninstall` says what the installed program writes in the uninstall
  registry (its key or MSI product code, the name, publisher and version),
  as a winget manifest's `ProductCode` and `AppsAndFeaturesEntries` do; it is
  how the program is found after it installed, for updates and uninstalling.
- `otw` (optional, added in #1804, still format 1: an older App Center
  passes it over) says how the program fared on OTW: `status` is `works`,
  `works-with-notes` or `untested`, `checked_on` the OTW version it was last
  seen working on, `notes` at most 600 characters. Results show "checked on
  OTW 0.5" (or "not tested on OTW") after the repository; the details show
  "On OTW", "Checked on" and "Notes"; `app-center show` prints them. A
  `status` this App Center does not know (a later one) is passed over with
  the object; an `otw` of the wrong type refuses the index like any other
  damage. OTW's catalogue gives it for every program; other repositories
  may.

The code: `apps/app-center/src/otw_repo.rs` (format, signature, rollback),
`repos.rs` (the list), `catalog.rs` (all repositories in one index),
`portable_install.rs`, `json.rs` (a strict JSON reader), `ui/repos.rs` (the
page), `bin/app-center-gui/window/repos.rs` (its painting and keys).

## Trust

What is checked, in this order:

1. **The index's signature, before anything in it is read**: Ed25519 (ring,
   the crypto rustls already brings) over the exact bytes of `index.json`,
   with the key the repository was added with. Not signed with that key
   (missing, truncated, another key, one byte changed): the repository is
   shown as refused with words and offers nothing; it is never half used.
2. **The serial**: an index whose `serial` is below the last one seen from
   that repository is refused ("an old copy may be being passed off as
   new"). The last serial and the last good index are kept per user in the
   App Center's cache folder (`repos\<16 hex digits>\`); a cleared cache
   forgets them.
3. **Each installer and icon** against the size and SHA-256 its signed entry
   gives, on the bytes downloaded, before it runs or shows: a download that
   grows past the size is stopped, one whose hash differs is deleted and
   nothing runs. An installer that needs an administrator is checked again
   by the elevated helper, which reads the administrators' list and fetches
   and verifies the index itself (it trusts nothing the unelevated App Center
   wrote).

Because everything is signed, an added repository may be plain `http://` (a
PC on the local network has no certificate); a redirect to another host is
followed and the hash still checked.

**What a signature promises:** the index (names, versions, addresses,
hashes) is the one the holder of the key published, and every installer is
the file that publisher listed. **What it does not:** that the publisher is
who they say, that the programs are safe or work on OTW, or that the key was
not stolen. The fingerprint is how you know the key is the publisher's:
compare it with what they gave you (another channel) before adding. Adding a
repository lets its publisher offer programs that run on this computer
(those of `scope: machine` with an administrator's rights, after the usual
prompt): add only repositories you trust. A publisher can stop updating or
remove a program; a replayed older index is refused only after a newer one
was seen.

## Publishing a repository in five commands

With `scripts/dev-app-repo.sh` (bash, python3, OpenSSL 3), on the computer
that serves it:

```sh
scripts/dev-app-repo.sh key                                    # once: ~/.local/share/otw-keys/otw-dev-apps.pem (mode 600)
scripts/dev-app-repo.sh add ~/apps-repo tool-1.2.0.zip --id Example.Tool --name "Example Tool" --version 1.2.0 --publisher Example
scripts/dev-app-repo.sh publish ~/apps-repo --name "Dev PC"    # index.json, index.sig, otw-apps.json; prints the fingerprint
scripts/dev-app-repo.sh serve ~/apps-repo                      # http://<this computer>:8766
```

and on the OTW machine, App Center → Repositories → "Add a repository...":
type a name, Tab, complete the address after `http://`
(`192.168.1.3:8766`), Tab to "Get key" and press Enter; compare the
fingerprint it shows with what `publish` printed; Add, confirm, agree in User
Account Control. Or on its command line:
`app-center repo add http://192.168.1.3:8766 Dev PC` (prints the key and its
fingerprint) and then the same with `--key <64 hex digits>`.

`add` takes `--kind`, `--silent`, `--exe`, `--alias`, `--arch`,
`--description`, `--homepage`, `--license` and `--product-code` too; the kind
comes from the file's name when not given (`.zip`: portable, its first
`.exe`). Run `publish` after every `add`: it raises the serial. `sign DIR
[--key PEM]` signs an `index.json` made another way (OTW's catalogue,
[app-catalogue.md](app-catalogue.md)). `self-test` checks the script in a
scratch folder with a scratch HOME.
