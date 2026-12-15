# Real Windows as a test oracle

None of OTW's machines runs Windows, but GitHub Actions' `windows-latest`
runners do, with Visual Studio and the Windows SDK (fxc.exe,
d3dcompiler_47, real gdi32). The programs here run there and print what
Windows does; their output is committed as test data and OTW's unit tests
compare with it.

| Program | Prints | Kept as |
| --- | --- | --- |
| `widenpath.c` | `GetPath` after `WidenPath` for caps, joins, widths, dashes, open and closed figures, mappings (#325) | `crates/otw-win32-core/src/win32/gdipath/widen_windows.rs` |
| `*.hlsl` + `reflect.cpp` | fxc's DXBC of shaders with interfaces and classes, its listing, and what `D3DReflect` says of it (#418) | `crates/otw-win32-d3dcompiler/src/win32/d3dcompiler/testdata/fxc/` |
| `namedsec.c` | the DACL and label an elevated process's named events, mutexes, semaphores, sections (#438) and pipes (#442) get (no descriptor, or explicit ones; session namespace and `Global\`), and what a UAC-filtered token of the same logon, one without the logon SID, another logon's, a Low one and Chromium's sandbox tokens (same access, limited with and without the logon SID, lockdown; #441) may do with them and make themselves | `crates/otw-win32-core/src/win32/security/testdata/namedsec-windows.txt` |
| `namedsec.c appcontainer` | real AppContainer, LPAC and capability-holding processes (CreateAppContainerProfile, CreateProcessAsUser with SECURITY_CAPABILITIES) opening an elevated process's pipes with various descriptors, and the name, DACL and label of the pipes they make (#447) | `crates/otw-win32-core/src/win32/security/testdata/namedsec-appcontainer-windows.txt` |
| `deadqueue.c` | which thread's GetMessage/PeekMessage gets the messages of a window destroyed while they wait (posted ones, TranslateMessage's WM_CHAR, a key-up whose key-down destroyed the focus window), with which filters, from real SendInput too (#445) | `crates/otw-win32-core/src/win32/testdata/deadqueue-windows.txt` |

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

Runs so far: 49495676928 (2026-12-15, Windows 10.0.26100, fxc 10.1);
49509647624 (2026-12-15, Windows 10.0.26100: the PS_INSIDEFRAME shapes and
U-turns of #429); 49557973666 and 49560667425 (2026-12-15, named-object
security, #438: built with `cl namedsec.c advapi32.lib netapi32.lib`, run
as `namedsec.exe`; the runner is an interactive session of the built-in
Administrator, elevated, with UAC on, which can make a second local
administrator and log it on to get a real filtered token). Run 49557254426
tried child processes on the filtered tokens instead (CreateProcessWithTokenW
from the runner): they never started, so the program acts as each token on
its own thread instead. Run 49565180254 (2026-12-15, #441 and #442) added
the Low and sandbox tokens and the pipes; its output replaced the file.
Run 49566864246 (2026-12-15, `cl deadqueue.c user32.lib`, from
`ci.yml` on a branch of its own run with `gh workflow run ci.yml --ref
ci-445`): the messages of a destroyed window, #445.
Run 49575084331 (2026-12-15, `cl namedsec.c advapi32.lib netapi32.lib
userenv.lib`, run as `namedsec.exe appcontainer`, from `ci.yml` on branch
`ci-447`): AppContainer processes and named pipes, #447. The program
copies itself to `C:\otw447` (a folder ALL APPLICATION PACKAGES and ALL
RESTRICTED APPLICATION PACKAGES may read) and starts the copies in the
AppContainer `otw447.appcontainer`, from a UAC-filtered Medium token of
its own (CreateProcessAsUser needs no privilege for a token filtered from
the caller's) and from its elevated one; an LPAC one with
PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY. They print to the
inherited stdout and wait on inherited events while the parent opens
their pipes. DeriveCapabilitySidsFromName is looked up in kernelbase.dll
(kernel32.lib has no import for it). SendInput works on
the runner (its session is interactive).
