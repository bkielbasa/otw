# Wine's conformance tests on OTW

Wine's conformance tests check, DLL by DLL, what Windows does; they pass
on Windows. Run on OTW they list, for every DLL at once, where OTW behaves
differently (#2229). They are a by-hand triage tool: not part of the unit
tests, `verify.sh`, the pre-release tests or CI.

## Conditions

* Wine's sources come only from `gitlab.winehq.org`, by a plain `git clone`
  of a release tag; the tag and commit built are recorded in
  `~/wine-tests/COMMIT`.
* Wine's sources and the built test executables never enter the OTW
  repository, an OTW image, CI or OTW's tests. They live in one folder on
  the build host (`~/wine-tests/`), outside every OTW checkout. The summary
  files a run writes quote Wine's file names and messages, so they stay
  there too; only totals go into issues.
* None of Wine's test or implementation code is copied, translated or
  paraphrased into OTW (Rust, probes or comments). A failing Wine check
  only says where OTW differs. The fix is OTW's own code with OTW's own
  unit test, written from Microsoft's documentation and, where behaviour is
  not documented, OTW's own probe run on Windows (`scripts/windows-oracle/`).
* Issues and commits may name the Wine test file and say "Wine's
  conformance test FILE reports a difference in FUNCTION", describing the
  behaviour in their own words, without quoting its code.

## Building

`scripts/wine-tests/build.sh [DIR]` (default `~/wine-tests`) needs
`nix-shell` (the NixOS build host): it takes flex, bison and the MinGW-w64
cross compilers from a temporary `nix-shell -p` (nothing is installed),
clones the tag (`WINE_TAG`, default `wine-11.0`) into `DIR/src`, configures
a build in `DIR/build` without X, fonts, sound or other host libraries
(`--enable-archs=i386,x86_64`), makes only the `dlls/*/tests` executables
of both architectures (`make -k`, at most 8 jobs) and copies them to
`DIR/out/x64` and `DIR/out/x86`. Through the job queue:

    RUN_HOST=HOST REMOTE_MAX=6h ~/.local/share/otw-agent/bin/remote.sh -n NAME -- \
      bash scripts/wine-tests/build.sh

`build.sh --clean-build [DIR]` removes the build tree afterwards (the
sources and executables stay).

## Running

    scripts/cargo.sh build --release --bin otw-vm
    python3 scripts/wine-tests/run.py ~/wine-tests/out --otw-vm target/release/otw-vm \
      --work ~/wine-tests/runs/NAME --jobs 4 [--arch x64] [--dlls kernel32,ntdll] [--all]

`run.py` asks each executable for its test files (`--list`), then runs each
`EXE TEST` under `otw-vm --run` with a time limit (`--timeout`, default
120 s), up to `--jobs` at once, each with a fresh drive C: (`OTW_DRIVE_C`),
`HOME` and `TMPDIR` of its own under the work folder; the executable is
copied to `C:\winetest`. A test whose output passes 96 MB or whose runner
holds more than 3 GB is stopped like one at the time limit (a `hang`), and
what a test leaves running is ended. `WINETEST_INTERACTIVE` is never set. Test files
that would reach outside the machine (network, real hosts) or need
hardware are skipped by the script's `SKIP` list, each with its reason.

It writes `WORK/summary.tsv` (dll, test, arch, outcome, reason, executed,
failures, todo, skipped, seconds, the first failing lines),
`WORK/missing.tsv` (the functions the runner reported missing and, as `GetProcAddress:NAME`, the names GetProcAddress did not find, with the
number of test files importing each) and each run's whole output under
`WORK/logs/ARCH/DLL/TEST.txt`. Outcomes: `ok`, `failures` (the summary line
counted failures), `crash` (no summary, an unhandled exception or an
unimplemented import called), `hang` (time limit), `not started` (a missing
DLL or entry point) and `skipped`.

    run.py --totals WORK/summary.tsv          per DLL and arch, as a Markdown table
    run.py --compare OLD.tsv NEW.tsv          what changed, and the totals before → after
    run.py --self-test
