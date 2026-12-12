---
title: "A folder is not a file on Windows: the broker's FindFirstFile that only a Windows host refused"
date: 2026-12-12
issue: [398, 68]
tags: [testing, sandbox, filesystem, kernel32, debugging]
description: "A sandboxed process lists a folder its token may not read by having its broker open the folder with NtOpenFile. The test for it passed on Linux and macOS and failed on the Windows CI runner: OTW opened the folder as a host file with std::fs::OpenOptions, and Windows' CreateFile opens a directory only with FILE_FLAG_BACKUP_SEMANTICS."
---

OTW runs Windows programs by implementing the Win32 API itself, on its own
kernel or, for tests and debugging, on top of a host OS (Linux, macOS or
Windows). Firefox's content processes run in a sandbox: their token may not
read `C:\Program Files\Mozilla Firefox`, yet they list the fonts Firefox
ships in its `fonts` folder. On Windows, the sandbox's broker (the parent
process) patches the child's NTDLL so that a refused `NtOpenFile` is asked
again of the broker, which opens the folder if its policy allows and hands
the handle over. #68 taught OTW's `FindFirstFile` to do what Windows'
KERNEL32 does there: open the folder with `NtOpenFile`, through the
broker's patched stub.

## The symptom

The test for it, `a_folder_a_sandbox_may_not_list_is_opened_by_its_broker`,
passed on Linux and both macOS runners. On the Windows x86_64 CI runner:

```
panicked at src\win32\ntfile.rs:1168:9:
assertion `left != right` failed
  left: 4294967295
 right: 4294967295
```

`FindFirstFileA("C:\Program Files\Mozilla Firefox\fonts\*.ttf")` still
returned `INVALID_HANDLE_VALUE` with the broker's interception in place.
The other broker tests (deleting a file through `NtOpenFile`, a DLL loaded
through it, file attributes through `NtQueryFullAttributesFile`) passed on
the same runner, so the broker's fake, its policy and the path translation
(`\??\C:\...` to the test's drive folder) worked on Windows.

## What differs: the thing being opened

The one thing this test opens that the others don't is a *folder*. Here is
the path the open takes:

```mermaid
sequenceDiagram
    participant P as Sandboxed process (FindFirstFileA)
    participant S as Patched NtOpenFile stub
    participant B as Broker (user's token)
    participant C as CreateFileW (OTW)
    participant H as Host file system
    P->>P: resolve folder for listing: access denied (5)
    P->>S: NtOpenFile(fonts, FILE_LIST_DIRECTORY, FILE_DIRECTORY_FILE)
    S->>S: original service: denied
    S->>B: ask the broker
    B->>C: CreateFileW(fonts, FILE_FLAG_BACKUP_SEMANTICS)
    C->>H: std::fs::OpenOptions::new().read(true).open(fonts)
    Note over H: Linux, macOS: open(2) of a directory, O_RDONLY: fine
    Note over H: Windows: CreateFileW without<br/>FILE_FLAG_BACKUP_SEMANTICS: ERROR_ACCESS_DENIED
    H-->>B: Err(PermissionDenied)
    B-->>P: STATUS_ACCESS_DENIED
    P-->>P: INVALID_HANDLE_VALUE
```

OTW's `NtOpenFile` turns `FILE_DIRECTORY_FILE` into
`FILE_FLAG_BACKUP_SEMANTICS`, as Windows does, and calls OTW's own
`CreateFileW`. That one keeps an open file as a host `std::fs::File`, made
by `crt::open_host` with `std::fs::OpenOptions`. On a Unix host, opening a
directory read-only is an ordinary `open(2)`. On a Windows host the
standard library calls the host's `CreateFileW`, and Windows opens a
directory only when the flags include `FILE_FLAG_BACKUP_SEMANTICS`;
without it the answer is `ERROR_ACCESS_DENIED`. The guest *had* asked for
backup semantics, but the flag stopped at OTW's guest-level `CreateFileW`
and never reached the host's.

That access denied then looked exactly like the broker refusing: the
`PermissionDenied` became error 5, the broker's call returned
`STATUS_ACCESS_DENIED`, and `FindFirstFile` failed as if the policy had
said no.

## The fix

`open_host` passes the flag to the host when it opens a directory on a
Windows host:

```rust
#[cfg(all(feature = "std", windows))]
if host.is_dir() {
    use ::std::os::windows::fs::OpenOptionsExt;
    options.custom_flags(0x0200_0000); // FILE_FLAG_BACKUP_SEMANTICS
}
```

A unit test in `win32::crt`, `a_folder_opens_for_listing_on_every_host`,
opens a folder through `open_host` directly. It runs on every host and
pins the behaviour where it matters, on a Windows host, without a broker in
between. With the fix, both it and the broker test pass on the Windows
x86_64 CI runner (CI run 48966668432).

## What it teaches

- A host that is "just the test bench" still has its own semantics under
  `std`. `std::fs::File::open` on a directory works on Unix and does not on
  Windows; the standard library doesn't hide that.
- An error code can have two sources that look the same from the outside.
  Here "access denied" from the host's file system was indistinguishable
  from the sandbox policy's "access denied", which sent the first guess
  towards the broker's path matching (case, separators, drive letters)
  rather than the open itself. The way in was to ask what this test does
  that its passing neighbours don't.
