---
title: "A build of master that wanted to \"update\" to an older release"
date: 2026-12-01
issue: [98]
tags: [kernel, testing, boot]
description: "An OTW image built from master offered to install v0.2.0, a release it was already ahead of. The kernel only knew its version when the release workflow told it; every other build called itself 0.1.0. Now every build knows what it is, from git describe, and SemVer build metadata keeps a development build from being offered the release it came from."
---

OTW updates its own kernel from GitHub releases. Two minutes after
someone logs on (and daily after that), it downloads the latest release's signed manifest, compares
each part's version with what is installed and, when something is newer,
shows a notice: *Updates are ready — OTW 0.2.0. Click to install.*

An image built from master showed exactly that notice. Master was 39
commits *ahead* of v0.2.0, so "installing" v0.2.0 would have gone back in
time.

## Where the version comes from

The kernel's version was a constant:

```rust
pub const VERSION: &str = match option_env!("OTW_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};
```

The release workflow builds the kernel with `OTW_VERSION` set from the
tag (`v0.2.0` → `0.2.0`). Nobody bumps `version` in `Cargo.toml`, which
has said `0.1.0` since the first commit. So every build that is not the
release workflow's — `make os`, a developer's image, a CI build of master —
was "0.1.0", and every release since looks newer to it.

```mermaid
sequenceDiagram
    participant K as Kernel built from master<br/>VERSION = "0.1.0"
    participant G as GitHub releases
    K->>G: latest/download/otw-update.json (+ .sig)
    G-->>K: kernel 0.2.0 (signed)
    Note over K: 0.2.0 > 0.1.0
    K->>K: toast "Updates are ready — OTW 0.2.0"
```

The comparison was right; the input was wrong. A build that isn't a
release must not pretend to be one.

## Every build says what it is

The crate now has a `build.rs` that sets the version for every build:

- `OTW_VERSION` set (the release workflow): that, as before — `0.2.0`.
- Otherwise `git describe --tags --long --match 'v[0-9]*'`, which names the
  last release tag, the commits since and the commit:
  `v0.2.0-39-gf90ba00` becomes **`0.2.0+dev.39.gf90ba00`**.
- No git or no tags (a source tarball): `0.1.0+dev`.

The `+...` part is SemVer *build metadata*. SemVer says it is ignored when
ordering versions, and OTW's comparison already dropped it. That is
exactly the meaning wanted: a development build *counts as the release it
was made from*. It is not older than v0.2.0 (which a pre-release such as
`0.2.0-dev.39` would be, and would be offered v0.2.0 again), and it is not
newer than v0.2.1.

```mermaid
flowchart LR
    A["0.1.0"] --> B["0.2.0 = 0.2.0+dev.39.gf90ba00"] --> C["0.2.1 / 0.3.0-rc.1"]
    style B fill:#dfd
```

The build script re-runs when `HEAD`, the branch it points to or the tags
change, so the version follows commits without a clean build. The parsing
of `git describe` lives in one small file, `src/update/describe.rs`, that
uses only `core`: `build.rs` includes it with `#[path]`, and the library
compiles the same file, so its unit tests cover what the build script runs.

## What the updater does with it

`check::offers` asks `version::is_offered(offered, installed, explicit)`:

| installed | v0.2.0 offered? | v0.3.0 offered? |
|---|---|---|
| `0.1.0` (an old release) | yes | yes |
| `0.2.0` | no | yes |
| `0.2.0+dev.39.gf90ba00` | **no** | yes |
| `0.1.0+dev` (does not know its release) | only when asked in Settings | only when asked |

The last row is the honest answer for a build that cannot know where it
stands: it never offers anything by itself, but the *Check for updates*
button in Settings still lists the release, since someone asking may want
to go back to it.

The release workflow, run by hand (not for a release), now names its
build the same way instead of `0.1.0-dev.<run number>` (a pre-release of
0.1.0, older than everything), and checks out the history and tags it
needs for that (`fetch-depth: 0`).

## What it teaches

- A version that comes from an environment variable only some builds set
  is a version most builds get wrong. Make the build itself say what it
  is, and make the fallback say *I am not a release*.
- SemVer's two suffixes mean different things. `-dev` (a pre-release)
  sorts *before* the release; `+dev` (build metadata) does not sort at all.
  For "made after release X", only the second is right.
