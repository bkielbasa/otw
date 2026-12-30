# Working on OTW

OTW is an operating system in Rust that runs unmodified Windows programs. It
boots by itself, with no other system underneath. The goal is that real
Windows programs work; everything else comes after that. `README.md` says
what it has and how to build and run it.

## Where things are

| Path | What |
|---|---|
| `baremetal/` | the kernel: boot, drivers, scheduler, the desktop's loop; a Cargo workspace of its own |
| `crates/otw-kernel` | the kernel's logic that can be tested on a host; the emulated CPU of the headless runner |
| `crates/otw-win32-core` | the Win32 API: kernel32, ntdll, user32, gdi32, the C runtimes, the loader |
| `crates/otw-win32-*` | other DLL families: common controls, Direct3D/OpenGL, COM, shell, crypto, network, MSI, audio, DirectWrite |
| `crates/otw-x86emu` | the x86 interpreter used on ARM64 |
| `src/` | the `otw-vm` crate: the shell and Settings, and the headless runner |
| `apps/app-center` | the App Center; a Cargo workspace of its own |
| `scripts/windows-oracle` | probes that measure what real Windows does, with notes |
| `docs/` | designs, one file per subject |

Find code with these instead of paging through files, then read the one unit
you need whole:

```sh
python3 scripts/code-map.py PATH_OR_CRATE   # a file's items as line ranges, and its tests
python3 scripts/code-map.py --find NAME
python3 scripts/code-map.py --issue N
```

## Picking work

- Work is in GitHub issues, planned by milestone. The next release comes
  first; new features go to the milestone after it.
- Compatibility first: a bug that stops a real program goes before exactness
  nobody notices.
- Until v0.6.0 is released, do not survey or test programs nobody has tried
  yet. Finish the open v0.6.0 issues, with the programs they name.
- An issue labelled `in-progress` is being worked on: leave it alone. Look
  for an open pull request that already fixes the issue, too. Add the label
  when you start, and take it off when you close the issue or stop.
- Keep to the issue. File anything else you find as a new issue, with label
  `bug`, or `compatibility` and a `compat(...)` title for a missing Windows
  function.
- One issue at a time per agent. Independent issues can go to several agents,
  each in its own git worktree.

## Branches and commits

- The default branch is `master`. Work on a branch and open a pull request:
  changes are collected in batches, and each batch is checked as a whole.
- Conventional Commits, naming the issue: `fix(user32): ... (#1234)`. Issue
  and pull request titles have the same form.
- No co-author or attribution trailers.
- Each commit builds by itself.
- Close an issue only once its fix is on `master`.
- Never use a bare `git stash`: worktrees share it.
- Tag or publish a release only when the maintainer asks.

## Code

- No Rust file over 3,000 lines; a test checks it. Put new code in new files.
- Ask before adding a crate, a font or any third-party binary.
- Unknown Windows behaviour is measured, not guessed. Look in
  `scripts/windows-oracle/notes/` first (`index.py WORD` searches them); the
  `README.md` there says how to run a probe on a GitHub Actions Windows
  runner. Measure on a throwaway `ci-NNN` branch, and delete it afterwards.
- When a DLL's exports change, run
  `python3 scripts/api-inventory.py own-exports` and commit the generated
  file.

## Tests

- Write unit tests for as many things as possible. They are quick: no clocks,
  no sleeps, no virtual machine, no real program. Put them in files of their
  own.
- Make it work with the real program first, by hand (a VM, or
  `otw-vm --run`). Then pin each behaviour the program needed with small unit
  tests of OTW's code alone.
- Do not add tests that run a real program (`#[ignore]`). Eight stay as the
  pre-release check (`make test-release`) and get no new siblings. They skip,
  and still say `ok`, when their program is not there.

While working, run only the tests of what you change:

```sh
scripts/cargo.sh test -p otw-win32-core --lib MODULE::
```

Before handing work over, after the last edit:

```sh
scripts/cargo.sh check --workspace --tests
scripts/cargo.sh test -p CRATE --lib      # each changed crate, whole
scripts/cargo.sh test -p otw-vm           # when src/ or baremetal/ changed
scripts/test-app-center.sh                # when apps/app-center changed
(cd baremetal && cargo check --release --target x86_64-unknown-uefi)
(cd baremetal && cargo check --release --target aarch64-unknown-uefi)
python3 scripts/module-deps.py --root . --check
python3 scripts/arg-counts.py --check
python3 scripts/high-pointer-guard.py
python3 scripts/api-inventory.py own-exports --check
python3 scripts/windows-oracle/index.py --check
```

The kernel checks must give no warnings. Use `scripts/cargo.sh` instead of
plain `cargo` outside `baremetal/`: it finds libclang and CMake.

Say plainly what was not tested or not proven.

## Virtual machines

- `target/os/otw.img` is the maintainer's own disk: never boot, change or
  delete it for a test. Build and boot another image:

  ```sh
  OS_IMAGE=$PWD/target/os/test.img make image
  OS_IMAGE=$PWD/target/os/test.img VM_PIDFILE=$PWD/target/os/test.pid \
    VM_QMP=$PWD/target/os/test.qmp VM_DISPLAY=none make os
  ```

- Stop only the VM you started, through its QMP socket (`quit`) or its
  pidfile. Never `pkill qemu`.
- OTW's log is on the serial port (`VM_SERIAL=FILE`). `OTW_PROFILE=1` when
  the image is built adds timings, and `OTW_KERNEL_ENV=NAME=value,...` sets
  tracing variables such as `OTW_TRACE_INPUT=1`.

## Legal and safety limits

- No reverse engineering: no disassembly, decompilation or `strings` of
  Microsoft's or any other vendor's files. Watch behaviour from the outside.
- Never download, commit or upload Microsoft's DLLs. Tables measured on or
  derived from Windows are fine with attribution, holding numbers and codes,
  not Microsoft's wording.
- No Wine code: do not open its sources to write OTW's, and copy or
  paraphrase nothing from it. Only the output of its tests is used
  (`docs/wine-tests.md`).
- Get installers only from the maker's own site or official GitHub releases.
  Never commit them, and never work around a site's bot protection.
- Programs under test get no real accounts or passwords. Refuse their crash
  reports, telemetry and update checks.
- The repository is public: no secrets, signing keys, personal paths, host
  names or user names in code, issues or commits.

## Blog

`blog/` gets a post only when a finding is useful to someone outside OTW: a
surprising root cause, how a real program or system behaves, a debugging
technique that worked. OTW's own refactors and progress are not posts. One
file per finding, `YYYY-MM-DD-short-slug.md`, with `title`, `date`, `issue`,
`tags` (reuse existing ones) and `description` in the front matter. Lead with
the general problem, show the evidence, and include at least one Mermaid
diagram. Commit it with the work it describes: `docs(blog): ...`.
