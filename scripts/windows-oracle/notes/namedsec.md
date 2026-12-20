---
program: namedsec.c
issues: [438, 442, 441, 447, 449, 429]
prints: "the DACL and label an elevated process's named events, mutexes, semaphores, sections (#438) and pipes (#442) ..."
kept_as:
  - crates/otw-win32-core/src/win32/security/testdata/namedsec-windows.txt
  - crates/otw-win32-core/src/win32/security/testdata/namedsec-appcontainer-windows.txt
  - crates/otw-win32-core/src/win32/security/testdata/namedsec-appcontainer-objects-windows.txt
---

# namedsec: `namedsec.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `namedsec.c` | the DACL and label an elevated process's named events, mutexes, semaphores, sections (#438) and pipes (#442) get (no descriptor, or explicit ones; session namespace and `Global\`), and what a UAC-filtered token of the same logon, one without the logon SID, another logon's, a Low one and Chromium's sandbox tokens (same access, limited with and without the logon SID, lockdown; #441) may do with them and make themselves | `crates/otw-win32-core/src/win32/security/testdata/namedsec-windows.txt` |
| `namedsec.c appcontainer` | real AppContainer, LPAC and capability-holding processes (CreateAppContainerProfile, CreateProcessAsUser with SECURITY_CAPABILITIES) opening an elevated process's pipes with various descriptors, and the name, DACL and label of the pipes they make (#447) | `crates/otw-win32-core/src/win32/security/testdata/namedsec-appcontainer-windows.txt` |
| `namedsec.c appcontainer-objects` | the same kind of AppContainer processes opening an elevated process's events, mutexes, semaphores and sections in `Global\` and in their own directory, files and keys, each with various DACLs (Everyone, ALL APPLICATION PACKAGES, the package, a capability, denials of each, NULL) and labels (Low, Medium, High, none), and folders and keys with inheritable entries; the kernel's names of what they make and open, and who finds their objects by which name (#449) | `crates/otw-win32-core/src/win32/security/testdata/namedsec-appcontainer-objects-windows.txt` |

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

Runs 49581384320 and 49582076446 (2026-12-15, `namedsec.exe
appcontainer-objects`, built as for #447, from `ci.yml` on branch
`ci-449`; the second's output is kept): AppContainer processes and named
objects, files and keys, #449. The package is `otw449.appcontainer`, the
files are under `C:\otw449`, the keys under `HKCU\Software\otw449`
(opened by their full `\REGISTRY\USER\<SID>\…` name with NtOpenKey, not
through HKEY_CURRENT_USER's handle). The parent makes the objects in the
AppContainer's directory while a child runs (the directory is there only
then), and prints each handle's kernel name (NtQueryObject).
