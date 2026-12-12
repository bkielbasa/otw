---
title: "Asking the stubs who is listening: which NTDLL functions Firefox's sandbox broker really intercepts"
date: 2026-12-12
issue: [68]
tags: [firefox, sandbox, ntdll, debugging, testing]
description: "OTW's KERNEL32 does not go through NTDLL, so a sandboxed Firefox process could only ask its broker for CreateFile. Before wiring up the rest, OTW read the patched stubs back to see what the broker listens for. Today's Firefox does not intercept the registry at all."
---

Firefox runs its web content in processes whose tokens can hardly open
anything: every group deny-only, the NULL SID as the only restricting SID,
untrusted integrity. Chromium's sandbox, which Firefox uses, lets such a
process do more than its token allows through a *broker*, its parent
process. When the target process starts, the broker patches some of the
target's NTDLL system call stubs. A patched stub first calls the original.
If that returns `STATUS_ACCESS_DENIED`, it sends the request over shared
memory to the broker, which checks its policy (rules such as "read
anything under the install folder"), does the operation itself and passes
back a handle or a result.

That works on Windows because every file, registry and loader call reaches
the kernel through those NTDLL stubs. On OTW it does not. OTW implements
KERNEL32 and ADVAPI32 directly, so `GetFileAttributesExW` checks the
token and fails without passing through `NtQueryFullAttributesFile`. Issue
#360 had already made CreateFile take the Windows route: when the token
refuses, OTW calls the process's own patched `NtCreateFile`, as Windows'
CreateFile would. Issue #68 was about everything else: registry opens,
attribute queries, deletes and renames, folder listings, and DLLs loaded
after the process has lowered its token.

## First, ask the program

Wiring all of these up would be pointless if the broker never listened
for them, and the issue had been written from Chromium's documentation, not
from Firefox. So the first change was a trace. OTW knows where each of its
NTDLL stubs is. An unpatched 64-bit stub starts `mov r10, rcx; mov eax,
<index>`. A patched one starts with something else, usually a jump into
the interception. When a sandboxed process lowers its token (the
`SetTokenInformation(TokenIntegrityLevel)` call that Chromium's
`LowerToken` makes), `OTW_TRACE_ACCESS` now prints which of the brokerable
functions have been patched. Firefox 161 in the headless runner showed
this:

```
content (untrusted, restricted to NULL):  NtCreateFile NtOpenFile NtQueryAttributesFile
    NtQueryFullAttributesFile NtSetInformationFile NtCreateSection NtOpenProcess NtOpenThread
utility, RDD (low, restricted to Users/Everyone/RESTRICTED):  NtCreateFile NtOpenFile
    NtQueryAttributesFile NtQueryFullAttributesFile NtCreateSection NtOpenProcess NtOpenThread
```

Across every process and every run, `NtOpenKey`, `NtOpenKeyEx` and
`NtCreateKey` were never patched. Chromium removed its registry
interception some years ago, and Firefox's copy went with it. The registry
opens that the content process's token refuses, four of them per process
from Chromium's `FlushCachedRegHandles` (`HKLM`, both halves of `HKCR`,
`HKU`, opened with `MAXIMUM_ALLOWED`), fail on Windows too. No broker
answers them and Chromium ignores the failure.

The same log had another trap. It was full of lines like
`sandbox denies C:\WINDOWS\bcryptprimitives.dll`, which look like late DLL
loads being refused. They are not. They are the DLL search trying folders
where the file does not exist. OTW checks the sandbox's grants before it
checks whether the file is there, then reports "not found" as Windows does.
The `OTW denied Read <path>` line is the one that marks a real refusal of
an existing file, and in a file:// run it showed one:
`C:\Program Files\Mozilla Firefox\fonts`, Firefox listing its bundled
fonts.

## The Windows route, function by function

Each call now does what Windows' own DLLs do when the token refuses it, and
calls the patched stub:

```mermaid
sequenceDiagram
    participant P as content process (Firefox)
    participant K as OTW KERNEL32
    participant S as patched NTDLL stub
    participant O as OTW system service
    participant B as broker (Firefox parent)
    P->>K: GetFileAttributesExW(C:\Program Files\...\x)
    K->>K: token check: refused (NULL SID)
    K->>S: NtQueryFullAttributesFile(\??\C:\Program Files\...\x)
    S->>O: original (in_service: no second broker round)
    O-->>S: STATUS_ACCESS_DENIED
    S->>B: IPC: NTQUERYFULLATTRIBUTESFILE
    B->>B: policy: install folder readable
    B-->>S: FILE_NETWORK_OPEN_INFORMATION
    S-->>K: STATUS_SUCCESS
    K-->>P: attributes, times, size
```

| Call refused by the token | What OTW now calls, as Windows does |
|---|---|
| GetFileAttributes(Ex) | NtQueryFullAttributesFile (or NtQueryAttributesFile) |
| DeleteFile, MoveFileEx(…, NULL) | NtOpenFile(DELETE), then the delete through that handle |
| MoveFile(Ex) | NtOpenFile(DELETE), then NtSetInformationFile(FileRenameInformation) |
| FindFirstFile | NtOpenFile(FILE_LIST_DIRECTORY) of the folder |
| LoadLibrary (the file, and its dependencies) | NtOpenFile(FILE_READ_DATA \| FILE_EXECUTE) |
| RegOpenKey(Ex), RegCreateKey(Ex) | NtOpenKeyEx / NtOpenKey / NtCreateKey |

Two details made this work. First, while the interception runs the
original service, OTW marks the call as `in_service`. Each brokered path
checks that mark, so a refused original reports `STATUS_ACCESS_DENIED`
back to the interception and does not start another round through the
broker. This is the recursion #360 hit. Second, a handle from the broker
has to be usable. A file handle the broker passes on with `DuplicateHandle`
is already a shared kernel object, and the rename's original finds its
path through it. Registry keys were not shareable between processes. They
now are, and a key the broker opened keeps the access it was opened with:
the target reads through the handle even though its own token could not
open the key. That matches Windows, which checks access when a key is
opened, not every time it is used.

The stub check had a bug too. ARM64 stubs are 16 bytes, `ldr x16, #8; br
x16`, not 32. The check used the x64 size and pattern, so it took every
ARM64 stub for a patched one, at the wrong address. It now knows both.

## Tests without Firefox

The tests use a fake broker. It is a guest memory whose `call_guest_at`
plays the interception: it reads the native name from `OBJECT_ATTRIBUTES`
(or from `FILE_RENAME_INFORMATION`), runs OTW's own service as the
sandboxed process, and, if that is denied and the name matches its policy
prefixes, runs it again with the user's token, as the broker would. Keys
are passed back with `DuplicateHandle` semantics. The tests check what
reaches the broker as well as the result: the exact native names, that a
file that is not there is "not found" without asking the broker, that a
rename out of the profile is refused even though the open was allowed, and
that a brokered key reads but does not write.

## What it teaches

Before implementing a protocol, check whether the other side takes part in
it. Reading the patched stubs back cost one trace line and showed that a
third of the issue (the registry) is handled by nothing in today's Firefox.
The rest is now implemented and tested. On Windows the hook point for a
sandbox is NTDLL. A reimplementation that skips NTDLL has to put that hook
point back for each call, or the broker never hears the request.
