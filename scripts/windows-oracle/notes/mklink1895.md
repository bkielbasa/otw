---
program: mklink1895.cmd mklink1895.yml
issues: [1895]
prints: "cmd.exe's mklink (usage, wrong switches and names, symbolic links to files and folders, hard links, junctions, which stream says what, ERRORLEVEL) and NET SESSION as an elevated administrator and as a standard user; NET's own usage"
kept_as:
  - crates/otw-win32-console/src/win32/testdata/mklink1895-windows.txt
  - crates/otw-win32-console/src/win32/testdata/mklink1895-user-windows.txt
---

# mklink1895: `mklink1895.cmd`

| Program | Prints | Kept as |
| --- | --- | --- |
| `mklink1895.cmd` (a batch file; `mklink1895.yml` copies it with CRLF line ends and runs `cmd /d /c mklink1895.cmd > out.txt 2>&1` as the runner's administrator, then as a new standard user through `Start-Process -Credential`, standard output and standard error to two files) | sections `== name`: mklink's answers and ERRORLEVEL for each form, a `streams` section with stdout and stderr apart, NET SESSION (also redirected, with a computer name, `/delete`), `net` and `net bogus` | `crates/otw-win32-core/src/win32/testdata/mklink1895-windows.txt` (administrator, Server 2025) and `mklink1895-user-windows.txt` (standard user, Server 2025; its standard error, which was written to a file of its own, follows `== done`). Replayed by `cmd/mklink_tests.rs` |

## Runs

- 51551195238 (2026-12-24, Server 2025 and 2022, branch ci-1895): round 1 as the administrator (the standard user's logon failed: `net user` made no account the credential could use).
- 51551383077 (2026-12-24, same): the standard user failed again.
- 51551537169 (2026-12-24, same): round 2 (`streams`, `relative-target-in-folder`, `quoted-switch`, `net-session-extra`, `net-session-delete`), the standard user made by `New-LocalUser`. Kept. The servers agree.

## What Windows does

- `mklink` with no argument text: the usage, ERRORLEVEL 1; with only blanks or one name: "The syntax of the command is incorrect." then the usage; three names: that line alone; `/?`: the usage. All on stderr, ERRORLEVEL 1.
- Switches `/D`, `/H`, `/J` anywhere (after the names too); `/d /h` makes a hard link; another switch is `Invalid switch - "x".`; a quoted `"/d"` is a name (three names: the syntax line).
- Made: `symbolic link created for LINK <<===>> TARGET`, `Hardlink created for ...`, `Junction created for ...`, the names as typed without quotes, on stdout, ERRORLEVEL 0. A symbolic link or a junction to something not there is made.
- Refused: the system's text on stderr, ERRORLEVEL 1: a name taken "Cannot create a file when that file already exists.", a hard link to nothing "The system cannot find the file specified.", to a folder "Access is denied.", into a folder not there "The system cannot find the path specified.".
- The runner's standard user could make symbolic links too (the runners allow it), so what an unprivileged user is told was not measured.
- NET SESSION, elevated: "There are no entries in the list." and a blank line on stdout, ERRORLEVEL 0; `\\nothere`: "A session does not exist with that computer name." and NET HELPMSG 2312, ERRORLEVEL 2; `/delete /y`: "The command completed successfully.", ERRORLEVEL 0. As a standard user: "System error 5 has occurred.", a blank line, "Access is denied." and a blank line on stderr, ERRORLEVEL 2.
- `net` and `net bogus`: NET's list of its commands (ACCOUNTS to VIEW), ERRORLEVEL 1.
