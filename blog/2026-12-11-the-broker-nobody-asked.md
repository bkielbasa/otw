---
title: "The broker nobody asked: three reasons a 32-bit Firefox GPU process could not write its shader cache"
date: 2026-12-11
issue: [360]
tags: [firefox, sandbox, ntdll, debugging, testing]
description: "Firefox's GPU process runs at low integrity and must ask its parent to open WebRender's shader-cache files. In 32-bit Firefox under OTW the request never arrived. Three separate faults blocked it: a sandboxed CreateFile that never reached the sandbox, a system service that recursed back into its own interception, and an NtQueryObject class whose failure made Firefox unmap the sandbox's IPC memory."
---

Firefox's GPU process keeps the shaders WebRender compiles in
`<profile>\shader-cache`, so that later starts can skip compiling them.
Under OTW every write failed and the GPU process logged
`Access is denied. (os error 5)`. It failed for every file, every run.

That error is expected at first. The GPU process runs sandboxed: its token
has low integrity (0x1000), so it cannot write into a medium-integrity
profile folder. Firefox knows this. When it starts the GPU process, its
sandbox policy (`AddShaderCachesToPolicy` in `sandboxBroker.cpp`) allows
the profile's `shader-cache` folder to be read and every file inside it to
be opened in any way. Such a policy is not enforced by the child. The child
asks its **broker**, the parent process, to open the file, and the broker
passes back a handle. The cache files are opened by the parent and written
by the child.

So the question was not why CreateFileW refused. It was why the broker was
never asked.

## How the sandbox asks

Chromium's sandbox, which Firefox uses, patches the system-call stubs in the
child's NTDLL. `NtCreateFile`'s stub jumps to `TargetNtCreateFile`, which:

1. calls the original stub (a copy of its bytes) to see whether the process
   can open the file itself;
2. only if that returns exactly `STATUS_ACCESS_DENIED`, maps the shared IPC
   memory, checks the policy, and sends `NTCREATEFILE` to the broker over
   that memory, signalling an event and waiting for the reply.

OTW's CreateFileW does not call NtCreateFile. It opens the file directly,
so a patched stub sees nothing. To bring the sandbox in, OTW's CreateFileW
calls `ntfile::brokered_open` when its access check says
`ERROR_ACCESS_DENIED`. That function checks whether NTDLL's NtCreateFile stub
has been patched, and if so calls it with a real `OBJECT_ATTRIBUTES`, as
kernelbase would. This already worked in 64-bit processes.

## Fault 1: the 32-bit stub was never recognised

`brokered_open` began with `if memory.ptr_size() != 8 { return None }`.
A 32-bit process therefore never asked. Removing that line was not enough,
because both checks inside were 64-bit only:

- **Is the stub patched?** A 64-bit stub begins `4C 8B D1 B8`
  (`mov r10, rcx; mov eax, n`); Chromium's 64-bit patch overwrites that.
  A 32-bit stub under OTW has the WOW64 shape: `B8 n` / `BA <service
  routine>` / `FF D2` / `C2 2C 00` (`mov eax, n; mov edx, x; call edx;
  ret 44`). Chromium's 32-bit patch keeps `mov eax, n` and changes the
  rest: its own thunk goes in EDX and `jmp edx` (`FF E2`) replaces the call.
  The 32-bit check therefore looks at bytes 5 to 11. The stub is still OTW's
  only if EDX is still loaded with OTW's service routine and the code still
  says `call edx`.
- **The structures.** A 32-bit `UNICODE_STRING` holds a 4-byte buffer
  pointer at offset 4. A 32-bit `OBJECT_ATTRIBUTES` is 24 bytes, with
  `ObjectName` at 8 and `Attributes` at 0xC.

With that fixed, the trace showed the interception being called, and still
no request reaching the broker.

## Fault 2: the original stub called the interception again

`OTW_TRACE_ACCESS` (which now also logs each NtCreateFile service) showed
about fifty lines for every attempt to open one file:

```
[access] process 0x10ec: NtCreateFile \??\C:\profile\shader-cache\startup_shaders access 0x40100080 disposition 3: handle 0xffffffff, error 5
[access] \??\C:\profile\shader-cache\startup_shaders through the broker: status 0xc0000022, handle 0x0
[access] process 0x10ec: NtCreateFile \??\C:\profile\shader-cache\startup_shaders access 0x40100080 disposition 3: handle 0xffffffff, error 5
[access] \??\C:\profile\shader-cache\startup_shaders through the broker: status 0xc0000022, handle 0x0
...
```

Step 1 of the interception, "call the original", reaches OTW's NtCreateFile
service. That service is built on the same CreateFile, which is denied and
calls `brokered_open`, which calls the patched stub, which runs the
interception again:

```mermaid
sequenceDiagram
    participant P as GPU process code
    participant K as OTW CreateFileW
    participant I as TargetNtCreateFile (interception)
    participant S as OTW NtCreateFile service
    P->>K: CreateFileW(shader-cache\startup_shaders)
    K->>K: access check: denied (low integrity)
    K->>I: brokered_open: patched NtCreateFile stub
    I->>S: original stub (copied bytes)
    S->>K: open the file
    K->>K: denied again
    K->>I: brokered_open again
    Note over I,S: 48 levels deep, until OTW refuses another guest callback
    S-->>I: STATUS_ACCESS_DENIED, the broker never asked
```

OTW already had a guard against this. While a system service runs,
`nt.in_service` is set, and `brokered_open` does nothing when it is set: a
service's own denial is final, as in the kernel. The flag was set only on
the 64-bit dispatch path. On the 32-bit path, a call through the service
table's `call edx` never set it. The fix sets the flag with a guard
(`ServiceMark`) at the top of the dispatch, which covers both widths, and
restores the previous value when the guard is dropped. That matters because
the 32-bit dispatch has dozens of early returns.

After that fix there was one NtCreateFile per file, as there should be, but
still no request reached the broker:

```
api KERNEL32.dll!CreateFileW args=[4041a860, 40000000, 7, 0, 4, 0, 0] t=4500
api ntdll.dll!NtCreateFile ret=0x0040504a args=[00804b40, 40100080, ...] t=4500
[access] process 0x10f8: NtCreateFile \??\C:\profile\shader-cache\startup_shaders ...: handle 0xffffffff, error 5
api ntdll.dll!NtMapViewOfSection ret=0x00428ce0 args=[00a00184, ffffffff, ...] t=4500
api ntdll.dll!NtQueryObject      ret=0x00428d02 args=[00a00184, 00000000, 1aeaf92c, 00000038, 0] t=4500
api ntdll.dll!NtUnmapViewOfSection ret=0x00428d57 args=[ffffffff, 20060000] t=4500
[access] \??\C:\profile\shader-cache\startup_shaders through the broker: status 0xc0000022
```

## Fault 3: Firefox unmapped the IPC memory

The interception got its `STATUS_ACCESS_DENIED` and went on to step 2. The
first time a sandboxed process asks its broker, it maps the IPC memory: a
section the broker gave it (`MapGlobalMemory`, `NtMapViewOfSection` on
`g_shared_section`). Then, in the same thread, came an `NtQueryObject` and an
`NtUnmapViewOfSection`, and the sandbox gave up.

The return addresses point into firefox.exe, not into the sandbox code.
Firefox also hooks `NtMapViewOfSection`, for its DLL blocklist. The hook
disassembles as follows:

```
428cde: call ecx                    ; the original NtMapViewOfSection
428ce2: test eax, eax / sets al
428ce7: cmp edi, -1 / setne cl      ; into this process?
428cef: jne done
428cfc: call [NtQueryObject]        ; (section, ObjectBasicInformation, buf, 0x38, 0)
428d04: js  failed                  ; query failed:
428d06: test byte [ebp-0x54], 8     ;   GrantedAccess & SECTION_MAP_EXECUTE
428d0d: jne check_the_image         ; executable: is it a blocked DLL?
...
failed:
428d52: call NtUnmapViewOfSection   ; undo the mapping
428d6e: mov edi, 0xC0000022         ; and say STATUS_ACCESS_DENIED
```

After each mapping into its own process, the hook asks for the section's
`ObjectBasicInformation` to learn whether the view can be executed. If
the view is executable, the hook checks the mapped image against the
blocklist. If it cannot ask at all, it refuses the mapping. OTW's
NtQueryObject answered only `ObjectTypeInformation` (class 2). For class 0
it returned `STATUS_NOT_IMPLEMENTED`, so every view the hook saw was undone.
The sandbox's IPC memory was one of those views, so no request could reach
the broker.

`NtQueryObject(ObjectBasicInformation)` now answers for the kernel objects
processes share (sections, pipes, processes, events and the rest kept by
`kobj`). It returns the 0x38-byte `OBJECT_BASIC_INFORMATION`, the same size
for 32- and 64-bit callers. For a section, `GrantedAccess` is
`SECTION_QUERY | SECTION_MAP_WRITE | SECTION_MAP_READ` plus the standard
rights. OTW's shared sections hold data and are never images, so
`SECTION_MAP_EXECUTE` is never set.

## The result

The same headless run of 32-bit Firefox (GPU process forced on, WebRender
in hardware mode) now shows the GPU process (0x10ec) denied, the parent
(0x1008) opening the file for it, and the handle passed back:

```
[access] process 0x10ec: NtCreateFile \??\C:\profile\shader-cache\startup_shaders ...: handle 0xffffffff, error 5
[access] process 0x1008: NtCreateFile \??\C:\profile\shader-cache\startup_shaders ...: handle 0x70047d, error 0
[access] \??\C:\profile\shader-cache\startup_shaders through the broker: status 0x0, handle 0xa00338
```

The cache folder now holds `startup_shaders` and a 7698-byte program binary,
`b2058cc1c3018d3e`, and the log no longer contains `os error 5`.

## What it teaches

- **A sandboxed process sees three layers of hooks.** Chromium's sandbox
  patches NTDLL's stubs, and Firefox's blocklist patches some of the same
  functions. Both run inside the process, on top of whatever OTW provides
  underneath. A reasonable `STATUS_NOT_IMPLEMENTED` in a query nobody seemed
  to need turned out to block the sandbox's IPC.
- **"Call the original" must actually be the original.** An interception
  that tries the real system call first relies on the call not coming back
  to it. In Windows that holds because the kernel does not call user-mode
  hooks. In OTW, which builds services out of Win32 functions, it holds only
  while the code knows it is inside a service, and that knowledge must not
  depend on how the call arrived (`syscall` or `call edx`).
- **Find the return address, then read the code there.** The `ret=` values
  in OTW's API trace showed whose code called NtQueryObject. A few dozen
  disassembled instructions at that address explained the failure more
  quickly than any further tracing would have.

## Tests

Each behaviour has a unit test that uses no VM and no Firefox:

- `a_32_bit_processs_patched_nt_create_file_is_called_with_4_byte_structures`
  (ntfile): a stub patched the way Chromium patches it is recognised, and is
  called with 32-bit `OBJECT_ATTRIBUTES`.
- `object_attributes_have_the_processs_pointer_width` (ntfile).
- `a_32_bit_service_is_not_handed_to_the_sandboxs_interception_again` (nt):
  a low-integrity 32-bit process with a patched NtCreateFile. Calling the
  service through its thunk returns `STATUS_ACCESS_DENIED` without calling
  the interception and clears the mark afterwards. The program's own
  CreateFileW calls the interception exactly once.
- `a_sections_basic_information_says_it_may_be_read_and_written_not_run`
  (nt): a section's `OBJECT_BASIC_INFORMATION` grants query, map-read and
  map-write but not map-execute. The test also checks the length-mismatch
  answer and an unknown handle.
