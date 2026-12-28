---
program: resenum2450.c resenum2450dll.c resenum2450-mui.ps1
issues: [2450, 2452]
prints: "FindResource and FindResourceEx with a language of the probe's own files with several languages of one resource in each state of the thread's languages, EnumResourceTypes, EnumResourceNames and EnumResourceLanguages (W, A and Ex) with their order, names, stops and errors, LoadString with and without a buffer length, FormatMessage of a module's message, a file with a .mui satellite through each kind of handle, and MapViewOfFile3 and MapViewOfFileNuma2 with an offset of 4 GiB and more"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/resenum2450-windows.txt
  - crates/otw-win32-core/src/win32/testdata/xview32-2452-windows.txt
---

# resenum2450: `resenum2450.c`, `resenum2450dll.c`, `resenum2450-mui.ps1`

Built `cl /nologo /W3 /MT resenum2450.c`, x64 and x86. The probe writes
every file it asks about itself: copies of the helper DLL
`resenum2450dll.c` (one export, no resources) that it fills with
`UpdateResource` ("rich": names and numbers of every kind; "swapped": the
same directory with two numbered types exchanged in the file; one "set"
per list of languages, with RCDATA 1 and string 1 in each). The files
with satellites are made by `resenum2450-mui.ps1` from `resenum2450.rc`
with the SDK's `rc`, `muirct` (`resenum2450.rcconfig`: the string
tables, type 300 and "PICT" are the localized ones) and `link`. Workflow
`resenum2450.yml` on the throwaway branch `ci-2450` (deleted), Windows
Server 2025 and Server 2022 in a matrix. Only the probe's own files are
read; what is printed is counts, sizes, booleans, error codes, the
names and numbers the probe wrote, and the first eight dwords of the
"MUI" resource `muirct` made.

## Runs

- 52297968999, 52301115963: failed to build (the link of LoadString;
  `muirct` refused the first configuration) or to finish
  (`LoadStringW` with a length of -1 faults).
- 52301868920, 52303333804: whole runs of earlier versions.
- 52303812144 (2026-12-28): the kept run. x86 and x64 print the same
  lines but for the banner and the pointer's size; Server 2022 and 2025
  agree but for the build number and LoadStringA's buffer where the
  string is missing and the length 0 (2022 writes a NUL, 2025 nothing).
  The kept files have Server 2025's x64 lines the tests replay
  (`resenum2450-windows.txt`) and the 32-bit view lines, prefixed `x86 `
  (`xview32-2452-windows.txt`).

## What it showed: the resource calls (#2450)

Every line is the same for a module, a file loaded with
LOAD_LIBRARY_AS_DATAFILE, with LOAD_LIBRARY_AS_IMAGE_RESOURCE and with
both.

No resources, a missing type, name, language:

- A file with no resource directory: every call fails with 1812
  (ERROR_RESOURCE_DATA_NOT_FOUND). A handle that is no module: the same,
  but EnumResourceLanguages fails with 193.
- A type that is not there 1813, a name 1814, a language 1815. A
  NULL callback 998.

Types and names:

- `"#10"` is the number 10; so are `"#0010"`, `"#10x"`, `"# 10"`,
  `"#+10"` and `"#4294967306"` (the number is read as the C library
  reads one in base ten and cut to 32 bits). `"#0x0A"` is 0 (not
  found). `"#"`, `"#65546"`, `"#-65526"`, `"#65537"`: 87.
- A name is compared upper-cased, ASCII letters only: a name stored with
  a lower-case letter outside ASCII is found by no spelling.
  `UpdateResource` stores a name `"#77"` as a name, which no call finds.
- A numbered entry is found by a binary search: in the "swapped" file
  the type the order hides is not found by FindResource, while the
  enumeration lists it.

Enumeration:

- The callbacks come in the file's order (names first, then numbers, as
  written), with the handle that was passed, names as text and numbers as
  numbers. The A calls give a name in the ANSI code page, best fit.
- All called back: TRUE; EnumResourceTypes and Names leave the last
  error, EnumResourceLanguages sets it to 0. A callback that says FALSE
  ends it: FALSE and 15106 (ERROR_RESOURCE_ENUM_USER_STOP), whatever
  last error the callback set.
- The Ex calls: flags 0, RESOURCE_ENUM_LN (1), RESOURCE_ENUM_MUI (2),
  both, and 8 list a file without satellites the same, except that 2
  alone fails with 15100 (ERROR_MUI_FILE_NOT_FOUND). Flag 4
  (RESOURCE_ENUM_MUI_SYSTEM): 87. LangId changes nothing in a file
  without satellites.

The language:

- FindResourceEx of a language L (primary and sublanguage): that entry;
  else the entry of L's primary language alone (sublanguage 0); else
  the entry 0; else 1815. No other sublanguage of the same primary
  language, and not the entry 0x400.
- FindResource, and FindResourceEx of 0, 0x400, 0x800, 0xC00, 0x1000,
  0x1400: the entry of that very id if there is one (0 for
  FindResource), else the first found of: each of the thread's preferred
  UI languages followed by its primary language, in the list's order
  (so "de-DE pl-PL" asks 0x407, 0x07, 0x415, 0x15), the user's default
  (0x409, 0x09 here), the thread's locale; else the first entry in the
  file. A neutral thread language ("pl") asks 0x15 only.
- LoadString, FormatMessage with language 0: as FindResource.

LoadString:

- A string of a block that is not there: 0, 1814, the buffer emptied.
  An empty entry of a block that is there: 0, the error left.
- A buffer length of 0 (W): the buffer gets a pointer into the module's
  resource, the result is the length. A NULL buffer: 0 and 87.
  LoadStringA with a length of 0 of a string that is there: -1.
- SizeofResource and LoadResource of no resource: 0 and 87;
  LockResource of none: NULL, the error left.
- FormatMessage of a message that is not in the module: 317.

A file with satellites (`NAME` with a "MUI" resource, `LANG\NAME.mui`):

- The "MUI" resource starts 0xFECDFECD, its size, 0x10000, 0, then the
  file's kind: 0x21 in the main file, 0x22 in a satellite.
- Through the main file's handle FindResource looks in the main file
  first, then in the satellite of the first of the thread's languages
  that has one (the list above; with none preferred, the user's:
  en-US). FindResourceEx of a language L looks in L's satellite first,
  whether or not L is one of the thread's, then in the main file.
- No satellite to look in: 15100 the first time the file is asked
  about, 15105 (ERROR_MUI_FILE_NOT_LOADED) after. A file with a
  satellite beside it but no "MUI" resource: 1812.
- LoadString's pointer for a length of 0 is in the satellite's view.
- EnumResourceTypes and Names list the main file's and the satellite's
  together, names then numbers, each sorted. EnumResourceLanguages lists
  the languages of every satellite there is. The Ex calls: flag 1 the
  main file alone, flag 2 the satellites alone, 0 both; with a LangId
  only that language's satellite (none: 15100 with flag 2, the main
  file's alone with 0).
- The satellite loaded itself is a file like any other.
  `UpdateResource` of a satellite fails with 50; of a main file it
  works.

## What it showed: a view's offset of 4 GiB and more (#2452)

A 32-bit process passes MapViewOfFile3, MapViewOfFile2 and
MapViewOfFileNuma2 a 64-bit offset, and prints what a 64-bit one does.
On a section of 0x23000 bytes an offset past its end fails with 5
(ERROR_ACCESS_DENIED): 0x30000, 4 GiB, 4 GiB + 0x10000,
0x8000000000000000 and 0xFFFFFFFF00000000 alike, so no half of the
offset is dropped (4 GiB + 0x10000 would map as 0x10000 does). On a
reserved section of 4 GiB + 0x20000 bytes with one page committed and
marked at 4 GiB + 0x10000, the view at that offset is committed and
shows the mark, the views at 0, 0x10000 and 4 GiB are reserved and do
not, and 4 GiB + 0x20000 and more fail with 5.

## Not measured

- Windows before Server 2022. The system's and the user's UI language
  other than en-US. A process's preferred UI languages.
- `SetThreadLocale(0x415)` (raw output, not kept: OTW's SetThreadLocale
  keeps no locale to replay it with) moves only the thread locale's
  place in the order above: an entry 0x415 is then found before the
  first in the file, an entry 0x15 is not, and no satellite is chosen
  by it.
