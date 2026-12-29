---
program: datafile2420.c datafile2420dll.c
issues: [2420, 2421]
prints: "LoadLibraryEx with LOAD_LIBRARY_AS_DATAFILE, _AS_IMAGE_RESOURCE, _AS_DATAFILE_EXCLUSIVE and their combinations of the probe's own DLL and exe (of the process's width and of the other), of files that are no PE, of names and of system DLLs: the handle's low bits, the view, what FindResource, LoadResource, SizeofResource, LoadString, FormatMessage, LoadIcon, LoadImage, LoadBitmap, LoadMenu, LoadAccelerators, CreateDialog, the EnumResource calls, GetProcAddress, GetModuleHandle(Ex), GetModuleFileName, DisableThreadLibraryCalls and FreeLibrary answer for it, how the file opens meanwhile; NtMapViewOfSectionEx and MapViewOfFile3 with a NUMA node, a partition, attribute flags, an image machine and alignments; NtUnmapViewOfSectionEx's flags, addresses and process handles"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/datafile2420-windows.txt
  - crates/otw-win32-core/src/win32/testdata/xviewex2421-windows.txt
---

# datafile2420: `datafile2420.c`, `datafile2420dll.c`

Built `cl /nologo /W3 /MT datafile2420.c`, x64 and x86. The helper DLL
`datafile2420dll.c` (one export) is linked with the resources of
`datafile2420dll.rc` (a string table, three RCDATA, an icon, a bitmap, a
message table, a menu, accelerators, a dialog, a version block; the
icon, the bitmap and the message table are written by
`datafile2420.exe make FOLDER`, the probe's own bytes), as
`dll2420-xNN.dll`; the probe built again with the same resources is
`exe2420-xNN.exe`, an exe to load as a data file. Each build loads the
other width's DLL and exe too. Workflow `datafile2420.yml` on the
throwaway branch `ci-2420` (deleted), Windows Server 2025 and Server 2022
in a matrix. Every case loads a copy of its own of the file. No address
and no resource's contents are printed: counts, sizes, booleans, error
codes. Of the system DLLs only which resource types they have.

## Runs

- 51944462417 (2026-12-26): Server 2025 and 2022 agree line for line
  but for "deleted while loaded" of a file loaded with
  LOAD_LIBRARY_AS_DATAFILE (TRUE on 2025, ERROR_ACCESS_DENIED on 2022)
  and the sizes of the probe's own images. x86 and x64 agree in every
  data file line; they differ in where views go (below 2 GiB) and in
  which image machine is the process's. The kept files have the x64
  Server 2025 lines the tests replay, and the x86 lines that differ,
  prefixed `x86 `.

## What it showed: LoadLibraryEx as a data file (#2420)

The handle and the view (a file that is not loaded):

- LOAD_LIBRARY_AS_DATAFILE (0x2), LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE
  (0x40), and 0x2 with DONT_RESOLVE_DLL_REFERENCES: the handle has bit 0
  set; the view is MEM_MAPPED, PAGE_READONLY, as long as the file up to
  a page: the file's bytes.
- LOAD_LIBRARY_AS_IMAGE_RESOURCE (0x20), alone or with 0x2 or 0x40: bit
  1; the view is MEM_IMAGE, as long as the image.
- 0x2 together with 0x40 (with or without 0x20), and a file handle
  given: ERROR_INVALID_PARAMETER.
- The last error is 0 after a view was mapped. Every load is a view of
  its own (the same flags twice: two handles).
- A DLL or an exe, of the process's width or the other, named `.dll`,
  `.dat` or without an extension (by its path): all the same. A plain
  load of the other width's file is ERROR_BAD_EXE_FORMAT.
- With LOAD_LIBRARY_SEARCH_SYSTEM32, LOAD_WITH_ALTERED_SEARCH_PATH,
  LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR or _SEARCH_DEFAULT_DIRS added to 0x2:
  as 0x2.

A module that is loaded:

- Named by its path or its name with any of the flags: the module
  itself, no bit, the last error left as it was (kernel32.dll,
  ntdll.dll, user32.dll, and the probe's DLL once it was loaded
  plainly). A file of the same name in another folder is a view of its
  own. A file loaded as a data file does not stand in the way of a plain
  load of it, which goes elsewhere.

The resource calls, on each kind of handle and on a module's alike:

- FindResource by ID, by name (in any case), by `#7`, with the type as
  `#10`: found, the entry and the bytes inside the view, SizeofResource
  the resource's size, the bytes the resource's. A name that is not
  there ERROR_RESOURCE_NAME_NOT_FOUND (1814), a type that is not
  ERROR_RESOURCE_TYPE_NOT_FOUND (1813), a file with no resources
  ERROR_RESOURCE_DATA_NOT_FOUND (1812). FindResourceEx with language 0,
  0x409, 0x400 and 0x800 finds the US English resource; 0x415 and 0x9
  are ERROR_RESOURCE_LANG_NOT_FOUND (1815).
- LoadStringW and LoadStringA give the strings (and, with a buffer
  length of 0, a pointer into the view); an ID with no block is 0 with
  1814, an empty entry 0. FormatMessage(FORMAT_MESSAGE_FROM_HMODULE)
  reads the message table; a message that is not there is 317.
- LoadIcon, LoadImage (icon, shared icon, bitmap), LoadBitmap, LoadMenu,
  LoadAccelerators and CreateDialogParam work; a resource that is not
  there is 1813.
- EnumResourceTypes, EnumResourceNames and EnumResourceLanguages list
  the same as for the module (10 types; RCDATA: `NAMED` first, then the
  IDs).
- The view's address without the handle's bits: an image view (bit 1)
  answers as the handle; a view of the file's bytes (bit 0) is
  ERROR_NOACCESS (998) from FindResource and LoadString.

The module calls:

- GetProcAddress (by name and by ordinal), GetModuleFileName,
  DisableThreadLibraryCalls, GetModuleHandleEx of an address in the view
  and of the handle: FALSE or 0 with ERROR_MOD_NOT_FOUND (126), with the
  bits and without. GetModuleHandle(Ex) of the file's name or path does
  not find it.
- FreeLibrary: TRUE, the view gone; again FALSE with
  ERROR_BAD_EXE_FORMAT (193); of the view's address without the bits
  FALSE with ERROR_MOD_NOT_FOUND, the view left.

The file meanwhile:

- 0x2: it opens for reading whatever the share mode, for writing and
  with DELETE access, and is renamed.
- 0x40: opening it with a share mode without FILE_SHARE_READ, or for
  writing, is ERROR_SHARING_VIOLATION.
- 0x20 (an image): opening it for writing is ERROR_SHARING_VIOLATION,
  deleting it ERROR_ACCESS_DENIED.

Files that are no PE, names:

- A text file, a file of one byte, `MZ` with no `PE` where the header
  says, a header past the end: ERROR_BAD_EXE_FORMAT with every flag. An
  empty file: ERROR_FILE_INVALID (1006) with 0x2 or 0x40,
  ERROR_BAD_EXE_FORMAT with 0x20. `MZ` and `PE` and nothing else: loaded
  with 0x2 and 0x40 (no resources: 1812), ERROR_BAD_EXE_FORMAT with
  0x20. A file that is not there: ERROR_FILE_NOT_FOUND (a plain load:
  ERROR_MOD_NOT_FOUND). A folder: ERROR_ACCESS_DENIED.
- A name with no folder is searched for as a DLL's is, `.dll` added to
  a name without an extension (`version`, a DLL in the program's
  folder); `version.` is ERROR_FILE_NOT_FOUND; an empty name
  ERROR_INVALID_PARAMETER.
- An API set's name (`api-ms-win-core-synch-l1-2-0.dll`) is a view of
  the API set's own file, bit set. (Found on the runner's PATH, not in
  the system folder: `image2451.md`.)
- The other width's system DLL by its path (SysWOW64, Sysnative): a
  view as any file; a plain load ERROR_BAD_EXE_FORMAT.

System DLLs that are not loaded (shell32, comctl32, comdlg32, imageres,
notepad.exe): a view with the bit, their resource types listed
(version, MUI and what each has), the version resource found, the first
icon group loaded as an icon; a string of the `en-US` `.mui` file loads
through the main file's handle and FindResource finds its block there.

OTW's own difference: a DLL OTW provides itself has no module to tell
loaded from not. NTDLL, KERNEL32, KERNELBASE and the DLLs the program's
image imports count as loaded; any other is OTW's own file of it
(`system_files`), with its export directory and its version resource.

Not in OTW (follow-ups): FindResourceEx's language, EnumResourceTypes
and EnumResourceLanguages (for any module), the `.mui` file's resources
through the main file's handle, an image view's file refusing a writer.

Replayed by `datafile2420_tests.rs` (`win32::xview::tests::datafile`).

## What it showed: the extended views (#2421)

NtMapViewOfSectionEx with one extended parameter, a view of 0x1000
bytes of a paging file's section (MapViewOfFile3 in brackets):

- A NUMA node (type 2): node 0 maps; node 1, 200, 0xFFFFFFFF and node 0
  with the high half of the value set are STATUS_INVALID_PARAMETER (the
  runner has one node). (MapViewOfFile3: the same,
  ERROR_INVALID_PARAMETER.)
- A partition handle (type 3) and a user physical handle (type 4), 0,
  no handle or an event: STATUS_INVALID_PARAMETER.
- Attribute flags (type 5): 0 maps; every bit tried (0x1 to 0x100, the
  top bit) is STATUS_INVALID_PARAMETER. (MapViewOfFile3:
  ERROR_INVALID_PARAMETER for 0 too.)
- An image machine (type 6): 0 maps. Of a data section any machine is
  STATUS_INVALID_PARAMETER. Of an image section the image's own machine
  maps (with the status a view without the parameter has:
  STATUS_SUCCESS, or for the other width's image
  STATUS_IMAGE_MACHINE_TYPE_MISMATCH 0x4000000E in the 64-bit process
  and STATUS_IMAGE_NOT_AT_BASE 0x40000003 in the 32-bit one); any other
  machine is STATUS_NOT_SUPPORTED (0xC00000BB). (MapViewOfFile3:
  ERROR_INVALID_PARAMETER whatever the machine.)
- Types 7, 8, 9 and 255, a reserved bit set beside the type, a node
  twice: STATUS_INVALID_PARAMETER. A node and attribute flags of 0
  together map.
- An alignment in the address requirements, 64 KiB or any other
  (0x1000, 1, 0x20000, 1 MiB, 4 MiB, 0x10001, 1 GiB), alone, with a
  highest address, in the child: STATUS_INVALID_PARAMETER.

NtUnmapViewOfSectionEx(process, address, flags), exported with
ZwUnmapViewOfSectionEx:

- Flags 0 and 1 (MEM_UNMAP_WITH_TRANSIENT_BOOST) unmap as
  NtUnmapViewOfSection does: by any address in the view (its last byte
  too), once (again STATUS_NOT_MAPPED_VIEW); in another process; the
  byte after the view, committed memory, a free address and 0 are
  STATUS_NOT_MAPPED_VIEW.
- Flags 2 (MEM_PRESERVE_PLACEHOLDER) and 3 of a view that replaced no
  placeholder: STATUS_CONFLICTING_ADDRESSES (0xC0000018), the view left.
  Of a view that replaced one: STATUS_SUCCESS, the placeholder there
  again (MEM_RESERVE, MEM_PRIVATE); of the placeholder itself
  STATUS_NOT_MAPPED_VIEW.
- Any other flag (4, 8, 0x10, 0x8000, 0x80000000):
  STATUS_INVALID_PARAMETER_3 (0xC00000F1), before the process handle
  and the address are looked at.
- The process handle: needs PROCESS_VM_OPERATION
  (STATUS_ACCESS_DENIED), no handle STATUS_INVALID_HANDLE, an event
  STATUS_OBJECT_TYPE_MISMATCH.
- An image's view is unmapped by an address inside it.

Replayed by `xviewex2421_tests.rs` (`win32::xview::tests::leftovers2421`).
