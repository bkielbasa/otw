---
program: mfstart2799.c
issues: [2799]
prints: "Media Foundation's start and stop: MFStartup for 15 versions and 9 flag values, MFShutdown before, between and after them and once too often, and what MFLockPlatform, MFAllocateWorkQueue and MFCreateAttributes answer with the platform started and not"
kept_as:
  - crates/otw-win32-core/src/win32/smallapi/testdata/mfstart2799-windows.txt
---

# mfstart2799: `mfstart2799.c`

`cl /nologo /W3 /MT mfstart2799.c ole32.lib`, x86 and x64; workflow
`mfstart2799.yml` on branch `ci-2799`, Server 2025 and Server 2022. Run
52565636451 (2026-12-29): the four outputs are the same byte for byte.

What it settled:

- MFStartup refuses a version by its high half alone (MF_SDK_VERSION):
  above 2 it answers MF_E_BAD_STARTUP_VERSION (C00D36E3), also while the
  platform is started. 0, 1 and 2 pass with any low half. No flag is
  refused.
- MFShutdown answers S_OK always: before any start and once more than
  there were starts. A stop too many does not take from a later start.
- Starts count: after two starts and one stop the platform still runs.
- MFLockPlatform and MFCreateAttributes work without a start.
  MFAllocateWorkQueue then answers C00D3E85 (MF_E_SHUTDOWN) and leaves the
  id as it was.
- MFStartup does not make the thread a COM thread: CoInitializeEx for an
  apartment answers S_OK after it.

OTW has MFStartup and MFShutdown only, and counts nothing: none of its
functions needs the platform started.
