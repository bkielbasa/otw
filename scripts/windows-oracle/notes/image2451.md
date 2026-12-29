---
program: image2451.c image2451dll.c
issues: [2451]
prints: "The file of a running exe, of a DLL loaded plainly, as an image resource, as a data file and exclusively, of an image section, its view and a view of the file's bytes: what CreateFile with each access, share mode and disposition, DeleteFile, FILE_FLAG_DELETE_ON_CLOSE, SetFileInformationByHandle's dispositions and renames, MoveFileEx, CopyFile, ReplaceFile, SetFileAttributes, streams, hard links, a rename of its folder, SHFileOperation, _wfopen and _wremove answer meanwhile and after FreeLibrary, ExitProcess, TerminateProcess and a crash; what loads a file some handle has open; LoadLibraryEx as a data file of API set names and of a system DLL loaded later; LoadString of a view without its bit"
kept_as:
  - crates/otw-win32-core/src/win32/testdata/image2451-windows.txt
---

# image2451: `image2451.c`, `image2451dll.c`

Built `cl /nologo /W3 /MT image2451.c`, x64 and x86, with the helper DLL
`cl /nologo /W3 /LD image2451dll.c`; run as `image2451.exe DLL`. The exe
starts copies of itself as the child processes. Workflow `image2451.yml`
on the throwaway branch `ci-2451` (deleted), Windows Server 2025 and
Server 2022 in a matrix. Every case starts from a folder with a fresh copy
of the image alone. It prints codes, booleans and the state of three
names, and of a system DLL only which resource types it has.

## Runs

- 52404829306 (2026-12-29): opens, dispositions, deletes, renames, ends,
  loads of an open file, names.
- 52405384627 (2026-12-29): and hard links, SHFileOperation, the C
  library, the API set names with an empty PATH. The shared lines as
  before, but for LoadString of a view without its bit (below).
- 52406873791 (2026-12-29): and ReplaceFile's cases. The shared lines as
  before. The kept file is this run's, checked against all four outputs.

x86 and x64 agree in every line. Server 2022 differs where the kept file
has a line `2022`: DeleteFile of a file with a view of its bytes, and of
one of two names of a loaded file, is ERROR_ACCESS_DENIED there (OTW
answers as Server 2025).

## What it showed: a loaded image's file

The program's exe, a DLL, LOAD_LIBRARY_AS_IMAGE_RESOURCE, an image section
and its view all answer alike, whichever process has it loaded:

- Opened with FILE_WRITE_DATA (GENERIC_WRITE, GENERIC_ALL,
  MAXIMUM_ALLOWED), whatever the share mode, by any of its names: 32.
  Any other access opens it, FILE_APPEND_DATA alone and DELETE among them,
  and its streams are written. CREATE_ALWAYS and TRUNCATE_EXISTING: 32
  whatever the access. CREATE_NEW: 80.
- DeleteFile, FILE_FLAG_DELETE_ON_CLOSE (the open fails),
  FileDispositionInfo and FileDispositionInfoEx with any flags: 5.
- Renamed away, with its folder too, moved over another file, copied from,
  linked to, its attributes set, left to MOVEFILE_DELAY_UNTIL_REBOOT: ok.
- Another file moved over it (MoveFileEx, FileRenameInfo, with POSIX
  semantics too): 5. Copied over it: 32.
- With another hard link left, DeleteFile, FileDispositionInfoEx without
  FORCE_IMAGE_SECTION_CHECK and a move over one name work; the other
  dispositions and FILE_FLAG_DELETE_ON_CLOSE are 5.
- After a rename the refusals are the new name's; a file made by the old
  name is free. GetModuleFileName still says the old name, and
  LoadLibrary of either name answers the module that is loaded.
- `_wfopen` to write: errno 13, _doserrno 32. SHFileOperation: a delete
  0x20, a copy over it 0x7C, a move over it 0x78, a rename 0; nothing
  aborted.

LOAD_LIBRARY_AS_DATAFILE, and a view of the file's bytes: opened to write
and moved over; CREATE_ALWAYS, TRUNCATE_EXISTING and CopyFile over it are
1224 (ERROR_USER_MAPPED_FILE), FileDispositionInfo and
FileDispositionInfoEx without POSIX_SEMANTICS or with the image check 5.
LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE: as well a handle that shares reading
and deleting.

ReplaceFile works on all of them: the loaded file goes to the backup's
name, and without a backup stays as `NAME~RFxxxxx.TMP` in the folder. A
loaded image as the backup to replace is 1175, as the replacement 32. A
handle on the replaced file must share deleting; one that reads the
replacement refuses it (32) whatever it shares.

The end: the last FreeLibrary; ExitProcess, TerminateProcess and a crash,
with the process's handle still open. The file is written and deleted at
once.

Loading a file that is open: a handle that does not share reading, or
that writes, whatever it shares: 32, from CreateProcess, LoadLibrary and
LoadLibraryEx with each flag. (An image section or a view is made of a
file a writer sharing reading has open.) A handle opened before with
DELETE access does not delete it by FileDispositionInfo: 5.

## What it showed: data files (what #2420 left)

- An API set's name with a data file flag is searched for as any file's.
  The system folder has none (`System32\downlevel` does): with
  LOAD_LIBRARY_SEARCH_SYSTEM32, with an empty PATH and by its path in
  System32 it is ERROR_FILE_NOT_FOUND. The view `datafile2420.c` got came
  from a folder on the runner's PATH. An `ext-ms-` name and a set that
  does not exist are ERROR_FILE_NOT_FOUND. A plain load answers the host's
  module, or ERROR_MOD_NOT_FOUND for a set that does not exist.
- winmm.dll, which the program does not import: a view, and
  GetModuleHandle does not find it. After LoadLibrary, by its name or its
  path and with each flag: the module, the last error left as it was, a
  FreeLibrary more needed. After the last FreeLibrary: a view again.
- LoadString of a view of shell32's bytes without the handle's bit: 0,
  with 1813 in the first run and 1814 in the later ones. #2420's own small
  DLL answered 998 (ERROR_NOACCESS), as FindResource does: OTW's answer.

Replayed by `image2451_tests.rs` (`win32::xview::tests::image_files`) and
`datafile2451_tests.rs` (`win32::xview::tests::datafile::leftovers`).
Not replayed: the section and view kinds (OTW's sections do not hold their
file) and streams.
