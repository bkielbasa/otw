---
program: backup2926.c
issues: [2926]
prints: "What BackupRead, BackupSeek and BackupWrite answer: a file's streams read whole and in pieces, with security and an alternate stream, empty files, folders, seeks, ending early, bad handles, streams written, on NTFS and FAT32"
kept_as:
  - crates/otw-win32-core/src/win32/nt6/testdata/backup2926-windows.txt
---

# backup2926: `backup2926.c`

`cl /nologo /W3 /MT backup2926.c advapi32.lib`, x64 and x86, as
`backup2926.yml` says (it makes a FAT32 volume in a VHD file), on the
throwaway branch `ci-2926` (deleted), Windows Server 2025 and 2022. All four
print the same.

| Run | What it gave |
| --- | --- |
| 52636989831 | a context used again after its end, and an access violation without a place for one; both since taken out |
| 52637274398 | every part; the FAT32 lines are kept, but for those that name an alternate stream |

What it showed:

- The bytes come from the file's start wherever its pointer was, and the
  file's pointer moves with them.
- An empty file and a folder have no stream; the end is success and 0 bytes.
- Ending early does not clear the program's context. Read with again it
  gives 0 bytes.
- `BackupSeek` past a stream's end moves to the end and fails with
  ERROR_SEEK; in a header or at a stream's end it fails and sets no error.
- `BackupWrite` cuts the file at the end of what it wrote. A stream kind it
  does not know (77, and BACKUP_PROPERTY_DATA) is ERROR_INVALID_DATA after
  the header.
- On FAT32 an alternate stream written is taken and dropped; on NTFS it is
  there afterwards (`:extra:$DATA`).
