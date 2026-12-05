---
title: "regsvr32 for a 64-bit DLL from a 32-bit installer, and what NdrDllRegisterProxy writes"
date: 2026-12-05
issue: [74]
tags: [firefox, installer, nsis, registry, pe-loader, win32]
description: "Firefox's 32-bit NSIS installer registers a 64-bit COM proxy DLL with regsvr32. OTW's built-in regsvr32 now takes the width of the DLL it is given, and RPCRT4's NdrDllRegisterProxy writes the Interface and CLSID keys that Windows writes, instead of returning S_OK."
---

Partway through a Firefox install, `install.log` used to say:

```
DLL Registration
  ** ERROR Registering: C:\Firefox\AccessibleMarshal.dll **
```

The installer runs
`"C:\WINDOWS\SYSTEM\regsvr32.exe" /s "C:\Firefox\AccessibleMarshal.dll"`.
OTW had no `regsvr32.exe`, so `CreateProcess` failed and NSIS logged the
error. The install carried on, but without the proxy and stub that COM needs
to marshal Firefox's accessibility interfaces between processes (screen
readers talk to Firefox through them).

## Windows' regsvr32, briefly

`regsvr32` is a small program with a precise contract:

- `regsvr32 dll`: `LoadLibraryEx(dll, LOAD_WITH_ALTERED_SEARCH_PATH)`, then
  `DllRegisterServer()`.
- `/u`: `DllUnregisterServer`. `/i[:cmdline]`: `DllInstall(TRUE, cmdline)`,
  after `DllRegisterServer` (or, with `/u`, `DllInstall(FALSE, ...)` before
  `DllUnregisterServer`). `/n` with `/i`: `DllInstall` alone.
- `/s`: no message box. Without it, success and failure both get a box
  captioned "RegSvr32".
- The exit code says what went wrong: 0 for success, 1 for a bad command
  line, 2 for `OleInitialize` failing, 3 when `LoadLibrary` fails, 4 when
  the entry point is missing, 5 when the function returned a failing
  HRESULT. NSIS only checks for zero.

OTW's built-in version follows this. The parsing, the order of the calls,
the exit codes and Windows' message texts (such as "The module "x" failed
to load. ...", "DllRegisterServer in x succeeded.") are all unit-tested
without running a program.

## The width problem

The installer is a 32-bit program (NSIS). `AccessibleMarshal.dll` in a
64-bit Firefox is a 64-bit DLL, and a 32-bit process can't load it.

On 64-bit Windows this works because of WOW64 file-system redirection, plus
a detail of regsvr32 that few people know about.
`C:\Windows\System32\regsvr32.exe` is 64-bit, but a 32-bit process asking
for that path gets `C:\Windows\SysWOW64\regsvr32.exe`, the 32-bit one. When
the 32-bit regsvr32 is given a 64-bit DLL, it doesn't fail: it starts the
64-bit regsvr32 with the same command line and waits for it.

OTW's built-in programs are stubs. Each is a tiny PE whose entry point
jumps to a subsystem function, such as `KERNEL32!OTW_RegSvr32`. So OTW can
skip the hand-off and choose the width when the process is created:

```mermaid
flowchart LR
    A["CreateProcess(regsvr32.exe /s C:\Firefox\AccessibleMarshal.dll)"] --> B{built-in program?}
    B -- no --> N[load the PE from disk]
    B -- REGSVR32.EXE --> C[name the DLLs on the command line]
    C --> D{"PE header of the DLL:<br/>OptionalHeader.Magic = 0x20B?"}
    D -- "yes (PE32+)" --> E["x86-64 stub<br/>(machine 0x8664, jmp [rip+0x4A])"]
    D -- "no / not found" --> F[32-bit stub]
    E --> G["OTW_RegSvr32 in a 64-bit process:<br/>LoadLibrary, DllRegisterServer"]
    F --> G
```

A relative DLL path is resolved against the directory `CreateProcess` was
given, and a bare name against the system folder, as `LoadLibrary` would
resolve it. The 64-bit stub is the ARM64 stub's layout with an AMD64
machine type and an x86-64 indirect jump through the same import slot. On
ARM64, where the built-in programs are ARM64 code, the choice is not made.

## What the DLL then asks of RPCRT4

`AccessibleMarshal.dll` is a MIDL-generated proxy/stub DLL. Its
`DllRegisterServer` is a single call:

```c
NdrDllRegisterProxy(hDll, aProxyFileList, &CLSID_PSFactoryBuffer);
```

OTW's `NdrDllRegisterProxy` returned `S_OK` and did nothing, so regsvr32
would have "succeeded" with nothing in the registry. Windows walks the
proxy file list and, for every interface, writes:

```
HKCR\Interface\{IID}                    (default) = interface name
HKCR\Interface\{IID}\ProxyStubClsid32   (default) = {CLSID}
HKCR\Interface\{IID}\NumMethods         (default) = method count
HKCR\CLSID\{CLSID}                      (default) = PSFactoryBuffer
HKCR\CLSID\{CLSID}\InprocServer32       (default) = path of the DLL
                                        ThreadingModel = Both
```

The CLSID is the one passed in or, if that is NULL, the first interface's
IID. That is the convention MIDL's `PROXY_CLSID_IS` macro relies on.

Reading the list means following MIDL's structures in the program's own
memory, with pointers 4 or 8 bytes wide:

- `aProxyFileList` is a NULL-terminated array of `ProxyFileInfo*`.
- A `ProxyFileInfo` has five pointers (proxy vtables, stub vtables,
  interface names, delegated IIDs, the IID lookup function) followed by a
  16-bit `TableSize`.
- Each stub vtable starts with a `CInterfaceStubHeader`: a pointer to the
  IID, a pointer to server info, and then `DispatchTableCount`, which is the
  method count.

`NdrDllUnregisterProxy` deletes the same keys. The DLL also imports the
`CStdStubBuffer_*` and `IUnknown_*_Proxy` functions, `NdrOleAllocate` and
`NdrOleFree`, and four OLEAUT32 user-marshal helpers by ordinal (283 to
286). It doesn't call them while registering, but it has to load, so they
exist now: the allocators for real, the marshalling helpers as stubs,
because OTW doesn't marshal anything across processes yet.

## The result

The default Firefox install now logs:

```
DLL Registration
  Registered: C:\Firefox\AccessibleMarshal.dll
```

The real-installer test checks that line and the registry: a CLSID whose
`InprocServer32` is `C:\Firefox\AccessibleMarshal.dll` with
`ThreadingModel=Both`, and interfaces whose `ProxyStubClsid32` names it.

## The search path the installer test hid

In a VM, I ran the same DLL through regsvr32 from the Run dialog, with
`VCRUNTIME140.dll` next to it in `C:\MS`. It failed with Windows' own
words:

```
RegSvr32: The module "C:\MS\AccessibleMarshal.dll" failed to load.
          Make sure the binary is stored at the specified path ...
          The specified module could not be found.
```

The DLL was there. It was the DLL's *dependency* that couldn't be found.
regsvr32 calls `LoadLibraryEx(path, NULL, LOAD_WITH_ALTERED_SEARCH_PATH)`.
That flag changes the first folder searched for the DLLs it imports, from
the program's folder (`C:\WINDOWS\SYSTEM`, for regsvr32) to the DLL's own
folder. OTW accepted the flag and ignored it. During the Firefox install
this didn't matter: NSIS had made `C:\Firefox` the current directory, which
is also searched, so `C:\Firefox\VCRUNTIME140.dll` was found anyway. From
the Run dialog the current directory is somewhere else, and the load
failed.

```mermaid
flowchart TB
    L["LoadLibraryEx(C:\MS\AccessibleMarshal.dll, LOAD_WITH_ALTERED_SEARCH_PATH)"] --> I[imports VCRUNTIME140.dll]
    I --> A{"search order"}
    A -- "before: program's folder first" --> P["C:\WINDOWS\SYSTEM\, current dir, system, PATH<br/>not found: 126"]
    A -- "now: the DLL's folder first" --> D["C:\MS\VCRUNTIME140.dll<br/>found"]
```

The loader now remembers the folder of a DLL loaded with the flag while that
DLL's imports load, and looks there first. A unit test loads a DLL from a
folder that is neither the program's nor the current one, with and without
the flag. Back in the VM, the same command now ends with Windows' success
box: "DllRegisterServer in C:\MS\AccessibleMarshal.dll succeeded."

## What it teaches

- **Width belongs to the image, not to the program's name.** "regsvr32" is
  two programs on 64-bit Windows, and which one runs depends on who asks and
  for which DLL. A built-in replacement has to make the same choice, at the
  point where Windows' redirection would make it.
- **"Return S_OK" stubs give false successes.** Registration is checked by
  someone else, much later: in this case COM, when a screen reader asks for
  an interface proxy. Writing the keys Windows writes was the only way to
  make "Registered:" in the log true.
- **A real-program test inherits the program's environment.** The
  installer's current directory hid a loader flag OTW ignored. Running the
  same step a second way (by hand, on bare metal) turned it up.
