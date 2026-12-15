---
title: "What the .NET Framework's loader checks: two clocks for one file, an image mapped flat, and an import table it could write to"
date: 2026-12-15
issue: [57]
tags: [dotnet, pe-loader, kernel32, emulation, debugging]
description: "Getting a .NET Framework 4.8 Hello World to run on a reimplemented Win32 took four fixes the error messages did not point to: two APIs disagreeing about a file's write time, SEC_IMAGE mappings that were flat, a converted PE whose import directory sat in a writable section, and Windows Runtime IIDs that are SHA-1 hashes of type names."
---

A C# console program built for the .NET Framework 4.8 and "Any CPU" is a
3 KB PE32 file. Everything interesting happens in Microsoft's code: the
shim `mscoree.dll`, the framework's own shim `mscoreei.dll`, the runtime
`clr.dll`, the JIT and `mscorlib.dll`. An OS that wants to run it (Wine,
ReactOS, an emulator, here OTW) mostly has to answer that code's Win32
calls the way Windows does. The code is unforgiving in ways its error
messages do not explain. This post is about four of them, found while
making this program run:

```csharp
static int Main() {
    Console.WriteLine($"Hello from .NET Framework {Environment.Version} on {IntPtr.Size * 8}-bit");
    return 42;
}
```

## How Windows starts it

The file is PE32, machine i386. Its CLR header says `ILONLY` and does not
set `32BITREQUIRED`, so 64-bit Windows runs it as a 64-bit process. The
image loader in ntdll (`LdrpCorFixupImage`) rewrites the headers into PE32+
in memory and calls `mscoree!_CorExeMain` itself. The x86 entry stub,
`jmp [_CorExeMain]`, never runs. Since .NET 4, the Windows `mscoree.dll`
only forwards: it loads `Framework64\v4.0.30319\mscoreei.dll`, which reads
the program's `.config`, loads `clr.dll`, passes it its runtime
information and calls into it.

```mermaid
sequenceDiagram
    participant L as Image loader
    participant M as mscoree.dll (system)
    participant S as mscoreei.dll (framework)
    participant C as clr.dll
    L->>L: PE32 IL-only → PE32+ headers in memory
    L->>M: _CorExeMain()
    M->>S: LoadLibrary, _CorExeMain()
    S->>S: read hello.exe.config, pick v4.0.30319
    S->>C: LoadLibrary, SetRuntimeInfo, _CorExeMain
    C->>C: map mscorlib.dll, JIT, run Main
    C-->>L: ExitProcess(Main's return value)
```

OTW does the conversion when it loads the file: the same sections at the
same RVAs (IL, metadata and resources are found by RVA, so nothing moves),
PE32+ headers, and one new section holding an import of
`mscoree.dll!_CorExeMain` and a 64-bit stub that jumps to it. Its MSCOREE
hands `_CorExeMain` to the real `mscoreei.dll`, as Windows' does.

Calling `clr!_CorExeMain` directly, skipping the framework shim, is a
tempting shortcut. It crashed on a null pointer at `clr+0xf4307`: the
runtime-info interface that `mscoreei` passes in through `clr!SetRuntimeInfo`
was never set. The shim layer is part of the contract.

## 1. "CLR error: 80004005", and two clocks for one file

The first run that got as far as loading `mscorlib.dll` stopped with a
message box: *CLR error: 80004005. The program will now terminate.* That
is `E_FAIL`, which says nothing. The trace showed the last calls before the
C++ exception (`EEMessageException`) that led to it:

```
CreateFileW("...\GAC_64\mscorlib\v4.0_4.0.0.0__b77a5c561934e089\mscorlib.dll") = 0x700237
GetFileAttributesExW(same path) = 1
RaiseException(0xe06d7363 ...)   ← EEMessageException
```

No API call between the file query and the throw, so the check was inside
`clr.dll`. Walking back from the throw in a disassembly showed what it was.
The loader keys its image cache on the file's identity. It takes the
**last write time and size twice**: once from `GetFileAttributesExW` by
path, once from `GetFileInformationByHandle` on the open handle. It then
compares the two with `memcmp`. If they differ, the file changed between
open and query, and the load fails.

OTW's `GetFileInformationByHandle` wrote zeros for all three times.
`GetFileAttributesExW` wrote the real write time, rounded to the second, into
all three. Neither was wrong enough to break any program before this one.
Together they told the CLR that mscorlib had changed while it opened it.

The fix: one function produces a file's creation, access and write times as
FILETIMEs to 100 ns, and every API that reports times uses it
(`GetFileTime`, `GetFileAttributesEx`, `GetFileInformationByHandle`). The
unit test asks for one file's times both ways and requires them to be
equal.

**Lesson:** when two APIs report the same fact, a real program will
eventually compare them. "Close enough" in each API alone is not enough.
They have to agree with each other exactly.

## 2. "The module was expected to contain an assembly manifest"

With the times fixed, mscorlib loaded, ran, and printed a managed
exception:

```
System.BadImageFormatException: Could not load file or assembly 'hello.exe'
or one of its dependencies. The module was expected to contain an assembly manifest.
```

The message says the metadata has no Assembly row. The metadata was fine.
Searching `clr.dll` for the HRESULT (`COR_E_ASSEMBLYEXPECTED`, 0x80131018)
found a place that *translates* `HRESULT_FROM_WIN32(ERROR_BAD_FORMAT)` into
it. Something had failed a format check, and the message was a translation
of that failure.

The image was `hello.exe` itself, through its module handle: the PE32+
image OTW had made. CoreCLR's `PEDecoder::CheckILOnlyImportDlls` (the
.NET Framework has the same check) requires the import directory of an
IL-only image to be `mscoree.dll!_CorExeMain` and nothing else. It also
requires the directory **not to be in a writable section**
(`CheckDirectoryEntry(IMAGE_DIRECTORY_ENTRY_IMPORT, IMAGE_SCN_MEM_WRITE)`).
OTW's added section was marked code | read | write, because an import
address table is normally written. Marking it code | execute | read
(`0x60000020`, like a compiler's `.text`) fixed it. The loader fills the
table regardless of the section's protection.

```
before: .otwclr  VA 0x8000  characteristics 0xE0000060   (…| MEM_WRITE)
after:  .otwclr  VA 0x8000  characteristics 0x60000020
```

**Lesson:** the CLR's "bad image" family of messages is a translation
layer. Find where the HRESULT is *produced*, not where the message text
comes from.

## 3. SEC_IMAGE mappings that were flat

Between those two fixes, a third one was needed. The CLR maps every
assembly it loads with `CreateFileMapping(file, …, PAGE_READONLY |
SEC_IMAGE, …)` and `MapViewOfFile`. With `SEC_IMAGE`, Windows' memory
manager lays the file out as an image: headers, then each section at its
RVA, relocated to wherever the view landed. OTW ignored the flag and
mapped the file as it is on disk. The CLR then read the section table, went
to `base + RVA` for the CLR header and found unrelated bytes.

```
file:   [headers][.text @0x200 ][.rsrc @0xA00 ][.reloc @0x1000]
image:  [headers]…zeros…[.text @0x2000 ]…[.rsrc @0x4000]…[.reloc @0x6000]
```

The mapping now records that it is an image, its size is the image's
`SizeOfImage`, and a view is the laid-out, relocated image. A file that is
not a PE fails with `ERROR_BAD_EXE_FORMAT`, as on Windows.

## 4. An IID that is a hash

The last missing function was `RoGetParameterizedTypeInstanceIID`. The
4.8 runtime calls it while loading mscorlib's collection types, because
those types map to Windows Runtime interfaces. Stubbing it to "success"
let Hello World finish. Implementing it properly turned out to be short,
because the IID of a parameterized Windows Runtime interface is not stored
anywhere. It is a **version 5 (SHA-1, name-based) UUID** of a type
signature:

```
IIterable<String>
  signature  pinterface({faa585ea-6214-4217-afda-7f46de5869b3};string)
  IID        UUIDv5(namespace 11f47ad5-7b73-42c0-abae-878b1e16adee, signature)
           = {e2fcc7c1-3bfc-5a0b-b2b0-72e769d1cb7e}
```

The caller passes the type as name elements in prefix order
(``Windows.Foundation.Collections.IIterable`1``, `String`) and a *metadata
locator*. For every name that is not a fundamental type, the function calls
the locator's `Locate(name, builder)`, and the locator tells a builder
object what the name is: an interface with a GUID, a parameterized
interface with a number of arguments, a struct and its fields, an enum and
its base type. OTW's builder is a vtable of its own entry points that
records the answer. The signature is built recursively and hashed. The
unit tests check the results against IIDs from Windows' headers. The
runtime asked for three:

```
[T…35C8, T…7700, String, Object]:
  pinterface({faa585ea…};pinterface({02b51929…};string;cinterface(IInspectable)))
```

## Result

```
$ otw-vm C:\apps\hello\hello.exe --run
Hello from .NET Framework 4.0.30319.42000 on 64-bit
guest exited with status 0x0000002a after 178164 API calls
```

What all four had in common: the failure surfaced far from its cause, and
the message named something else. The method that worked each time: find
the last Win32 call before the throw, disassemble the runtime around that
point, and read which comparison failed.
