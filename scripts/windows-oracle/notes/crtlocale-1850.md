---
program: crtlocale.c
issues: [1850]
prints: "mui: KERNEL32's UI languages (GetThreadUILanguage, Set/GetThreadPreferredUILanguages in every format and fallback, the process's, the user's and the system's lists, SetThreadUILanguage), GetCPInfoExW/A, GetSystemWindowsDirectoryW/A and EnumCalendarInfoW/A/ExW, as the Delphi run-time asks them at start"
kept_as:
  - crates/otw-win32-core/src/win32/nt6/testdata/mui1850-windows.txt
---

# crtlocale-1850: `crtlocale.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `crtlocale.c` run as `crtlocale.exe ucrtbase mui`, built for x86 and x64 | the thread's, the process's, the user's and the system's UI languages in names and IDs, with and without fallbacks, the buffer sizes, what SetThreadPreferredUILanguages, SetProcessPreferredUILanguages and SetThreadUILanguage take and refuse, another thread's list; GetCPInfoExW/A of 22 code pages; GetSystemWindowsDirectoryW/A and GetWindowsDirectoryW at six buffer sizes; EnumCalendarInfoW/A/ExW of seven locales' calendars and of each calendar type | `crates/otw-win32-core/src/win32/nt6/testdata/mui1850-windows.txt` (the x86 run's `mui` lines, its one line with a non-ASCII byte left out; the x64 run printed the same), replayed in `nt6/mui_tests.rs`, `nt6/calendar_tests.rs`, `nt6/cpinfo_tests.rs` and `nt6/windir_tests.rs` |

Runs 51506239318 and 51506597992 (2026-12-24, Windows Server 2025
10.0.26100, `windows-2025`, on branch `ci-1850`, a trimmed workflow
building `crtlocale.c` with `cl /MT` for x86 and x64 and running both).
The second run added code pages and calendar types; the kept file is
its output. What it settled:
- a list the resource loader goes by (no flag, MUI_MERGE_USER_FALLBACK,
  MUI_MERGE_SYSTEM_FALLBACK alone or with it) is the thread's
  languages, the process's, en-US and "en", each once; with the system
  fallback each is followed by its neutral language ("pl-PL", "pl");
  MUI_THREAD_LANGUAGES gives the thread's alone (none: count 0, size 2,
  two NULs); MUI_LANGUAGE_ID with MUI_LANGUAGE_NAME, or
  MUI_THREAD_LANGUAGES with a fallback, is ERROR_INVALID_PARAMETER;
- the IDs are four upper-case hex digits ("040C"); the size counts the
  list's last extra NUL ("en-US|en||" is 10);
- a buffer too small: FALSE, ERROR_INSUFFICIENT_BUFFER, the count and
  the size needed written, and the buffer's first two units 0 (the
  entries that fit with one unit after them copied first); a NULL
  buffer with a size that is not 0 is ERROR_INVALID_PARAMETER;
- a Set list keeps the first five languages, each once, names in
  Windows' spelling ("de-de" is "de-DE"); an entry that is no language is
  skipped, a list of none fails with ERROR_GEN_FAILURE, or
  ERROR_NOT_SUPPORTED for LOCALE_USER_DEFAULT's 0400; no list or an
  empty one clears it and leaves the count; the filters take no list
  and change nothing in the list; the process takes no filter;
- a new thread starts with no list of its own;
- SetThreadUILanguage(id) sets the thread's list to that language and
  returns it; 0 returns the thread's first; 0x1234 fails with
  ERROR_FILE_NOT_FOUND, 0x0400 with ERROR_NOT_SUPPORTED, both returning
  the thread's first;
- an empty process list leaves GetProcessPreferredUILanguages' count
  as it was (size 2);
- not replayed: while the process's list was ru-RU (set by ID),
  GetThreadUILanguage gave 0409, where with pl-PL and de-DE (by name)
  it gave 0415;
- GetCPInfoEx: CP_ACP and CP_THREAD_ACP are 1252, CP_OEMCP 437, CP_MACCP
  10000; the name is the number in five columns, a space and the
  description in parentheses, written with its NUL and nothing after
  it; 1200 and 12345 are ERROR_INVALID_PARAMETER, flags
  ERROR_INVALID_FLAGS, no structure ERROR_INVALID_PARAMETER;
  CPINFOEXW is 544 bytes, CPINFOEXA 284;
- GetSystemWindowsDirectory is GetWindowsDirectory's C:\Windows: a
  buffer too small gets nothing, the size needed is returned;
- en-US has calendars 1 and 2; each type's values are the formats a
  user picks from, the one in use first; CAL_IYEAROFFSETRANGE and the
  13th month give no call and TRUE; CAL_RETURN_NUMBER and
  LOCALE_NOUSEROVERRIDE change nothing; a type that is none is
  ERROR_INVALID_FLAGS, a calendar or locale that is none, or no
  callback, ERROR_INVALID_PARAMETER; the callback's FALSE ends it with
  TRUE. ja-JP, zh-TW and ko-KR have eras of their own (not replayed:
  OTW has no such calendars).
