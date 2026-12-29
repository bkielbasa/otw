---
program: appdata2738.cpp
issues: [2738]
prints: "what a program with no package gets from the classes that describe the running package (ApplicationData, Package, AppInfo, AppInstance, StartupTask, CoreApplication: their factories' interfaces, names, trust and IIDs, ActivateInstance, get_Current and the like, the error left) and from GetCurrentPackageFullName and its kin, by path type, flags and token"
kept_as:
  - crates/otw-win32-core/src/win32/nt6/testdata/appdata2738-windows.txt
  - crates/otw-win32-com/src/win32/winrt/testdata/appdata2738-windows.txt
---

# appdata2738: `appdata2738.cpp`

Built and run by `appdata2738.yml` (copied to `.github/workflows` on a
throwaway branch `ci-2738`, deleted) on Windows Server 2025 and 2022, x64
and x86. Run 52483015853: the same 605 lines on all four. `flat` asks
KERNELBASE's functions; `class N MODE` asks one class, in a process of its
own, in a multithreaded apartment, a single-threaded one, or none.

What it showed:

- **The classes are there for every desktop program**, in both apartments
  alike. `ApplicationData.Current` and `Package.Current` are 0x80073D54
  (APPMODEL_ERROR_NO_PACKAGE) with a NULL out, `AppInfo.Current` 0x80073D57
  (APPMODEL_ERROR_NO_APPLICATION) with the out as it was. A NULL out is
  E_INVALIDARG, AppInfo's E_POINTER. They leave no error behind for
  GetRestrictedErrorInfo.
- A thread in no apartment gets CO_E_NOTINITIALIZED from
  RoGetActivationFactory (OTW's gives the factory).
- A class's factory is one object: the same pointer each time, and
  IActivationFactory and the statics are one identity. `ActivateInstance`
  is E_NOTIMPL, GetRuntimeClassName E_ILLEGAL_METHOD_CALL, which does leave
  its error (OTW leaves none). It is agile, with IMarshal, and has no
  IWeakReferenceSource.
- Not in OTW: AppInstance's RecommendedInstance is S_OK and NULL, its
  GetActivatedEventArgs 0xD0000225; StartupTask's GetForCurrentPackageAsync
  0x80070490; CoreApplication's Id an empty string.
- The functions return the error and leave the last error, the length, the
  count and the buffer alone. A length that is not 0 without a buffer is
  ERROR_INVALID_PARAMETER, like no length. GetCurrentPackageInfo3 gives
  HRESULTs. The `...FromToken` functions take the pseudo tokens and refuse
  another handle with ERROR_INVALID_HANDLE.
- KERNEL32 has only the older ones; GetCurrentPackagePath2,
  GetCurrentPackageInfo2 and 3 and the `...FromToken` ones are KERNELBASE's.
