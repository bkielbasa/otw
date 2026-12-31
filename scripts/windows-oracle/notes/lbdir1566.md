---
program: lbdir1566.c
issues: [1566, 1586, 1587]
prints: "(#1566) what LB_DIR, LB_ADDFILE, CB_DIR, DlgDirList(ComboBox) and DlgDirSelect(ComboBox)Ex give for a folder of known files: return values, last errors, the items and their order, the path buffer, the static's text and the current directory"
kept_as:
  - crates/otw-win32-controls/src/win32/testdata/lbdir1566-windows.txt
---

# lbdir1566: `lbdir1566.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `lbdir1566.c` (`lbdir1566.exe`; `lbdir1566.yml` builds it for x86 and x64 and runs both on Server 2025 and 2022) | It makes `C:\lbdir1566` (plain, read-only, hidden, system and no-archive files, long, mixed-case, spaced and non-ASCII names, folders, a hidden one), maps `X:` to it, and prints a line a case: `KIND FORM STYLE ATTR "PATH" ret= err= [N] items` for LB_DIR (`lb`), CB_DIR (`cb`), LB_ADDFILE (`add`) in W and A boxes, unsorted and sorted, with and without an item before; `dl`/`dlc` lines for DlgDirList(ComboBox) with the path buffer after (`spec=`), the static's text and the current directory; `sel`/`selc` for DlgDirSelect(ComboBox)Ex; round 2: where a sorted box puts bracketed texts (`addstring`), LB_DIR and LB_ADDFILE into a sorted box holding items (`held`), the drive items, more DlgDirList flags, the static's text at ten widths; rounds 3 and 4: a sorted box's comparison (`order`, `pair`) and the file calls the paths go through (`file`) | `crates/otw-win32-core/src/win32/testdata/lbdir1566-windows.txt` (Server 2025, x64, round 4's run; the DlgDirList lines for `""` and `..`, which list the runner's own `C:\`, left out). Replayed by `controls/dir_list_tests.rs`, 32- and 64-bit |

## Runs

- 51287532570 (2026-12-23, branch ci-1566): round 1. Server 2022 and 2025, x86 and x64 agree but for the case of the current directory after DlgDirList of an absolute path to the folder that is current already (2022 x64: as it was, `C:\lbdir1566`; the others `C:\LBDIR1566`) and the runners' own `C:\` files.
- 51288190515 (2026-12-23, branch ci-1566): rounds 1 and 2. The same agreement.
- 51291839655 (2026-12-23, branch ci-1566): round 3 (`order`, `locale`, `file` lines): a sorted box's order of 40 texts beside CompareStringW's and lstrcmpiW's; FindFirstFileW, SetCurrentDirectoryW and GetFullPathNameW of the paths DlgDirList takes apart.
- 51292496995 (2026-12-23, branch ci-1566): round 4 (`pair` lines): two texts given a sorted box one way round and the other; kept (2025 x64, rounds 1 to 4; `GetFullPathNameW("")`'s answer, the runner's own path, replaced by `~`).

## What Windows does

- LB_DIR (CB_DIR is the combo's list's) lists what FindFirstFile finds for the path, in its order (NTFS's), names as on the disk (no case change), a folder as `[name]` (`[..]` too, never `.`), then with DDL_DRIVES `[-c-]` for each drive in small letters. Hidden, system and folder entries only when the flags ask for each of their attributes (the `..` of a drive's root is hidden and system: `[..]` there needs 0x16); read-only and archive bits list nothing more; DDL_EXCLUSIVE: only entries with one of the attributes asked (0x8000 lists nothing). DDL_POSTMSGS changes nothing.
- It answers the index of the box's last item, whatever it added: LB_ERR for a box left empty, 0 for a box holding one item when nothing matched. The box's own items stay. Last error: 18 (ERROR_NO_MORE_FILES) after a listing, FindFirstFile's when nothing was found (2, or 3 for a missing folder or an empty path), 0 when the drives were listed.
- A sorted box puts each where it sorts; the drives go at the end. The box compares as CompareStringW(NORM_IGNORECASE) (which lstrcmpiW agrees with; locale 0409), but a text that starts with `[` comes after one that starts with a letter or digit (`zz`, `0`, `9z`, `é`, `ż`, `Α`, `一`, `ª`, `²`, `A`), and the other way round; against `!`, ` a`, `_`, `~`, `-b`, `]`, `[b]` CompareStringW decides. That comparison is not transitive (`[a` < `\` < `a` by CompareStringW, yet `[a` > `a` by the rule), so where a text goes hangs on the items the box's halving search compares it with: `!y abc Zebra zz [..] [-a-] [aa] [x [-z-] [zz] ]q _x -b` for round 2's texts in their order, round 3's 40 with `[a` among the symbols and `[` last. A search that halves [low, high) with the middle at (low + high) / 2, going right on equal, gives both.
- An A box's names: a character the code page lacks as its best fit (`z\xf3lw.dat` for `żółw.dat`).
- LB_ADDFILE adds the name of the first thing FindFirstFile finds (`plain.TXT` adds `Plain.txt`, `*.txt` the first, a folder `[SubDir]`), where it sorts in a sorted box; its index; LB_ERR with FindFirstFile's error when there is none.
- DlgDirList: the path is made capitals (the W form's buffer at once, even when it fails; the A form's only when it works), split into a folder and a name with wildcards; a path without wildcards is a folder whose names are `*`. It changes the current directory to the folder (failing: 0, last error 2 for a missing folder, 1417 ERROR_NO_WILDCARD_CHARACTERS for a path without wildcards that is no folder), leaves the name in the buffer, empties the box, lists the files the name finds (the flags without DDL_DIRECTORY and DDL_DRIVES; none with DDL_EXCLUSIVE and DDL_DIRECTORY), then with DDL_DIRECTORY every folder (`*.*`; hidden and system ones as the flags ask), then with DDL_DRIVES the drives. The static shows the current directory in small letters, shortened to its width: `c:\...\subdir\name`, `c:\...\name`, else `c:\...`. A list or static id the dialog lacks: left out, it still answers 1. DDL_POSTMSGS: the box fills once the posted messages are done (OTW fills it at once). DlgDirListComboBox the same with CB_DIR.
- DlgDirSelectEx: the selected item as a path: `name\` for `[name]` (`..\` for `[..]`), `c:` for `[-c-]`, both answering 1; a file's name, 0; cut to the room with its NUL. Nothing selected: 0, the W buffer left, the A buffer emptied. The current directory is not changed.
- DlgDirList with DDL_DRIVES alone lists the drives alone (no files).
- The file calls (round 3, current directory `C:\lbdir1566`): FindFirstFileW `""` ERROR_PATH_NOT_FOUND (3), `missing` 2, `missing\` 87, `missing\sub` 3; SetCurrentDirectoryW `""` 123, `missing` and `missing\` 2, `missing\sub` 3, a file 267. Drive-relative paths: `X:` is `X:\` (not the current drive), `X:SubDir` `X:\SubDir`, `C:` the current directory, `X:*.txt` finds (OTW: #1586).
- Not replayed: DlgDirList with an empty path (it listed the runner's `C:\` files and the folder's folders) and `..` (the runner's root); the static at 30 pixels (`c:\...\`, wider than the static).

## Round 5 (#1586, #1587)

Run 51296549993 (2026-12-23, branch ci-1586): `round5()` at the end of
`lbdir1566.c` (its child is the program run as `lbdir1566.exe child`).
Server 2022 and 2025, x86 and x64 agree but for the runner's own
variables (their count; the `=D:` the runner's cmd.exe gave, its own
folder, kept as `~`). Kept: the `dr*`, `mk` and `ord` lines (2025 x64).
Replayed by `controls/dir_list_round5_tests.rs` (`dr*`) and
`controls/dir_list_tests.rs` (`ord`).

- A drive-relative path (`X:`, `X:name`, `X:*.txt`, `X:..\a`; the letter
  in either case) on the current directory's drive is in the current
  directory; on another drive in the folder its `=X:` environment
  variable names (`=X:=X:\SubDir`), else in the drive's root, the letter
  a capital (`x:SubDir` is `X:\SubDir`). The variable is taken as it is
  (`x:\subdir` gives `x:\subdir\a`, `X:\SubDir\` gives `X:\SubDir\\a`,
  `C:\Windows` for X: gives `C:\Windows\a` and SetCurrentDirectoryW("X:")
  goes there) when it is a full path of a folder that is there; a
  removed folder, `junk`, `X:SubDir` and `\\?\X:\SubDir` give the root.
  Variable names in any case (`=x:`). FindFirstFileW, GetFileAttributesW,
  CreateFileW and SetCurrentDirectoryW take the path the same way; a
  drive that is not there: GetFullPathNameW `Q:\a`, the others error 3.
- Making such a path full when the drive has no `=X:` variable sets it to
  the root (`=Q:=Q:\` after GetFullPathNameW("Q:a"), a drive that is not
  there too); SetCurrentDirectoryW never sets or changes one (also not
  the drive it leaves).
- The C runtime: `_wchdir` sets the new current directory's drive's
  variable (`_wchdir("C:")` with none: `C:\`, `=C:=C:\`); `_wgetdcwd` of
  another drive is its variable's folder or root, of a drive that is not
  there NULL with errno EACCES after the invalid parameter handler;
  `_wfullpath` and `_wfopen` take the path as GetFullPathNameW does;
  `environ` has none of the `=` variables and `getenv("=X:")` finds
  nothing.
- A child started without an environment of its own has the parent's
  `=X:` variables (none added for its current directory); one given
  `lpCurrentDirectory` `X:` starts in X:'s folder.
- NTFS lists a folder (`ord`) `.` and `..` first, then by the names'
  UTF-16 units compared one by one, each upcased: ` a !a #a +a -a 0 10
  2a 9 a a- a.b a0 aa aZ a_ B c f k Z [a ]a ^a _a `a {a ~a`, then
  `µx È é ß ıx ÿ ſx ǅx ςx А K ...`, non-BMP names by their surrogates
  (U+10428 and U+1F600 before U+E000 and U+FF41). The upcase table (`mk`
  pairs: a second name that is the first upcased fails with 80) has a
  capital for a letter only where the capital's small letter is it
  again (ı, ſ, µ, ς, ǅ are their own; ǆ is one name with ǅ or Ǆ; ÿ Ÿ; ａ Ａ; ⓐ Ⓐ; ⅰ Ⅰ),
  none for Georgian (ა, Ა) and Cherokee small letters (ᏸ, Ᏸ), none
  outside the BMP (U+10428, U+10400), ß and ẞ two names.
