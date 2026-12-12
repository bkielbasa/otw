---
title: "A SID that is a hash of its name: starting Firefox's media-engine CDM in a less privileged AppContainer"
date: 2026-12-12
issue: [76, 396]
tags: [firefox, sandbox, debugging, testing]
description: "Firefox's about:support starts a media-engine CDM process in a less privileged AppContainer. OTW used to refuse the AppContainer, and current Firefox then gives up on the launch. Implementing it took SHA-256 SIDs, five KERNELBASE functions Chromium binds at run time, and lowbox tokens."
---

When `about:support` opens, Firefox asks every kind of process what media
it can decode. One of those processes is the *media-engine CDM* utility
process, which hosts Windows' Media Foundation content decryption. Firefox
runs it in a **less privileged AppContainer** (LPAC). This is Windows' most
restrictive sandbox. The process may only touch objects that grant access
to its own package SID, to one of its capability SIDs, or to "ALL
RESTRICTED APPLICATION PACKAGES".

Two weeks earlier (see
[the post on #69](2026-12-01-two-runners-one-stub.md)) OTW had chosen to
*refuse* AppContainers. `DeriveAppContainerSidFromAppContainerName` returned
`HRESULT_FROM_WIN32(ERROR_NOT_SUPPORTED)` and no SID. The reason was that
returning a real SID led Chromium's sandbox into a `CHECK` on a missing
KERNELBASE export, which crashed Firefox's parent process. Refusing the
AppContainer avoided the crash and started the process without one.

## What current Firefox does with a refusal

On today's master, Firefox 161 in the headless runner, with
`OTW_TRACE_ACCESS` and `about:support`, logs this:

```
[Parent 4104, IPC I/O Parent] WARNING: Failed to launch utility subprocess
    @SetSecurityLevelForUtilityProcess (Error:0)
```

Firefox no longer falls back to starting the CDM without its sandbox, and
that is the right policy. The page still renders, but there is no CDM
process. So the refusal had to become an implementation.

## What the broker calls

Chromium's `app_container_base.cc` and `Sid` code, together with
`OTW_TRACE_MODULES`, show the sequence. With each missing piece added, the
next run got one step further:

```mermaid
sequenceDiagram
    participant F as Firefox parent (broker)
    participant U as USERENV
    participant K as KERNELBASE
    participant N as NTDLL
    participant O as OTW spawn
    F->>U: DeriveAppContainerSidFromAppContainerName("…cdm…")
    U-->>F: S-1-15-2-790078335-…-4058360096
    F->>F: CreateMutex(_app_container_profile_lock_…), wait
    F->>K: GetProcAddress: AppContainerRegisterSid, …UnregisterSid,<br/>…LookupMoniker, …FreeMemory (CHECK each)
    F->>K: AppContainerRegisterSid(sid, moniker, display name)
    loop each named capability
        F->>N: RtlDeriveCapabilitySidsFromName("lpacCom", …)
        N-->>F: S-1-5-32-… (group), S-1-15-3-1024-… (capability)
    end
    F->>K: CreateAppContainerToken(NULL, SECURITY_CAPABILITIES)
    K-->>F: lowbox token (NOALLAPPPKG capability: LPAC)
    F->>O: CreateProcess(…, SECURITY_CAPABILITIES attribute)
    O-->>F: firefox.exe in AppContainer S-1-15-2-…, LPAC, 17 capabilities
```

Each failure along the way was quiet. One probe run ended with
`GetProcAddress(…, RtlDeriveCapabilitySidsFromName) not found` 16 times and
then `Failed to launch utility subprocess @SB::LA::SpawnTarget
(Error:-2147024769)`, which is `0x8007007F`, `ERROR_PROC_NOT_FOUND` as an
HRESULT. The missing function was `CreateAppContainerToken`, which Chromium
also binds at run time. With it in place, the next run showed:

```
[access] C:\Program Files\Mozilla Firefox\firefox.exe: started in AppContainer
    S-1-15-2-790078335-998561069-2208156648-988539944-4021756109-3505228477-4058360096
    (less privileged) with 17 capabilities
```

After that the process loaded `nss3.dll`, `gkcodecs.dll` and `xul.dll`.

## SIDs that are hashes

An AppContainer's SID is not allocated. It is computed from its name, so
every program derives the same SID for the same package:

| | Hashed text | SID |
|---|---|---|
| package | name, **lowercased**, UTF-16LE | `S-1-15-2-` + the first 7 DWORDs of SHA-256 |
| capability | name, **uppercased**, UTF-16LE | `S-1-15-3-1024-` + all 8 DWORDs |
| capability's group | the same | `S-1-5-32-` + all 8 DWORDs |

The test that pins the package derivation uses Windows' own value instead
of a number OTW computed: `Microsoft.WindowsCalculator_8wekyb3d8bbwe` is
`S-1-15-2-466767348-3739614953-2700836392-1801644223-4227750657-1087833535-2488631167`
on every Windows machine.

## The access model

A lowbox token is the user's token with three additions: the package SID,
the capabilities, and low integrity. For any object, Windows makes the
usual DACL check and then a second one that only the package, a
capability, or an "all packages" SID can pass. OTW's tokens already did
such a second check for restricted tokens, so the AppContainer is one more
condition in the same place:

```mermaid
flowchart LR
    A[access request] --> B{user, groups<br/>granted?}
    B -- no --> D[denied]
    B -- yes --> C{AppContainer?}
    C -- no --> G[granted]
    C -- yes --> E{"package, a capability,<br/>ALL RESTRICTED APPLICATION PACKAGES,<br/>or (not LPAC) ALL APPLICATION PACKAGES<br/>granted?"}
    E -- yes --> G
    E -- no --> D
```

OTW's system and program folders, and the machine's registry keys, grant
read access to both "all packages" SIDs, as Windows' do. The user's own
files and keys grant neither. So the CDM can read `xul.dll` and
`mfplat.dll` and cannot read the user's documents, whether or not it is
LPAC.

## What is not done

This is the launch, not the whole feature. OTW has no per-package profile
folder (`…\AppData\Local\Packages\<name>\AC`) with its DACL, no
AppContainer named-object directory, and no objects that grant access to
specific capabilities. Whether the CDM can play protected media is a
question for after those exist. They are filed for the next milestone as #396.

## What it teaches

- A refusal that was right for one version of a program can be wrong for
  the next. The #69 workaround depended on Firefox falling back when the
  AppContainer failed, and Firefox stopped falling back.
- Functions a program binds with `GetProcAddress` don't appear in its
  import table, so an import scan misses them. Tracing failed
  `GetProcAddress` calls (`OTW_TRACE_MODULES`) found the two missing ones,
  one per run.
- When an identifier is derived rather than allocated, test it against a
  value from real Windows, not against your own implementation.
