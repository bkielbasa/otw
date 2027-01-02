---
program: roinit2721.cpp
issues: [2721]
prints: "apartments made by RoInitialize and ended by RoUninitialize, beside CoInitializeEx, OleInitialize, CoIncrementMTAUsage, CoGetApartmentType, CoGetContextToken, RoGetActivationFactory, RoActivateInstance, the thread's error and inter-apartment proxies"
kept_as:
  - crates/otw-win32-core/src/win32/nt6/testdata/roinit2721-windows.txt
---

# roinit2721: `roinit2721.cpp`

Built and run by `roinit2721.yml` (copied to `.github/workflows` on a
throwaway branch `ci-2721`, deleted) on Windows Server 2025 and 2022, x64
and x86. Each scenario is a process of its own, a list of steps on the
first thread and two worker threads (`other`, `third`).

| Run | What it gave |
| --- | --- |
| 53296173010 | all 59 scenarios, byte-for-byte the same on all four (46 of them kept in `roinit2721-windows.txt`, the rest inline in tests) |

What it showed:

- **`RoInitialize` and `RoUninitialize` share the thread's COM apartment
  and count with `CoInitializeEx` and `CoUninitialize`.**
  `RoInitialize(RO_INIT_SINGLETHREADED = 0)` joins a classic STA
  (`CoGetApartmentType`: `APTTYPE_MAINSTA` 3 with qualifier 0 on the
  first STA thread, `APTTYPE_STA` 0 with qualifier 0 on another);
  `RoInitialize(RO_INIT_MULTITHREADED = 1)` joins the MTA (`APTTYPE_MTA`
  1, qualifier 0), putting threads in no apartment into the implicit MTA
  (1/1) with its context token.
- Any `initType` other than 0 or 1 (`2`, `3`, `4`, `8`, `0x10`,
  `0x80000000`, `0xFFFFFFFF`) answers `E_INVALIDARG` (`0x80070057`),
  outside or inside an apartment, taking no count and leaving any error
  object on the thread alone.
- Repeating the same model on the thread (mixing `RoInitialize` and
  `CoInitializeEx` in either order, or after `OleInitialize`) answers
  `S_FALSE` (`0x00000001`) and adds one to the shared count; asking for
  the other model answers `RPC_E_CHANGED_MODE` (`0x80010106`), taking no
  count and leaving the thread's error object alone.
- `RoUninitialize` and `CoUninitialize` decrement the same count: a
  `RoInitialize` is undone by `CoUninitialize`, a `CoInitializeEx` by
  `RoUninitialize`, and `CoInitializeEx` + `RoInitialize` by two calls of
  either in any order. An extra `RoUninitialize` (before any init or
  after the count reached 0) does not fault and leaves the thread's error
  object alone; the call that takes the count from 1 to 0 leaves the
  apartment, disconnects its proxies, and lets go of the thread's error
  object (`SetErrorInfo` / `RoOriginateError`).
- **`RoGetActivationFactory` and `RoActivateInstance` check the out
  pointer, then the apartment, then the class name.** A NULL out pointer
  faults (`0xC0000005`) whether or not an apartment exists. With a valid
  out pointer, a thread with `CoGetApartmentType` = `CO_E_NOTINITIALIZED`
  (no apartment on the thread and no MTA alive in the process, even if
  another thread is in an STA) gets `*out = NULL` and
  `CO_E_NOTINITIALIZED` (`0x800401F0`) for every class — registered,
  unregistered, wrong IID, or NULL/empty `HSTRING` — leaving the thread's
  error object alone.
- Once the thread is in an STA or the MTA (via `RoInitialize` or
  `CoInitializeEx`) **or in the implicit MTA** (another thread in the MTA
  via `RoInitialize(1)` or `CoInitializeEx(0)`, or a
  `CoIncrementMTAUsage` cookie held), both functions proceed: NULL/empty
  `HSTRING` answers `E_INVALIDARG` (`0x80070057`) with `*out = NULL`, an
  unregistered class `REGDB_E_CLASSNOTREG` (`0x80040154`) with `*out =
  NULL`, and a registered class its factory or instance. (In scenario 55,
  activating `XmlDocument` loads its server DLL, which holds an MTA usage
  cookie of its own; in scenarios 1 and 3, a worker thread that joins an
  STA before the process's first thread does gets `APTTYPE_MAINSTA`.)
