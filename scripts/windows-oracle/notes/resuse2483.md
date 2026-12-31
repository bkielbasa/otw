---
program: resuse2483.c resuse2483.rc resuse2483-body.rc resuse2483a.rcconfig resuse2483b.rcconfig resuse2483c.rcconfig resuse2483-build.ps1
issues: [2483, 2482]
prints: "Which language's variant of a resource LoadMenu, CreateDialogParam, DialogBoxParam, LoadAccelerators, LoadBitmap, LoadIcon, LoadCursor, LoadImage, LoadString and FindResource give of the probe's own files with a resource in several languages and of files with .mui satellites, in each state of the thread's preferred UI languages and of SetThreadLocale; FormatMessage with FORMAT_MESSAGE_FROM_HMODULE (and FROM_SYSTEM) by message and language with its last errors; GetFileVersionInfo and GetFileVersionInfoEx with each of the flags; what SetThreadLocale keeps and refuses, per thread"
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/resuse2483-windows.txt
---

# resuse2483: `resuse2483.c` and its resource files

Built `cl /nologo /W3 /MT resuse2483.c`, x64 and x86. Its files are
built by `resuse2483-build.ps1` with the SDK's `rc`, `muirct` and `link`
from `resuse2483.rc` (which includes `resuse2483-body.rc` once per
language) and the helper DLL of `resenum2450dll.c`: "seta" (every
resource 1 in US English, Polish and German), "setb" (Polish and
German), "setc" (the neutral language, Polish and German); "sata",
"satb" and "satc", main files with en-US and pl-PL satellites, split by
the three `.rcconfig` files (which types are in the satellites; "satc"
has the version in both); "alone" and "plonly", "sata" with no satellite
and with the Polish one alone. The message tables are `.bin` files the
script writes (the resource compiler takes a message table only from a
file). Workflow `resuse2483.yml` on the throwaway branch `ci-2483`
(deleted), Windows Server 2025 and Server 2022 in a matrix.

Only the probe's own files are read. What is printed is the probe's own
marker of the variant found (a text "en", "pl", "de", "nn"; an ID; a
bitmap's width; an icon's colour; a cursor's hot spot; a file version),
error codes, counts, LANGIDs and LCIDs. A message of the system is
printed as "other".

## Runs

- 52312911165: the resource compiler refused the message table written
  as a statement of type 11; the rest was built without. The
  accelerator's line had its arguments in the wrong order.
- 52313897503: whole, but the files were freed between the states:
  USER32 keeps an accelerator table by its resource's address and an
  icon by its module, so some lines showed an earlier state's.
- 52314901874 (2026-12-28): the kept run, the files staying loaded. The
  four outputs (x86 and x64, Server 2022 and 2025) are the same line for
  line. The kept file has 148 of Server 2025's x64 lines.

## What Windows does

- Every loader gives the variant FindResource finds, for a module and
  for a file loaded as a data file, in every state: the neutral one if
  the resource has it, else the first of the thread's preferred UI
  languages, the user's, the thread's locale, the first in the file.
  Through a main file's handle a type the satellites have comes from the
  satellite of the first of the thread's languages that has one.
- A resource that is missing: ERROR_RESOURCE_NAME_NOT_FOUND from
  LoadMenu, CreateDialogParam, DialogBoxParam (which returns -1),
  LoadAccelerators, LoadBitmap, LoadString; from LoadIcon, LoadCursor
  and LoadImage of an icon or a cursor ERROR_RESOURCE_TYPE_NOT_FOUND,
  also where the satellite is not there (the others:
  ERROR_MUI_FILE_NOT_FOUND the first time, ERROR_MUI_FILE_NOT_LOADED
  after).
- LoadIcon, LoadCursor and LoadImage with LR_SHARED give the handle of
  the first load of that module and name whatever the languages are
  later ("shared" lines, not kept).
- FormatMessage with FORMAT_MESSAGE_FROM_HMODULE finds the message table
  as FindResourceEx finds resource 1 of type 11 with the language given
  (0, 0x400, 0x800: the thread's languages; a language: that one, else
  its primary language alone, else the neutral one, else
  ERROR_RESOURCE_LANG_NOT_FOUND) and looks for the message in that one
  table: ERROR_MR_MID_NOT_FOUND where it has not, whatever another
  language's table has. With a main file a language given is looked for
  in that language's satellite, then its neutral language's; the error
  is the last one's. 0xC00 of a main file gave the en-US satellite's
  table with pl-PL preferred, and the pl-PL one's where there was no
  en-US satellite.
- With FORMAT_MESSAGE_FROM_SYSTEM as well the module's message wins; the
  system's is taken where the module's table has not the message or its
  satellite is not there, not where it has no table in the language
  (ERROR_RESOURCE_LANG_NOT_FOUND stays) or no table at all
  (ERROR_RESOURCE_TYPE_NOT_FOUND, run 52312911165). A message of the
  system in a language Windows has no system satellite of:
  ERROR_MUI_FILE_NOT_FOUND, then ERROR_MUI_FILE_NOT_LOADED.
- GetFileVersionInfo of a file with its version in several languages
  gives one as FindResource would. GetFileVersionInfoEx: flags 0 are 2
  (FILE_VER_GET_NEUTRAL), 3 the plain call. They differ only where the
  thread's locale decides: with the locale Polish and a file in Polish
  and German, flags 1 give the Polish block, 0 and 2 the German one,
  and the plain call the Polish block with the German one's fixed file
  information. A main file with a version gives its own whatever its
  satellites have; one without gives the thread's satellite's with
  flags 1 and 3 and ERROR_RESOURCE_TYPE_NOT_FOUND with 0 and 2.
- SetThreadLocale keeps a language's LCID as given (0x415, 0x809, 0x7F,
  0x15, 0x10407), makes 0, 0x400, 0x800, 0xC00 and 0x1000 the user's
  (0x409), and refuses 0x1400, 0x1234, 0x3FF, 0x20409 and 0x10415 with
  ERROR_INVALID_PARAMETER. The locale is the thread's own: a new thread
  starts with the user's. GetThreadUILanguage does not change with it.

## Not measured

- A numbered resource out of order in the directory (Windows searches
  it by halves, `resenum2450`).
- FORMAT_MESSAGE_FROM_SYSTEM after ERROR_RESOURCE_DATA_NOT_FOUND or
  ERROR_RESOURCE_NAME_NOT_FOUND from the module.
- Which sorts SetThreadLocale takes of which language, beyond the ones
  listed.
- 0xC00 in any other state than the two above.
