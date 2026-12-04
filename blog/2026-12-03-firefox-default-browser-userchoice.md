---
title: "\"Make Firefox your default browser?\" at every start: UserChoice hashes and the question Firefox asks Windows"
date: 2026-12-03
issue: [109, 99]
tags: [firefox, registry, advapi32, debugging]
description: "Firefox asked to be the default browser at every start, however often the user said yes. It never got an answer to \"who is the default?\", it would not write its choice without finding Windows' signed UserChoice keys first, and it could not find its own classes through HKEY_CLASSES_ROOT. How the hash works, and what OTW had to become for Firefox to trust it."
---

On Windows 10 and 11 a program cannot simply write itself in as the
default browser. Since Windows 8 the user's choice lives in a `UserChoice`
key that carries a hash, and a choice whose hash does not check out is
thrown away. Firefox nonetheless makes itself the default with one click
("Set as default browser", no trip to Settings), because Mozilla
reimplemented that hash. On OTW the click did nothing visible, and the
same question came back at the next start, and the one after.

## The symptom

Firefox 161 on OTW, second start: the "Make Firefox your default
browser?" bar. Click **Set as default browser**. The serial log shows
Firefox running its uninstaller's helper twice,

```
"C:\ff\uninstall\helper.exe" /SetAsDefaultAppUser
```

for 562 ms and 270 ms, and nothing that looks like an error. Third start,
fourth start after a reboot: the same bar.

## Two questions, two failures

Firefox needs two things from Windows here, and the headless runner's COM
and registry traces (`OTW_TRACE_COM`, `OTW_TRACE_REGISTRY`) showed both
failing. The run used `firefox.exe -setDefaultBrowser`, which takes the
same path as the button.

**"Am I the default?"** At every start, `nsWindowsShellService::IsDefaultBrowser`
creates `CLSID_ApplicationAssociationRegistration` and asks
`IApplicationAssociationRegistration::QueryCurrentDefault(L"http",
AT_URLPROTOCOL, AL_EFFECTIVE)` which class opens `http`. It then reads that
class's `shell\open\command` under `HKEY_CLASSES_ROOT` and compares the
program in it with its own path. OTW had no such class:

```
[com] {591209C7-767B-42B2-9FBA-44EE4615F2C7} is not registered
```

When `CoCreateInstance` fails, `IsDefaultBrowser` answers "no" without
looking any further. So even a perfect write could never have been seen.

**"Make me the default."** `ShellService.setDefaultBrowser` first tries
the one-click path, `setAsDefaultUserChoice`, and drops to the old one (the
helper, then the Settings app) only when it throws. The trace shows where
it gave up:

```
[reg] RegOpenKeyExW HKEY_LOCAL_MACHINE\SOFTWARE\Classes "FirefoxURL-E30042FCC0FDA6D8" -> 0
[reg] RegOpenKeyExW HKEY_LOCAL_MACHINE\SOFTWARE\Classes "FirefoxHTML-E30042FCC0FDA6D8" -> 0
[reg] RegOpenKeyExW HKEY_LOCAL_MACHINE\SOFTWARE\Classes "FirefoxPDF-E30042FCC0FDA6D8" -> 0
[reg] RegOpenKeyExW HKEY_USERS\.DEFAULT "SOFTWARE\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\https" -> 2
```

Its classes are there (`checkAllProgIDsExist`), and then
`checkBrowserUserChoiceHashes` opens the user's choice for `https` and
finds no key. Reading Mozilla's `WindowsUserChoice.cpp` shows why that is
fatal:

```cpp
switch (CheckUserChoiceHash(exts[i], userSid.get())) {
  case CheckUserChoiceHashResult::OK_V1:
    break;
  case CheckUserChoiceHashResult::ERR_MISMATCH:
  case CheckUserChoiceHashResult::ERR_OTHER:   // no key at all
    return false;
}
```

Firefox writes its own choices only when the choices already there for
`https`, `http`, `.html` and `.htm` all carry hashes that its own
algorithm reproduces. That is a canary: if Windows ever changes the hash,
the existing keys stop matching and Firefox does not write keys Windows
would throw away. Every real Windows has those four keys (they point at
Edge out of the box). OTW had none, so the canary always died, and Firefox
fell back to the helper and to a Settings page that does not exist.

```mermaid
sequenceDiagram
    participant U as User
    participant F as Firefox (JS ShellService)
    participant X as xul.dll (WindowsUserChoice)
    participant R as Registry
    participant H as helper.exe
    U->>F: Set as default browser
    F->>X: checkAllProgIDsExist()
    X->>R: open HKCR\FirefoxURL-…, FirefoxHTML-…
    R-->>X: found
    F->>X: checkBrowserUserChoiceHashes()
    X->>R: open UrlAssociations\https\UserChoice
    R-->>X: ERROR_FILE_NOT_FOUND
    X-->>F: false ("ErrHash")
    F->>H: /SetAsDefaultAppUser (fallback)
    H-->>F: exit 0, nothing chosen
    Note over F: next start: CoCreateInstance(IApplicationAssociationRegistration) fails → "not default" → ask again
```

## The hash

The hash Firefox checks (and Windows checks) is not a secret any more;
it was reverse engineered years ago (PS-SFTA, SetUserFTA) and Mozilla's
copy is commented. The input is one lower-cased UTF-16 string:

```
<ext or protocol><user SID><ProgId><FILETIME high, %08x><FILETIME low, %08x>
User Choice set via Windows User Experience {D18B6DD5-6124-4341-9318-804003BAFA0B}
```

The FILETIME is the **last write time of the `UserChoice` key itself**,
truncated to the minute, as `RegQueryInfoKey` reports it. The string,
with its terminating NUL, goes through MD5; the first two MD5 words, each
OR 1, become multipliers in two small mixing functions run over the
string eight bytes at a time; the two results and their running sums are
folded into eight bytes and Base64-encoded. That is the `Hash` value next
to `ProgId`.

Because the key's own timestamp is an input, a writer has to compute the
hash for "now", write `ProgId` and `Hash`, and land in the same minute.
Firefox checks the clock first and sleeps past the minute boundary if it
is within a second of it.

For OTW this meant several missing pieces, each of which would have
broken the canary on its own:

| What Firefox calls | What OTW did | Now |
| --- | --- | --- |
| `RegQueryInfoKeyW(…, &lastWriteTime)` | wrote zeros: the registry kept no times | each key keeps its last write time, saved with the registry |
| `BCryptOpenAlgorithmProvider(L"MD5")`, `BCryptCreateHash`, `BCryptHashData`, `BCryptFinishHash` | `STATUS_NOT_FOUND` | MD5, SHA-1, SHA-256 hash objects |
| `CryptBinaryToStringW(…, CRYPT_STRING_BASE64 \| CRYPT_STRING_NOCRLF)` | missing | Base64 and hex |
| `RegRenameKey` (around the write, to get past Windows 11's UCPD driver) | missing | renames the key; open handles follow it |
| `IApplicationAssociationRegistration` | not registered | `QueryCurrentDefault`, `QueryAppIsDefault(All)`, `SetAppAsDefault(All)` |
| `UserChoice` for `http`, `https`, `.htm`, `.html` | absent | made and signed at log on |

## OTW signs its users' choices

The last row is the design decision. OTW is the shell, so it now behaves
like the Windows shell: every choice it writes (Settings' Default apps,
Open with "Always") is a signed `UserChoice`, and at log on each user gets
a signed choice for the four browser associations if they have none. When
no browser is installed the choice names the class the registry already
has (`.html`'s class, or `htmlfile`; the protocol's own name for `http`),
and a choice whose class is not registered does not count when OTW opens
a file or a URL, just as Windows ignores a choice of a missing class. A
choice that fails its hash (made for another user: a new user's hive
starts as a copy of `.DEFAULT`, whose choices are the legacy user's) is
signed again.

```mermaid
stateDiagram-v2
    [*] --> Missing: new user / old drive
    Missing --> Signed: log on: OTW writes ProgId + Hash
    Signed --> Signed: Firefox writes FirefoxURL-… + its own Hash
    Signed --> Unsigned: copied to another user, or a program writes ProgId alone
    Unsigned --> Signed: next log on: OTW signs it again
    Signed --> [*]: QueryCurrentDefault answers ProgId
```

## Checking it against the real thing

The best test of a reimplemented checksum is the original
implementation, and Firefox ships one. With the changes in, the same
headless run (`firefox.exe -setDefaultBrowser`) went through the canary
without stopping: Firefox read each of the four keys OTW had signed
(`RegQueryInfoKeyW` for the time, `ProgId`, `Hash`), computed its own
hash, and moved on to the next. That alone says OTW's Rust port of the
hash and Mozilla's C++ agree.

Then it wrote its own choices, with the rename dance that gets past
Windows 11's UserChoice Protection Driver:

```
[reg] RegOpenKeyExW HKEY_USERS\.DEFAULT "SOFTWARE\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\https" -> 0
[reg] RegRenameKey …\UrlAssociations\{dee3b524-4549-450f-b226-43301dd0228c} "" -> 0
[reg] RegCreateKeyExW …\UrlAssociations\{dee3b524-…} "UserChoice" -> 0
[reg] RegSetValueExW …\{dee3b524-…}\UserChoice "ProgID" -> 0
[reg] RegSetValueExW …\{dee3b524-…}\UserChoice "Hash" -> 0
[reg] RegRenameKey …\UrlAssociations\https "" -> 0
```

and the same for `http`, `.html` and `.htm` (the file types get their old
`UserChoice` deleted first). A third implementation, a forty-line Python
script reading `REGISTRY.REG`, agreed with all four hashes Firefox wrote:

```
…\UrlAssociations\http\UserChoice   FirefoxURL-E30042FCC0FDA6D8  nxCHkNJ6GLY=  OK
…\UrlAssociations\https\UserChoice  FirefoxURL-E30042FCC0FDA6D8  bvoDEW8pLTg=  OK
…\FileExts\.htm\UserChoice          FirefoxHTML-E30042FCC0FDA6D8 BYszcA6vVXs=  OK
…\FileExts\.html\UserChoice         FirefoxHTML-E30042FCC0FDA6D8 hDi5+wTr3iU=  OK
```

Those four are now a unit test of OTW's hash.

One more thing failed right after, and the event log Firefox writes
through `ReportEventW` said exactly what:

```
[event log] 0x80070002 in mozilla::default_agent::SetUserChoiceRegistry:178
[event log] Error: Failed setting default with E30042FCC0FDA6D8
```

With no PDF viewer registered, Firefox also makes itself the PDF handler,
and `SetUserChoiceRegistry` opens `FileExts\.pdf` and deletes its
`UserChoice` before writing a new one. On Windows both are always there
(Edge is the PDF viewer out of the box); on OTW neither was, so the whole
change counted as failed and Firefox fell back to the helper again, even
though the browser choices had been written. (Making only the key was not
enough: the next run failed one step later, on `RegDeleteKeyW(…,
L"UserChoice")` returning `ERROR_FILE_NOT_FOUND`, line 207 of the same
function.) OTW now gives `.pdf` a signed choice at log on too, naming
`pdffile` until a program registers a PDF class.

On the next start the trace shows the question finally answered:
`IsDefaultBrowser` asks the new `IApplicationAssociationRegistration` for
`http` and `.html`, gets Firefox's own classes back, and opens their
commands to compare paths:

```
[reg] RegOpenKeyExW HKEY_LOCAL_MACHINE\SOFTWARE\Classes "FirefoxURL-E30042FCC0FDA6D8\\shell\\open\\command" -> 0
[reg] RegOpenKeyExW HKEY_LOCAL_MACHINE\SOFTWARE\Classes "FirefoxHTML-E30042FCC0FDA6D8\\shell\\open\\command" -> 0
```

The same choice now also decides where `ShellExecute("open",
"https://…")` goes (issue #99): the `UrlAssociations` choice names
`FirefoxURL-…`, whose command starts Firefox with `-osint -url`. When
nothing is registered for the protocol, `ShellExecute` now fails with
`SE_ERR_NOASSOC` as Windows does, instead of returning success and doing
nothing.

## On bare metal: a third failure

The headless runner runs Firefox elevated, as the machine's
administrator. On the bare-metal OS (a QEMU VM, a fresh drive C: with
Firefox copied to `C:\ff`, a new account) the user's programs run
unelevated, and there the button still did nothing: the second start
showed the bar, the click ran `helper.exe /SetAsDefaultAppUser` again.

The registry, read out of the VM's disk image with mtools while it ran,
showed why. OTW had signed the user's four choices at log on, but
Firefox's classes were not where OTW looked:

```
[HKEY_USERS\S-1-5-21-…-1000\Software\Classes\FirefoxURL-E30042FCC0FDA6D8]
[HKEY_USERS\S-1-5-21-…-1000\Software\Classes\FirefoxURL-E30042FCC0FDA6D8\shell\open\command]
```

Unelevated, Firefox may not write `HKLM\SOFTWARE\Classes`, so it (and its
helper) registers `FirefoxURL-…` and `FirefoxHTML-…` in the user's own
classes, and then checks for them through `HKEY_CLASSES_ROOT`
(`CheckProgIDExists`, and the command lookup in `IsPathDefaultForClass`).
Since Windows 2000, `HKEY_CLASSES_ROOT` is a merged view: the user's
`HKCU\Software\Classes` over the machine's `HKLM\SOFTWARE\Classes`. OTW's
`HKEY_CLASSES_ROOT` was the machine's key and nothing else, a Windows 95
leftover. So `checkAllProgIDsExist()` failed ("ErrProgID"), and even a
correct choice would have led `IsDefaultBrowser` to a command it could not
open.

```mermaid
flowchart LR
    P[RegOpenKeyEx HKCR\FirefoxURL-…] --> V{HKEY_CLASSES_ROOT}
    V -->|first| U[HKCU\Software\Classes\FirefoxURL-…]
    V -->|then| M[HKLM\SOFTWARE\Classes\FirefoxURL-…]
    W[RegSetValueEx through HKCR] --> D{key is the user's?}
    D -->|yes| U
    D -->|no| M
```

`HKEY_CLASSES_ROOT` handles now name a view: reads and enumerations look
at the user's classes, then the machine's; a write goes to the user's
classes when the key is theirs and to the machine's otherwise (where an
unelevated process is refused, as on Windows).

## A copy that was never installed

With `HKEY_CLASSES_ROOT` merged, running Firefox headless as the VM's user
(its `SAM` and `REGISTRY.REG` copied out of the disk image, `OTW_USER`,
`OTW_UNELEVATED=1`) went all the way: five signed choices written, no
fallback. The VM itself still ran the helper on the first click, and the
order of events explained it. The issue's Firefox, like this one, is a
copied program folder, not an installation: nothing registers
`FirefoxURL-…` before the first click. So `checkAllProgIDsExist()` fails
("ErrProgID"), and it is the fallback, `helper.exe /SetAsDefaultAppUser`,
that registers the classes and Firefox's `Capabilities` in the user's
keys. On Windows 10 Firefox then opens the Settings app at Default apps
(`IApplicationActivationManager`), or, failing that, the older "Set
Program Associations" page for itself
(`IApplicationAssociationRegistrationUI::LaunchAdvancedAssociationUI`),
and the user picks Firefox there. OTW had neither, so the click ended in
nothing.

```mermaid
sequenceDiagram
    participant F as Firefox
    participant H as helper.exe
    participant S as OTW (appassoc, userchoice)
    F->>F: checkAllProgIDsExist() fails: classes not registered yet
    F->>H: /SetAsDefaultAppUser
    H->>S: HKCU\Software\Classes\FirefoxURL-…, RegisteredApplications, Capabilities
    F->>S: CoCreateInstance(IApplicationActivationManager): not served
    F->>S: LaunchAdvancedAssociationUI("Firefox-E30042FCC0FDA6D8")
    S->>S: every association in Firefox's Capabilities → signed UserChoice
    Note over F,S: next start: QueryCurrentDefault("http") = FirefoxURL-… → no prompt
```

OTW now serves `IApplicationAssociationRegistrationUI`. Its one method
takes the user's click as the choice it is: every association the
application registered becomes the user's signed choice, the same thing
`SetAppAsDefaultAll` does, without a page of check boxes in between.

Run as the VM's user, unelevated, on a copy of the VM's registry, the
one-click path now writes all five choices (`http`, `https`, `.html`,
`.htm`, `.pdf`), each with a hash that a separate implementation
confirms, and the next start's `IsDefaultBrowser` reads Firefox's own
command lines through `HKEY_CLASSES_ROOT`, so the question does not come
back.

## The whole thing, on the desktop

The last check was the issue's own steps on the bare-metal OS: a fresh
drive C: with Firefox copied to `C:\ff`, a new account, Firefox started
from the Run dialog. The first start shows Firefox's welcome pages. The
second start shows the "Make Firefox your default browser?" dialog; one
click on **Set as default browser** runs `helper.exe
/SetAsDefaultAppUser` (519 ms on the serial log) and the dialog goes
away. Close Firefox, start it again: no dialog, and Firefox's own
Settings page says "Firefox is your default browser. Good choice."

That run found one more gap, outside Firefox. Typing
`https://example.com/` in OTW's Run dialog answered "Cannot find the file
'https://example.com/'": the Run dialog is OTW's own shell, which looked
only for files and programs on drive C:, not the associations
`ShellExecute` uses. On Windows, Run hands what it is given to
`ShellExecuteEx`, so a URL goes to the protocol's handler. The shell's
Run now does the same for a URL: the user's `UrlAssociations` choice (or
the protocol's own class) gives the command, here `"C:\ff\firefox.exe"
-osint -url "https://example.com/"`, and with no handler at all it says
that no program is associated instead of claiming the file is missing.
On the VM, with Firefox closed, Run `https://example.com/` now opens the
page in a new Firefox. With Firefox already open, the new `firefox.exe`
does not yet manage to hand the URL to the running one and shows
Firefox's "already running, but is not responding" message instead (#120).

```mermaid
flowchart LR
    R[Run: https://example.com/] --> S{a URL?}
    S -->|no| F[file or program on C:]
    S -->|yes| C[UrlAssociations\https\UserChoice]
    C -->|FirefoxURL-…, registered| X[FirefoxURL-…\shell\open\command]
    C -->|none| P[HKCR\https\shell\open\command]
    X --> L[start firefox.exe -osint -url …]
    P --> L
    P -->|missing| N[no program associated]
```

## What it teaches

- A "does nothing, no error" bug can be several independent failures
  that each hide the others: fixing only the write would still have left
  `IsDefaultBrowser` saying no, fixing only the query would have had
  nothing to find, and both together still failed for an unelevated user
  whose classes `HKEY_CLASSES_ROOT` did not show.
- Test as the user runs. The elevated headless runner passed; the
  unelevated desktop session found the last failure.
- Programs check the environment before they act. Firefox's hash check is
  a canary for "this Windows still signs choices the way I think", and an
  environment that lacks what every real installation has fails it even
  when every API it calls works.
- Metadata nobody reads until somebody does: a registry key's last write
  time was zeros in OTW without consequence until now. Here it is an input
  to a checksum.
