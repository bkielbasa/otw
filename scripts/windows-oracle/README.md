# Real Windows as a test oracle

None of OTW's machines runs Windows, but GitHub Actions' `windows-latest`
runners do, with Visual Studio and the Windows SDK (fxc.exe,
d3dcompiler_47, real gdi32). The programs here run there and print what
Windows does; their output is committed as test data and OTW's unit tests
compare with it.

## What is where

- The probes: the `.c`, `.cpp`, `.py`, `.ps1` and `.hlsl` files of this
  folder, plus the workflows that run them (`windows-oracle.yml`, and a
  few of their own: `crypt431.yml`, `doh526.yml`, `smb479.yml`).
- `notes/NAME.md`: one file per probe, and for a probe measured in many
  rounds (`uspprobe.c`, `taskdlg.c`, `sendmsg.c`, ...) one file per round
  or issue (`notes/uspprobe-853.md`). Each says what the probe prints,
  where its output is kept, the runs that measured it and what they
  settled.
- `index.py`: the index of the notes, made from their front matter.

To find the probe for a question, ask the index, then read that one
notes file:

    python3 scripts/windows-oracle/index.py            # every probe, one line each
    python3 scripts/windows-oracle/index.py listview   # filter by a word of the name, program or line
    python3 scripts/windows-oracle/index.py 1066       # or by an issue number
    python3 scripts/windows-oracle/index.py --check    # the notes are whole (tests/layering.rs runs it)

No generated table is committed: the front matter is the index.

## Running it

The workflow is not on master (it would run on every push). Put it on a
branch of its own and push that branch:

    git switch -c ci-oracle
    mkdir -p .github/workflows
    cp scripts/windows-oracle/windows-oracle.yml .github/workflows/
    sed -i 's/ci-418/ci-oracle/' .github/workflows/windows-oracle.yml
    git add .github && git commit -m "ci(windows-oracle): run" && git push origin ci-oracle
    gh run watch "$(gh run list --branch ci-oracle --limit 1 --json databaseId --jq '.[0].databaseId')"
    gh run download RUN_ID -D /tmp/oracle

then copy the files over (`sed 's/\r$//'`: the runner writes CRLF) and
delete the branch (`git push origin --delete ci-oracle`).

Most probes are measured by a trimmed copy of the workflow (or a workflow
of their own) with only their step, on a throwaway branch named after the
issue (`ci-NNN`), often on both Windows Server 2025 and Server 2022 in a
matrix. Download the artifact, then delete the branch; the workflow
copy is never merged.

## Conventions

- A new probe is named after the issue it settles: `lv1066.c`,
  `theme1082.c`, `tthint966.py`. A new round of an existing probe is a
  new argument or part named after its issue (`uspprobe.exe FONTS sj1012`,
  `taskdlg.exe ..\..\fonts X` for round 1010), not a new program.
- Raw output stays out of the repository (download it to a scratch
  folder). What a test replays is kept as test data next to that test,
  usually `crates/CRATE/src/win32/testdata/NAME-windows.txt` (and
  `NAMEv6-windows.txt` for a comctl32 version 6 build), with the run
  that made it named in the notes; a few answers are kept inline in the
  tests instead.
- Never committed: the runner's raw artifacts, Microsoft's fonts or
  files (or data copied out of them), anything generated from them that
  is not OTW's own measurement, secrets or passwords used by a probe.
- Every probe source file is named in the `program` line of some notes
  file; `index.py --check` fails otherwise.

## Adding a notes file

Add or extend a probe together with a notes file of its own: a new probe
gets `notes/PROBE.md`, a new round of an existing probe gets
`notes/PROBE-ISSUE.md` (do not edit another probe's or round's notes:
two agents then never touch the same file). It starts with this front
matter:

    ---
    program: lv1066.c
    issues: [1087]
    prints: "a list view's small icons in version 6: rows, fonts, ..."
    kept_as:
      - crates/otw-win32-comctl/src/win32/testdata/lv1087v6-windows.txt
    ---

- `program`: the probe's source files, separated by spaces (the first is
  the probe; helpers such as a hook DLL or a font maker follow).
- `issues`: the issue numbers it measured for.
- `prints`: one line, a JSON string, what it prints.
- `kept_as`: the repository paths of its kept output (files or folders);
  `[]` when the answers are inline in tests or not kept.

Below it: how it is built and run, the runs (run ID, date, Windows
version, branch), what each settled, what is kept where and which tests
replay it. Then run `python3 scripts/windows-oracle/index.py --check`.
